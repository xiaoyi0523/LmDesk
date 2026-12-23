//! MySQL/MariaDB 驱动（sqlx）
//!
//! 连接走 `MySqlConnectOptions` builder（不用 DSN 拼接），
//! `dsn()` 仅供展示/日志，用户名、密码、库名均做 URL 百分号编码。
//! `extra.ssl_mode` 可选：`disabled` / `preferred`（默认）/ `required` /
//! `verify_ca` / `verify_identity`。配置编辑器高级/SSL/参数页字段
//! （SSH 隧道/代理经应用层转发、SSL 证书路径、参数表会话变量、
//! 连接超时、编码）由 lm-db conn_config 统一解析后真消费；
//! 未知参数、证书文件缺失、加密私钥口令（sqlx 不支持）明确报错。

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use lm_db::{
is_read_query, normalize_page, page_offset, qualified_name, split_sql_statements,
ConnCache, ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult, Result, SslVerify,
TablePage, TableStats, TreeNode,
};
use serde_json::{json, Value as Json};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlRow, MySqlSslMode};
use sqlx::pool::PoolConnection;
use sqlx::{Column, Pool, MySql, Row, TypeInfo};

/// MySQL 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct MysqlDriver;

mod session;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 3306;
const DEFAULT_USER: &str = "root";
/// 元数据树中隐藏的系统库。
const SYSTEM_SCHEMAS: &str = "('information_schema', 'mysql', 'performance_schema', 'sys')";

fn host(p: &ConnectionParams) -> &str {
p.host
.as_deref()
.map(str::trim)
.filter(|h|!h.is_empty())
.unwrap_or(DEFAULT_HOST)
}

fn username(p: &ConnectionParams) -> &str {
p.username
.as_deref()
.map(str::trim)
.filter(|u|!u.is_empty())
.unwrap_or(DEFAULT_USER)
}

/// URL 百分号编码（保留 unreserved 字符）。
fn percent_encode(s: &str) -> String {
let mut out = String::with_capacity(s.len());
for b in s.bytes() {
match b {
b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
out.push(b as char)
}
_ => out.push_str(&format!("%{b:02X}")),
}
}
out
}

/// 构造 DSN：`mysql://user:pass@host:port/database`，
/// 用户名/密码/库名均百分号编码，IPv6 主机自动加方括号。
pub fn dsn(p: &ConnectionParams) -> String {
let host = host(p);
let host_part = if host.contains(':') &&!host.starts_with('[') {
format!("[{host}]")
} else {
host.to_string()
};
let mut out = format!(
"mysql://{}",
percent_encode(username(p))
);
if let Some(password) = p.password.as_deref().filter(|s|!s.is_empty()) {
out.push(':');
out.push_str(&percent_encode(password));
}
out.push_str(&format!("@{}:{}", host_part, p.port_or(DEFAULT_PORT)));
if let Some(db) = p.database.as_deref().map(str::trim).filter(|s|!s.is_empty()) {
out.push('/');
out.push_str(&percent_encode(db));
}
out
}

/// 参数表支持的会话变量（SET SESSION 真下发，建连后由连接池
/// after_connect 执行）；charset/collation/time_zone 走 sqlx 选项。
const SESSION_PARAMS: &[&str] = &[
    "sql_mode", "time_zone", "transaction_isolation", "tx_isolation",
    "wait_timeout", "interactive_timeout", "max_execution_time",
    "group_concat_max_len", "foreign_key_checks", "unique_checks",
    "autocommit", "character_set_client", "character_set_connection",
    "character_set_results", "collation_connection", "net_read_timeout",
    "net_write_timeout", "sort_buffer_size", "join_buffer_size",
    "tmp_table_size", "max_heap_table_size", "lock_wait_timeout",
    "innodb_lock_wait_timeout", "charset", "collation",
];

