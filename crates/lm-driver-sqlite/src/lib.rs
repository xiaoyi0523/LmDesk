//! SQLite 驱动（sqlx）
//!
//! `ConnectionParams.database` 为数据库文件路径（也兼容 `extra.path`），
//! 填 `:memory:` 时使用内存库。文件库的连接池按连接 id 缓存复用
//! （见 [`evict_cached_connection`]）；内存库不缓存、每次操作新建连接，
//! 不同操作之间不共享数据（同一条 `execute` 内的多条语句共享）。

use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
cached_table_meta, cached_table_total, is_read_query, keyset_where_sql, next_scan_cursor,
normalize_page, page_offset, qualified_name, split_sql_statements, stable_order_sql,
store_table_meta, store_table_total, ConnCache, ConnectionParams, DbDriver, DbError, IdentQuote,
QueryResult, Result, ScanBatch, ScanCursor, TableMeta, TablePage, TableStats, TreeNode,
};
use serde_json::{json, Value as Json};
use sqlx::pool::PoolConnection;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{Column, Pool, Row, Sqlite, TypeInfo};

/// SQLite 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct SqliteDriver;

mod session;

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

/// 构造 DSN（sqlx 风格）。未填路径时按内存库表示。
pub fn dsn(p: &ConnectionParams) -> String {
match db_path(p).as_deref() {
None | Some(":memory:") => "sqlite::memory:".to_string(),
Some(path) => format!("sqlite://{path}"),
}
}

fn conn_err(e: sqlx::Error) -> DbError {
DbError::Connection(format!("SQLite 连接失败: {e}"))
}

/// 文件库连接池缓存（按连接 id/参数指纹）；内存库不进缓存。
static POOL_CACHE: std::sync::LazyLock<ConnCache<Pool<Sqlite>>> =
std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存连接池（连接被删改、连接出错时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
POOL_CACHE.evict(p)
}

/// 清空全部缓存连接池（切换连接库时调用）。
pub fn clear_connection_cache() {
POOL_CACHE.clear()
}

pub(crate) fn query_err(e: sqlx::Error) -> DbError {
match e {
sqlx::Error::Io(_)
| sqlx::Error::Tls(_)
| sqlx::Error::PoolTimedOut
| sqlx::Error::PoolClosed => DbError::Connection(e.to_string()),
_ => DbError::Query(e.to_string()),
}
}

/// 取一条连接：文件库走缓存连接池（多语句仍在同一条连接上执行，
/// 会话语义不变），内存库每次新建单连接池。
pub(crate) async fn connect(p: &ConnectionParams) -> Result<PoolConnection<Sqlite>> {
// 本地文件库：隧道/代理/SSL 无意义，启用了明确报错不假装
if p.transport_needed()? {
return Err(DbError::Unsupported(
"SQLite 是本地文件库，不支持 SSH 隧道/代理，请关闭高级/代理页相关开关".into(),
));
}
p.ensure_not_expired("SQLite")?;
if p.ssl_config(false).enabled {
return Err(DbError::Unsupported("SQLite 本地文件库不支持 SSL".into()));
}
if p.config().get("authMethod").and_then(Json::as_str) == Some("密码")
&& p.password.as_deref().is_some_and(|pw| !pw.is_empty())
{
return Err(DbError::Unsupported(
"SQLite 加密库（SQLCipher）暂不支持，密码不会被使用，请改用不验证或先解密数据库文件".into(),
));
}
if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
let path = db_path(p).ok_or_else(|| {
DbError::Connection("未指定 SQLite 文件路径（database 字段）".to_string())
})?;
// P09 single-flight：文件库同资产+指纹并发 miss 只建一个池；
// 内存库不缓存、每次新建（数据不跨操作共享）。
let pool = if path == ":memory:" {
build_pool(p, &path).await?
} else {
POOL_CACHE.get_or_create(p, || build_pool(p, &path)).await?
};
pool.acquire().await.map_err(|e| {
if path != ":memory:" { POOL_CACHE.evict(p); }
conn_err(e)
})
}

