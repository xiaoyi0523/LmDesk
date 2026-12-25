//! DuckDB 驱动（duckdb crate，bundled）
//!
//! `ConnectionParams.database` 为数据库文件路径（也兼容 `extra.path`），
//! 填 `:memory:` 时使用内存库。duckdb crate 是同步 API，
//! 所有操作经 `tokio::task::spawn_blocking` 执行，不阻塞异步运行时。
//! 文件库连接按连接 id 缓存复用（Mutex 串行化，见
//! [`evict_cached_connection`]）；内存库不缓存、每次新建，
//! 不同操作之间不共享数据（同一条 `execute` 内共享同一连接）。

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use duckdb::types::{TimeUnit, Value as DuckValue};
use lm_db::{
cached_table_meta, cached_table_total, keyset_where_sql, next_scan_cursor, normalize_page,
page_offset, qualified_name, split_sql_statements, stable_order_sql, store_table_meta,
store_table_total, ConnCache, ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult,
Result, ScanBatch, ScanCursor, TableMeta, TablePage, TableStats, TreeNode,
};
use serde_json::{json, Map, Value as Json};

/// DuckDB 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct DuckdbDriver;

/// 取数据库路径：优先 `database` 字段，其次 `extra.path`。
fn db_path(p: &ConnectionParams) -> Option<String> {
p.database
.as_deref()
.map(str::trim)
.filter(|s|!s.is_empty())
.map(str::to_string)
.or_else(|| {
p.extra_str("path")
.map(str::trim)
.filter(|s|!s.is_empty())
.map(str::to_string)
})
}

/// 构造 DSN：DuckDB 的连接串即文件路径本身（或 `:memory:`）。
pub fn dsn(p: &ConnectionParams) -> String {
db_path(p).unwrap_or_else(|| ":memory:".to_string())
}

/// 打开连接并真下发参数表（SET 白名单）、默认 Schema、附加数据库。
fn open_connection_with(path: &str, p: &ConnectionParams) -> Result<duckdb::Connection> {
if p.transport_needed()? {
return Err(DbError::Unsupported(
"DuckDB 是本地文件库，不支持 SSH 隧道/代理，请关闭相关开关".into(),
));
}
p.ensure_not_expired("DuckDB")?;
if p.ssl_config(false).enabled {
return Err(DbError::Unsupported("DuckDB 本地文件库不支持 SSL".into()));
}
let conn = if path == ":memory:" {
duckdb::Connection::open_in_memory()
} else {
duckdb::Connection::open(path)
};
let conn = conn.map_err(|e| DbError::Connection(format!("DuckDB 连接失败: {e}")))?;
let literal = |v: &str| format!("'{}'", v.replace('\'', "''"));
for (name, value) in p.validated_params(
"DuckDB",
&["threads", "memory_limit", "max_memory", "temp_directory", "preserve_insertion_order", "enable_progress_bar", "default_collation", "timezone", "search_path"],
)? {
conn.execute_batch(&format!("SET {name} = {}", literal(&value)))
.map_err(|e| DbError::Connection(format!("DuckDB 参数 {name} 下发失败: {e}")))?;
}
if let Some(schema) = p
.config()
.get("defaultSchema")
.and_then(Json::as_str)
.map(str::trim)
.filter(|v| !v.is_empty() && *v != "main")
{
conn.execute_batch(&format!("SET search_path = {}", literal(schema)))
.map_err(|e| DbError::Connection(format!("DuckDB 默认 Schema 下发失败: {e}")))?;
}
if let Some(rows) = p.config().get("attachedDbs").and_then(Json::as_array) {
for row in rows {
let name = row.get("name").and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty());
let att_path = row.get("path").and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty());
if let (Some(name), Some(att_path)) = (name, att_path) {
validate_ident(name)?;
let readonly = if row.get("readonly").and_then(Json::as_bool) == Some(true) {
" (READ_ONLY)"
} else {
""
};
conn.execute_batch(&format!(
"ATTACH {} AS \"{}\"{readonly}",
literal(att_path),
name.replace('"', "\"\"")
))
.map_err(|e| DbError::Connection(format!("DuckDB 附加数据库 {name} 失败: {e}")))?;
}
}
}
Ok(conn)
}

