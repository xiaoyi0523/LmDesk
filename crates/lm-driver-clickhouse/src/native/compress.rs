//! ClickHouse 原生压缩帧（审计数据源第 18 条）：CityHash128 校验
//! （v1.0.2 变体，与 ClickHouse 服务端一致）+ LZ4(0x82)/ZSTD(0x90)
//! 压缩块。帧格式：checksum[16] + method[1] + compressed_size u32 LE
//! （含 9 字节头）+ original_size u32 LE + 压缩载荷。

use super::*;

// CityHash v1.0.2（ClickHouse 使用的变体）
const K0: u64 = 0xc3a5c85c97cb3127;
const K1: u64 = 0xb492b66fbe98f273;
const K2: u64 = 0x9ae16a3b2f90404f;
const K3: u64 = 0xc949d7c7509e6557;

fn fetch64(s: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(s[at..at + 8].try_into().unwrap())
}
fn fetch32(s: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(s[at..at + 4].try_into().unwrap())
}
fn rotate(v: u64, shift: u32) -> u64 {
    if shift == 0 { v } else { v.rotate_right(shift) }
}
fn shift_mix(v: u64) -> u64 {
    v ^ (v >> 47)
}
fn hash128_to_64(l: u64, h: u64) -> u64 {
    const K_MUL: u64 = 0x9ddfea08eb382d69;
    let mut a = (l ^ h).wrapping_mul(K_MUL);
    a ^= a >> 47;
    let mut b = (h ^ a).wrapping_mul(K_MUL);
    b ^= b >> 47;
    b.wrapping_mul(K_MUL)
}
fn hash_len16(u: u64, v: u64) -> u64 {
    hash128_to_64(u, v)
}
fn hash_len0to16(s: &[u8]) -> u64 {
    let len = s.len();
    if len > 8 {
        let a = fetch64(s, 0);
        let b = fetch64(s, len - 8);
        return hash_len16(a, rotate(b.wrapping_add(len as u64), len as u32)) ^ b;
    }
    if len >= 4 {
        let a = u64::from(fetch32(s, 0));
        return hash_len16((len as u64).wrapping_add(a << 3), u64::from(fetch32(s, len - 4)));
    }
    if len > 0 {
        let a = u32::from(s[0]);
        let b = u32::from(s[len >> 1]);
        let c = u32::from(s[len - 1]);
        let y = a + (b << 8);
        let z = len as u32 + (c << 2);
        return shift_mix((y as u64).wrapping_mul(K2) ^ (z as u64).wrapping_mul(K3)).wrapping_mul(K2);
    }
    K2
}
fn weak_hash32(w: u64, x: u64, y: u64, z: u64, mut a: u64, mut b: u64) -> (u64, u64) {
    a = a.wrapping_add(w);
    b = rotate(b.wrapping_add(a).wrapping_add(z), 21);
    let c = a;
    a = a.wrapping_add(x);
    a = a.wrapping_add(y);
    b = b.wrapping_add(rotate(a, 44));
    (a.wrapping_add(z), b.wrapping_add(c))
}
fn weak_hash32_bytes(s: &[u8], at: usize, a: u64, b: u64) -> (u64, u64) {
    weak_hash32(
        fetch64(s, at),
        fetch64(s, at + 8),
        fetch64(s, at + 16),
        fetch64(s, at + 24),
        a,
        b,
    )
}

fn city_murmur(s: &[u8], seed: (u64, u64)) -> (u64, u64) {
    let (mut a, mut b) = seed;
    let (mut c, mut d);
    let mut len = s.len();
    let mut at = 0usize;
    if len <= 16 {
        a = shift_mix(a.wrapping_mul(K1)).wrapping_mul(K1);
        c = b.wrapping_mul(K1).wrapping_add(hash_len0to16(s));
        d = shift_mix(a.wrapping_add(if len >= 8 { fetch64(s, 0) } else { c }));
    } else {
        c = hash_len16(fetch64(s, len - 8).wrapping_add(K1), a);
        d = hash_len16(
            b.wrapping_add(len as u64),
            c.wrapping_add(fetch64(s, len - 16)),
        );
        a = a.wrapping_add(d);
        loop {
            a ^= shift_mix(fetch64(s, at).wrapping_mul(K1)).wrapping_mul(K1);
            a = a.wrapping_mul(K1);
            b ^= a;
            c ^= shift_mix(fetch64(s, at + 8).wrapping_mul(K1)).wrapping_mul(K1);
            c = c.wrapping_mul(K1);
            d ^= c;
            at += 16;
            len -= 16;
            if len <= 16 {
                break;
            }
        }
    }
    a = hash_len16(a, c);
    b = hash_len16(d, b);
    (a ^ b, hash_len16(b, a))
}

