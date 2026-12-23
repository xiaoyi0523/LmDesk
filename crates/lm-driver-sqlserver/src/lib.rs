//! SQL Server 驱动
//!
//! - 连接：TCP + TDS，SQL 账号认证；默认要求 TLS 且信任服务器证书
//! （SQL Server 常见自签证书），可用 `extra.trust_cert=false` 改为校验证书，
//! `extra.encrypt` 可取 `required`（默认）/ `on` / `off`，
//! `extra.timeout_ms` 控制连接超时（默认 10000）。
//! - 元数据：`sys.databases` 列库；当前库内 `sys.tables` / `sys.views`
//! 按 schema 分组列出表与视图。
//! - 表分页：`OFFSET/FETCH`（需 `ORDER BY`，用 `ORDER BY (SELECT NULL)`）。
//! - 执行：逐条语句执行，只读语句返回结果集，写语句返回影响行数。

use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
is_read_query, normalize_page, page_offset, qualified_name, split_sql_statements, ConnCache,
ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult, Result, TablePage, TableStats,
TreeNode,
};
use serde_json::{json, Value};
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

pub const DEFAULT_PORT: u16 = 1433;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;

type SqlClient = Client<Compat<TcpStream>>;

/// SQL Server 驱动（连接按连接 id 缓存复用，见 [`evict_cached_connection`]）。
#[derive(Debug, Default, Clone, Copy)]
pub struct SqlServerDriver;

fn validate_ident(name: &str) -> Result<()> {
if name.trim().is_empty() || name.chars().any(|c| c == ';' || c == '\0' || c == '\n' || c == '\r') {
return Err(DbError::Query(format!("非法标识符: {name:?}")));
}
Ok(())
}

fn extra_bool(p: &ConnectionParams, key: &str) -> Option<bool> {
p.extra.get(key).and_then(Value::as_bool)
}

fn timeout_of(p: &ConnectionParams) -> Duration {
// extra.timeout_ms > 高级页连接超时(秒) > 默认 10 秒
p.connect_timeout(DEFAULT_TIMEOUT_MS / 1000)
}