/// 文件库连接缓存（按连接 id/参数指纹）；内存库不进缓存。
/// DuckDB 连接非 Sync，用 Mutex 串行化同一连接的并发操作。
static CONN_CACHE: std::sync::LazyLock<
ConnCache<std::sync::Arc<std::sync::Mutex<duckdb::Connection>>>,
> = std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存连接（连接被删改、连接出错时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
CONN_CACHE.evict(p)
}

/// 清空全部缓存连接（切换连接库时调用）。
pub fn clear_connection_cache() {
CONN_CACHE.clear()
}

/// 在阻塞线程池里取连接（文件库优先缓存）并执行闭包。
async fn run_blocking<T, F>(p: &ConnectionParams, f: F) -> Result<T>
where
T: Send + 'static,
F: FnOnce(&duckdb::Connection) -> Result<T> + Send + 'static,
{
let path = db_path(p).ok_or_else(|| {
DbError::Connection("未指定 DuckDB 文件路径（database 字段）".to_string())
})?;
let params = p.clone();
let result = tokio::task::spawn_blocking(move || {
if path == ":memory:" {
let conn = open_connection_with(&path, &params)?;
return f(&conn);
}
let shared = match CONN_CACHE.get(&params) {
Some(shared) => shared,
None => {
let conn = open_connection_with(&path, &params)?;
CONN_CACHE.insert(&params, std::sync::Arc::new(std::sync::Mutex::new(conn)))
}
};
let guard = shared
.lock()
.map_err(|_| DbError::Connection("DuckDB 连接锁已损坏".to_string()))?;
f(&guard)
})
.await
.map_err(|e| DbError::Query(format!("阻塞任务执行失败: {e}")))?;
if matches!(result, Err(DbError::Connection(_))) {
CONN_CACHE.evict(p);
}
result
}

fn query_err(e: duckdb::Error) -> DbError {
DbError::Query(e.to_string())
}

