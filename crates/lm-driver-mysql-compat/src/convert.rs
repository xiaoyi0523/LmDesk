use super::*;

/// 文本协议无绑定参数，字符串字面量只能内联：单引号翻倍转义（SQL 标准写法，
/// 两者均支持）。只用于元数据查询里的 schema/表名等已校验标识符。
pub(crate) fn string_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// 以文本协议执行一条查询并取全部行（见 crate 文档：不用预处理语句）。
pub(crate) async fn fetch_all(conn: &mut PoolConnection<MySql>, sql: &str) -> Result<Vec<MySqlRow>> {
    conn.fetch_all(sqlx::raw_sql(sql)).await.map_err(query_err)
}

/// 校验标识符（schema/表名）：非空且不含分号/控制字符；引用转义另行处理。
pub(crate) fn validate_ident(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name
            .chars()
            .any(|c| c == ';' || c == '\0' || c == '\n' || c == '\r')
    {
        return Err(DbError::Query(format!("非法标识符: {name:?}")));
    }
    Ok(())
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

/// 把一行中的一个单元格转成 JSON 值。
///
/// 文本协议下单元格都是文本形式，按列类型分派解码：整数/无符号整数/
/// 浮点/Decimal（字符串保精度，任意精度 bigdecimal，见 Cargo.toml 注释）/
/// 文本/布尔/JSON/日期时间（字符串）/字节（`base64:` 前缀字符串）/NULL。
/// Doris/StarRocks 的 ARRAY/MAP/STRUCT 等复杂类型在 MySQL 协议里以文本形式返回，
/// 落到文本兜底原样展示。
pub(crate) fn cell_to_json(row: &MySqlRow, idx: usize) -> Json {
    let ty = row.column(idx).type_info().name().to_ascii_uppercase();

    macro_rules! try_decode {
        ($t:ty, $conv:expr) => {
            if let Ok(v) = row.try_get::<Option<$t>, _>(idx) {
                return match v {
                    None => Json::Null,
                    Some(v) => ($conv)(v),
                };
            }
        };
    }

    if ty.contains("BOOL") {
        try_decode!(bool, |v: bool| json!(v));
    } else if ty == "JSON" {
        try_decode!(Json, |v: Json| v);
    } else if ty.contains("DECIMAL") || ty.contains("NUMERIC") {
        try_decode!(bigdecimal::BigDecimal, |v: bigdecimal::BigDecimal| {
            json!(v.to_string())
        });
    } else if ty.contains("FLOAT") || ty.contains("DOUBLE") || ty.contains("REAL") {
        try_decode!(f64, f64_json);
    } else if ty.contains("INT") || ty == "YEAR" {
        if ty.contains("UNSIGNED") {
            try_decode!(u64, |v: u64| json!(v));
        }
        try_decode!(i64, |v: i64| json!(v));
        try_decode!(u64, |v: u64| json!(v));
    } else if ty.contains("DATETIME") || ty.contains("TIMESTAMP") {
        try_decode!(NaiveDateTime, |v: NaiveDateTime| {
            json!(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
        });
    } else if ty == "DATE" {
        try_decode!(NaiveDate, |v: NaiveDate| {
            json!(v.format("%Y-%m-%d").to_string())
        });
    } else if ty == "TIME" {
        // TIME 可超出 24 小时，NaiveTime 解不了，用 MySqlTime 全范围解码
        try_decode!(sqlx::mysql::types::MySqlTime, |v: sqlx::mysql::types::MySqlTime| {
            json!(v.to_string())
        });
        try_decode!(NaiveTime, |v: NaiveTime| {
            json!(v.format("%H:%M:%S%.f").to_string())
        });
    } else if ty.contains("BLOB") || ty.contains("BINARY") || ty == "BIT" {
        try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
        try_decode!(u64, |v: u64| json!(v));
    }
    // 文本类（VARCHAR/TEXT/ENUM/SET 等）与未命中分派的类型走兜底链
    try_decode!(String, |v: String| json!(v));
    try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
    try_decode!(i64, |v: i64| json!(v));
    try_decode!(u64, |v: u64| json!(v));
    try_decode!(f64, f64_json);
    try_decode!(bool, |v: bool| json!(v));
    try_decode!(Json, |v: Json| v);
    try_decode!(NaiveDateTime, |v: NaiveDateTime| {
        json!(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
    });
    Json::String(format!("<无法解码: {ty}>"))
}

pub(crate) fn rows_to_result(rows: &[MySqlRow]) -> QueryResult {
    let columns = rows
        .first()
        .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
        .unwrap_or_default();
    let rows = rows
        .iter()
        .map(|r| (0..r.len()).map(|i| cell_to_json(r, i)).collect())
        .collect();
    QueryResult::new(columns, rows)
}

/// 从文本行里取第 `idx` 列的字符串（元数据查询专用，NULL 按空串处理）。
pub(crate) fn text_cell(row: &MySqlRow, idx: usize) -> String {
    row.try_get::<Option<String>, _>(idx)
        .ok()
        .flatten()
        .unwrap_or_default()
}