/// 由连接参数构建 tiberius `Config`（纯函数，可单测）。
pub fn build_config(p: &ConnectionParams) -> Result<Config> {
p.ensure_transport_resolved("SQL Server")?;
let host = p.require_host()?;
let cfg = p.config();
let cfg_str = |key: &str| {
cfg.get(key)
.and_then(Value::as_str)
.map(str::trim)
.filter(|v| !v.is_empty())
.map(str::to_string)
};
let windows_auth = cfg_str("authMethod").as_deref() == Some("Windows认证")
|| cfg_str("authMethod").as_deref() == Some("windows");
if cfg_str("defaultSchema").is_some() {
return Err(DbError::Unsupported(
"SQL Server 默认 Schema 无法按会话设置（由登录账号的默认架构决定），请清空该字段或在 SQL 里写全限定名".into(),
));
}
if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
let ssl = p.ssl_config(false);
ssl.check_cert_files("SQL Server")?;
if ssl.enabled && (ssl.cert.is_some() || ssl.key.is_some() || ssl.key_password.is_some()) {
return Err(DbError::Unsupported(
"SQL Server 驱动（tiberius）不支持 Client Cert/Key 双向 TLS，请只填 CA 证书或清空客户端证书字段".into(),
));
}
let mut config = Config::new();
// 证书中的主机名：TLS 校验名用它，TCP 仍连真实主机（connect_fresh）
config.host(ssl.host_name.as_deref().unwrap_or(host));
config.port(p.port_or(DEFAULT_PORT));
if let Some(db) = p.database.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
config.database(db);
}
if windows_auth {
#[cfg(windows)]
{
match p.username.as_deref().filter(|u| !u.is_empty()) {
Some(user) => config.authentication(AuthMethod::windows(
user,
p.password.as_deref().unwrap_or(""),
)),
None => config.authentication(AuthMethod::Integrated),
}
}
#[cfg(not(windows))]
{
return Err(DbError::Unsupported(
"SQL Server Windows 认证（SSPI/Kerberos/NTLM）仅在 Windows 版可用；当前平台请改用 SQL Server 认证".into(),
));
}
} else if let Some(user) = p.username.as_deref().filter(|u| !u.is_empty()) {
config.authentication(AuthMethod::sql_server(
user,
p.password.as_deref().unwrap_or(""),
));
}
// 加密：高级页加密模式 > SSL 页开关 > extra.encrypt 旧口径 > 默认 Required
let encrypt_mode = cfg_str("encryptMode");
match encrypt_mode.as_deref() {
Some("可选") => config.encryption(EncryptionLevel::On),
Some("强制") => config.encryption(EncryptionLevel::Required),
Some("严格") => {
return Err(DbError::Unsupported(
"SQL Server 严格加密（TDS 8.0 Strict）暂不支持（tiberius 未实现），请改用强制".into(),
))
}
_ => match p.extra_str("encrypt").map(str::to_ascii_lowercase).as_deref() {
Some("off") | Some("false") => config.encryption(EncryptionLevel::Off),
Some("on") | Some("true") => config.encryption(EncryptionLevel::On),
_ => config.encryption(EncryptionLevel::Required),
},
}
if cfg.get("sslEnabled").and_then(Value::as_bool) == Some(false)
&& encrypt_mode.is_none()
&& p.extra_str("encrypt").is_none()
{
config.encryption(EncryptionLevel::Off);
}
// 证书信任：CA 路径 > 信任服务器证书勾选 > extra.trust_cert > 默认信任自签
let trust_checked = cfg.get("trustCert").and_then(Value::as_bool);
if ssl.enabled {
match ssl.verify {
lm_db::SslVerify::VerifyCa | lm_db::SslVerify::VerifyFull => {
match &ssl.ca {
Some(ca) => config.trust_cert_ca(ca.clone()),
None => {} // 系统证书链校验
}
}
_ => config.trust_cert(),
}
} else if let Some(ca) = &ssl.ca {
config.trust_cert_ca(ca.clone());
} else if trust_checked.unwrap_or_else(|| extra_bool(p, "trust_cert").unwrap_or(true)) {
config.trust_cert();
}
config.application_name(cfg_str("appName").as_deref().unwrap_or("LmDesk"));
if let Some(instance) = cfg_str("instanceName") {
if p.transport_resolved() {
return Err(DbError::Unsupported(
"SQL Server 实例名（SQL Browser 动态端口查询）与 SSH 隧道/代理转发不能组合，请填实例实际端口直连转发".into(),
));
}
config.instance_name(instance);
}
// 参数表白名单真下发
for (name, value) in p.validated_params(
"SQL Server",
&["application_name", "instance_name", "database", "encrypt", "trust_server_certificate", "readonly"],
)? {
match name.to_ascii_lowercase().as_str() {
"application_name" => config.application_name(value),
"instance_name" => config.instance_name(value),
"database" => config.database(value),
"encrypt" => match value.to_ascii_lowercase().as_str() {
"off" | "false" => config.encryption(EncryptionLevel::Off),
"on" | "true" => config.encryption(EncryptionLevel::On),
"required" => config.encryption(EncryptionLevel::Required),
other => {
return Err(DbError::Connection(format!(
"SQL Server 参数 encrypt 不合法: {other}（off/on/required）"
)))
}
},
"trust_server_certificate" => {
if matches!(value.as_str(), "true" | "1") {
if ssl.ca.is_some() {
return Err(DbError::Connection(
"SQL Server CA 证书与 trust_server_certificate=true 不能同时设置".into(),
));
}
config.trust_cert();
}
}
"readonly" => config.readonly(matches!(value.as_str(), "true" | "1")),
_ => unreachable!(),
}
}
Ok(config)
}

/// 拼 ADO.NET 风格连接串（展示/复制用；密码默认打码，`include_password=true` 才带明文）。
pub fn ado_connection_string(p: &ConnectionParams, include_password: bool) -> String {
let host = p.host.as_deref().unwrap_or("localhost");
let mut parts = vec![format!("Server=tcp:{host},{}", p.port_or(DEFAULT_PORT))];
if let Some(db) = p.database.as_deref().filter(|d|!d.is_empty()) {
parts.push(format!("Database={db}"));
}
if let Some(user) = p.username.as_deref().filter(|u|!u.is_empty()) {
parts.push(format!("User Id={user}"));
let pwd = if include_password {
p.password.as_deref().unwrap_or("")
} else {
"******"
};
parts.push(format!("Password={pwd}"));
}
let trust = extra_bool(p, "trust_cert").unwrap_or(true);
parts.push(format!(
"TrustServerCertificate={}",
if trust { "true"} else { "false"}
));
parts.join(";")
}

/// 连接缓存（TDS 连接非池化，Mutex 串行化同一连接的并发操作；
/// 按连接 id/参数指纹复用，免每次 TCP+TLS+登录握手）。
static CONN_CACHE: std::sync::LazyLock<
ConnCache<std::sync::Arc<tokio::sync::Mutex<SqlClient>>>,
> = std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存连接（连接被删改、连接出错时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
CONN_CACHE.evict(p)
}