/// 校验标识符（schema/表名）：非空且不含分号/控制字符；引用转义另行处理。
fn validate_ident(name: &str) -> Result<()> {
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
fn base64_encode(data: &[u8]) -> String {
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

fn f64_json(v: f64) -> Json {
serde_json::Number::from_f64(v)
.map(Json::Number)
.unwrap_or_else(|| Json::String(v.to_string()))
}

/// 时间戳（TimeUnit + 数值）转字符串；超出 chrono 范围时回退原始数值。
fn timestamp_json(unit: TimeUnit, v: i64) -> Json {
let nanos: Option<i64> = match unit {
TimeUnit::Second => v.checked_mul(1_000_000_000),
TimeUnit::Millisecond => v.checked_mul(1_000_000),
TimeUnit::Microsecond => v.checked_mul(1_000),
TimeUnit::Nanosecond => Some(v),
};
if let Some(nanos) = nanos {
if let Some(dt) = DateTime::from_timestamp_nanos(nanos).naive_utc().into() {
let dt: NaiveDateTime = dt;
return json!(dt.format("%Y-%m-%d %H:%M:%S%.f").to_string());
}
}
json!(v)
}

/// 一天内时间（TimeUnit + 数值）转字符串。
fn time_json(unit: TimeUnit, v: i64) -> Json {
let nanos: Option<i64> = match unit {
TimeUnit::Second => v.checked_mul(1_000_000_000),
TimeUnit::Millisecond => v.checked_mul(1_000_000),
TimeUnit::Microsecond => v.checked_mul(1_000),
TimeUnit::Nanosecond => Some(v),
};
if let Some(nanos) = nanos {
if nanos >= 0 {
let secs = (nanos / 1_000_000_000) as u32;
let sub = (nanos % 1_000_000_000) as u32;
if let Some(t) = NaiveTime::from_num_seconds_from_midnight_opt(secs, sub) {
return json!(t.format("%H:%M:%S%.f").to_string());
}
}
}
json!(v)
}

/// DuckDB 值转 JSON。Decimal/HugeInt 等超出 JSON 数值范围的类型转字符串保精度，
/// Blob 转 `base64:` 前缀字符串，List/Array 转 JSON 数组，
/// Struct 转 JSON 对象，Map 转键值对数组。
fn value_to_json(v: DuckValue) -> Json {
match v {
DuckValue::Null => Json::Null,
DuckValue::Boolean(b) => json!(b),
DuckValue::TinyInt(n) => json!(n),
DuckValue::SmallInt(n) => json!(n),
DuckValue::Int(n) => json!(n),
DuckValue::BigInt(n) => json!(n),
DuckValue::HugeInt(n) => json!(n.to_string()),
DuckValue::UHugeInt(n) => json!(n.to_string()),
DuckValue::UTinyInt(n) => json!(n),
DuckValue::USmallInt(n) => json!(n),
DuckValue::UInt(n) => json!(n),
DuckValue::UBigInt(n) => json!(n),
DuckValue::Float(f) => f64_json(f64::from(f)),
DuckValue::Double(f) => f64_json(f),
DuckValue::Decimal(d) => json!(d.to_string()),
DuckValue::Timestamp(unit, n) => timestamp_json(unit, n),
DuckValue::Text(s) => json!(s),
DuckValue::Blob(bytes) => json!(base64_encode(&bytes)),
DuckValue::Geometry(bytes) => json!(base64_encode(&bytes)),
DuckValue::Date32(days) => {
let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch date");
match epoch.checked_add_signed(chrono::Duration::days(i64::from(days))) {
Some(d) => json!(d.format("%Y-%m-%d").to_string()),
None => json!(days),
}
}
DuckValue::Time64(unit, n) => time_json(unit, n),
DuckValue::Interval {
months,
days,
nanos,
} => json!(format!("{months} months {days} days {nanos} ns")),
DuckValue::List(items) | DuckValue::Array(items) => {
Json::Array(items.into_iter().map(value_to_json).collect())
}
DuckValue::Enum(s) => json!(s),
DuckValue::Struct(map) => {
let mut obj = Map::new();
for (k, v) in map.iter() {
obj.insert(k.clone(), value_to_json(v.clone()));
}
Json::Object(obj)
}
DuckValue::Map(map) => Json::Array(
map.iter()
.map(|(k, v)| {
json!({
"key": value_to_json(k.clone()),
"value": value_to_json(v.clone()),
})
})
.collect(),
),
DuckValue::Union(inner) => value_to_json(*inner),
_ => Json::Null,
}
}

/// 执行一条查询语句，收集列名与全部行。
fn run_query(conn: &duckdb::Connection, sql: &str) -> Result<QueryResult> {
run_query_params(conn, sql, duckdb::params![])
}

fn run_query_params<P: duckdb::Params>(
conn: &duckdb::Connection,
sql: &str,
params: P,
) -> Result<QueryResult> {
let mut stmt = conn.prepare(sql).map_err(query_err)?;
let column_count = stmt.column_count();
let mut rows = Vec::new();
{
let mut iter = stmt.query(params).map_err(query_err)?;
while let Some(row) = iter.next().map_err(query_err)? {
let mut cells = Vec::with_capacity(column_count);
for i in 0..column_count {
let v: DuckValue = row.get(i).map_err(query_err)?;
cells.push(value_to_json(v));
}
rows.push(cells);
}
}
// column_names 要求语句已执行过，故在迭代结束后取
let columns = stmt.column_names();
Ok(QueryResult::new(columns, rows))
}

/// 查询单列字符串结果（元数据用）。
fn query_strings(conn: &duckdb::Connection, sql: &str) -> Result<Vec<Vec<String>>> {
let result = run_query(conn, sql)?;
Ok(result
.rows
.into_iter()
.map(|row| {
row.into_iter()
.map(|c| match c {
Json::String(s) => s,
other => other.to_string(),
})
.collect()
})
.collect())
}

/// 表/视图目录查询（文本行）：schema, name, type, 列数, 注释, 预估行数,
/// 索引数, 是否临时, 主键列, 外键数。duckdb_tables/views/constraints 目录函数。
const TABLE_SELECT: &str = "SELECT t.table_schema, t.table_name, t.table_type, \
    CAST((SELECT count(*) FROM information_schema.columns c \
           WHERE c.table_schema=t.table_schema AND c.table_name=t.table_name) AS VARCHAR), \
    COALESCE(dt.comment, dv.comment, ''), \
    COALESCE(CAST(dt.estimated_size AS VARCHAR), ''), \
    COALESCE(CAST(dt.index_count AS VARCHAR), ''), \
    COALESCE(CAST(COALESCE(dt.temporary, dv.temporary) AS VARCHAR), ''), \
    COALESCE((SELECT array_to_string(con.constraint_column_names, ', ') \
                FROM duckdb_constraints() con \
               WHERE con.schema_name=t.table_schema AND con.table_name=t.table_name \
                 AND con.constraint_type='PRIMARY KEY' LIMIT 1), ''), \
    CAST((SELECT count(*) FROM duckdb_constraints() con \
           WHERE con.schema_name=t.table_schema AND con.table_name=t.table_name \
             AND con.constraint_type='FOREIGN KEY') AS VARCHAR) \
    FROM information_schema.tables t \
    LEFT JOIN duckdb_tables() dt ON dt.schema_name=t.table_schema AND dt.table_name=t.table_name \
    LEFT JOIN duckdb_views() dv ON dv.schema_name=t.table_schema AND dv.view_name=t.table_name";

fn table_node(r: &[String]) -> TreeNode {
    let cell = |i: usize| r.get(i).map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "null");
    let num = |i: usize| TableStats::parse_u64_text(cell(i).as_deref());
    let kind = if r.get(2).map(|t| t.eq_ignore_ascii_case("VIEW")).unwrap_or(false) {
        "view"
    } else {
        "table"
    };
    let stats = TableStats {
        table_rows: num(5),
        primary_key: TableStats::clean_text(cell(8)),
        index_count: num(6),
        fk_count: num(9),
        is_temporary: cell(7).map(|v| v.eq_ignore_ascii_case("true")),
        ..Default::default()
    };
    let mut node = TreeNode::new(r[1].clone(), kind)
        .with_column_count(num(3).unwrap_or(0))
        .with_stats(Some(stats));
    node.comment = TableStats::clean_text(cell(4));
    node
}


// ---------------------------------------------------------------------------
// P01/P02：列元信息/总数缓存 + 稳定排序 + keyset 扫描
// ---------------------------------------------------------------------------

/// 查列名 + 稳定排序键（主键优先；无主键时取全部列非空的唯一约束）。
/// 约束目录查询失败时回退无键（OFFSET），不让分页整体失败。
fn fetch_table_meta(conn: &duckdb::Connection, schema: &str, table: &str) -> Result<TableMeta> {
    let esc = |v: &str| v.replace('\'', "''");
    let col_rows = query_strings(
        conn,
        &format!(
            "SELECT column_name, is_nullable FROM information_schema.columns \
             WHERE table_schema='{}' AND table_name='{}' ORDER BY ordinal_position",
            esc(schema),
            esc(table)
        ),
    )?;
    let columns: Vec<String> = col_rows
        .iter()
        .filter_map(|r| r.first().cloned())
        .collect();
    let not_null: Vec<String> = col_rows
        .iter()
        .filter(|r| r.get(1).is_some_and(|v| v.eq_ignore_ascii_case("NO")))
        .filter_map(|r| r.first().cloned())
        .collect();
    let constraints = query_strings(
        conn,
        &format!(
            "SELECT constraint_type, array_to_string(constraint_column_names, chr(1)) \
             FROM duckdb_constraints() \
             WHERE schema_name='{}' AND table_name='{}' \
               AND constraint_type IN ('PRIMARY KEY', 'UNIQUE')",
            esc(schema),
            esc(table)
        ),
    )
    .unwrap_or_default();
    let parse_cols = |row: &Vec<String>| -> Vec<String> {
        row.get(1)
            .map(|joined| {
                joined
                    .split('\u{1}')
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let key_columns = constraints
        .iter()
        .find(|r| r.first().is_some_and(|t| t == "PRIMARY KEY"))
        .map(&parse_cols)
        .filter(|cols| !cols.is_empty())
        .or_else(|| {
            let mut unique: Vec<Vec<String>> = constraints
                .iter()
                .filter(|r| r.first().is_some_and(|t| t == "UNIQUE"))
                .map(&parse_cols)
                .filter(|cols| {
                    !cols.is_empty()
                        && cols.iter().all(|c| {
                            not_null.iter().any(|n| n.eq_ignore_ascii_case(c))
                        })
                })
                .collect();
            unique.sort_by_key(|cols| cols.len());
            unique.into_iter().next()
        })
        .unwrap_or_default();
    Ok(TableMeta::new(columns, key_columns))
}

fn resolve_schema(schema: Option<&str>) -> Result<String> {
    let schema = schema
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_string();
    validate_ident(&schema)?;
    Ok(schema)
}

#[async_trait]
impl DbDriver for DuckdbDriver {
fn kind(&self) -> &'static str {
"duckdb"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
run_blocking(p, |conn| {
let one: i64 = conn
.query_row("SELECT 1", [], |r| r.get(0))
.map_err(|e| DbError::Connection(e.to_string()))?;
if one!= 1 {
return Err(DbError::Connection("SELECT 1 返回异常".to_string()));
}
Ok(())
})
.await
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
run_blocking(p, |conn| {
let schemas = query_strings(
conn,
"SELECT schema_name FROM information_schema.schemata \
WHERE schema_name NOT IN ('pg_catalog', 'information_schema') \
ORDER BY schema_name",
)?;
let tables = query_strings(
conn,
&format!("{TABLE_SELECT} WHERE t.table_schema NOT IN ('pg_catalog', 'information_schema') \
ORDER BY t.table_schema, t.table_name"),
)?;
let columns = query_strings(
conn,
"SELECT table_schema, table_name, column_name \
FROM information_schema.columns \
WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
ORDER BY table_schema, table_name, ordinal_position",
)?;

// schema -> table -> (node, columns)
let mut tree: BTreeMap<String, BTreeMap<String, (TreeNode, Vec<String>)>> =
BTreeMap::new();
for s in schemas {
if let Some(name) = s.into_iter().next() {
tree.entry(name).or_default();
}
}
for t in tables {
if t.len() >= 3 {
let node = table_node(&t);
tree.entry(t[0].clone())
.or_default()
.entry(t[1].clone())
.or_insert_with(|| (node, Vec::new()));
}
}
for c in columns {
if c.len() == 3 {
if let Some(entry) = tree
.get_mut(&c[0])
.and_then(|tables| tables.get_mut(&c[1]))
{
entry.1.push(c[2].clone());
}
}
}

Ok(tree
.into_iter()
.map(|(schema, tables)| {
TreeNode::new(schema, "schema").with_children(
tables
.into_iter()
.map(|(_table, (mut node, cols))| {
node.has_children = !cols.is_empty();
node.children = cols.into_iter()
.map(|c| TreeNode::new(c, "column"))
.collect();
node
})
.collect(),
)
})
.collect())
})
.await
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
run_blocking(p, |conn| {
let schemas = query_strings(conn,
"SELECT schema_name FROM information_schema.schemata \
WHERE schema_name NOT IN ('pg_catalog', 'information_schema') ORDER BY schema_name")?;
Ok(schemas.into_iter().filter_map(|r| r.into_iter().next())
.map(|n| TreeNode::new(n, "schema").lazy()).collect())
}).await
}
async fn list_tables(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("main").to_string();
validate_ident(&schema)?;
run_blocking(p, move |conn| {
let tables = query_strings(conn, &format!(
"{TABLE_SELECT} WHERE t.table_schema='{}' ORDER BY t.table_name",
schema.replace('\'', "''")))?;
Ok(tables.iter().filter(|r| r.len() >= 3).map(|r| table_node(r)).collect())
}).await
}
async fn list_columns(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("main").to_string();
validate_ident(&schema)?; validate_ident(table)?;
let table = table.to_string();
run_blocking(p, move |conn| {
let cols = query_strings(conn, &format!(
"SELECT column_name FROM information_schema.columns \
WHERE table_schema='{}' AND table_name='{}' ORDER BY ordinal_position",
schema.replace('\'', "''"), table.replace('\'', "''")))?;
Ok(cols.into_iter().filter_map(|r| r.into_iter().next())
.map(|n| TreeNode::new(n, "column")).collect())
}).await
}

async fn table_page(
&self,
p: &ConnectionParams,
schema: Option<&str>,
table: &str,
page: u32,
page_size: u32,
) -> Result<TablePage> {
validate_ident(table)?;
let schema = resolve_schema(schema)?;
let table = table.to_string();
let (page, page_size) = normalize_page(page, page_size);
let offset = page_offset(page, page_size) as i64;
// P01：列元信息与总数都走缓存，翻页只剩数据查询；
// 总数命中缓存时 total_cached=true 标注可能滞后，刷新失效重查
let cached_meta = cached_table_meta("duckdb", p, Some(&schema), &table);
let cached_total = cached_table_total("duckdb", p, Some(&schema), &table);
let params = p.clone();
let schema_for_store = schema.clone();
let table_for_store = table.clone();
let (page_result, fetched_meta, fetched_total) = run_blocking(p, move |conn| {
    let qualified = qualified_name(Some(&schema), &table, IdentQuote::DoubleQuote);
    let (meta, fetched_meta) = match cached_meta {
        Some(meta) => (meta, None),
        None => {
            let meta = fetch_table_meta(conn, &schema, &table)?;
            (meta.clone(), Some(meta))
        }
    };
    let (total, total_cached, fetched_total) = match cached_total {
        Some(total) => (total, true, None),
        None => {
            let total: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {qualified}"), [], |r| r.get(0))
                .map_err(query_err)?;
            (total, false, Some(total))
        }
    };
    // 有主键/唯一键时稳定排序，OFFSET 精确跳页保留
    let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
    let result = run_query_params(
        conn,
        &format!("SELECT * FROM {qualified}{order} LIMIT ? OFFSET ?"),
        duckdb::params![i64::from(page_size), offset],
    )?;
    let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
    let mut page_result = TablePage::new(columns, result.rows, total);
    page_result.total_cached = total_cached;
    Ok((page_result, fetched_meta, fetched_total))
})
.await?;
if let Some(meta) = fetched_meta {
    store_table_meta("duckdb", &params, Some(&schema_for_store), &table_for_store, meta);
}
if let Some(total) = fetched_total {
    store_table_total("duckdb", &params, Some(&schema_for_store), &table_for_store, total);
}
Ok(page_result)
}

async fn table_scan(
&self,
p: &ConnectionParams,
schema: Option<&str>,
table: &str,
cursor: Option<&str>,
limit: u32,
) -> Result<ScanBatch> {
validate_ident(table)?;
let schema = resolve_schema(schema)?;
let table = table.to_string();
let limit = limit.clamp(1, lm_db::MAX_PAGE_SIZE);
let cursor = cursor.and_then(ScanCursor::decode);
// P02：扫描无 COUNT；元信息缓存命中时每批只剩数据查询
let cached_meta = cached_table_meta("duckdb", p, Some(&schema), &table);
let params = p.clone();
let schema_for_store = schema.clone();
let table_for_store = table.clone();
let (batch, fetched_meta) = run_blocking(p, move |conn| {
    let qualified = qualified_name(Some(&schema), &table, IdentQuote::DoubleQuote);
    let (meta, fetched_meta) = match cached_meta {
        Some(meta) => (meta, None),
        None => {
            let meta = fetch_table_meta(conn, &schema, &table)?;
            (meta.clone(), Some(meta))
        }
    };
    let offset = cursor.as_ref().map(|c| c.offset).unwrap_or(0);
    let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
    // keyset 续读优先；无键/键值不可用回退 OFFSET
    let keyset = cursor
        .as_ref()
        .and_then(|c| c.key_values.as_ref())
        .and_then(|values| {
            keyset_where_sql(
                "duckdb",
                meta.scan_key_columns(),
                values,
                IdentQuote::DoubleQuote,
                false,
            )
        });
    let result = match &keyset {
        Some(predicate) => run_query_params(
            conn,
            &format!("SELECT * FROM {qualified} WHERE {predicate}{order} LIMIT ?"),
            duckdb::params![i64::from(limit)],
        )?,
        None => run_query_params(
            conn,
            &format!("SELECT * FROM {qualified}{order} LIMIT ? OFFSET ?"),
            duckdb::params![i64::from(limit), offset as i64],
        )?,
    };
    let next_cursor = next_scan_cursor(
        meta.scan_key_columns(),
        if meta.columns.is_empty() { &result.columns } else { &meta.columns },
        &result.rows,
        offset,
        limit,
    );
    let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
    Ok((
        ScanBatch {
            columns,
            rows: result.rows,
            next_cursor,
        },
        fetched_meta,
    ))
})
.await?;
if let Some(meta) = fetched_meta {
    store_table_meta("duckdb", &params, Some(&schema_for_store), &table_for_store, meta);
}
Ok(batch)
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        lm_db::ensure_account_permission(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("SQL 为空".to_string()));
}
run_blocking(p, move |conn| {
let mut results = Vec::with_capacity(statements.len());
// R02：批次中途报错且事务未提交时同连接先 ROLLBACK 再返回
let mut tx_open = false;
let mut failure = None;
for stmt_sql in &statements {
let step = if lm_db::returns_rows(stmt_sql) {
run_query(conn, stmt_sql)
} else {
conn.execute(stmt_sql, [])
.map(|affected| QueryResult::affected(affected as u64))
.map_err(query_err)
};
match step {
Ok(result) => {
tx_open = lm_db::tx_open_after(tx_open, stmt_sql);
results.push(result);
}
Err(e) => {
failure = Some(e);
break;
}
}
}
if let Some(e) = failure {
if tx_open {
let _ = conn.execute("ROLLBACK", []);
}
return Err(e);
}
Ok(results)
})
.await
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
let path = db_path(p).ok_or_else(|| {
DbError::Connection("未指定 DuckDB 文件路径（database 字段）".to_string())
})?;
let params = p.clone();
let conn = tokio::task::spawn_blocking(move || {
if path == ":memory:" {
return open_connection_with(&path, &params);
}
// 文件库：从缓存连接 try_clone 共享同一数据库实例，避免双开
// 同一文件导致目录不一致/锁冲突；会话仍是独立连接，事务隔离
let shared = match CONN_CACHE.get(&params) {
Some(shared) => shared,
None => {
let conn = open_connection_with(&path, &params)?;
CONN_CACHE.insert(&params, std::sync::Arc::new(std::sync::Mutex::new(conn)))
}
};
let guard = shared
.lock()
.map_err(|_| DbError::Connection("DuckDB 连接锁已损坏".to_string()))?;
guard
.try_clone()
.map_err(|e| DbError::Connection(format!("DuckDB 会话克隆失败: {e}")))
})
.await
.map_err(|e| DbError::Query(format!("阻塞任务执行失败: {e}")))??;
let server_id = format!("duckdb-{}", SESSION_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
INTERRUPT_REGISTRY
.lock()
.unwrap()
.insert(server_id.clone(), conn.interrupt_handle());
Ok(Box::new(DuckdbSession {
conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
params: p.clone(),
server_id,
in_transaction: false,
connected: true,
}))
}

async fn cancel_server_query(&self, _p: &ConnectionParams, server_id: &str) -> Result<bool> {
let handle = INTERRUPT_REGISTRY.lock().unwrap().get(server_id.trim()).cloned();
match handle {
Some(handle) => {
handle.interrupt();
Ok(true)
}
None => Err(DbError::Query(format!(
"会话 {server_id} 不存在或已关闭，无法中止"
))),
}
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
lm_db::ensure_readonly_sql(p, sql)?;
lm_db::ensure_account_permission(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("SQL 为空".to_string()));
}
run_blocking(p, move |conn| {
let mut results = Vec::with_capacity(statements.len());
for stmt_sql in &statements {
if lm_db::returns_rows(stmt_sql) {
results.push(run_query_limited(conn, stmt_sql, limit)?);
} else {
let affected = conn.execute(stmt_sql, []).map_err(query_err)?;
results.push(QueryResult::affected(affected as u64));
}
}
Ok(results)
})
.await
}
}

/// 逐行取数、取满 limit+1 即停（不物化全结果集）。
fn run_query_limited(conn: &duckdb::Connection, sql: &str, limit: usize) -> Result<QueryResult> {
let mut stmt = conn.prepare(sql).map_err(query_err)?;
let column_count = stmt.column_count();
let mut rows = Vec::new();
let mut truncated = false;
{
let mut iter = stmt.query([]).map_err(query_err)?;
while let Some(row) = iter.next().map_err(query_err)? {
if rows.len() > limit {
truncated = true;
break;
}
let mut cells = Vec::with_capacity(column_count);
for i in 0..column_count {
let v: DuckValue = row.get(i).map_err(query_err)?;
cells.push(value_to_json(v));
}
rows.push(cells);
}
}
if rows.len() > limit {
rows.truncate(limit);
truncated = true;
}
let mut result = QueryResult::new(stmt.column_names(), rows);
result.truncated = truncated;
if truncated {
result.row_limit = Some(limit);
}
Ok(result)
}

static SESSION_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static INTERRUPT_REGISTRY: std::sync::LazyLock<
std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<duckdb::InterruptHandle>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 固定会话：钉住一条 DuckDB 连接（独立于缓存连接），事务跨调用保持。
struct DuckdbSession {
conn: std::sync::Arc<std::sync::Mutex<duckdb::Connection>>,
params: ConnectionParams,
server_id: String,
in_transaction: bool,
connected: bool,
}

#[async_trait]
impl lm_db::DbSession for DuckdbSession {
fn server_id(&self) -> Option<String> {
Some(self.server_id.clone())
}
fn kind(&self) -> &'static str {
"duckdb"
}
fn state(&self) -> lm_db::SessionState {
lm_db::SessionState {
kind: "duckdb".to_string(),
server_id: Some(self.server_id.clone()),
database: self.params.database.clone(),
schema: Some("main".to_string()),
in_transaction: self.in_transaction,
connected: self.connected,
last_tx_outcome: None,
}
}
async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
lm_db::ensure_readonly_sql(&self.params, sql)?;
lm_db::ensure_account_permission(&self.params, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("SQL 为空".to_string()));
}
let conn = self.conn.clone();
let results = tokio::task::spawn_blocking(move || {
let guard = conn
.lock()
.map_err(|_| DbError::Connection("DuckDB 连接锁已损坏".to_string()))?;
let mut results = Vec::with_capacity(statements.len());
for stmt_sql in &statements {
if lm_db::returns_rows(stmt_sql) {
results.push(run_query(&guard, stmt_sql)?);
} else {
let affected = guard.execute(stmt_sql, []).map_err(query_err)?;
results.push(QueryResult::affected(affected as u64));
}
}
Ok::<_, DbError>(results)
})
.await
.map_err(|e| DbError::Query(format!("阻塞任务执行失败: {e}")))??;
let upper = sql.trim_start().to_ascii_uppercase();
if upper.starts_with("BEGIN") {
self.in_transaction = true;
} else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
self.in_transaction = false;
}
Ok(results)
}
async fn ping(&mut self) -> Result<()> {
self.execute("SELECT 1").await?;
self.connected = true;
Ok(())
}
async fn close(&mut self) -> Result<()> {
if self.in_transaction {
let _ = self.execute("ROLLBACK").await;
self.in_transaction = false;
}
INTERRUPT_REGISTRY.lock().unwrap().remove(&self.server_id);
self.connected = false;
Ok(())
}
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod value_tests;