/// 构建连接选项 + 待下发的会话变量。SSL 证书路径/校验模式、
/// 参数表、编码在此真消费；不合法明确报错。
fn connect_options(p: &ConnectionParams) -> Result<(MySqlConnectOptions, Vec<(String, String)>)> {
    p.ensure_transport_resolved("MySQL")?;
    let mut options = MySqlConnectOptions::new()
        .host(host(p))
        .port(p.port_or(DEFAULT_PORT))
        .username(username(p));
    if let Some(password) = p.password.as_deref() {
        options = options.password(password);
    }
    if let Some(db) = p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        options = options.database(db);
    }
    // SSL：编辑器开关优先；无编辑器配置时兼容 extra.ssl_mode 旧口径
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("MySQL")?;
    let ssl_mode = if p.config().get("sslEnabled").is_some() {
        if !ssl.enabled {
            MySqlSslMode::Preferred
        } else {
            match ssl.verify {
                SslVerify::VerifyCa => MySqlSslMode::VerifyCa,
                SslVerify::VerifyFull => MySqlSslMode::VerifyIdentity,
                _ => MySqlSslMode::Required,
            }
        }
    } else {
        match p.extra_str("ssl_mode") {
            Some("disabled") | Some("disable") => MySqlSslMode::Disabled,
            Some("required") | Some("require") => MySqlSslMode::Required,
            Some("verify_ca") => MySqlSslMode::VerifyCa,
            Some("verify_identity") => MySqlSslMode::VerifyIdentity,
            _ => MySqlSslMode::Preferred,
        }
    };
    options = options.ssl_mode(ssl_mode);
    if ssl.enabled {
        if ssl.key_password.is_some() {
            return Err(DbError::Unsupported(
                "MySQL 驱动（sqlx）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
            ));
        }
        if ssl.cert.is_some() != ssl.key.is_some() {
            return Err(DbError::Connection(
                "MySQL Client Cert 与 Client Key 必须成对填写".into(),
            ));
        }
        if ssl.verify == SslVerify::VerifyFull && p.transport_resolved() {
            return Err(DbError::Unsupported(
                "MySQL VerifyFull（证书主机名校验）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1，主机名校验必然失败；请改用 VerifyCA 或直连".into(),
            ));
        }
        if let Some(ca) = &ssl.ca {
            options = options.ssl_ca(ca);
        }
        if let Some(cert) = &ssl.cert {
            options = options.ssl_client_cert(cert);
        }
        if let Some(key) = &ssl.key {
            options = options.ssl_client_key(key);
        }
    }
    // 编码（高级页）：UTF-8/GBK/Latin1 映射 MySQL 字符集名
    if let Some(encoding) = p.config_encoding() {
        let charset = match encoding.as_str() {
            "UTF-8" => "utf8mb4",
            "GBK" => "gbk",
            "Latin1" => "latin1",
            other => {
                return Err(DbError::Unsupported(format!(
                    "MySQL 不支持编码 {other}（支持 UTF-8 / GBK / Latin1）"
                )))
            }
        };
        options = options.charset(charset);
    }
    // 参数表：charset/collation/time_zone 进 sqlx 选项，其余会话变量
    let mut session_vars = Vec::new();
    for (name, value) in p.validated_params("MySQL", SESSION_PARAMS)? {
        match name.to_ascii_lowercase().as_str() {
            "charset" => options = options.charset(&value),
            "collation" => options = options.collation(&value),
            "time_zone" => options = options.timezone(Some(value)),
            _ => session_vars.push((name, value)),
        }
    }
    Ok((options, session_vars))
}

fn conn_err(e: sqlx::Error) -> DbError {
    DbError::Connection(format!("MySQL 连接失败: {e}"))
}

/// 连接池缓存（按连接 id/参数指纹复用，免每次 TCP+TLS+认证握手）。
static POOL_CACHE: std::sync::LazyLock<ConnCache<Pool<MySql>>> =
    std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存连接池（连接被删改、连接出错时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
    POOL_CACHE.evict(p)
}

/// 清空全部缓存连接池（切换连接库时调用）。
pub fn clear_connection_cache() {
    POOL_CACHE.clear()
}