/// 建池并首连验证（验证连接随即归还池）；验证失败不入缓存。
async fn build_pool(p: &ConnectionParams, path: &str) -> Result<Pool<Sqlite>> {
let timeout = p.connect_timeout(5);
let mut options = SqliteConnectOptions::new()
.foreign_keys(true)
// busy 下限 10s：并发写排队时 5s 易报 database is locked（实测 16 连接并发插入 53/480 失败）
.busy_timeout(timeout.max(Duration::from_secs(10)))
.pragma("cache_size", "-8000")
.pragma("temp_store", "MEMORY");
// 参数表：PRAGMA 白名单真下发
let user_params = p.validated_params(
"SQLite",
&["journal_mode", "synchronous", "cache_size", "temp_store", "mmap_size", "page_size", "auto_vacuum", "foreign_keys", "busy_timeout", "wal_autocheckpoint", "analysis_limit"],
)?;
let user_set_journal = user_params.iter().any(|(n, _)| n == "journal_mode");
let user_set_sync = user_params.iter().any(|(n, _)| n == "synchronous");
for (name, value) in user_params {
options = options.pragma(name, value);
}
options = if path == ":memory:" {
options.in_memory(true)
} else {
options.filename(path).create_if_missing(true)
};
// 附加数据库：建连后 ATTACH 真执行；加密附加库不支持明确报错
let attached: Vec<(String, String)> = match p.config().get("attachedDbs").and_then(Json::as_array) {
Some(rows) => {
let mut out = Vec::new();
for row in rows {
let name = row.get("name").and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty());
let att_path = row.get("path").and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty());
if let (Some(name), Some(att_path)) = (name, att_path) {
if row.get("encrypted").and_then(Json::as_bool) == Some(true) {
return Err(DbError::Unsupported(format!(
"SQLite 加密附加数据库 {name} 暂不支持（SQLCipher 未启用）"
)));
}
validate_ident(name)?;
out.push((name.to_string(), att_path.to_string()));
}
}
out
}
None => Vec::new(),
};
let mut pool_options = SqlitePoolOptions::new()
.max_connections(if path == ":memory:" { 1 } else { 4 })
.idle_timeout(Duration::from_secs(300))
.acquire_timeout(timeout);
{
let want_wal = path != ":memory:" && !user_set_journal;
pool_options = pool_options.after_connect(move |conn, _meta| {
let attached = attached.clone();
Box::pin(async move {
if want_wal {
// 默认 WAL：读写不互相阻塞、并发写排队更稳。只读文件/网络盘上会失败，
// 忽略错误保持原 journal 模式，不阻断打开（用户参数表显式设置时不覆盖）。
let _ = sqlx::query("PRAGMA journal_mode=WAL").execute(&mut *conn).await;
if !user_set_sync {
let _ = sqlx::query("PRAGMA synchronous=NORMAL").execute(&mut *conn).await;
}
}
for (name, att_path) in &attached {
sqlx::query(&format!("ATTACH DATABASE ? AS `{}`", name.replace('`', "``")))
.bind(att_path)
.execute(&mut *conn)
.await?;
}
Ok(())
})
});
}
let pool = pool_options.connect_lazy_with(options);
pool.acquire().await.map_err(conn_err)?;
Ok(pool)
}

