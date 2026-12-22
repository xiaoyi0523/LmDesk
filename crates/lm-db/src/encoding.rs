//! 字符集可选转码（审计数据源第 18 条）：连接编码可选
//! GBK/GB18030/Big5/Latin1 等。服务端以该编码返回文本、驱动按
//! Latin1 逐字节保留时，结果字符串是 mojibake；转码把字符串按
//! Latin1 还原字节再按目标编码解码。已是正常 Unicode 的字符串
//! （含 Latin1 范围外字符）不触碰，避免二次破坏。

use crate::{DbError, QueryResult, Result};
use serde_json::Value;

pub const SUPPORTED_ENCODINGS: &[&str] = &[
    "UTF-8", "GBK", "GB18030", "GB2312", "Big5", "Latin1", "ISO-8859-1", "windows-1252",
    "Shift_JIS", "EUC-JP", "EUC-KR", "ASCII",
];

fn encoding_for(label: &str) -> Option<&'static encoding_rs::Encoding> {
    match label.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "utf-8" | "utf8" => Some(encoding_rs::UTF_8),
        "gbk" | "gb2312" | "gb-2312" => Some(encoding_rs::GBK),
        "gb18030" => Some(encoding_rs::GB18030),
        "big5" => Some(encoding_rs::BIG5),
        "latin1" | "iso-8859-1" | "windows-1252" => Some(encoding_rs::WINDOWS_1252),
        "shift-jis" | "shift_jis" | "sjis" => Some(encoding_rs::SHIFT_JIS),
        "euc-jp" => Some(encoding_rs::EUC_JP),
        "euc-kr" => Some(encoding_rs::EUC_KR),
        "ascii" => Some(encoding_rs::WINDOWS_1252),
        _ => encoding_rs::Encoding::for_label(label.trim().as_bytes()),
    }
}

pub fn validate_encoding(label: &str) -> Result<()> {
    if encoding_for(label).is_some() {
        Ok(())
    } else {
        Err(DbError::Unsupported(format!(
            "不支持的字符编码 {label}（可选：{}）",
            SUPPORTED_ENCODINGS.join(" / ")
        )))
    }
}

pub fn is_utf8(label: &str) -> bool {
    matches!(label.trim().to_ascii_lowercase().as_str(), "utf-8" | "utf8" | "")
}

/// Latin1 mojibake 字符串 → 目标编码解码；含非 Latin1 字符原样返回。
pub fn transcode_mojibake(text: &str, label: &str) -> String {
    if is_utf8(label) || text.is_ascii() {
        return text.to_string();
    }
    if text.chars().any(|c| (c as u32) > 0xFF) {
        return text.to_string();
    }
    let Some(encoding) = encoding_for(label) else {
        return text.to_string();
    };
    let bytes: Vec<u8> = text.chars().map(|c| c as u8).collect();
    let (decoded, _, had_errors) = encoding.decode(&bytes);
    if had_errors {
        text.to_string()
    } else {
        decoded.into_owned()
    }
}

fn transcode_value(value: &mut Value, label: &str) {
    match value {
        Value::String(s) => *s = transcode_mojibake(s, label),
        Value::Array(items) => items.iter_mut().for_each(|v| transcode_value(v, label)),
        Value::Object(map) => map.values_mut().for_each(|v| transcode_value(v, label)),
        _ => {}
    }
}

/// 对结果集字符串单元格做可选转码（encoding 为 None/UTF-8 时无操作）。
pub fn transcode_results(results: &mut [QueryResult], encoding: Option<&str>) {
    let Some(label) = encoding.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    if is_utf8(label) {
        return;
    }
    for result in results {
        for row in &mut result.rows {
            for cell in row {
                transcode_value(cell, label);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gbk_mojibake_roundtrip() {
        // 中文 GBK 字节按 Latin1 保留的 mojibake
        let (bytes, _, _) = encoding_rs::GBK.encode("中文测试");
        let mojibake: String = bytes.iter().map(|b| *b as char).collect();
        assert_eq!(transcode_mojibake(&mojibake, "GBK"), "中文测试");
        assert_eq!(transcode_mojibake("已是中文", "GBK"), "已是中文");
        assert_eq!(transcode_mojibake("ascii", "GBK"), "ascii");
        assert!(validate_encoding("GB18030").is_ok());
        assert!(validate_encoding("不存在的编码xyz").is_err());
    }
}