/// 连接池状态（审计四-24 可观测）：(总连接, 空闲, 上限)；无缓存池返回 None。
pub fn pool_stats(p: &ConnectionParams) -> Option<(u32, usize, u32)> {
    POOL_CACHE.get(p).map(|pool| (pool.size(), pool.num_idle(), p.pool_size_or_default()))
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

/// 取一条连接：优先缓存连接池（多语句仍在同一条连接上执行，会话语义不变；
/// 获取超时 5 秒，池内死连接由 sqlx 自动回收重连）。
pub(crate) async fn connect(p: &ConnectionParams) -> Result<PoolConnection<MySql>> {
    p.ensure_transport_resolved("MySQL")?;
    if let Some(pool) = POOL_CACHE.get(p) {
        return pool.acquire().await.map_err(|e| {
            POOL_CACHE.evict(p);
            conn_err(e)
        });
    }
    let (options, session_vars) = connect_options(p)?;
    let mut pool_options = MySqlPoolOptions::new()
        .max_connections(p.pool_size_or_default())
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        // 连接超时（高级页，默认 5 秒）真下发为连接池获取/建连超时
        .acquire_timeout(p.connect_timeout(5));
    if !session_vars.is_empty() {
        pool_options = pool_options.after_connect(move |conn, _meta| {
            let session_vars = session_vars.clone();
            Box::pin(async move {
                for (name, value) in &session_vars {
                    // 变量名已过白名单校验；值走绑定参数
                    sqlx::query(&format!("SET SESSION `{name}` = ?"))
                        .bind(value)
                        .execute(&mut *conn)
                        .await?;
                }
                Ok(())
            })
        });
    }
    let pool = pool_options.connect_lazy_with(options);
    let conn = pool.acquire().await.map_err(conn_err)?;
    POOL_CACHE.insert(p, pool);
    Ok(conn)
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

/// 把一行中的一个单元格转成 JSON 值。
///
/// 按 MySQL 列类型分派：整数/无符号整数/浮点/Decimal（字符串保精度）/
/// 文本/布尔/JSON/日期时间（字符串）/字节（`base64:` 前缀字符串）/NULL。
fn cell_to_json(row: &MySqlRow, idx: usize) -> Json {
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
try_decode!(rust_decimal::Decimal, |v: rust_decimal::Decimal| {
json!(v.to_string())
});
} else if ty.contains("FLOAT") || ty.contains("DOUBLE") || ty.contains("REAL") {
try_decode!(f64, f64_json);
} else if ty.contains("INT") || ty == "YEAR" {
// B05: 超出 JS Number 安全整数范围时以十进制字符串传输，避免网格定位丢精度
const JS_MAX: i64 = 9007199254740991;
const JS_MAX_U: u64 = 9007199254740991;
if ty.contains("UNSIGNED") {
try_decode!(u64, |v: u64| {
if v > JS_MAX_U { json!(v.to_string()) } else { json!(v) }
});
}
try_decode!(i64, |v: i64| {
if v > JS_MAX || v < -JS_MAX { json!(v.to_string()) } else { json!(v) }
});
try_decode!(u64, |v: u64| {
if v > JS_MAX_U { json!(v.to_string()) } else { json!(v) }
});
} else if ty.contains("DATETIME") || ty.contains("TIMESTAMP") {
try_decode!(NaiveDateTime, |v: NaiveDateTime| {
json!(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
});
} else if ty == "DATE" {
try_decode!(NaiveDate, |v: NaiveDate| {
json!(v.format("%Y-%m-%d").to_string())
});
} else if ty == "TIME" {
// MySQL TIME 可超出 24 小时（甚至为负），NaiveTime 解不了，
// 且 String 兜底对 TIME 列也解不了（实测），必须用 sqlx 的 MySqlTime 全范围解码
try_decode!(sqlx::mysql::types::MySqlTime, |v: sqlx::mysql::types::MySqlTime| {
json!(v.to_string())
});
try_decode!(NaiveTime, |v: NaiveTime| {
json!(v.format("%H:%M:%S%.f").to_string())
});
} else if ty.contains("BLOB") || ty.contains("BINARY") || ty == "BIT" {
try_decode!(Vec<u8>, |v: Vec<u8>| match String::from_utf8(v.clone()) {
Ok(text) if !text.contains('\0') => json!(text),
_ => json!(base64_encode(&v)),
});
try_decode!(u64, |v: u64| json!(v));
}
// 文本类（VARCHAR/TEXT/ENUM/SET 等）与未命中分派的类型走兜底链
try_decode!(String, |v: String| json!(v));
try_decode!(Vec<u8>, |v: Vec<u8>| match String::from_utf8(v.clone()) {
Ok(text) if !text.contains('\0') => json!(text),
_ => json!(base64_encode(&v)),
});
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

/// 主键/索引数/外键数/触发器数标量子查询（别名 t 指 information_schema.TABLES）。
const TABLE_PK_COL: &str = "(SELECT GROUP_CONCAT(s.COLUMN_NAME ORDER BY s.SEQ_IN_INDEX SEPARATOR ', ') \
    FROM information_schema.STATISTICS s \
    WHERE s.TABLE_SCHEMA=t.TABLE_SCHEMA AND s.TABLE_NAME=t.TABLE_NAME \
      AND s.INDEX_NAME='PRIMARY')";
const TABLE_INDEX_COUNT_COL: &str = "CAST((SELECT COUNT(DISTINCT s.INDEX_NAME) \
    FROM information_schema.STATISTICS s \
    WHERE s.TABLE_SCHEMA=t.TABLE_SCHEMA AND s.TABLE_NAME=t.TABLE_NAME) AS CHAR)";
const TABLE_FK_COUNT_COL: &str = "CAST((SELECT COUNT(DISTINCT k.CONSTRAINT_NAME) \
    FROM information_schema.KEY_COLUMN_USAGE k \
    WHERE k.TABLE_SCHEMA=t.TABLE_SCHEMA AND k.TABLE_NAME=t.TABLE_NAME \
      AND k.REFERENCED_TABLE_NAME IS NOT NULL) AS CHAR)";
const TABLE_TRIGGER_COUNT_COL: &str = "CAST((SELECT COUNT(*) \
    FROM information_schema.TRIGGERS tr \
    WHERE tr.EVENT_OBJECT_SCHEMA=t.TABLE_SCHEMA \
      AND tr.EVENT_OBJECT_TABLE=t.TABLE_NAME) AS CHAR)";

fn enrich_stats(
    stats: Option<TableStats>,
    pk: Option<String>,
    index_count: Option<String>,
    fk_count: Option<String>,
    trigger_count: Option<String>,
) -> Option<TableStats> {
    let mut stats = stats.unwrap_or_default();
    stats.primary_key = TableStats::clean_text(pk);
    stats.index_count = TableStats::parse_u64_text(index_count.as_deref());
    stats.fk_count = TableStats::parse_u64_text(fk_count.as_deref());
    stats.trigger_count = TableStats::parse_u64_text(trigger_count.as_deref());
    if stats.is_empty() { None } else { Some(stats) }
}

#[async_trait]
impl DbDriver for MysqlDriver {
fn kind(&self) -> &'static str {
"mysql"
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
let schemas: Vec<(String,)> = sqlx::query_as(&format!(
"SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA \
WHERE SCHEMA_NAME NOT IN {SYSTEM_SCHEMAS} ORDER BY SCHEMA_NAME"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let tables: Vec<(String, String, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
"SELECT CAST(t.TABLE_SCHEMA AS CHAR), CAST(t.TABLE_NAME AS CHAR), CAST(t.TABLE_TYPE AS CHAR), \
CAST(t.TABLE_ROWS AS CHAR), CAST(t.DATA_LENGTH AS CHAR), CAST(t.INDEX_LENGTH AS CHAR), CAST(t.AUTO_INCREMENT AS CHAR), \
CAST(t.ENGINE AS CHAR), CAST(t.TABLE_COLLATION AS CHAR), CAST(t.UPDATE_TIME AS CHAR), CAST(t.CREATE_TIME AS CHAR), \
{TABLE_PK_COL}, {TABLE_INDEX_COUNT_COL}, {TABLE_FK_COUNT_COL}, {TABLE_TRIGGER_COUNT_COL} \
FROM information_schema.TABLES t \
WHERE t.TABLE_SCHEMA NOT IN {SYSTEM_SCHEMAS} \
ORDER BY t.TABLE_SCHEMA, t.TABLE_NAME"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let columns: Vec<(String, String, String)> = sqlx::query_as(&format!(
"SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS \
WHERE TABLE_SCHEMA NOT IN {SYSTEM_SCHEMAS} \
ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;

// schema -> table -> (kind, columns, stats)
let mut tree: BTreeMap<String, BTreeMap<String, (String, Vec<String>, Option<TableStats>)>> = BTreeMap::new();
for (schema,) in schemas {
tree.entry(schema).or_default();
}
for (schema, table, table_type, trows, dlen, ilen, auto_inc, engine, collation, updated, created, pk, idx_cnt, fk_cnt, trg_cnt) in tables {
let kind = if table_type.eq_ignore_ascii_case("VIEW") {
"view"
} else {
"table"
};
let stats = enrich_stats(TableStats::from_text_cells(
trows.as_deref(), dlen.as_deref(), ilen.as_deref(), auto_inc.as_deref(),
engine, collation, updated, created), pk, idx_cnt, fk_cnt, trg_cnt);
tree.entry(schema)
.or_default()
.entry(table)
.or_insert_with(|| (kind.to_string(), Vec::new(), stats));
}
for (schema, table, column) in columns {
if let Some(entry) = tree.get_mut(&schema).and_then(|t| t.get_mut(&table)) {
entry.1.push(column);
}
}

Ok(tree
.into_iter()
.map(|(schema, tables)| {
TreeNode::new(schema, "database").with_children(
tables
.into_iter()
.map(|(table, (kind, cols, stats))| {
TreeNode::new(table, kind).with_stats(stats).with_children(
cols.into_iter()
.map(|c| TreeNode::new(c, "column"))
.collect(),
)
})
.collect(),
)
})
.collect())
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
let rows: Vec<(String,)> = sqlx::query_as(&format!(
"SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME NOT IN {SYSTEM_SCHEMAS} ORDER BY SCHEMA_NAME"))
.fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(n,)| TreeNode::new(n, "database").lazy()).collect())
}
async fn list_tables(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
let db = database.map(str::trim).filter(|s| !s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
let mut conn = connect(p).await?;
let rows: Vec<(String, String, i64, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
"SELECT CAST(t.TABLE_NAME AS CHAR), CAST(t.TABLE_TYPE AS CHAR), COUNT(c.COLUMN_NAME), CAST(t.TABLE_COMMENT AS CHAR), \
MAX(CAST(t.TABLE_ROWS AS CHAR)), MAX(CAST(t.DATA_LENGTH AS CHAR)), MAX(CAST(t.INDEX_LENGTH AS CHAR)), \
MAX(CAST(t.AUTO_INCREMENT AS CHAR)), MAX(CAST(t.ENGINE AS CHAR)), MAX(CAST(t.TABLE_COLLATION AS CHAR)), \
MAX(CAST(t.UPDATE_TIME AS CHAR)), MAX(CAST(t.CREATE_TIME AS CHAR)), \
MAX({TABLE_PK_COL}), MAX({TABLE_INDEX_COUNT_COL}), MAX({TABLE_FK_COUNT_COL}), MAX({TABLE_TRIGGER_COUNT_COL}) \
FROM information_schema.TABLES t LEFT JOIN information_schema.COLUMNS c \
ON c.TABLE_SCHEMA=t.TABLE_SCHEMA AND c.TABLE_NAME=t.TABLE_NAME \
WHERE t.TABLE_SCHEMA=? GROUP BY t.TABLE_NAME, t.TABLE_TYPE, t.TABLE_COMMENT ORDER BY t.TABLE_NAME"))
.bind(db).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(name, ty, cols, comment, trows, dlen, ilen, auto_inc, engine, collation, updated, created, pk, idx_cnt, fk_cnt, trg_cnt)| {
let stats = enrich_stats(TableStats::from_text_cells(
trows.as_deref(), dlen.as_deref(), ilen.as_deref(), auto_inc.as_deref(),
engine, collation, updated, created), pk, idx_cnt, fk_cnt, trg_cnt);
let mut n = TreeNode::new(name, if ty.eq_ignore_ascii_case("VIEW") { "view" } else { "table" })
.with_column_count(cols.max(0) as u64).with_stats(stats);
n.comment = comment.filter(|c| !c.is_empty()); n
}).collect())
}
async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let db = database.map(str::trim).filter(|s| !s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
let mut conn = connect(p).await?;
let rows: Vec<(String,)> = sqlx::query_as(
"SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
.bind(db).bind(table).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(n,)| TreeNode::new(n, "column")).collect())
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
let schema = schema
.map(str::trim)
.filter(|s|!s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s|!s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库（schema）".to_string()))?;
validate_ident(schema)?;
let (page, page_size) = normalize_page(page, page_size);
let qualified = qualified_name(Some(schema), table, IdentQuote::Backtick);
let mut conn = connect(p).await?;

let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {qualified}"))
.fetch_one(&mut *conn)
.await
.map_err(query_err)?;

// 列名从 information_schema 取，空页时也能返回完整列名
let col_rows: Vec<(String,)> = sqlx::query_as(
"SELECT COLUMN_NAME FROM information_schema.COLUMNS \
WHERE TABLE_SCHEMA =? AND TABLE_NAME =? ORDER BY ORDINAL_POSITION",
)
.bind(schema)
.bind(table)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let mut columns: Vec<String> = col_rows.into_iter().map(|(c,)| c).collect();

let rows = sqlx::query(&format!("SELECT * FROM {qualified} LIMIT? OFFSET?"))
.bind(i64::from(page_size))
.bind(page_offset(page, page_size) as i64)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let result = rows_to_result(&rows);
if columns.is_empty() {
columns = result.columns;
}
Ok(TablePage::new(columns, result.rows, total))
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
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
let step = if is_read_query(stmt) {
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

async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
session::cancel(p, server_id).await
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
    use futures_util::TryStreamExt;
    lm_db::ensure_readonly_sql(p, sql)?;
    let statements = split_sql_statements(sql);
    if statements.is_empty() {
        return Err(DbError::Query("SQL 为空".to_string()));
    }
    let mut conn = connect(p).await?;
    let mut results = Vec::with_capacity(statements.len());
    for stmt in &statements {
        if is_read_query(stmt) {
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

#[test]
fn dsn_building_with_encoding() {
let p = ConnectionParams {
host: Some("db.example.com".to_string()),
port: Some(3307),
username: Some("app user".to_string()),
password: Some("p@ss:word/#".to_string()),
database: Some("my db".to_string()),
..Default::default()
};
assert_eq!(
dsn(&p),
"mysql://app%20user:p%40ss%3Aword%2F%23@db.example.com:3307/my%20db"
);
// 明文特殊字符不得出现在 DSN 里
assert!(!dsn(&p).contains("p@ss"));
}

#[test]
fn dsn_defaults() {
assert_eq!(dsn(&ConnectionParams::default()), "mysql://root@127.0.0.1:3306");
let v6 = ConnectionParams {
host: Some("::1".to_string()),
..Default::default()
};
assert_eq!(dsn(&v6), "mysql://root@[::1]:3306");
assert_eq!(MysqlDriver.kind(), "mysql");
}

#[tokio::test]
async fn unreachable_server_is_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
username: Some("root".to_string()),
..Default::default()
};
let err = MysqlDriver.test_connection(&p).await;
assert!(
matches!(err, Err(DbError::Connection(_))),
"不可达地址必须返回连接错误，实际: {err:?}"
);
}

#[tokio::test]
async fn invalid_table_name_rejected_before_connect() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
database: Some("app".to_string()),
..Default::default()
};
let err = MysqlDriver
.table_page(&p, None, "users; DROP TABLE users", 1, 10)
.await;
assert!(matches!(err, Err(DbError::Query(_))));
}

#[test]
fn percent_encode_and_base64_and_f64_edges() {
assert_eq!(percent_encode("AZaz09-._~"), "AZaz09-._~");
assert_eq!(percent_encode("a b@c/d"), "a%20b%40c%2Fd");
assert_eq!(percent_encode("中文"), "%E4%B8%AD%E6%96%87");
assert_eq!(base64_encode(b""), "base64:");
assert_eq!(base64_encode(b"f"), "base64:Zg==");
assert_eq!(base64_encode(b"fo"), "base64:Zm8=");
assert_eq!(base64_encode(b"foo"), "base64:Zm9v");
assert_eq!(base64_encode(&[0x00, 0xff, 0x10]), "base64:AP8Q");
assert_eq!(f64_json(1.5), json!(1.5));
assert_eq!(f64_json(f64::NAN), json!("NaN"));
assert_eq!(f64_json(f64::INFINITY), json!("inf"));
assert_eq!(f64_json(f64::NEG_INFINITY), json!("-inf"));
}

#[test]
fn host_username_trim_and_dsn_edges() {
// 空白 host/username 回退默认值；带方括号的 IPv6 不重复加括号
let p = ConnectionParams {
host: Some("  ".into()),
username: Some(" ".into()),
password: Some(String::new()),
database: Some("  ".into()),
..Default::default()
};
assert_eq!(host(&p), "127.0.0.1");
assert_eq!(username(&p), "root");
assert_eq!(dsn(&p), "mysql://root@127.0.0.1:3306");
let p = ConnectionParams {
host: Some(" [::1] ".into()),
username: Some(" app ".into()),
..Default::default()
};
assert_eq!(dsn(&p), "mysql://app@[::1]:3306");
}

#[test]
fn editor_config_ssl_params_and_guard() {
    // 编辑器 SSL 页：VerifyCA + CA 路径不存在 -> 明确报错
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": "/no/ca.pem"}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("CA"));
    // 参数表：会话变量收集、charset 进选项、未知参数报错
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"params": [
            {"name": "sql_mode", "value": "STRICT_ALL_TABLES"},
            {"name": "charset", "value": "gbk"}
        ]}}),
        ..Default::default()
    };
    let (_, vars) = connect_options(&p).unwrap();
    assert_eq!(vars, vec![("sql_mode".to_string(), "STRICT_ALL_TABLES".to_string())]);
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"params": [{"name": "bogus_param", "value": "1"}]}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("bogus_param"));
    // 隧道未解析拒绝直连
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("拒绝直连"));
    // VerifyFull + 已转发组合明确不支持
    let p = ConnectionParams {
        host: Some("127.0.0.1".into()),
        extra: json!({"transport_resolved": true, "config": {"sslEnabled": true, "sslMode": "VerifyFull"}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("VerifyFull"));
}

#[test]
fn connect_options_ssl_modes() {
for (extra, want) in [
("disabled", "Disabled"),
("disable", "Disabled"),
("required", "Required"),
("require", "Required"),
("verify_ca", "VerifyCa"),
("verify_identity", "VerifyIdentity"),
("preferred", "Preferred"),
("bogus", "Preferred"),
] {
let p = ConnectionParams {
host: Some("db.internal".into()),
port: Some(3307),
username: Some("app".into()),
database: Some("appdb".into()),
extra: json!({ "ssl_mode": extra }),
..Default::default()
};
let (options, _) = connect_options(&p).unwrap();
assert_eq!(options.get_host(), "db.internal");
assert_eq!(options.get_port(), 3307);
assert_eq!(options.get_username(), "app");
assert_eq!(options.get_database(), Some("appdb"));
assert_eq!(format!("{:?}", options.get_ssl_mode()), want, "ssl_mode={extra}");
}
}

#[test]
fn validate_ident_and_error_mapping() {
assert!(validate_ident("users").is_ok());
assert!(validate_ident("用户表").is_ok());
for bad in ["", "  ", "a;b", "a\nb", "a\rb", "a\0b"] {
assert!(matches!(validate_ident(bad), Err(DbError::Query(_))), "{bad:?}");
}
assert!(matches!(conn_err(sqlx::Error::PoolClosed), DbError::Connection(_)));
assert!(matches!(query_err(sqlx::Error::PoolTimedOut), DbError::Connection(_)));
assert!(matches!(query_err(sqlx::Error::PoolClosed), DbError::Connection(_)));
assert!(matches!(
query_err(sqlx::Error::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "x"))),
DbError::Connection(_)
));
assert!(matches!(query_err(sqlx::Error::RowNotFound), DbError::Query(_)));
// 未缓存参数的失效/清空不报错
let p = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
assert!(!evict_cached_connection(&p));
clear_connection_cache();
}