/// 校验标识符（表名）：非空且不含分号/控制字符；引用转义另行处理。
fn validate_ident(name: &str) -> Result<()> {
if name.trim().is_empty()
|| name
.chars()
.any(|c| c == ';' || c == '\0' || c == '\n' || c == '\r')
{
return Err(DbError::Query(format!("非法表名: {name:?}")));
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

/// 把一行中的一个单元格转成 JSON 值。
///
/// 按列的声明类型分派（BOOLEAN/INTEGER/REAL/TEXT/BLOB 等），
/// 表达式列无声明类型时按存储类型依次尝试整数→浮点→文本→字节。
fn cell_to_json(row: &SqliteRow, idx: usize) -> Json {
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
try_decode!(i64, |v: i64| json!(v));
} else if ty.contains("INT") {
try_decode!(i64, |v: i64| json!(v));
} else if ty.contains("REAL") || ty.contains("FLOA") || ty.contains("DOUB") {
try_decode!(f64, f64_json);
try_decode!(i64, |v: i64| json!(v));
} else if ty.contains("BLOB") {
try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
} else if ty.contains("TEXT")
|| ty.contains("CHAR")
|| ty.contains("CLOB")
|| ty.contains("DATE")
|| ty.contains("TIME")
{
try_decode!(String, |v: String| json!(v));
// DATE/TIME 列也可能存整数时间戳或浮点
try_decode!(i64, |v: i64| json!(v));
try_decode!(f64, f64_json);
try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
}
// 无声明类型（表达式）或上面的分派解码失败：按存储类型兜底尝试
try_decode!(i64, |v: i64| json!(v));
try_decode!(f64, f64_json);
try_decode!(String, |v: String| json!(v));
try_decode!(Vec<u8>, |v: Vec<u8>| json!(base64_encode(&v)));
try_decode!(bool, |v: bool| json!(v));
Json::String(format!("<无法解码: {ty}>"))
}

pub(crate) fn rows_to_result(rows: &[SqliteRow]) -> QueryResult {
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

/// 表目录行：(type, name, 列数, 主键列, 索引数, 外键数, 触发器数)。
/// pragma 表值函数单查询聚合，避免逐表 PRAGMA 的 N+1。
type TableRow = (String, String, i64, Option<String>, i64, i64, i64);
const TABLE_SELECT: &str = "SELECT m.type, m.name, \
    (SELECT count(*) FROM pragma_table_info(m.name)), \
    (SELECT group_concat(name, ', ') FROM \
       (SELECT name FROM pragma_table_info(m.name) WHERE pk > 0 ORDER BY pk)), \
    (SELECT count(*) FROM pragma_index_list(m.name)), \
    (SELECT count(DISTINCT id) FROM pragma_foreign_key_list(m.name)), \
    (SELECT count(*) FROM sqlite_master tr WHERE tr.type='trigger' AND tr.tbl_name=m.name) \
    FROM sqlite_master m \
    WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'";

fn table_node(row: TableRow) -> TreeNode {
    let (ty, name, cols, pk, index_count, fk_count, trigger_count) = row;
    let stats = TableStats {
        primary_key: TableStats::clean_text(pk),
        index_count: Some(index_count.max(0) as u64),
        fk_count: Some(fk_count.max(0) as u64),
        trigger_count: Some(trigger_count.max(0) as u64),
        ..Default::default()
    };
    TreeNode::new(name, if ty == "view" { "view" } else { "table" })
        .with_column_count(cols.max(0) as u64)
        .with_stats(Some(stats))
}


// ---------------------------------------------------------------------------
// P01/P02：列元信息/总数缓存 + 稳定排序 + keyset 扫描
// ---------------------------------------------------------------------------

/// 查列名 + 稳定排序键。SQLite 历史表主键可含 NULL（非 INTEGER 主键
/// 且未声明 NOT NULL）：这类键只做稳定排序，keyset_safe=false，
/// 扫描回退 OFFSET，避免元组比较遇 NULL 漏行。无主键时取全部列
/// 非空的唯一索引（部分/表达式索引排除）。
async fn fetch_table_meta(
    conn: &mut PoolConnection<Sqlite>,
    table: &str,
) -> Result<TableMeta> {
    let pragma = format!(
        "PRAGMA table_info({})",
        qualified_name(None, table, IdentQuote::DoubleQuote)
    );
    let rows = sqlx::query(&pragma)
        .fetch_all(&mut **conn)
        .await
        .map_err(query_err)?;
    // (列名, 类型, 是否非空, 主键序 0=非主键)
    let cols: Vec<(String, String, bool, i64)> = rows
        .iter()
        .filter_map(|r| {
            Some((
                r.try_get::<String, _>(1).ok()?,
                r.try_get::<String, _>(2).unwrap_or_default(),
                r.try_get::<i64, _>(3).unwrap_or(0) != 0,
                r.try_get::<i64, _>(5).unwrap_or(0),
            ))
        })
        .collect();
    let columns: Vec<String> = cols.iter().map(|(c, _, _, _)| c.clone()).collect();
    let mut pk: Vec<&(String, String, bool, i64)> =
        cols.iter().filter(|(_, _, _, pk)| *pk > 0).collect();
    pk.sort_by_key(|(_, _, _, seq)| *seq);
    if !pk.is_empty() {
        let key_columns: Vec<String> = pk.iter().map(|(c, _, _, _)| c.clone()).collect();
        // 单列 INTEGER 主键是 rowid 别名永不为 NULL；其余须声明 NOT NULL
        let keyset_safe = pk.iter().all(|(_, ty, not_null, _)| {
            *not_null || (pk.len() == 1 && ty.eq_ignore_ascii_case("INTEGER"))
        });
        return Ok(TableMeta {
            columns,
            key_columns,
            keyset_safe,
        });
    }
    // 唯一索引兜底
    let list_pragma = format!(
        "PRAGMA index_list({})",
        qualified_name(None, table, IdentQuote::DoubleQuote)
    );
    let index_rows = sqlx::query(&list_pragma)
        .fetch_all(&mut **conn)
        .await
        .map_err(query_err)?;
    let mut candidates: Vec<Vec<String>> = Vec::new();
    for row in &index_rows {
        // (seq, name, unique, origin, partial)
        let unique = row.try_get::<i64, _>(2).unwrap_or(0) != 0;
        let partial = row.try_get::<i64, _>(4).unwrap_or(0) != 0;
        let name = match row.try_get::<String, _>(1) {
            Ok(name) => name,
            Err(_) => continue,
        };
        if !unique || partial {
            continue;
        }
        let info_pragma = format!(
            "PRAGMA index_info({})",
            qualified_name(None, &name, IdentQuote::DoubleQuote)
        );
        let info_rows = sqlx::query(&info_pragma)
            .fetch_all(&mut **conn)
            .await
            .map_err(query_err)?;
        let mut key: Vec<String> = Vec::new();
        let mut usable = !info_rows.is_empty();
        for info in &info_rows {
            // 表达式索引列名为 NULL，不可用
            match info.try_get::<Option<String>, _>(2) {
                Ok(Some(column)) => {
                    let not_null = cols
                        .iter()
                        .find(|(c, _, _, _)| c.eq_ignore_ascii_case(&column))
                        .map(|(_, _, nn, _)| *nn)
                        .unwrap_or(false);
                    if !not_null {
                        usable = false;
                        break;
                    }
                    key.push(column);
                }
                _ => {
                    usable = false;
                    break;
                }
            }
        }
        if usable {
            candidates.push(key);
        }
    }
    candidates.sort_by_key(|cols| cols.len());
    Ok(TableMeta::new(
        columns,
        candidates.into_iter().next().unwrap_or_default(),
    ))
}

/// 元信息走缓存（TTL/DDL 失效见 lm_db::paging），未命中才查 PRAGMA。
/// 注意 :memory: 库每次操作新连接、表不跨操作存在，缓存命中的
/// 元信息只影响列名/排序键，数据查询仍会在无表时如实报错。
async fn table_meta(
    p: &ConnectionParams,
    conn: &mut PoolConnection<Sqlite>,
    table: &str,
) -> Result<TableMeta> {
    if let Some(meta) = cached_table_meta("sqlite", p, None, table) {
        return Ok(meta);
    }
    let meta = fetch_table_meta(conn, table).await?;
    store_table_meta("sqlite", p, None, table, meta.clone());
    Ok(meta)
}

#[async_trait]
impl DbDriver for SqliteDriver {
fn kind(&self) -> &'static str {
"sqlite"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
let mut conn = connect(p).await?;
sqlx::query_scalar::<_, i64>("SELECT 1")
.fetch_one(&mut *conn)
.await
.map_err(conn_err)?;
Ok(())
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
// 单查询取全部表/视图与列（pragma_table_info 表值函数），避免逐表 PRAGMA 的 N+1
let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
"SELECT m.type, m.name, p.name FROM sqlite_master m \
LEFT JOIN pragma_table_info(m.name) p ON 1 = 1 \
WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
ORDER BY m.name, p.cid",
)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;

let mut tables: Vec<TreeNode> = Vec::new();
for (obj_type, name, column) in rows {
if tables.last().map(|t: &TreeNode| t.name.as_str()) != Some(name.as_str()) {
tables.push(TreeNode::new(
name,
if obj_type == "view" { "view" } else { "table" },
));
}
if let Some(column) = column {
tables
.last_mut()
.expect("刚推入表节点")
.add_child(TreeNode::new(column, "column"));
}
}

// 表统计（主键/索引/外键/触发器）按表名并入树节点
let stat_rows: Vec<TableRow> = sqlx::query_as(TABLE_SELECT)
.fetch_all(&mut *conn).await.map_err(query_err)?;
let stats_by_name: std::collections::HashMap<String, Option<TableStats>> = stat_rows
.into_iter().map(|row| { let n = table_node(row); (n.name, n.stats) }).collect();
for table in &mut tables {
if let Some(stats) = stats_by_name.get(&table.name) {
table.stats = stats.clone();
table.column_count = Some(table.children.len() as u64);
}
}
let root_name = match db_path(p).as_deref() {
None | Some(":memory:") => ":memory:".to_string(),
Some(path) => std::path::Path::new(path)
.file_name()
.map(|s| s.to_string_lossy().into_owned())
.unwrap_or_else(|| path.to_string()),
};
Ok(vec![TreeNode::new(root_name, "database").with_children(tables)])
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let root_name = match db_path(p).as_deref() {
None | Some(":memory:") => ":memory:".to_string(),
Some(path) => std::path::Path::new(path).file_name()
.map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string()),
};
Ok(vec![TreeNode::new(root_name, "database").lazy()])
}
async fn list_tables(&self, p: &ConnectionParams, _database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
let rows: Vec<TableRow> = sqlx::query_as(&format!("{TABLE_SELECT} ORDER BY m.name"))
.fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(table_node).collect())
}
async fn list_columns(&self, p: &ConnectionParams, _database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
validate_ident(table)?;
let mut conn = connect(p).await?;
let pragma = format!("PRAGMA table_info({})", qualified_name(None, table, IdentQuote::DoubleQuote));
let rows = sqlx::query(&pragma).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.iter().filter_map(|r| r.try_get::<String, _>(1).ok())
.map(|n| TreeNode::new(n, "column")).collect())
}

