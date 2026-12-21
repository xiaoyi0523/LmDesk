//! DEFLATE 解压（RFC 1951）：读外部 XLSX（zip deflate 条目）用，
//! 避免为 xlsx 引入新依赖。只解压不压缩；写入走 zip stored 条目。

use super::*;

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // 字节位置
    bit: u32,   // 当前字节内位位置
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, pos: 0, bit: 0 }
    }
    fn bits(&mut self, count: u32) -> Result<u32> {
        let mut value = 0u32;
        for i in 0..count {
            if self.pos >= self.data.len() {
                return Err(DbError::Query("压缩数据意外结束".into()));
            }
            let bit = (self.data[self.pos] >> self.bit) & 1;
            value |= u32::from(bit) << i;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(value)
    }
    fn align_byte(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

/// Huffman 解码表：按码长逐位匹配（条目量小，简单可靠）。
struct Huffman {
    /// (code, len, symbol)，code 为位反转后的自然序（逐位累积比较）。
    entries: Vec<(u32, u32, u16)>,
    max_len: u32,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        let max_len = *lengths.iter().max().unwrap_or(&0) as u32;
        if max_len == 0 {
            return Err(DbError::Query("压缩数据 Huffman 表为空".into()));
        }
        let mut bl_count = vec![0u32; (max_len + 1) as usize];
        for &len in lengths {
            if len > 0 {
                bl_count[len as usize] += 1;
            }
        }
        let mut next_code = vec![0u32; (max_len + 1) as usize];
        let mut code = 0u32;
        for bits in 1..=max_len as usize {
            code = (code + bl_count[bits - 1]) << 1;
            next_code[bits] = code;
        }
        let mut entries = Vec::new();
        for (symbol, &len) in lengths.iter().enumerate() {
            if len > 0 {
                entries.push((next_code[len as usize], u32::from(len), symbol as u16));
                next_code[len as usize] += 1;
            }
        }
        Ok(Huffman { entries, max_len })
    }

    fn decode(&self, reader: &mut BitReader) -> Result<u16> {
        let mut code = 0u32;
        for len in 1..=self.max_len {
            code = (code << 1) | reader.bits(1)?;
            for &(entry_code, entry_len, symbol) in &self.entries {
                if entry_len == len && entry_code == code {
                    return Ok(symbol);
                }
            }
        }
        Err(DbError::Query("压缩数据 Huffman 编码无效".into()))
    }
}

const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn inflate_block(
    reader: &mut BitReader,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<()> {
    loop {
        let symbol = lit.decode(reader)?;
        match symbol {
            0..=255 => {
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let idx = (symbol - 257) as usize;
                if idx >= LENGTH_BASE.len() {
                    return Err(DbError::Query("压缩数据长度码无效".into()));
                }
                let length = LENGTH_BASE[idx] + reader.bits(LENGTH_EXTRA[idx])? as usize;
                let dist_symbol = dist.decode(reader)? as usize;
                if dist_symbol >= DIST_BASE.len() {
                    return Err(DbError::Query("压缩数据距离码无效".into()));
                }
                let distance =
                    DIST_BASE[dist_symbol] + reader.bits(DIST_EXTRA[dist_symbol])? as usize;
                if distance > out.len() {
                    return Err(DbError::Query("压缩数据回溯距离越界".into()));
                }
                let start = out.len() - distance;
                for i in 0..length {
                    let byte = out[start + i];
                    out.push(byte);
                }
            }
            _ => return Err(DbError::Query("压缩数据符号无效".into())),
        }
        if out.len() > limit {
            return Err(DbError::Query(format!(
                "解压后超过上限 {limit} 字节，已拒绝（防压缩炸弹）"
            )));
        }
    }
}

/// 解压一段 raw DEFLATE 数据，输出上限 limit 字节。
pub(crate) fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    loop {
        let last = reader.bits(1)? == 1;
        let block_type = reader.bits(2)?;
        match block_type {
            0 => {
                reader.align_byte();
                if reader.pos + 4 > data.len() {
                    return Err(DbError::Query("压缩数据意外结束".into()));
                }
                let len = u16::from_le_bytes([data[reader.pos], data[reader.pos + 1]]) as usize;
                let nlen = u16::from_le_bytes([data[reader.pos + 2], data[reader.pos + 3]]);
                if len as u16 != !nlen {
                    return Err(DbError::Query("压缩数据存储块校验失败".into()));
                }
                reader.pos += 4;
                if reader.pos + len > data.len() {
                    return Err(DbError::Query("压缩数据意外结束".into()));
                }
                out.extend_from_slice(&data[reader.pos..reader.pos + len]);
                reader.pos += len;
                if out.len() > limit {
                    return Err(DbError::Query("解压后超过上限，已拒绝".into()));
                }
            }
            1 => {
                let mut lit_lengths = [0u8; 288];
                lit_lengths[0..144].fill(8);
                lit_lengths[144..256].fill(9);
                lit_lengths[256..280].fill(7);
                lit_lengths[280..288].fill(8);
                let lit = Huffman::new(&lit_lengths)?;
                let dist = Huffman::new(&[5u8; 30])?;
                inflate_block(&mut reader, &lit, &dist, &mut out, limit)?;
            }
            2 => {
                let hlit = reader.bits(5)? as usize + 257;
                let hdist = reader.bits(5)? as usize + 1;
                let hclen = reader.bits(4)? as usize + 4;
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for &idx in ORDER.iter().take(hclen) {
                    code_lengths[idx] = reader.bits(3)? as u8;
                }
                let code_huffman = Huffman::new(&code_lengths)?;
                let total = hlit + hdist;
                let mut lengths = vec![0u8; total];
                let mut i = 0;
                while i < total {
                    let symbol = code_huffman.decode(&mut reader)?;
                    match symbol {
                        0..=15 => {
                            lengths[i] = symbol as u8;
                            i += 1;
                        }
                        16 => {
                            if i == 0 {
                                return Err(DbError::Query("压缩数据重复码无前值".into()));
                            }
                            let prev = lengths[i - 1];
                            let repeat = 3 + reader.bits(2)? as usize;
                            for _ in 0..repeat {
                                if i >= total {
                                    return Err(DbError::Query("压缩数据码长溢出".into()));
                                }
                                lengths[i] = prev;
                                i += 1;
                            }
                        }
                        17 => {
                            let repeat = 3 + reader.bits(3)? as usize;
                            i = (i + repeat).min(total + 1);
                            if i > total {
                                return Err(DbError::Query("压缩数据码长溢出".into()));
                            }
                        }
                        18 => {
                            let repeat = 11 + reader.bits(7)? as usize;
                            i += repeat;
                            if i > total {
                                return Err(DbError::Query("压缩数据码长溢出".into()));
                            }
                        }
                        _ => return Err(DbError::Query("压缩数据码长符号无效".into())),
                    }
                }
                let lit = Huffman::new(&lengths[..hlit])?;
                let dist = Huffman::new(&lengths[hlit..])?;
                inflate_block(&mut reader, &lit, &dist, &mut out, limit)?;
            }
            _ => return Err(DbError::Query("压缩数据块类型无效".into())),
        }
        if last {
            break;
        }
    }
    Ok(out)
}

/// CRC32（zip 条目校验）。
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *entry = c;
    }
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc = table[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xffff_ffff
}
