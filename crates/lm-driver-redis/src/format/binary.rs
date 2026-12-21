use super::*;

pub fn encode(value: &Value) -> Result<Vec<u8>> {
    match value {
        Value::String(s) => {
            let t = s.trim();
            // 纯 hex（含空格/0x 前缀）按 hex，否则按 base64
            let hexish = t
                .strip_prefix("0x")
                .unwrap_or(t)
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c.is_whitespace());
            if hexish && !t.is_empty() {
                hex_decode(t)
            } else {
                super::super::base64_decode(t).map_err(DbError::Query)
            }
        }
        Value::Object(map) => {
            if let Some(hex) = map.get("$binary_hex").and_then(Value::as_str) {
                hex_decode(hex)
            } else if let Some(b64) = map.get("$binary_b64").and_then(Value::as_str) {
                super::super::base64_decode(b64).map_err(DbError::Query)
            } else {
                Err(DbError::Query(
                    "binary 格式需要 $binary_hex 或 $binary_b64".into(),
                ))
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let n = item
                    .as_u64()
                    .filter(|n| *n <= 255)
                    .ok_or_else(|| DbError::Query("binary 字节数组每项须为 0-255".into()))?;
                out.push(n as u8);
            }
            Ok(out)
        }
        _ => Err(DbError::Query(
            "binary 格式需要 hex/base64 文本或字节数组".into(),
        )),
    }
}