async fn table_page(
&self,
p: &ConnectionParams,
_schema: Option<&str>,
table: &str,
page: u32,
page_size: u32,
) -> Result<TablePage> {
validate_ident(table)?;
let (page, page_size) = normalize_page(page, page_size);
let qualified = qualified_name(None, table, IdentQuote::DoubleQuote);
let mut conn = connect(p).await?;
// P01：列元信息与总数都走缓存，翻页只剩数据查询一条 SQL；
// 总数命中缓存时 total_cached=true 标注可能滞后，刷新失效重查
let meta = table_meta(p, &mut conn, table).await?;
let (total, total_cached) = match cached_table_total("sqlite", p, None, table) {
    Some(total) => (total, true),
    None => {
        let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {qualified}"))
            .fetch_one(&mut *conn)
            .await
            .map_err(query_err)?;
        store_table_total("sqlite", p, None, table, total);
        (total, false)
    }
};
// 有主键/唯一键时稳定排序，OFFSET 精确跳页保留
let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
let rows = sqlx::query(&format!("SELECT * FROM {qualified}{order} LIMIT ? OFFSET ?"))
.bind(i64::from(page_size))
.bind(page_offset(page, page_size) as i64)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let result = rows_to_result(&rows);
let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
let mut page_result = TablePage::new(columns, result.rows, total);
page_result.total_cached = total_cached;
Ok(page_result)
}