/// 清空全部缓存连接（切换连接库时调用）。
pub fn clear_connection_cache() {
CONN_CACHE.clear()
}

async fn connect(p: &ConnectionParams) -> Result<std::sync::Arc<tokio::sync::Mutex<SqlClient>>> {
p.ensure_transport_resolved("SQL Server")?;
if let Some(client) = CONN_CACHE.get(p) {
// TDS 无连接池自愈：复用前 SELECT 1 探活，死连接淘汰重连
// （一轮往返仍远便宜于 TCP+TLS+登录握手）
let alive = {
let mut guard = client.lock().await;
query_all(&mut guard, "SELECT 1").await.is_ok()
};
if alive {
return Ok(client);
}
CONN_CACHE.evict(p);
}
let client = connect_fresh(p).await?;
Ok(CONN_CACHE.insert(p, std::sync::Arc::new(tokio::sync::Mutex::new(client))))
}

async fn connect_fresh(p: &ConnectionParams) -> Result<SqlClient> {
let config = build_config(p)?;
// TCP 连真实主机:端口；config.host 可能是证书主机名（TLS 校验名）
let addr = format!("{}:{}", p.require_host()?, p.port_or(DEFAULT_PORT));
let timeout = timeout_of(p);
let tcp = tokio::time::timeout(timeout, TcpStream::connect(&addr))
.await
.map_err(|_| DbError::Connection(format!("连接 {addr} 超时（{}ms）", timeout.as_millis())))?
.map_err(|e| DbError::Connection(format!("连接 {addr} 失败: {e}")))?;
tcp.set_nodelay(true)
.map_err(|e| DbError::Connection(e.to_string()))?;
tokio::time::timeout(timeout, Client::connect(config, tcp.compat_write()))
.await
.map_err(|_| DbError::Connection(format!("登录 {addr} 超时（{}ms）", timeout.as_millis())))?
.map_err(|e| DbError::Connection(format!("登录 SQL Server 失败: {e}")))
}

/// 把一行 tiberius 数据转成 JSON 值数组（日期/时间/GUID/XML 转字符串，二进制转 hex）。
fn row_to_json(row: &Row) -> Vec<Value> {
row.cells()
.enumerate()
.map(|(idx, (_col, cell))| cell_to_json(row, idx, cell))
.collect()
}

