//! CSV 编解码（RFC 4180）与导入字面量推断。

use super::*;

// ---------------------------------------------------------------------------
// CSV 编解码（RFC 4180）
// ---------------------------------------------------------------------------

/// 一个 CSV 字段：值 + 是否带引号（导入推断靠它区分字符串与字面量）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvField {
    pub value: String,
    pub quoted: bool,
}

impl CsvField {
    pub fn new(value: impl Into<String>, quoted: bool) -> Self {
        CsvField {
            value: value.into(),
            quoted,
        }
    }
}

/// 解析 CSV 全文为记录列表（字段带引号标记）。
///
/// 支持：引号字段内嵌逗号/换行、`""` 转义、CRLF 与 LF（及孤立 CR）、
/// 文件头 BOM。完全空的行被跳过（尾部换行不产生空记录）；带引号的
/// 空字段 `""` 是真实的一列空字符串，不跳过。
#[allow(unused_assignments)]
pub fn parse_csv_records(content: &str) -> Vec<Vec<CsvField>> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let chars: Vec<char> = content.chars().collect();
    let mut records: Vec<Vec<CsvField>> = Vec::new();
    let mut record: Vec<CsvField> = Vec::new();
    let mut field = String::new();
    let mut field_quoted = false;
    let mut field_started = false;
    let mut record_dirty = false;
    let mut in_quotes = false;
    let mut i = 0;

    macro_rules! end_field {
        () => {{
            record.push(CsvField::new(std::mem::take(&mut field), field_quoted));
            field_quoted = false;
            field_started = false;
        }};
    }
    macro_rules! end_record {
        () => {{
            if record_dirty {
                end_field!();
                records.push(std::mem::take(&mut record));
            } else {
                record.clear();
                field.clear();
                field_quoted = false;
                field_started = false;
            }
            record_dirty = false;
        }};
    }

    while i < chars.len() {
        let ch = chars[i];
        if in_quotes {
            if ch == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' if !field_started => {
                    in_quotes = true;
                    field_quoted = true;
                    field_started = true;
                    record_dirty = true;
                }
                ',' => {
                    record_dirty = true;
                    end_field!();
                }
                '\r' => {
                    if chars.get(i + 1) == Some(&'\n') {
                        i += 1;
                    }
                    end_record!();
                }
                '\n' => end_record!(),
                _ => {
                    field.push(ch);
                    field_started = true;
                    record_dirty = true;
                }
            }
        }
        i += 1;
    }
    // 末尾无换行的最后一条记录（引号未闭合也宽容收尾）
    if record_dirty {
        end_field!();
        records.push(record);
    }
    records
}

/// 解析 CSV 全文为纯字符串记录（丢弃引号标记）。
pub fn parse_csv(content: &str) -> Vec<Vec<String>> {
    parse_csv_records(content)
        .into_iter()
        .map(|record| record.into_iter().map(|f| f.value).collect())
        .collect()
}

/// RFC 4180 字段转义：含逗号/引号/换行时加引号，内部引号双写。
pub fn csv_escape_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// 强制加引号的字段（类型保真用）。
pub(crate) fn csv_quote_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// 字符串外观是否会被导入推断成非字符串（NULL/布尔/数字/空串）。
pub(crate) fn looks_like_literal(value: &str) -> bool {
    value.is_empty()
        || value.eq_ignore_ascii_case("null")
        || value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("false")
        || !matches!(infer_literal(value), Value::String(_))
}

/// 一个单元格值 → CSV 字段文本（含必要的引号）。
///
/// NULL → `NULL`，布尔 → `true`/`false`，数字原样，对象/数组 →
/// JSON 文本；字符串按 RFC 4180 转义，且外观像字面量或带首尾
/// 空白时强制加引号保类型。
pub fn value_to_csv_field(value: &Value) -> String {
    // DB-05：大整数标签导出为裸十进制，导入推断再还原标签
    if let Some(text) = crate::bigint_text(value) {
        return text.to_string();
    }
    match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if looks_like_literal(s) || s.trim() != s {
                csv_quote_field(s)
            } else {
                csv_escape_field(s)
            }
        }
        Value::Array(_) | Value::Object(_) => csv_escape_field(&value.to_string()),
    }
}

