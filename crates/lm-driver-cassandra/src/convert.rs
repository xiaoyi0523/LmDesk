use super::*;

/// scylla QueryResult → 统一结果（run_cql 与原生分页共用）。
pub(crate) fn scylla_result_to_query(
    result: scylla::response::query_result::QueryResult,
) -> Result<QueryResult> {
    if !result.is_rows() {
        return Ok(QueryResult::affected(0));
    }
    let rows_result = result
        .into_rows_result()
        .map_err(|e| DbError::Query(e.to_string()))?;
    let columns: Vec<String> = rows_result
        .column_specs()
        .iter()
        .map(|spec| spec.name().to_string())
        .collect();
    let mut rows = Vec::with_capacity(rows_result.rows_num());
    for row in rows_result
        .rows::<Row>()
        .map_err(|e| DbError::Query(e.to_string()))?
    {
        let row = row.map_err(|e| DbError::Query(e.to_string()))?;
        rows.push(
            row.columns
                .iter()
                .map(|cell| cell.as_ref().map(cql_value_to_json).unwrap_or(Json::Null))
                .collect(),
        );
    }
    Ok(QueryResult::new(columns, rows))
}

/// 从统一结果里取文本单元格（元数据查询专用，非文本/NULL 按空串处理）。
pub(crate) fn text_cell(result: &QueryResult, row: usize, col: usize) -> String {
    result
        .rows
        .get(row)
        .and_then(|r| r.get(col))
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn int_cell(result: &QueryResult, row: usize, col: usize) -> i64 {
    result
        .rows
        .get(row)
        .and_then(|r| r.get(col))
        .and_then(Json::as_i64)
        .unwrap_or(-1)
}

/// 列排序键：分区键 → 聚簇键（各自按 position）→ 静态列 → 普通列。
pub(crate) fn column_sort_key(kind: &str, position: i64) -> (u8, i64) {
    match kind {
        "partition_key" => (0, position),
        "clustering" => (1, position),
        "static" => (2, position),
        _ => (3, position),
    }
}

/// 字节转 base64 字符串（带 `base64:` 前缀以便前端区分普通文本）。
pub(crate) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("base64:");
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn f64_json(v: f64) -> Json {
    serde_json::Number::from_f64(v)
        .map(Json::Number)
        .unwrap_or_else(|| Json::String(v.to_string()))
}

/// 二进制补码大端字节（CQL varint 表示）转十进制字符串，任意精度。
pub(crate) fn varint_bytes_to_decimal(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "0".to_string();
    }
    let negative = bytes[0] & 0x80 != 0;
    // 取绝对值的字节表示：负数做二进制补码取反加一
    let mut magnitude: Vec<u8> = bytes.to_vec();
    if negative {
        let mut carry = 1u16;
        for b in magnitude.iter_mut().rev() {
            let v = (!*b) as u16 + carry;
            *b = (v & 0xff) as u8;
            carry = v >> 8;
        }
    }
    // 逐字节 value = value * 256 + byte，digits 为小端 base-1e9
    let mut digits: Vec<u32> = vec![0];
    for &byte in &magnitude {
        let mut carry = u64::from(byte);
        for d in &mut digits {
            let cur = u64::from(*d) * 256 + carry;
            *d = (cur % 1_000_000_000) as u32;
            carry = cur / 1_000_000_000;
        }
        while carry > 0 {
            digits.push((carry % 1_000_000_000) as u32);
            carry /= 1_000_000_000;
        }
    }
    let mut out = String::new();
    if negative && digits.iter().any(|&d| d != 0) {
        out.push('-');
    }
    let mut iter = digits.iter().rev();
    if let Some(first) = iter.next() {
        out.push_str(&first.to_string());
        for d in iter {
            out.push_str(&format!("{d:09}"));
        }
    }
    out
}

/// CQL decimal（整数值 × 10^-scale）转十进制字符串，保精度。
pub(crate) fn decimal_to_string(bytes: &[u8], scale: i32) -> String {
    let int_str = varint_bytes_to_decimal(bytes);
    if scale == 0 {
        return int_str;
    }
    let (sign, digits) = match int_str.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", int_str.as_str()),
    };
    if scale < 0 {
        return format!("{sign}{digits}{}", "0".repeat((-scale) as usize));
    }
    let scale = scale as usize;
    if digits.len() > scale {
        let split = digits.len() - scale;
        format!("{sign}{}.{}", &digits[..split], &digits[split..])
    } else {
        format!("{sign}0.{}{digits}", "0".repeat(scale - digits.len()))
    }
}

/// CQL time（自午夜纳秒数）转 `HH:MM:SS[.fffffffff]`（尾零修剪）。
pub(crate) fn time_to_string(nanos: i64) -> String {
    let secs = nanos.div_euclid(1_000_000_000);
    let frac = nanos.rem_euclid(1_000_000_000);
    let base = format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    );
    if frac == 0 {
        base
    } else {
        let frac_str = format!("{frac:09}");
        format!("{base}.{}", frac_str.trim_end_matches('0'))
    }
}