/// 非时间类单元格转 JSON（纯函数，可单测）；时间类返回 `None`，
/// 由 [`cell_to_json`] 经 Row 按 chrono 类型解码。
fn column_data_to_json(cell: &ColumnData<'_>) -> Option<Value> {
Some(match cell {
ColumnData::U8(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::I16(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::I32(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::I64(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::F32(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::F64(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::Bit(v) => v.map_or(Value::Null, |v| json!(v)),
ColumnData::String(v) => v
.as_ref()
.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::Guid(v) => v.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::Binary(v) => v.as_ref().map_or(Value::Null, |v| {
Value::String(v.iter().map(|b| format!("{b:02x}")).collect())
}),
// decimal 保留文本形式，避免 f64 精度丢失
ColumnData::Numeric(v) => v.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::Xml(v) => v
.as_ref()
.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::DateTime(_)
| ColumnData::SmallDateTime(_)
| ColumnData::DateTime2(_)
| ColumnData::Date(_)
| ColumnData::Time(_)
| ColumnData::DateTimeOffset(_) => return None,
})
}

fn cell_to_json(row: &Row, idx: usize, cell: &ColumnData<'static>) -> Value {
if let Some(v) = column_data_to_json(cell) {
return v;
}
match cell {
ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => row
.try_get::<chrono::NaiveDateTime, _>(idx)
.ok()
.flatten()
.map_or(Value::Null, |v| {
Value::String(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
}),
ColumnData::Date(_) => row
.try_get::<chrono::NaiveDate, _>(idx)
.ok()
.flatten()
.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::Time(_) => row
.try_get::<chrono::NaiveTime, _>(idx)
.ok()
.flatten()
.map_or(Value::Null, |v| Value::String(v.to_string())),
ColumnData::DateTimeOffset(_) => row
.try_get::<chrono::DateTime<chrono::Utc>, _>(idx)
.ok()
.flatten()
.map_or(Value::Null, |v| Value::String(v.to_rfc3339())),
// 非时间类已在 column_data_to_json 处理完，此处不可达
_ => Value::Null,
}
}

fn rows_to_result(rows: Vec<Row>) -> QueryResult {
let columns = rows
.first()
.map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
.unwrap_or_default();
let rows = rows.iter().map(row_to_json).collect();
QueryResult::new(columns, rows)
}

async fn query_all(client: &mut SqlClient, sql: &str) -> Result<Vec<Row>> {
client
.simple_query(sql)
.await
.map_err(|e| DbError::Query(e.to_string()))?
.into_first_result()
.await
.map_err(|e| DbError::Query(e.to_string()))
}

fn str_cell(row: &Row, idx: usize) -> String {
row.try_get::<&str, _>(idx)
.ok()
.flatten()
.unwrap_or_default()
.to_string()
}

/// 表/视图目录查询（全部 CAST 成文本走 str_cell）：
/// schema, name, type, 列数, 预估行数, 注释, 所有者, 创建时间, 修改时间,
/// 数据字节, 索引字节, 主键列, 索引数, 外键数, 触发器数。
const TABLE_SELECT: &str = "SELECT s.name, o.name, o.type, \
    CAST((SELECT COUNT(*) FROM sys.columns c WHERE c.object_id=o.object_id) AS NVARCHAR(20)), \
    CAST((SELECT SUM(p.rows) FROM sys.partitions p \
           WHERE p.object_id=o.object_id AND p.index_id IN (0,1)) AS NVARCHAR(30)), \
    CAST(ep.value AS NVARCHAR(4000)), dp.name, \
    CONVERT(NVARCHAR(19), o.create_date, 120), \
    CONVERT(NVARCHAR(19), o.modify_date, 120), \
    CAST((SELECT SUM(a.total_pages) * 8192 FROM sys.partitions p \
           JOIN sys.allocation_units a ON a.container_id=p.partition_id \
          WHERE p.object_id=o.object_id AND p.index_id IN (0,1)) AS NVARCHAR(30)), \
    CAST((SELECT SUM(a.total_pages) * 8192 FROM sys.partitions p \
           JOIN sys.allocation_units a ON a.container_id=p.partition_id \
          WHERE p.object_id=o.object_id AND p.index_id > 1) AS NVARCHAR(30)), \
    STUFF((SELECT ', ' + c.name FROM sys.indexes i \
           JOIN sys.index_columns ic ON ic.object_id=i.object_id AND ic.index_id=i.index_id \
           JOIN sys.columns c ON c.object_id=ic.object_id AND c.column_id=ic.column_id \
          WHERE i.object_id=o.object_id AND i.is_primary_key=1 \
          ORDER BY ic.key_ordinal FOR XML PATH(''), TYPE).value('.', 'NVARCHAR(MAX)'), 1, 2, ''), \
    CAST((SELECT COUNT(*) FROM sys.indexes i \
           WHERE i.object_id=o.object_id AND i.index_id > 0) AS NVARCHAR(20)), \
    CAST((SELECT COUNT(*) FROM sys.foreign_keys fk \
           WHERE fk.parent_object_id=o.object_id) AS NVARCHAR(20)), \
    CAST((SELECT COUNT(*) FROM sys.triggers tr \
           WHERE tr.parent_id=o.object_id) AS NVARCHAR(20)) \
    FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
    LEFT JOIN sys.database_principals dp ON dp.principal_id = s.principal_id \
    LEFT JOIN sys.extended_properties ep ON ep.major_id=o.object_id \
         AND ep.minor_id=0 AND ep.name='MS_Description' \
    WHERE o.type IN ('U','V')";

fn table_node(row: &Row) -> TreeNode {
    let cell = |i: usize| { let v = str_cell(row, i); if v.trim().is_empty() { None } else { Some(v) } };
    let num = |i: usize| TableStats::parse_u64_text(cell(i).as_deref());
    let kind = if str_cell(row, 2).trim() == "V" { "view" } else { "table" };
    let stats = TableStats {
        table_rows: num(4),
        data_length: num(9),
        index_length: num(10),
        owner: TableStats::clean_text(cell(6)),
        primary_key: TableStats::clean_text(cell(11)),
        index_count: num(12),
        fk_count: num(13),
        trigger_count: num(14),
        update_time: TableStats::clean_text(cell(8)),
        create_time: TableStats::clean_text(cell(7)),
        ..Default::default()
    };
    let mut node = TreeNode::new(str_cell(row, 1), kind)
        .with_column_count(num(3).unwrap_or(0))
        .with_stats(Some(stats));
    node.comment = TableStats::clean_text(cell(5));
    node
}

#[async_trait]
impl DbDriver for SqlServerDriver {
fn kind(&self) -> &'static str {
"sql_server"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
let shared = connect(p).await?;
let mut client = shared.lock().await;
query_all(&mut client, "SELECT 1").await?;
Ok(())
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let shared = connect(p).await?;
let mut client = shared.lock().await;

// 当前库的 schema → 表/视图
let objects = query_all(
&mut client,
&format!("{TABLE_SELECT} ORDER BY s.name, o.name"),
)
.await?;
let mut schemas: Vec<TreeNode> = Vec::new();
for row in &objects {
let schema = str_cell(row, 0);
let node = table_node(row);
match schemas.iter_mut().find(|n| n.name == schema) {
Some(parent) => parent.add_child(node),
None => schemas.push(
TreeNode::new(schema, "schema").with_children(vec![node]),
),
}
}

// 全部数据库；当前连接的库挂上 schema 子树，其余只列库名
let current = query_all(&mut client, "SELECT DB_NAME() AS db").await?;
let current_db = current.first().map(|r| str_cell(r, 0)).unwrap_or_default();
let dbs = query_all(
&mut client,
"SELECT name FROM sys.databases WHERE state = 0 ORDER BY name",
)
.await?;
let mut tree = Vec::new();
for row in &dbs {
let name = str_cell(row, 0);
if name == current_db {
tree.push(TreeNode::new(name, "database").with_children(schemas.clone()));
} else {
tree.push(TreeNode::new(name, "database"));
}
}
if tree.is_empty() {
tree.push(TreeNode::new(current_db, "database").with_children(schemas));
}
Ok(tree)
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let shared = connect(p).await?;
let mut client = shared.lock().await;
let current = query_all(&mut client, "SELECT DB_NAME() AS db").await?;
let current_db = current.first().map(|r| str_cell(r, 0)).unwrap_or_default();
let schema_rows = query_all(&mut client,
"SELECT name FROM sys.schemas WHERE name NOT IN ('sys','INFORMATION_SCHEMA','guest','db_owner','db_accessadmin','db_securityadmin','db_ddladmin','db_backupoperator','db_datareader','db_datawriter','db_denydatareader','db_denydatawriter') ORDER BY name").await?;
let schemas: Vec<TreeNode> = schema_rows.iter()
.map(|r| TreeNode::new(str_cell(r, 0), "schema").lazy()).collect();
let dbs = query_all(&mut client,
"SELECT name FROM sys.databases WHERE state = 0 ORDER BY name").await?;
let mut out: Vec<TreeNode> = dbs.iter().map(|r| {
let name = str_cell(r, 0);
if name == current_db {
TreeNode::new(name, "database").with_children(schemas.clone())
} else { TreeNode::new(name, "database").lazy() }
}).collect();
if out.is_empty() {
out.push(TreeNode::new(current_db, "database").with_children(schemas));
}
Ok(out)
}
async fn list_tables(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("dbo");
validate_ident(schema)?;
let shared = connect(p).await?;
let mut client = shared.lock().await;
let rows = query_all(&mut client, &format!(
"{TABLE_SELECT} AND s.name = '{}' ORDER BY o.name",
schema.replace('\'', "''"))).await?;
Ok(rows.iter().map(table_node).collect())
}
async fn list_columns(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("dbo");
validate_ident(schema)?; validate_ident(table)?;
let shared = connect(p).await?;
let mut client = shared.lock().await;
let rows = query_all(&mut client, &format!(
"SELECT c.name FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id \
JOIN sys.schemas s ON s.schema_id = o.schema_id \
WHERE s.name = '{}' AND o.name = '{}' ORDER BY c.column_id",
schema.replace('\'', "''"), table.replace('\'', "''"))).await?;
Ok(rows.iter().map(|r| TreeNode::new(str_cell(r, 0), "column")).collect())
}

async fn table_page(
&self,
p: &ConnectionParams,
schema: Option<&str>,
table: &str,
page: u32,
page_size: u32,
) -> Result<TablePage> {
let shared = connect(p).await?;
let mut client = shared.lock().await;
let qualified = qualified_name(schema, table, IdentQuote::Bracket);
let (page, page_size) = normalize_page(page, page_size);
let offset = page_offset(page, page_size);

let count_rows = query_all(
&mut client,
&format!("SELECT COUNT_BIG(*) AS total FROM {qualified}"),
)
.await?;
let total = count_rows
.first()
.and_then(|r| r.try_get::<i64, _>(0).ok().flatten())
.unwrap_or(0);

let rows = query_all(
&mut client,
&format!(
"SELECT * FROM {qualified} ORDER BY (SELECT NULL) \
OFFSET {offset} ROWS FETCH NEXT {page_size} ROWS ONLY"
),
)
.await?;
let result = rows_to_result(rows);
Ok(TablePage::new(result.columns, result.rows, total))
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("没有可执行的 SQL".to_string()));
}
let shared = connect(p).await?;
let mut client = shared.lock().await;
let mut results = Vec::with_capacity(statements.len());
// R02：批次中途报错且事务未提交时同连接先 ROLLBACK，共享 client
// 不得带着未提交事务被下一次执行复用
let mut tx_open = false;
let mut failure = None;
for stmt in &statements {
let step = if is_read_query(stmt) {
query_all(&mut client, stmt).await.map(rows_to_result)
} else {
client
.execute(stmt.as_str(), &[])
.await
.map(|done| QueryResult::affected(done.total()))
.map_err(|e| DbError::Query(e.to_string()))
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
let _ = client.execute("ROLLBACK", &[]).await;
}
return Err(e);
}
Ok(results)
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
let mut client = connect_fresh(p).await?;
let spid_rows = query_all(&mut client, "SELECT @@SPID AS spid, DB_NAME() AS db").await?;
let (server_id, database) = match spid_rows.first() {
Some(row) => (
row.try_get::<i16, _>(0).ok().flatten().map(|v| v.to_string()),
Some(str_cell(row, 1)).filter(|s| !s.is_empty()),
),
None => (None, p.database.clone()),
};
Ok(Box::new(SqlServerSession {
client,
params: p.clone(),
server_id,
database,
in_transaction: false,
connected: true,
}))
}

async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
let spid: i32 = server_id.trim().parse().map_err(|_| {
DbError::Query(format!("会话标识不合法: {server_id:?}"))
})?;
let mut client = connect_fresh(p).await?;
client
.execute(format!("KILL {spid}").as_str(), &[])
.await
.map_err(|e| DbError::Query(e.to_string()))?;
Ok(true)
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
use futures_util::TryStreamExt;
lm_db::ensure_readonly_sql(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("没有可执行的 SQL".to_string()));
}
// 独立连接流式取行，取满即断开释放服务端游标，不污染缓存连接
let mut client = connect_fresh(p).await?;
let mut results = Vec::with_capacity(statements.len());
for stmt in &statements {
if is_read_query(stmt) {
let mut stream = client
.simple_query(stmt.as_str())
.await
.map_err(|e| DbError::Query(e.to_string()))?
.into_row_stream();
let mut rows: Vec<Row> = Vec::new();
let mut truncated = false;
while let Some(row) = stream.try_next().await.map_err(|e| DbError::Query(e.to_string()))? {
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
let mut result = rows_to_result(rows);
result.truncated = truncated;
if truncated {
result.row_limit = Some(limit);
}
results.push(result);
} else {
let affected = client
.execute(stmt.as_str(), &[])
.await
.map_err(|e| DbError::Query(e.to_string()))?
.total();
results.push(QueryResult::affected(affected));
}
}
Ok(results)
}
}

/// 固定会话：钉住一条 TDS 连接，事务/当前库跨调用保持。
struct SqlServerSession {
client: SqlClient,
params: ConnectionParams,
server_id: Option<String>,
database: Option<String>,
in_transaction: bool,
connected: bool,
}

#[async_trait]
impl lm_db::DbSession for SqlServerSession {
fn server_id(&self) -> Option<String> {
self.server_id.clone()
}
fn kind(&self) -> &'static str {
"sql_server"
}
fn state(&self) -> lm_db::SessionState {
lm_db::SessionState {
kind: "sql_server".to_string(),
server_id: self.server_id.clone(),
database: self.database.clone(),
schema: None,
in_transaction: self.in_transaction,
connected: self.connected,
last_tx_outcome: None,
}
}
async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
lm_db::ensure_readonly_sql(&self.params, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("没有可执行的 SQL".to_string()));
}
let mut results = Vec::with_capacity(statements.len());
for stmt in &statements {
if is_read_query(stmt) {
let rows = query_all(&mut self.client, stmt).await?;
results.push(rows_to_result(rows));
} else {
let affected = self
.client
.execute(stmt.as_str(), &[])
.await
.map_err(|e| DbError::Query(e.to_string()))?
.total();
results.push(QueryResult::affected(affected));
}
}
// @@TRANCOUNT / DB_NAME 回读校正状态
if let Ok(rows) = query_all(&mut self.client, "SELECT @@TRANCOUNT AS tc, DB_NAME() AS db").await {
if let Some(row) = rows.first() {
self.in_transaction = row.try_get::<i32, _>(0).ok().flatten().unwrap_or(0) > 0;
let db = str_cell(row, 1);
if !db.is_empty() {
self.database = Some(db);
}
}
}
Ok(results)
}
async fn ping(&mut self) -> Result<()> {
query_all(&mut self.client, "SELECT 1").await?;
self.connected = true;
Ok(())
}
async fn close(&mut self) -> Result<()> {
if self.in_transaction {
let _ = self.client.execute("ROLLBACK", &[]).await;
self.in_transaction = false;
}
self.connected = false;
Ok(())
}
}