fn city_hash128_with_seed(s: &[u8], seed: (u64, u64)) -> (u64, u64) {
    if s.len() < 128 {
        return city_murmur(s, seed);
    }
    let mut v: (u64, u64);
    let mut w: (u64, u64);
    let mut x = seed.0;
    let mut y = seed.1;
    let mut z = (s.len() as u64).wrapping_mul(K1);
    v = (
        rotate(y ^ K1, 49).wrapping_mul(K1).wrapping_add(fetch64(s, 0)),
        0,
    );
    v.1 = rotate(v.0, 42).wrapping_mul(K1).wrapping_add(fetch64(s, 8));
    w = (rotate(y.wrapping_add(z), 35).wrapping_mul(K1).wrapping_add(x), 0);
    w.1 = rotate(x.wrapping_add(fetch64(s, 88)), 53).wrapping_mul(K1);
    let mut at = 0usize;
    let mut len = s.len();
    loop {
        for _ in 0..2 {
            x = rotate(
                x.wrapping_add(y).wrapping_add(v.0).wrapping_add(fetch64(s, at + 16)),
                37,
            )
            .wrapping_mul(K1);
            y = rotate(
                y.wrapping_add(v.1).wrapping_add(fetch64(s, at + 48)),
                42,
            )
            .wrapping_mul(K1);
            x ^= w.1;
            y ^= v.0;
            z = rotate(z ^ w.0, 33);
            v = weak_hash32_bytes(s, at, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
            w = weak_hash32_bytes(s, at + 32, z.wrapping_add(w.1), y);
            std::mem::swap(&mut z, &mut x);
            at += 64;
        }
        len -= 128;
        if len < 128 {
            break;
        }
    }
    y = y.wrapping_add(rotate(w.0, 37).wrapping_mul(K0)).wrapping_add(z);
    x = x.wrapping_add(rotate(v.0.wrapping_add(z), 49).wrapping_mul(K0));
    let mut tail_done = 0usize;
    while tail_done < len {
        tail_done += 32;
        y = rotate(y.wrapping_sub(x), 42).wrapping_mul(K0).wrapping_add(v.1);
        w.0 = w.0.wrapping_add(fetch64(s, at + len - tail_done + 16));
        x = rotate(x, 49).wrapping_mul(K0).wrapping_add(w.0);
        w.0 = w.0.wrapping_add(v.0);
        v = weak_hash32_bytes(s, at + len - tail_done, v.0, v.1);
    }
    x = hash_len16(x, v.0);
    y = hash_len16(y, w.0);
    (
        hash_len16(x.wrapping_add(v.1), w.1).wrapping_add(y),
        hash_len16(x.wrapping_add(w.1), y.wrapping_add(v.1)),
    )
}

/// CityHash128（ClickHouse 校验和）：返回 16 字节小端（low, high）。
pub fn city_hash128(s: &[u8]) -> [u8; 16] {
    let (low, high) = if s.len() >= 16 {
        city_hash128_with_seed(&s[16..], (fetch64(s, 0) ^ K3, fetch64(s, 8)))
    } else if s.len() >= 8 {
        city_hash128_with_seed(
            &[],
            (
                fetch64(s, 0) ^ (s.len() as u64).wrapping_mul(K0),
                fetch64(s, s.len() - 8) ^ K1,
            ),
        )
    } else {
        city_hash128_with_seed(s, (K0, K1))
    };
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&low.to_le_bytes());
    out[8..].copy_from_slice(&high.to_le_bytes());
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    #[default]
    None,
    Lz4,
    Zstd,
}