#[tokio::test]
async fn empty_sql_and_missing_schema_rejected_before_connect() {
let p = ConnectionParams {
host: Some("127.0.0.1".into()),
port: Some(1),
..Default::default()
};
assert!(matches!(MysqlDriver.execute(&p, "  ; ; ").await, Err(DbError::Query(_))));
assert!(matches!(
MysqlDriver.table_page(&p, None, "t", 1, 10).await,
Err(DbError::Query(_))
));
assert!(matches!(
MysqlDriver.table_page(&p, Some("a;b"), "t", 1, 10).await,
Err(DbError::Query(_))
));
}

/// 真 MySQL 集成测试：需 `LM_MYSQL_PW`（SSH 隧道 13306 -> Altare MySQL，
/// 库/用户 lmtest）。无 env 时跳过（不失败），CI 无服务器也能跑全量。
#[tokio::test]
async fn live_mysql_full_path() {
let Ok(password) = std::env::var("LM_MYSQL_PW") else {
eprintln!("跳过 live_mysql_full_path：未设置 LM_MYSQL_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-cov-mysql".into()),
host: Some("127.0.0.1".into()),
port: Some(13306),
username: Some("lmtest".into()),
password: Some(password),
database: Some("lmtest".into()),
..Default::default()
};
let d = MysqlDriver;
d.test_connection(&p).await.unwrap();

// 错误密码必须是连接错误（不走缓存：无 asset_id、指纹不同）
let mut wrong = p.clone();
wrong.asset_id = None;
wrong.password = Some("lm-cov-wrong-password".into());
assert!(matches!(d.test_connection(&wrong).await, Err(DbError::Connection(_))));

d.execute(&p, "DROP VIEW IF EXISTS lm_cov_v; DROP TABLE IF EXISTS lm_cov_t; DROP TABLE IF EXISTS lm_cov_empty")
.await
.unwrap();
d.execute(
&p,
"CREATE TABLE lm_cov_t (\
id INT PRIMARY KEY, big BIGINT, ubig BIGINT UNSIGNED, f DOUBLE, \
decv DECIMAL(10,2), txt VARCHAR(64), js JSON, dt DATETIME, d DATE, \
t TIME, bl BLOB, bin VARBINARY(16), yr YEAR, en ENUM('a','b'), nul INT)",
)
.await
.unwrap();
let inserted = d
.execute(
&p,
"INSERT INTO lm_cov_t VALUES \
(1, -9000000000, 18000000000000000000, 1.5, 123.45, 'hello', '{\"k\": 1}', \
'2026-12-20 10:11:12', '2026-12-20', '25:00:00', 'blob-text', UNHEX('00FF10'), 2026, 'b', NULL), \
(2, 2, 3, -0.25, -1.00, 'world', '[1, 2]', '2026-01-01 00:00:00', '2026-01-01', \
'01:02:03', X'00FF', UNHEX('6162'), 2025, 'a', 7)",
)
.await
.unwrap();
assert_eq!(inserted[0].affected, 2);

// 多语句：写 + 读在同一连接顺序执行
let results = d
.execute(&p, "UPDATE lm_cov_t SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM lm_cov_t ORDER BY id")
.await
.unwrap();
assert_eq!(results.len(), 2);
assert_eq!(results[0].affected, 1);
assert_eq!(results[1].columns, ["id", "txt"]);
assert_eq!(results[1].rows[0], vec![json!(1), json!("hello2")]);

// 全类型解码
let rows = d
.execute(&p, "SELECT big, ubig, f, decv, js, dt, d, bl, bin, yr, en, nul FROM lm_cov_t WHERE id = 1")
.await
.unwrap();
let row = &rows[0].rows[0];
assert_eq!(row[0], json!(-9000000000i64));
assert_eq!(row[1], json!({"$lm_bigint": "18000000000000000000"})); // DB-05
assert_eq!(row[2], json!(1.5));
assert_eq!(row[3], json!("123.45"));
assert_eq!(row[4], json!({"k": 1}));
assert!(row[5].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
assert_eq!(row[6], json!("2026-12-20"));
assert_eq!(row[7], json!("blob-text"));
assert_eq!(row[8], json!("base64:AP8Q"));
assert_eq!(row[9], json!(2026));
assert_eq!(row[10], json!("b"));
assert_eq!(row[11], Json::Null);
// 二进制 BLOB（含 NUL）走 base64；TIME 超 24 小时不丢数据
let rows = d.execute(&p, "SELECT bl, t FROM lm_cov_t WHERE id = 2").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!("base64:AP8="));
let rows = d.execute(&p, "SELECT t FROM lm_cov_t WHERE id = 1").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!("25:00:00"));