#[cfg(test)]
mod tests {
use super::*;

fn params() -> ConnectionParams {
ConnectionParams {
asset_id: None,
host: Some("db.example.com".to_string()),
port: Some(14330),
username: Some("sa".to_string()),
password: Some("secret".to_string()),
database: Some("app".to_string()),
extra: json!({}),
..Default::default()
}
}

#[test]
fn kind_is_sql_server() {
assert_eq!(SqlServerDriver.kind(), "sql_server");
}

#[test]
fn build_config_uses_params() {
let config = build_config(&params()).unwrap();
assert_eq!(config.get_addr(), "db.example.com:14330");
}

#[test]
fn build_config_defaults_port() {
let mut p = params();
p.port = None;
assert_eq!(build_config(&p).unwrap().get_addr(), "db.example.com:1433");
}

#[test]
fn build_config_requires_host() {
let p = ConnectionParams::default();
assert!(matches!(build_config(&p), Err(DbError::Connection(_))));
}

#[test]
fn ado_string_masks_password_by_default() {
let s = ado_connection_string(&params(), false);
assert!(s.contains("Server=tcp:db.example.com,14330"), "{s}");
assert!(s.contains("Database=app"), "{s}");
assert!(s.contains("User Id=sa"), "{s}");
assert!(!s.contains("secret"), "{s}");
let s = ado_connection_string(&params(), true);
assert!(s.contains("Password=secret"), "{s}");
}

#[tokio::test]
async fn unreachable_server_returns_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
username: Some("sa".to_string()),
password: Some("x".to_string()),
extra: json!({"timeout_ms": 500}),
..Default::default()
};
let err = SqlServerDriver.test_connection(&p).await.unwrap_err();
assert!(matches!(err, DbError::Connection(_)), "{err}");
}

