//! 所选 charset 的真转码：接收增量解码（分包边界不乱码）、发送按编码编码。
//! UTF-8/GBK/GB2312/GB18030 走 encoding_rs（GB2312 按 WHATWG 映射到 GBK 超集）；
//! ISO-8859-1 与 ASCII 手工逐字节（encoding_rs 把 iso-8859-1 标签映射到
//! windows-1252，0x80..=0x9F 段与真 Latin-1 不同，故不用它）。

use encoding_rs::{CoderResult, Decoder, Encoding, GB18030, GBK, UTF_8};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    Utf8,
    Gbk,
    Gb2312,
    Gb18030,
    Iso8859_1,
    Ascii,
}

pub const CHARSET_NAMES: [&str; 6] =
    ["UTF-8", "GBK", "GB2312", "GB18030", "ISO-8859-1", "ASCII"];

impl Charset {
    /// 解析前端/配置里的编码名（大小写不敏感；Latin1/空/自动按 ISO-8859-1/UTF-8）。
    /// 未知名称返回 None，调用方应报错而不是静默回退。
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().replace('_', "-").as_str() {
            "" | "自动" | "AUTO" | "UTF-8" | "UTF8" => Some(Self::Utf8),
            "GBK" => Some(Self::Gbk),
            "GB2312" | "GB-2312" | "EUC-CN" => Some(Self::Gb2312),
            "GB18030" | "GB-18030" => Some(Self::Gb18030),
            "ISO-8859-1" | "ISO8859-1" | "LATIN1" | "LATIN-1" => Some(Self::Iso8859_1),
            "ASCII" | "US-ASCII" => Some(Self::Ascii),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Gbk => "GBK",
            Self::Gb2312 => "GB2312",
            Self::Gb18030 => "GB18030",
            Self::Iso8859_1 => "ISO-8859-1",
            Self::Ascii => "ASCII",
        }
    }

    pub(super) fn encoding(&self) -> Option<&'static Encoding> {
        match self {
            Self::Utf8 => Some(UTF_8),
            Self::Gbk | Self::Gb2312 => Some(GBK),
            Self::Gb18030 => Some(GB18030),
            Self::Iso8859_1 | Self::Ascii => None,
        }
    }

    /// 发送方向：Unicode 文本 -> 所选编码字节。无法表示的字符替换为 '?'，
    /// 不用 encoding_rs 默认的数值字符引用（&#...;）污染终端输入。
    pub fn encode(&self, text: &str) -> Vec<u8> {
        match self {
            Self::Iso8859_1 => text
                .chars()
                .map(|c| if (c as u32) <= 0xFF { c as u8 } else { b'?' })
                .collect(),
            Self::Ascii => text
                .chars()
                .map(|c| if (c as u32) <= 0x7F { c as u8 } else { b'?' })
                .collect(),
            _ => {
                let enc = self.encoding().unwrap();
                let (bytes, _, had_errors) = enc.encode(text);
                if !had_errors {
                    return bytes.into_owned();
                }
                let mut out = Vec::with_capacity(bytes.len());
                for c in text.chars() {
                    let mut buf = [0u8; 4];
                    let (b, _, err) = enc.encode(c.encode_utf8(&mut buf));
                    if err {
                        out.push(b'?');
                    } else {
                        out.extend_from_slice(&b);
                    }
                }
                out
            }
        }
    }

    pub fn decoder(&self) -> CharsetDecoder {
        CharsetDecoder {
            charset: *self,
            inner: self.encoding().map(|e| e.new_decoder()),
        }
    }

    /// 一次性解码（内部仍走增量解码器并 flush）。
    pub fn decode(&self, bytes: &[u8]) -> String {
        let mut d = self.decoder();
        let mut s = d.decode_chunk(bytes);
        s.push_str(&d.finish());
        s
    }
}

/// 增量解码器：跨包保留未完整的多字节序列，分包边界不产生替换字符。
/// 切换编码时丢弃旧解码器、新建即可（新数据按新编码解）。
pub struct CharsetDecoder {
    pub(super) charset: Charset,
    pub(super) inner: Option<Decoder>,
}

impl CharsetDecoder {
    pub fn charset(&self) -> Charset {
        self.charset
    }

    pub fn decode_chunk(&mut self, bytes: &[u8]) -> String {
        self.decode_inner(bytes, false)
    }

    /// 流结束时 flush：残缺序列产出 U+FFFD。
    pub fn finish(&mut self) -> String {
        self.decode_inner(&[], true)
    }

    pub(super) fn decode_inner(&mut self, bytes: &[u8], last: bool) -> String {
        match self.charset {
            Charset::Iso8859_1 => bytes.iter().map(|&b| b as char).collect(),
            Charset::Ascii => bytes
                .iter()
                .map(|&b| if b <= 0x7F { b as char } else { '\u{FFFD}' })
                .collect(),
            _ => {
                let dec = self.inner.as_mut().expect("encoding_rs 解码器");
                let mut out = String::new();
                let mut rest = bytes;
                loop {
                    // 预留足够空间，避免 OutputFull 时反复扩容
                    let need = dec
                        .max_utf8_buffer_length(rest.len())
                        .unwrap_or(rest.len() * 3 + 8);
                    out.reserve(need);
                    let (result, read, _) = dec.decode_to_string(rest, &mut out, last);
                    rest = &rest[read..];
                    match result {
                        CoderResult::InputEmpty => break,
                        CoderResult::OutputFull => continue,
                    }
                }
                out
            }
        }
    }
}