async fn table_scan(
&self,
p: &ConnectionParams,
_schema: Option<&str>,
table: &str,
cursor: Option<&str>,
limit: u32,
) -> Result<ScanBatch> {
validate_ident(table)?;
let limit = limit.clamp(1, lm_db::MAX_PAGE_SIZE);
let qualified = qualified_name(None, table, IdentQuote::DoubleQuote);
let mut conn = connect(p).await?;
// P02：扫描无 COUNT；元信息缓存命中时每批只剩数据查询
let meta = table_meta(p, &mut conn, table).await?;
let cursor = cursor.and_then(ScanCursor::decode);
let offset = cursor.as_ref().map(|c| c.offset).unwrap_or(0);
let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
// keyset 续读优先；无键/可空主键/键值不可用回退 OFFSET
let keyset = cursor
    .as_ref()
    .and_then(|c| c.key_values.as_ref())
    .and_then(|values| {
        keyset_where_sql("sqlite", meta.scan_key_columns(), values, IdentQuote::DoubleQuote, false)
    });
let rows = match &keyset {
    Some(predicate) => {
        sqlx::query(&format!(
            "SELECT * FROM {qualified} WHERE {predicate}{order} LIMIT ?"
        ))
        .bind(i64::from(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(query_err)?
    }
    None => {
        sqlx::query(&format!("SELECT * FROM {qualified}{order} LIMIT ? OFFSET ?"))
            .bind(i64::from(limit))
            .bind(offset as i64)
            .fetch_all(&mut *conn)
            .await
            .map_err(query_err)?
    }
};
let result = rows_to_result(&rows);
let next_cursor = next_scan_cursor(
    meta.scan_key_columns(),
    if meta.columns.is_empty() { &result.columns } else { &meta.columns },
    &result.rows,
    offset,
    limit,
);
let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
Ok(ScanBatch { columns, rows: result.rows, next_cursor })
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        lm_db::ensure_account_permission(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("SQL 为空".to_string()));
}
let mut conn = connect(p).await?;
let mut results = Vec::with_capacity(statements.len());
// R02：批次中途报错且事务未提交时，同连接先 ROLLBACK 再归还池连接，
// 禁止未提交事务/锁残留给下一个借用者（恢复守卫靠此整批回滚）
let mut tx_open = false;
let mut failure = None;
for stmt in &statements {
let step = if lm_db::returns_rows(stmt) {
sqlx::query(stmt)
.fetch_all(&mut *conn)
.await
.map(|rows| rows_to_result(&rows))
.map_err(query_err)
} else {
sqlx::query(stmt)
.execute(&mut *conn)
.await
.map(|done| QueryResult::affected(done.rows_affected()))
.map_err(query_err)
};
match step {
Ok(result) => {
tx_open = lm_db::tx_open_after(tx_open, stmt);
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
let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
}
return Err(e);
}
Ok(results)
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
session::open(p).await
}

async fn cancel_server_query(&self, _p: &ConnectionParams, server_id: &str) -> Result<bool> {
session::cancel(server_id).await
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
    use futures_util::TryStreamExt;
    lm_db::ensure_readonly_sql(p, sql)?;
        lm_db::ensure_account_permission(p, sql)?;
    let statements = split_sql_statements(sql);
    if statements.is_empty() {
        return Err(DbError::Query("SQL 为空".to_string()));
    }
    let mut conn = connect(p).await?;
    let mut results = Vec::with_capacity(statements.len());
    for stmt in &statements {
        if lm_db::returns_rows(stmt) {
            let mut stream = sqlx::query(stmt).fetch(&mut *conn);
            let mut rows = Vec::new();
            let mut truncated = false;
            while let Some(row) = stream.try_next().await.map_err(query_err)? {
                if rows.len() > limit {
                    truncated = true;
                    break;
                }
                rows.push(row);
            }
            drop(stream);
            if rows.len() > limit {
                rows.truncate(limit);
                truncated = true;
            }
            let mut result = rows_to_result(&rows);
            result.truncated = truncated;
            if truncated {
                result.row_limit = Some(limit);
            }
            results.push(result);
        } else {
            let done = sqlx::query(stmt).execute(&mut *conn).await.map_err(query_err)?;
            results.push(QueryResult::affected(done.rows_affected()));
        }
    }
    Ok(results)
}
}


#[cfg(test)]
mod tests {
use super::*;
use std::path::PathBuf;

fn temp_db(tag: &str) -> PathBuf {
let nanos = std::time::SystemTime::now()
.duration_since(std::time::UNIX_EPOCH)
.unwrap()
.as_nanos();
std::env::temp_dir().join(format!(
"lm-sqlite-test-{tag}-{}-{nanos}.db",
std::process::id()
))
}

fn cleanup(path: &PathBuf) {
for suffix in ["", "-wal", "-shm", "-journal"] {
let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
}
}

fn params(path: &PathBuf) -> ConnectionParams {
ConnectionParams {
database: Some(path.to_string_lossy().into_owned()),
..Default::default()
}
}

fn find_node<'a>(nodes: &'a [TreeNode], name: &str) -> Option<&'a TreeNode> {
for node in nodes {
if node.name == name {
return Some(node);
}
if let Some(found) = find_node(&node.children, name) {
return Some(found);
}
}
None
}