impl Compression {
    pub fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            None | Some("") | Some("none") | Some("0") | Some("false") => Ok(Self::None),
            Some("lz4") | Some("1") | Some("true") => Ok(Self::Lz4),
            Some("zstd") => Ok(Self::Zstd),
            Some(other) => Err(DbError::Connection(format!(
                "ClickHouse compression 不合法: {other}（应为 none/lz4/zstd）"
            ))),
        }
    }
    pub fn enabled(&self) -> bool {
        *self != Self::None
    }
}

/// 压缩一个块载荷为 CH 帧（checksum + 头 + 载荷）。
pub fn compress_frame(method: Compression, data: &[u8]) -> Result<Vec<u8>> {
    let (code, payload): (u8, Vec<u8>) = match method {
        Compression::None => return Ok(data.to_vec()),
        Compression::Lz4 => (0x82, lz4_flex::block::compress(data)),
        Compression::Zstd => (
            0x90,
            zstd::bulk::compress(data, 3)
                .map_err(|e| DbError::Other(format!("ZSTD 压缩失败: {e}")))?,
        ),
    };
    let compressed_size = (payload.len() + 9) as u32;
    let mut frame = Vec::with_capacity(16 + compressed_size as usize);
    frame.push(code);
    frame.extend_from_slice(&compressed_size.to_le_bytes());
    frame.extend_from_slice(&(data.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    let checksum = city_hash128(&frame);
    let mut out = Vec::with_capacity(16 + frame.len());
    out.extend_from_slice(&checksum);
    out.extend_from_slice(&frame);
    Ok(out)
}

/// 从 Reader 读一个压缩帧并解压（校验 checksum）。
pub async fn read_compressed_frame(reader: &mut Reader) -> Result<Vec<u8>> {
    let checksum = reader.read_exact(16).await?;
    let header = reader.read_exact(9).await?;
    let method = header[0];
    let compressed_size = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
    let original_size = u32::from_le_bytes(header[5..9].try_into().unwrap()) as usize;
    if compressed_size < 9 || compressed_size > 1 << 30 {
        return Err(DbError::Connection(format!(
            "ClickHouse 压缩帧大小异常: {compressed_size}"
        )));
    }
    let payload = reader.read_exact(compressed_size - 9).await?;
    let mut frame = Vec::with_capacity(compressed_size);
    frame.extend_from_slice(&header);
    frame.extend_from_slice(&payload);
    if city_hash128(&frame).as_slice() != checksum.as_slice() {
        return Err(DbError::Connection(
            "ClickHouse 压缩帧 CityHash128 校验失败".into(),
        ));
    }
    let data = match method {
        0x82 => lz4_flex::block::decompress(&payload, original_size)
            .map_err(|e| DbError::Connection(format!("LZ4 解压失败: {e}")))?,
        0x90 => zstd::bulk::decompress(&payload, original_size)
            .map_err(|e| DbError::Connection(format!("ZSTD 解压失败: {e}")))?,
        other => {
            return Err(DbError::Connection(format!(
                "ClickHouse 未知压缩方法字节: 0x{other:02x}"
            )))
        }
    };
    if data.len() != original_size {
        return Err(DbError::Connection(format!(
            "ClickHouse 解压大小不符: {} != {original_size}",
            data.len()
        )));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn city_hash128_deterministic_and_sensitive() {
        assert_eq!(city_hash128(b""), city_hash128(b""));
        assert_ne!(city_hash128(b"hello"), city_hash128(b"hellp"));
        // 长输入走 >=128 路径
        let long = vec![7u8; 500];
        assert_eq!(city_hash128(&long), city_hash128(&long));
        assert_ne!(city_hash128(&long), city_hash128(&vec![7u8; 499]));
    }

    #[test]
    fn frame_roundtrip_via_bytes() {
        for method in [Compression::Lz4, Compression::Zstd] {
            let data = b"hello clickhouse compression ".repeat(50);
            let frame = compress_frame(method, &data).unwrap();
            assert_eq!(city_hash128(&frame[16..]).as_slice(), &frame[..16]);
            let original = u32::from_le_bytes(frame[21..25].try_into().unwrap()) as usize;
            assert_eq!(original, data.len());
        }
    }
}
