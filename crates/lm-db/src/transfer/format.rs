//! 导出格式与导入文件编码解码。

use super::*;

// ---------------------------------------------------------------------------
// 导出格式
// ---------------------------------------------------------------------------

/// 导出格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Json,
    Sql,
}

impl ExportFormat {
    /// 解析格式名（大小写不敏感，可带前导 `.`，如 `.csv`）。
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "csv" => Ok(ExportFormat::Csv),
            "json" => Ok(ExportFormat::Json),
            "sql" => Ok(ExportFormat::Sql),
            other => Err(DbError::Other(format!(
                "不支持的导出格式: {other}（可选 csv / json / sql）"
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
            ExportFormat::Sql => "sql",
        }
    }
}

impl std::str::FromStr for ExportFormat {
    type Err = DbError;
    fn from_str(s: &str) -> Result<Self> {
        ExportFormat::parse(s)
    }
}

impl std::fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// 导入文件编码解码
// ---------------------------------------------------------------------------

/// 前端可选的导入编码（值即传给 [`decode_import_bytes`] 的标签）。
pub const IMPORT_ENCODINGS: &[&str] = &[
    "auto",
    "utf-8",
    "gbk",
    "gb18030",
    "big5",
    "shift_jis",
    "euc-jp",
    "euc-kr",
    "utf-16le",
    "utf-16be",
    "windows-1252",
    "iso-8859-1",
];

/// 把导入文件字节解码为文本。
///
/// - `encoding` 为 `None`/空/`auto`：先看 BOM（UTF-8/UTF-16LE/
///   UTF-16BE），无 BOM 时严格 UTF-8，失败则按 GBK 解码（国内
///   Excel 导出的 CSV 最常见）；GBK 仍有无法解码的字节时报错，
///   提示手动选编码，而不是塞替换字符静默损坏数据。
/// - 显式编码走 encoding_rs 的 WHATWG 标签（`gb2312` 按规范映射
///   到 GBK 超集；`iso-8859-1` 标签在 WHATWG 里映射到
///   windows-1252，这里特判为真 ISO-8859-1 逐字节映射，与终端
///   编码模块口径一致）。显式编码解出替换字符同样报错。
/// - 结果剥掉首部 BOM 字符（U+FEFF）。
pub fn decode_import_bytes(bytes: &[u8], encoding: Option<&str>) -> Result<String> {
    let label = encoding.map(str::trim).filter(|s| !s.is_empty());
    let text = match label {
        None => decode_auto(bytes)?,
        Some(label) if label.eq_ignore_ascii_case("auto") => decode_auto(bytes)?,
        Some(label) => decode_labeled(bytes, label)?,
    };
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

pub(crate) fn decode_auto(bytes: &[u8]) -> Result<String> {
    // BOM 优先：UTF-16 无 BOM 时无法与单字节编码可靠区分，不猜
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec()).map_err(|_| {
            DbError::Other("导入文件带 UTF-8 BOM 但内容不是有效 UTF-8".to_string())
        });
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let label = if bytes.starts_with(&[0xFF, 0xFE]) {
            "utf-16le"
        } else {
            "utf-16be"
        };
        return decode_labeled(bytes, label);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_string());
    }
    // 非 UTF-8：国内场景绝大多数是 GBK/GB18030，先 GBK 严格试
    let (text, _, had_errors) = encoding_rs::GBK.decode(bytes);
    if !had_errors {
        return Ok(text.into_owned());
    }
    Err(DbError::Other(
        "导入文件不是 UTF-8，按 GBK 自动解码也有无法识别的字节；\
         请在导入选项里手动选择文件编码（如 GB18030 / Big5 / Shift_JIS / UTF-16）"
            .to_string(),
    ))
}

pub(crate) fn decode_labeled(bytes: &[u8], label: &str) -> Result<String> {
    let normalized = label.to_ascii_lowercase().replace('_', "-");
    if matches!(normalized.as_str(), "iso-8859-1" | "iso8859-1" | "latin1") {
        // 真 ISO-8859-1：字节值即码点（encoding_rs 会把该标签映射到
        // windows-1252，0x80–0x9F 段结果不同，故手工映射）
        return Ok(bytes.iter().map(|b| *b as char).collect());
    }
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes()).ok_or_else(|| {
        DbError::Other(format!(
            "不支持的导入编码: {label}（可选 {}）",
            IMPORT_ENCODINGS.join(" / ")
        ))
    })?;
    // UTF-16 的 BOM 与显式标签冲突时以标签为准，encoding_rs 的
    // decode 会按 BOM 嗅探改判，故 UTF-16 手工剥 BOM 后再解
    let bytes = match normalized.as_str() {
        "utf-16le" => bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes),
        "utf-16be" => bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes),
        "utf-8" => bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes),
        _ => bytes,
    };
    let (text, _, had_errors) = encoding.decode(bytes);
    if had_errors {
        return Err(DbError::Other(format!(
            "导入文件按 {label} 解码出现无法识别的字节，编码可能选错了；\
             可换一种编码重试（如 GB18030 覆盖面最广）"
        )));
    }
    Ok(text.into_owned())
}