// 元数据树：库 -> 表/视图 -> 列，系统库隐藏
d.execute(&p, "CREATE VIEW lm_cov_v AS SELECT id, txt FROM lm_cov_t").await.unwrap();
let tree = d.metadata_tree(&p).await.unwrap();
assert!(!tree.iter().any(|n| n.name == "information_schema"));
let db = tree.iter().find(|n| n.name == "lmtest").expect("元数据树应含 lmtest 库");
let table = db.children.iter().find(|n| n.name == "lm_cov_t").expect("应含 lm_cov_t");
assert_eq!(table.kind, "table");
assert!(table.children.iter().any(|c| c.name == "txt" && c.kind == "column"));
let view = db.children.iter().find(|n| n.name == "lm_cov_v").expect("应含视图 lm_cov_v");
assert_eq!(view.kind, "view");

// 分页：显式 schema / 回退 database / 空表列名
let page = d.table_page(&p, Some("lmtest"), "lm_cov_t", 1, 1).await.unwrap();
assert_eq!(page.total, 2);
assert_eq!(page.rows.len(), 1);
assert!(page.columns.contains(&"txt".to_string()));
let page2 = d.table_page(&p, None, "lm_cov_t", 2, 1).await.unwrap();
assert_eq!(page2.rows.len(), 1);
d.execute(&p, "CREATE TABLE lm_cov_empty (a INT, b VARCHAR(8))").await.unwrap();
let empty = d.table_page(&p, None, "lm_cov_empty", 1, 10).await.unwrap();
assert_eq!(empty.total, 0);
assert_eq!(empty.columns, ["a", "b"]);
assert!(empty.rows.is_empty());

// SQL 错误是 Query 错误，不是连接错误
assert!(matches!(d.execute(&p, "SELECT * FROM lm_cov_no_such_table").await, Err(DbError::Query(_))));
assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

// 连接缓存失效后能重连
assert!(evict_cached_connection(&p));
assert!(!evict_cached_connection(&p));
d.test_connection(&p).await.unwrap();
clear_connection_cache();
assert!(!evict_cached_connection(&p));
d.test_connection(&p).await.unwrap();

d.execute(&p, "DROP VIEW IF EXISTS lm_cov_v; DROP TABLE IF EXISTS lm_cov_t; DROP TABLE IF EXISTS lm_cov_empty")
.await
.unwrap();
}
}