pub(crate) fn write_csv_record<W: Write>(writer: &mut W, fields: &[String]) -> Result<()> {
    let line = fields.join(",");
    writer
        .write_all(line.as_bytes())
        .and_then(|_| writer.write_all(b"\r\n"))
        .map_err(|e| DbError::Other(format!("写入导出文件失败: {e}")))
}

/// 写 CSV 表头一行。
pub fn write_csv_header<W: Write>(writer: &mut W, columns: &[String]) -> Result<()> {
    let fields: Vec<String> = columns.iter().map(|c| csv_escape_field(c)).collect();
    write_csv_record(writer, &fields)
}

/// 写一批 CSV 数据行。
pub fn write_csv_rows<W: Write>(writer: &mut W, rows: &[Vec<Value>]) -> Result<()> {
    for row in rows {
        let fields: Vec<String> = row.iter().map(value_to_csv_field).collect();
        write_csv_record(writer, &fields)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 导入字面量推断
// ---------------------------------------------------------------------------

/// 无引号 CSV 字段 → JSON 值推断：
/// 空 / `NULL`（大小写不敏感）→ NULL，`true`/`false` → 布尔，
/// 整数/浮点 → 数字，其余字符串。前导零的数字串（如 `007`、
/// `01.5`）保持字符串防丢零；超 i64/u64 的整数保持字符串保精度；
/// `NaN`/`inf` 不是数字。
pub fn infer_literal(value: &str) -> Value {
    if value.is_empty() || value.eq_ignore_ascii_case("null") {
        return Value::Null;
    }
    if value.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if value.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Some(n) = parse_integer_literal(value) {
        return n;
    }
    if let Some(n) = parse_float_literal(value) {
        return n;
    }
    Value::String(value.to_string())
}

/// 带引号字段一律字符串（保类型），无引号走 [`infer_literal`]。
pub fn infer_csv_field(field: &CsvField) -> Value {
    if field.quoted {
        Value::String(field.value.clone())
    } else {
        infer_literal(&field.value)
    }
}

/// 整数外观校验：可选符号 + 纯数字，前导零（`0` 本身除外）拒绝。
pub(crate) fn parse_integer_literal(value: &str) -> Option<Value> {
    let digits = value
        .strip_prefix(['-', '+'])
        .unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return None; // 前导零：保持字符串
    }
    if let Ok(n) = value.parse::<i64>() {
        // DB-05：超 JS 安全范围打标签，防导入值经前端/JSON 丢精度
        return Some(crate::normalize_bigints(Value::from(n)));
    }
    if let Ok(n) = value.parse::<u64>() {
        return Some(crate::normalize_bigints(Value::from(n)));
    }
    None // 超范围整数保持字符串保精度
}

/// 浮点外观校验：必须含 `.` 或指数，整数部分前导零拒绝，
/// 且整体能被 f64 解析为有限值。
pub(crate) fn parse_float_literal(value: &str) -> Option<Value> {
    if !value.contains(['.', 'e', 'E']) {
        return None;
    }
    // 字符集先行过滤，挡住 NaN/inf/十六进制等 f64 能解析但非数字外观的串
    if !value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'-' | b'+'))
    {
        return None;
    }
    let mantissa = value.split(['e', 'E']).next().unwrap_or(value);
    let int_part = mantissa
        .strip_prefix(['-', '+'])
        .unwrap_or(mantissa)
        .split('.')
        .next()
        .unwrap_or_default();
    if int_part.len() > 1 && int_part.starts_with('0') {
        return None; // 前导零：保持字符串
    }
    let n: f64 = value.parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    serde_json::Number::from_f64(n).map(Value::Number)
}