#[test]
fn timeout_and_extra_bool_edges() {
assert_eq!(timeout_of(&params()), Duration::from_millis(10_000));
let mut p = params();
p.extra = json!({ "timeout_ms": 2500 });
assert_eq!(timeout_of(&p), Duration::from_millis(2500));
p.extra = json!({ "connect_timeout_ms": 3000 });
assert_eq!(timeout_of(&p), Duration::from_millis(3000));
// timeout_ms 优先于 connect_timeout_ms；0 与非数字回退默认
p.extra = json!({ "timeout_ms": 100, "connect_timeout_ms": 3000 });
assert_eq!(timeout_of(&p), Duration::from_millis(100));
p.extra = json!({ "timeout_ms": 0 });
assert_eq!(timeout_of(&p), Duration::from_millis(10_000));
p.extra = json!({ "timeout_ms": "fast" });
assert_eq!(timeout_of(&p), Duration::from_millis(10_000));

assert_eq!(extra_bool(&p, "trust_cert"), None);
p.extra = json!({ "trust_cert": false });
assert_eq!(extra_bool(&p, "trust_cert"), Some(false));
p.extra = json!({ "trust_cert": "no" });
assert_eq!(extra_bool(&p, "trust_cert"), None);
}

#[test]
fn build_config_encrypt_and_trust_variants() {
for encrypt in ["off", "false", "OFF", "on", "true", "On", "required", "bogus"] {
let mut p = params();
p.extra = json!({ "encrypt": encrypt });
assert_eq!(build_config(&p).unwrap().get_addr(), "db.example.com:14330", "{encrypt}");
}
for trust in [true, false] {
let mut p = params();
p.extra = json!({ "trust_cert": trust });
assert!(build_config(&p).is_ok());
}
// 无用户名（集成认证占位）/ 空库名 / 空白主机
let mut p = params();
p.username = None;
p.password = None;
p.database = Some("  ".into());
assert!(build_config(&p).is_ok());
p.host = Some("   ".into());
assert!(matches!(build_config(&p), Err(DbError::Connection(_))));
p.host = Some(" db.example.com ".into());
assert_eq!(build_config(&p).unwrap().get_addr(), "db.example.com:14330");
}