/// Map 的键转 JSON 对象键：仅标量可字符串化，其余返回 None（改走键值对数组）。
pub(crate) fn map_key_to_string(key: &CqlValue) -> Option<String> {
    match key {
        CqlValue::Ascii(s) | CqlValue::Text(s) => Some(s.clone()),
        CqlValue::Boolean(b) => Some(b.to_string()),
        CqlValue::Int(i) => Some(i.to_string()),
        CqlValue::BigInt(i) => Some(i.to_string()),
        CqlValue::SmallInt(i) => Some(i.to_string()),
        CqlValue::TinyInt(i) => Some(i.to_string()),
        CqlValue::Counter(c) => Some(c.0.to_string()),
        CqlValue::Uuid(u) => Some(u.to_string()),
        CqlValue::Timeuuid(t) => Some(t.to_string()),
        CqlValue::Inet(ip) => Some(ip.to_string()),
        _ => None,
    }
}

/// 把一个 CQL 值转成 JSON 值。集合/元组转数组、Map/UDT 转对象、
/// blob 转 `base64:` 前缀字符串、decimal/varint 转字符串保精度、
/// 日期时间转字符串、NULL 由调用方处理。
pub(crate) fn cql_value_to_json(value: &CqlValue) -> Json {
    match value {
        CqlValue::Ascii(s) | CqlValue::Text(s) => json!(s),
        CqlValue::Boolean(b) => json!(b),
        CqlValue::Blob(bytes) => json!(base64_encode(bytes)),
        CqlValue::Counter(c) => json!(c.0),
        CqlValue::Decimal(d) => {
            let (bytes, scale) = d.as_signed_be_bytes_slice_and_exponent();
            json!(decimal_to_string(bytes, scale))
        }
        CqlValue::Date(d) => {
            // CqlDate 是以 2^31 为零点的天数
            let days = i64::from(d.0) - (1i64 << 31);
            let date = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
                .and_then(|epoch| epoch.checked_add_signed(chrono::Duration::days(days)));
            match date {
                Some(date) => json!(date.format("%Y-%m-%d").to_string()),
                None => json!(format!("<date out of range: {}>", d.0)),
            }
        }
        CqlValue::Double(v) => f64_json(*v),
        CqlValue::Float(v) => f64_json(f64::from(*v)),
        CqlValue::Duration(d) => json!(format!("{}mo{}d{}ns", d.months, d.days, d.nanoseconds)),
        // 空值与 NULL 不同（旧版遗留），用空串区分
        CqlValue::Empty => json!(""),
        CqlValue::Int(i) => json!(i),
        CqlValue::BigInt(i) => json!(i),
        CqlValue::SmallInt(i) => json!(i),
        CqlValue::TinyInt(i) => json!(i),
        CqlValue::Timestamp(ts) => match chrono::DateTime::from_timestamp_millis(ts.0) {
            Some(dt) => json!(dt.format("%Y-%m-%d %H:%M:%S%.3fZ").to_string()),
            None => json!(format!("<timestamp out of range: {}>", ts.0)),
        },
        CqlValue::Inet(ip) => json!(ip.to_string()),
        CqlValue::List(items) | CqlValue::Set(items) | CqlValue::Vector(items) => {
            Json::Array(items.iter().map(cql_value_to_json).collect())
        }
        CqlValue::Map(pairs) => {
            let mut object = JsonMap::new();
            let mut as_object = true;
            for (k, v) in pairs {
                match map_key_to_string(k) {
                    Some(key) if !object.contains_key(&key) => {
                        object.insert(key, cql_value_to_json(v));
                    }
                    _ => {
                        as_object = false;
                        break;
                    }
                }
            }
            if as_object {
                Json::Object(object)
            } else {
                Json::Array(
                    pairs
                        .iter()
                        .map(|(k, v)| Json::Array(vec![cql_value_to_json(k), cql_value_to_json(v)]))
                        .collect(),
                )
            }
        }
        CqlValue::UserDefinedType { fields, .. } => Json::Object(
            fields
                .iter()
                .map(|(name, v)| {
                    (
                        name.clone(),
                        v.as_ref().map(cql_value_to_json).unwrap_or(Json::Null),
                    )
                })
                .collect(),
        ),
        CqlValue::Time(t) => json!(time_to_string(t.0)),
        CqlValue::Timeuuid(t) => json!(t.to_string()),
        CqlValue::Tuple(items) => Json::Array(
            items
                .iter()
                .map(|item| item.as_ref().map(cql_value_to_json).unwrap_or(Json::Null))
                .collect(),
        ),
        CqlValue::Uuid(u) => json!(u.to_string()),
        CqlValue::Varint(v) => json!(varint_bytes_to_decimal(v.as_signed_bytes_be_slice())),
        // CqlValue 是 non_exhaustive，未来新类型走 CQL 字面量文本兜底
        other => json!(other.to_string()),
    }
}

/// 切分待执行 CQL：BATCH 块整块一条，其余按分号切分。
pub(crate) fn split_cql(sql: &str) -> Vec<String> {
    let head: String = sql
        .trim_start()
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_uppercase();
    if head.starts_with("BEGIN BATCH")
        || head.starts_with("BEGIN UNLOGGED BATCH")
        || head.starts_with("BEGIN COUNTER BATCH")
    {
        return vec![sql.trim().to_string()];
    }
    split_sql_statements(sql)
}

/// 解析 `USE <keyspace>`（带或不带双引号），命中返回 keyspace 名。
pub(crate) fn parse_use_keyspace(stmt: &str) -> Option<String> {
    let mut parts = stmt.trim().splitn(2, char::is_whitespace);
    if !parts.next()?.eq_ignore_ascii_case("use") {
        return None;
    }
    let rest = parts.next()?.trim().trim_end_matches(';').trim();
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return None;
    }
    Some(rest.trim_matches('"').replace("\"\"", "\""))
}