#[tokio::test]
async fn returning_rows_and_guard_rollback() {
let path = temp_db("r0102");
let p = params(&path);
let driver = SqliteDriver;
driver
.execute(
&p,
"CREATE TABLE t (id TEXT PRIMARY KEY DEFAULT 'new', name TEXT); \
INSERT INTO t VALUES ('2', 'same');",
)
.await
.unwrap();
// R01：INSERT ... RETURNING 同语句返回真实主键（不是 rowid）
let results = driver
.execute(&p, "INSERT INTO t (name) VALUES ('same') RETURNING id, name")
.await
.unwrap();
assert_eq!(results[0].columns, vec!["id", "name"]);
assert_eq!(results[0].rows[0][0], serde_json::json!("new"));
// R02：事务内守卫失败整批回滚，且池连接不残留未提交事务
let err = driver
.execute(
&p,
"BEGIN IMMEDIATE; \
CREATE TEMP TABLE lm_restore_guard(ok INTEGER CONSTRAINT lm_restore_conflict CHECK(ok = 1)); \
UPDATE t SET name = 'changed' WHERE id = '2'; \
INSERT INTO lm_restore_guard SELECT CASE WHEN (SELECT COUNT(*) FROM t WHERE id = 'nope') = 1 THEN 1 ELSE 0 END; \
COMMIT",
)
.await;
assert!(err.is_err());
let results = driver
.execute(&p, "SELECT name FROM t WHERE id = '2'")
.await
.unwrap();
assert_eq!(results[0].rows[0][0], serde_json::json!("same"));
cleanup(&path);
}

