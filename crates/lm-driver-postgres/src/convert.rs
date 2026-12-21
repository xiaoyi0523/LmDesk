use super::*;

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
/// 按 PostgreSQL 类型名分派：布尔/整数/浮点/Numeric（字符串保精度）/
/// 文本/UUID/JSON/日期时间（字符串）/bytea（`base64:` 前缀字符串）/
/// 数组（JSON 数组）/NULL。
pub(crate) fn cell_to_json(row: &PgRow, idx: usize) -> Json {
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

// 数组类型名 sqlx 报 "INT4[]" 形式（PG 内部名 _INT4 不会出现，实测）；
// 两种写法都认。元素按位宽解码（i64 解 INT4[] 会失败，与标量同理）。
let elem = ty
.strip_suffix("[]")
.or_else(|| ty.strip_prefix('_'));
if let Some(elem) = elem {
match elem {
"BOOL" => try_decode!(Vec<Option<bool>>, |v: Vec<Option<bool>>| {
Json::Array(v.into_iter().map(|x| json!(x)).collect())
}),
"INT2" => try_decode!(Vec<Option<i16>>, |v: Vec<Option<i16>>| {
Json::Array(v.into_iter().map(|x| json!(x)).collect())
}),
"INT4" => try_decode!(Vec<Option<i32>>, |v: Vec<Option<i32>>| {
Json::Array(v.into_iter().map(|x| json!(x)).collect())
}),
"INT8" | "OID" => {
try_decode!(Vec<Option<i64>>, |v: Vec<Option<i64>>| {
Json::Array(v.into_iter().map(|x| json!(x)).collect())
})
}
"FLOAT4" => try_decode!(Vec<Option<f32>>, |v: Vec<Option<f32>>| {
Json::Array(
v.into_iter()
.map(|x| x.map(|f| f64_json(f as f64)).unwrap_or(Json::Null))
.collect(),
)
}),
"FLOAT8" => try_decode!(Vec<Option<f64>>, |v: Vec<Option<f64>>| {
Json::Array(
v.into_iter()
.map(|x| x.map(f64_json).unwrap_or(Json::Null))
.collect(),
)
}),
_ => try_decode!(Vec<Option<String>>, |v: Vec<Option<String>>| {
Json::Array(v.into_iter().map(|x| json!(x)).collect())
}),
}
}

match ty.as_str() {
"BOOL" => try_decode!(bool, |v: bool| json!(v)),
"INT2" => try_decode!(i16, |v: i16| json!(v)),
"INT4" => try_decode!(i32, |v: i32| json!(v)),
"INT8" => try_decode!(i64, |v: i64| json!(v)),
"OID" => {
try_decode!(sqlx::postgres::types::Oid, |v: sqlx::postgres::types::Oid| json!(v.0));
try_decode!(i64, |v: i64| json!(v));
}
"FLOAT4" => try_decode!(f32, |v: f32| f64_json(v as f64)),
"FLOAT8" => try_decode!(f64, f64_json),
"NUMERIC" | "MONEY" => try_decode!(rust_decimal::Decimal, |v: rust_decimal::Decimal| {
json!(v.to_string())
}),
"BYTEA" => try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v))),
"JSON" | "JSONB" => try_decode!(Json, |v: Json| v),
"UUID" => try_decode!(uuid::Uuid, |v: uuid::Uuid| json!(v.to_string())),
"DATE" => try_decode!(NaiveDate, |v: NaiveDate| {
json!(v.format("%Y-%m-%d").to_string())
}),
"TIME" | "TIMETZ" => try_decode!(NaiveTime, |v: NaiveTime| {
json!(v.format("%H:%M:%S%.f").to_string())
}),
"TIMESTAMP" => try_decode!(NaiveDateTime, |v: NaiveDateTime| {
json!(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
}),
"TIMESTAMPTZ" => try_decode!(DateTime<Utc>, |v: DateTime<Utc>| {
json!(v.to_rfc3339())
}),
"CHAR" => {
// 单字节内部类型
try_decode!(i8, |v: i8| json!(v));
try_decode!(String, |v: String| json!(v));
}
"INET" | "CIDR" => {
// String 兜底解不了 INET/CIDR（实测），用 IpNet 全范围解码；
// 主机地址不带 /32、/128 后缀，与 PG 文本输出一致
try_decode!(ipnet::IpNet, |v: ipnet::IpNet| {
let max = if v.addr().is_ipv4() { 32 } else { 128 };
if v.prefix_len() == max {
json!(v.addr().to_string())
} else {
json!(format!("{}/{}", v.addr(), v.prefix_len()))
}
});
}
_ => {}
}
// 文本类（VARCHAR/TEXT/BPCHAR/NAME/INET/INTERVAL 等）与未命中类型走兜底链
try_decode!(String, |v: String| json!(v));
try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
try_decode!(i64, |v: i64| json!(v));
try_decode!(f64, f64_json);
try_decode!(bool, |v: bool| json!(v));
try_decode!(Json, |v: Json| v);
try_decode!(uuid::Uuid, |v: uuid::Uuid| json!(v.to_string()));
try_decode!(NaiveDateTime, |v: NaiveDateTime| {
json!(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
});
Json::String(format!("<无法解码: {ty}>"))
}

pub(crate) fn rows_to_result(rows: &[PgRow]) -> QueryResult {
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