#[test]
fn ado_string_variants() {
// 无参数：localhost 默认端口、信任证书、无库/用户/密码段
let s = ado_connection_string(&ConnectionParams::default(), false);
assert_eq!(s, "Server=tcp:localhost,1433;TrustServerCertificate=true");
// trust_cert=false 透传；空 user/db 不出段
let mut p = params();
p.username = Some(String::new());
p.database = Some(String::new());
p.extra = json!({ "trust_cert": false });
let s = ado_connection_string(&p, true);
assert!(s.contains("TrustServerCertificate=false"), "{s}");
assert!(!s.contains("User Id"), "{s}");
assert!(!s.contains("Database="), "{s}");
assert!(!s.contains("Password="), "{s}");
// 有用户无密码：include 时密码段为空，打码时为 ******
let mut p = params();
p.password = None;
assert!(ado_connection_string(&p, true).contains("Password=;"));
assert!(ado_connection_string(&p, false).contains("Password=******;"));
}

#[test]
fn column_data_to_json_all_non_temporal() {
use std::borrow::Cow;
assert_eq!(column_data_to_json(&ColumnData::U8(Some(7))), Some(json!(7)));
assert_eq!(column_data_to_json(&ColumnData::U8(None)), Some(Value::Null));
assert_eq!(column_data_to_json(&ColumnData::I16(Some(-7))), Some(json!(-7)));
assert_eq!(column_data_to_json(&ColumnData::I32(Some(-70000))), Some(json!(-70000)));
assert_eq!(column_data_to_json(&ColumnData::I64(Some(-9000000000))), Some(json!(-9000000000i64)));
assert_eq!(column_data_to_json(&ColumnData::F32(Some(1.5))), Some(json!(1.5)));
assert_eq!(column_data_to_json(&ColumnData::F64(Some(-2.25))), Some(json!(-2.25)));
assert_eq!(column_data_to_json(&ColumnData::Bit(Some(true))), Some(json!(true)));
assert_eq!(column_data_to_json(&ColumnData::Bit(None)), Some(Value::Null));
assert_eq!(
column_data_to_json(&ColumnData::String(Some(Cow::Borrowed("hello")))),
Some(json!("hello"))
);
assert_eq!(column_data_to_json(&ColumnData::String(None)), Some(Value::Null));
let guid = tiberius::Uuid::parse_str("123e4567-e89b-12d3-a456-426614174000").unwrap();
assert_eq!(
column_data_to_json(&ColumnData::Guid(Some(guid))),
Some(json!("123e4567-e89b-12d3-a456-426614174000"))
);
assert_eq!(
column_data_to_json(&ColumnData::Binary(Some(Cow::Borrowed(&[0x00u8, 0xff, 0x10][..])))),
Some(json!("00ff10"))
);
assert_eq!(column_data_to_json(&ColumnData::Binary(None)), Some(Value::Null));
// decimal 保留文本精度
assert_eq!(
column_data_to_json(&ColumnData::Numeric(Some(
tiberius::numeric::Numeric::new_with_scale(12345, 2)
))),
Some(json!("123.45"))
);
assert_eq!(
column_data_to_json(&ColumnData::Xml(Some(Cow::Owned(
tiberius::xml::XmlData::new("<a>1</a>")
)))),
Some(json!("<a>1</a>"))
);
// 时间类交回 Row 解码
assert_eq!(column_data_to_json(&ColumnData::DateTime(None)), None);
assert_eq!(column_data_to_json(&ColumnData::SmallDateTime(None)), None);
assert_eq!(column_data_to_json(&ColumnData::DateTime2(None)), None);
assert_eq!(column_data_to_json(&ColumnData::Date(None)), None);
assert_eq!(column_data_to_json(&ColumnData::Time(None)), None);
assert_eq!(column_data_to_json(&ColumnData::DateTimeOffset(None)), None);
}

#[test]
fn cache_evict_clear_unknown_params() {
let p = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
assert!(!evict_cached_connection(&p));
clear_connection_cache();
assert!(!evict_cached_connection(&p));
}

#[tokio::test]
async fn empty_sql_rejected_and_unreachable_paths_are_connection_errors() {
let p = ConnectionParams {
host: Some("127.0.0.1".into()),
port: Some(1),
username: Some("sa".into()),
extra: json!({ "timeout_ms": 300 }),
..Default::default()
};
assert!(matches!(SqlServerDriver.execute(&p, " ; ").await, Err(DbError::Query(_))));
assert!(matches!(SqlServerDriver.metadata_tree(&p).await, Err(DbError::Connection(_))));
assert!(matches!(
SqlServerDriver.table_page(&p, Some("dbo"), "users", 1, 10).await,
Err(DbError::Connection(_))
));
assert!(matches!(
SqlServerDriver.execute(&p, "SELECT 1").await,
Err(DbError::Connection(_))
));
// 缺主机在连接前就报连接错误
assert!(matches!(
SqlServerDriver.test_connection(&ConnectionParams::default()).await,
Err(DbError::Connection(_))
));
}
}