#[test]
fn dsn_building() {
let p = ConnectionParams {
database: Some("/tmp/app.db".to_string()),
..Default::default()
};
assert_eq!(dsn(&p), "sqlite:///tmp/app.db");
let mem = ConnectionParams {
database: Some(":memory:".to_string()),
..Default::default()
};
assert_eq!(dsn(&mem), "sqlite::memory:");
assert_eq!(SqliteDriver.kind(), "sqlite");
}

#[tokio::test]
async fn real_file_database_roundtrip() {
let path = temp_db("roundtrip");
let p = params(&path);
let driver = SqliteDriver;

driver.test_connection(&p).await.unwrap();

let results = driver
.execute(
&p,
"CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, score REAL, \
data BLOB, active BOOLEAN); \
INSERT INTO users VALUES (1, '小明', 98.5, x'00ff', 1), \
(2, '小红', 88.0, NULL, 0);",
)
.await
.unwrap();
assert_eq!(results.len(), 2);
assert_eq!(results[1].affected, 2);

let results = driver
.execute(
&p,
"SELECT id, name, score, data, active FROM users ORDER BY id",
)
.await
.unwrap();
assert_eq!(
results[0].columns,
vec!["id", "name", "score", "data", "active"]
);
assert_eq!(results[0].rows[0][0], json!(1));
assert_eq!(results[0].rows[0][1], json!("小明"));
assert_eq!(results[0].rows[0][2], json!(98.5));
assert_eq!(results[0].rows[0][3], json!("base64:AP8="));
// BOOLEAN 声明列应解码为布尔；若 sqlx 报告为 INTEGER 则为 1
assert!(
results[0].rows[0][4] == json!(true) || results[0].rows[0][4] == json!(1),
"active 列实际值: {}",
results[0].rows[0][4]
);
assert_eq!(results[0].rows[1][3], Json::Null);

// 表达式列与 NULL
let results = driver
.execute(&p, "SELECT 1 + 1 AS two, NULL AS nil, 'x' AS s")
.await
.unwrap();
assert_eq!(results[0].rows[0], vec![json!(2), Json::Null, json!("x")]);

// 分页
let page1 = driver.table_page(&p, None, "users", 1, 1).await.unwrap();
assert_eq!(page1.total, 2);
assert_eq!(page1.columns, vec!["id", "name", "score", "data", "active"]);
assert_eq!(page1.rows.len(), 1);
assert_eq!(page1.rows[0][0], json!(1));
let page2 = driver.table_page(&p, None, "users", 2, 1).await.unwrap();
assert_eq!(page2.rows[0][0], json!(2));
let page9 = driver.table_page(&p, None, "users", 9, 10).await.unwrap();
assert_eq!(page9.total, 2);
assert!(page9.rows.is_empty());
assert_eq!(page9.columns.len(), 5);

// 元数据树含该表与列
let tree = driver.metadata_tree(&p).await.unwrap();
let users = find_node(&tree, "users").expect("元数据树应含 users 表");
assert_eq!(users.kind, "table");
let col_names: Vec<&str> = users.children.iter().map(|c| c.name.as_str()).collect();
assert_eq!(col_names, vec!["id", "name", "score", "data", "active"]);

// 表名注入被拒绝且表未被删
assert!(driver
.table_page(&p, None, "users; DROP TABLE users", 1, 10)
.await
.is_err());
let tree = driver.metadata_tree(&p).await.unwrap();
assert!(find_node(&tree, "users").is_some());

// 坏 SQL 返回 Query 错误
let err = driver.execute(&p, "SELECT * FROM no_such_table").await;
assert!(matches!(err, Err(DbError::Query(_))));

cleanup(&path);
}

#[tokio::test]
async fn list_tables_carries_pk_index_fk_trigger_stats() {
let path = temp_db("stats");
let p = params(&path);
let driver = SqliteDriver;
driver.execute(&p,
"CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); \
 CREATE TABLE orders (user_id INTEGER, order_id INTEGER, \
   PRIMARY KEY (user_id, order_id), \
   FOREIGN KEY (user_id) REFERENCES users(id)); \
 CREATE INDEX idx_orders_user ON orders(user_id); \
 CREATE VIEW v_users AS SELECT id FROM users;")
.await.unwrap();
let tables = driver.list_tables(&p, None, None).await.unwrap();
let orders = tables.iter().find(|t| t.name == "orders").expect("orders");
let stats = orders.stats.as_ref().expect("orders 应带统计");
assert_eq!(stats.primary_key.as_deref(), Some("user_id, order_id"));
assert_eq!(stats.index_count, Some(2)); // 主键自动索引 + idx_orders_user
assert_eq!(stats.fk_count, Some(1));
assert_eq!(stats.trigger_count, Some(0));
assert_eq!(orders.column_count, Some(2));
let view = tables.iter().find(|t| t.name == "v_users").expect("v_users");
assert_eq!(view.kind, "view");
assert_eq!(view.stats.as_ref().and_then(|s| s.primary_key.as_deref()), None);
cleanup(&path);
}

#[tokio::test]
async fn memory_database_single_execute() {
let p = ConnectionParams {
database: Some(":memory:".to_string()),
..Default::default()
};
let driver = SqliteDriver;
driver.test_connection(&p).await.unwrap();
let results = driver
.execute(
&p,
"CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (7); SELECT id FROM t",
)
.await
.unwrap();
assert_eq!(results.len(), 3);
assert_eq!(results[2].rows[0][0], json!(7));
}

#[tokio::test]
async fn readonly_mode_blocks_writes_allows_reads() {
let path = temp_db("readonly");
let driver = SqliteDriver;
let writable = params(&path);
driver
.execute(&writable, "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1)")
.await
.unwrap();
let mut readonly = params(&path);
readonly.extra = json!({"config": {"readonly": true}});
// 读放行
let rows = driver.execute(&readonly, "SELECT id FROM t").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!(1));
// 写拦截（DML/DDL/混合批次），且数据未被改动
for sql in [
"INSERT INTO t VALUES (2)",
"UPDATE t SET id = 9",
"DELETE FROM t",
"DROP TABLE t",
"SELECT 1; DELETE FROM t",
] {
let err = driver.execute(&readonly, sql).await.unwrap_err();
assert!(err.to_string().contains("只读模式"), "{sql}: {err}");
}
let rows = driver.execute(&readonly, "SELECT COUNT(*) AS c FROM t").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!(1));
cleanup(&path);
}

#[tokio::test]
async fn search_objects_finds_tables_views_and_database() {
let path = temp_db("search");
let p = params(&path);
let driver = SqliteDriver;
driver
.execute(
&p,
"CREATE TABLE orders (id INTEGER); CREATE TABLE order_items (id INTEGER); \
CREATE TABLE users (id INTEGER); CREATE VIEW v_orders AS SELECT * FROM orders;",
)
.await
.unwrap();

// 子串 + 大小写不敏感：前缀档按名称序，子串档 v_orders 在后，视图 kind=view
let hits = driver.search_objects(&p, "ORDER", 20).await.unwrap();
let names: Vec<(&str, &str)> = hits.iter().map(|h| (h.name.as_str(), h.kind.as_str())).collect();
assert_eq!(
names,
vec![("order_items", "table"), ("orders", "table"), ("v_orders", "view")]
);
// 库名命中（pragma_database_list 的 main）
let hits = driver.search_objects(&p, "main", 20).await.unwrap();
assert!(hits.iter().any(|h| h.name == "main" && h.kind == "database"), "{hits:?}");
// 无命中为空、limit 截断
assert!(driver.search_objects(&p, "不存在的表", 20).await.unwrap().is_empty());
assert_eq!(driver.search_objects(&p, "o", 2).await.unwrap().len(), 2);
cleanup(&path);
}

#[tokio::test]
async fn missing_path_is_connection_error() {
let driver = SqliteDriver;
let err = driver.test_connection(&ConnectionParams::default()).await;
assert!(matches!(err, Err(DbError::Connection(_))));
}
}
