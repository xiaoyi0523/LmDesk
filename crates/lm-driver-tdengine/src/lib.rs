//! TDengine 驱动（taosAdapter REST 接口，默认 6041）
//!
//! 直接用 reqwest 调 `POST /rest/sql[/{db}]`（Basic auth，请求体为
//! SQL 文本），不绑 TDengine C 客户端库：
//! - `test_connection`：`SELECT server_version()`；
//!   `metadata_tree`：`SHOW DATABASES` → 每库 `SHOW TABLES` +
//!   `SHOW STABLES` → 每表 `DESCRIBE`（隐藏 information_schema /
//!   performance_schema）；`table_page` / `execute` 透传 SQL。
//! - 响应同时兼容 3.x（`{code, column_meta, data, rows}`，`code != 0`
//!   为错误）与 2.x（`{status: "succ"/"error", head, data, rows}`）。
//!   `INSERT` 返回的 `affected_rows` 列转成统一模型的 `affected`。
//! - 默认账号 `root` / `taosdata`（TDengine 出厂默认，填了用户名但
//!   没填密码时密码为空）。`extra.scheme=https` 开 TLS，
//!   `extra.ssl_verify=false` 跳过自签名校验。
//! - reqwest 关掉默认特性（无 system-proxy）且 builder 显式
//!   `no_proxy()`，不读 egress 代理环境变量，本地/内网地址直连。

use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
    normalize_page, page_offset, split_sql_statements, ConnectionParams, DbDriver, DbError,
    QueryResult, Result, TablePage, TableStats, TreeNode,
};
use serde_json::Value as Json;

/// TDengine 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct TdengineDriver;

const DEFAULT_PORT: u16 = 6041;
const DEFAULT_USER: &str = "root";
const DEFAULT_PASSWORD: &str = "taosdata";
/// 元数据树中隐藏的系统库。
const SYSTEM_DATABASES: [&str; 2] = ["information_schema", "performance_schema"];

fn scheme(p: &ConnectionParams) -> &'static str {
    if p.config().get("sslEnabled").and_then(Json::as_bool) == Some(true) {
        return "https";
    }
    if let Some(s) = p.extra_str("scheme") {
        if s.eq_ignore_ascii_case("https") {
            return "https";
        }
        if s.eq_ignore_ascii_case("http") {
            return "http";
        }
    }
    match p.host.as_deref().map(str::trim) {
        Some(h) if h.to_ascii_lowercase().starts_with("https://") => "https",
        _ => "http",
    }
}

fn host_part(raw: &str) -> String {
    let h = raw.trim();
    let h = h
        .strip_prefix("http://")
        .or_else(|| h.strip_prefix("https://"))
        .or_else(|| h.strip_prefix("HTTP://"))
        .or_else(|| h.strip_prefix("HTTPS://"))
        .unwrap_or(h)
        .trim_end_matches('/');
    if h.contains(':') && !h.starts_with('[') {
        format!("[{h}]")
    } else {
        h.to_string()
    }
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

/// 基础地址：`{scheme}://{host}:{port}`。
pub fn base_url(p: &ConnectionParams) -> Result<String> {
    Ok(format!(
        "{}://{}:{}",
        scheme(p),
        host_part(p.require_host()?),
        p.port_or(DEFAULT_PORT)
    ))
}

/// REST SQL 地址：带库名时为 `/rest/sql/{db}`（该库成为默认库），
/// 否则 `/rest/sql`。
pub fn rest_sql_url(p: &ConnectionParams, database: Option<&str>) -> Result<String> {
    let base = base_url(p)?;
    // 参数表：taosAdapter REST 无通用设置参数，仅 database 可下发
    // （覆盖默认库）；其余参数明确报错，不静默忽略。
    let params = p.validated_params("TDengine", &["database"])?;
    let param_db = params
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("database"))
        .map(|(_, value)| value.trim().to_string())
        .filter(|v| !v.is_empty());
    if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
    let database = param_db.as_deref().or(database);
    match database.map(str::trim).filter(|s| !s.is_empty()) {
        Some(db) => Ok(format!("{base}/rest/sql/{}", percent_encode(db))),
        None => Ok(format!("{base}/rest/sql")),
    }
}

/// 账号：未填用户名用出厂默认 root/taosdata；
/// 填了用户名未填密码则密码为空。
fn credentials(p: &ConnectionParams) -> (&str, &str) {
    match p
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(user) => (user, p.password.as_deref().unwrap_or("")),
        None => (DEFAULT_USER, p.password.as_deref().unwrap_or(DEFAULT_PASSWORD)),
    }
}

/// HTTP 客户端缓存：reqwest::Client 内含连接池，按 ssl_verify 分两档
/// 全局复用（keep-alive 连接跨操作保留，免每次 TCP/TLS 握手）。
/// 客户端不绑定主机/认证，故无需按连接区分。
static CLIENT_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, reqwest::Client>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 失效缓存的 HTTP 客户端（接口与其它驱动统一；HTTP 无长连接状态，
/// 连接删改无需调用，保留给命令层统一清理）。
pub fn evict_cached_connection(_p: &ConnectionParams) -> bool {
    // 证书文件同路径内容变更时靠此失效（连接删改时命令层调用）
    if let Ok(mut guard) = CLIENT_CACHE.lock() {
        let had = !guard.is_empty();
        guard.clear();
        return had;
    }
    false
}

/// 清空缓存的 HTTP 客户端（切换连接库时调用）。
pub fn clear_connection_cache() {
    if let Ok(mut guard) = CLIENT_CACHE.lock() {
        guard.clear();
    }
}

fn client(p: &ConnectionParams) -> Result<reqwest::Client> {
    p.ensure_transport_resolved("TDengine")?;
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("TDengine")?;
    let skip_verify = (ssl.enabled && ssl.verify == lm_db::SslVerify::RequiredNoVerify)
        || p.extra.get("ssl_verify").and_then(Json::as_bool) == Some(false)
        || p.extra_str("ssl_verify") == Some("false");
    if ssl.enabled && ssl.verify == lm_db::SslVerify::VerifyFull && p.transport_resolved()
        && p.config().get("tlsServerName").and_then(Json::as_str).map(str::trim).filter(|s| !s.is_empty()).is_none()
    {
        return Err(DbError::Unsupported(
            "TDengine TLS 校验（证书主机名）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1；请改用不校验、填 TLS server name，或直连".into(),
        ));
    }
    if ssl.enabled && ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "TDengine 驱动（reqwest/rustls）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    if ssl.enabled && ssl.cert.is_some() != ssl.key.is_some() {
        return Err(DbError::Connection(
            "TDengine Client Cert 与 Client Key 必须成对填写".into(),
        ));
    }
    let connect_timeout = p.connect_timeout(5);
    // 缓存键含 SSL 配置与连接超时，改配置即换客户端（证书内容同路径
    // 变更需清缓存：连接删改时命令层调 evict_cached_connection）
    let cache_key = format!(
        "{}|{:?}|{}|{}|{}|{}",
        skip_verify,
        ssl.verify,
        ssl.ca.as_deref().unwrap_or_default(),
        ssl.cert.as_deref().unwrap_or_default(),
        ssl.key.as_deref().unwrap_or_default(),
        connect_timeout.as_millis()
    );
    if let Ok(guard) = CLIENT_CACHE.lock() {
        if let Some(cached) = guard.get(&cache_key) {
            return Ok(cached.clone());
        }
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(connect_timeout)
        .timeout(Duration::from_secs(60).max(connect_timeout))
        .pool_idle_timeout(Duration::from_secs(90));
    if skip_verify {
        builder = builder.danger_accept_invalid_certs(true);
    } else if ssl.enabled {
        if let Some(ca) = &ssl.ca {
            let pem = std::fs::read(ca).map_err(|e| {
                DbError::Connection(format!("TDengine 读取 CA 证书失败 {ca}: {e}"))
            })?;
            let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("TDengine CA 证书解析失败 {ca}: {e}"))
            })?;
            builder = builder.add_root_certificate(cert);
        }
        if let (Some(cert_path), Some(key_path)) = (&ssl.cert, &ssl.key) {
            let mut pem = std::fs::read(cert_path).map_err(|e| {
                DbError::Connection(format!("TDengine 读取 Client Cert 失败 {cert_path}: {e}"))
            })?;
            pem.extend_from_slice(&std::fs::read(key_path).map_err(|e| {
                DbError::Connection(format!("TDengine 读取 Client Key 失败 {key_path}: {e}"))
            })?);
            let identity = reqwest::Identity::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("TDengine Client Cert/Key 解析失败: {e}"))
            })?;
            builder = builder.identity(identity);
        }
    }
    let built = builder
        .build()
        .map_err(|e| DbError::Connection(format!("构建 HTTP 客户端失败: {e}")))?;
    if let Ok(mut guard) = CLIENT_CACHE.lock() {
        guard.insert(cache_key, built.clone());
    }
    Ok(built)
}

fn transport_err(e: reqwest::Error) -> DbError {
    DbError::Connection(format!("网络请求失败（检查主机/端口/网络）: {e}"))
}

/// TDengine 标识符引用：反引号包裹，内部反引号双写。
fn quote_ident(ident: &str) -> String {
    format!("`{}`", ident.replace('`', "``"))
}

fn qualified(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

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

// ---------------------------------------------------------------------------
// SQL 构建（纯函数，便于单测）
// ---------------------------------------------------------------------------

const TEST_SQL: &str = "SELECT server_version()";
const SHOW_DATABASES_SQL: &str = "SHOW DATABASES";
const SHOW_TABLES_SQL: &str = "SHOW TABLES";
const SHOW_STABLES_SQL: &str = "SHOW STABLES";

fn describe_sql(schema: &str, table: &str) -> String {
    format!("DESCRIBE {}", qualified(schema, table))
}

fn count_sql(schema: &str, table: &str) -> String {
    format!("SELECT COUNT(*) FROM {}", qualified(schema, table))
}

fn page_sql(schema: &str, table: &str, page: u32, page_size: u32) -> String {
    let (page, page_size) = normalize_page(page, page_size);
    format!(
        "SELECT * FROM {} LIMIT {} OFFSET {}",
        qualified(schema, table),
        page_size,
        page_offset(page, page_size)
    )
}

// ---------------------------------------------------------------------------
// 响应解析（纯函数，便于单测）
// ---------------------------------------------------------------------------

/// 解析 REST 响应（3.x 与 2.x 两种形状）。
///
/// - 3.x 成功：`{"code":0,"column_meta":[[name,type,len],...],"data":[[...]],"rows":n}`
/// - 3.x 失败：`{"code":<非0>,"desc":"..."}`（HTTP 也可能非 200）
/// - 2.x 成功：`{"status":"succ","head":[name,...],"data":[[...]],"rows":n}`
/// - 2.x 失败：`{"status":"error","code":...,"desc":"..."}`
///
/// `INSERT` 的单列 `affected_rows` 结果转成 `QueryResult::affected`。
fn parse_response(body: &str) -> Result<QueryResult> {
    let v: Json = serde_json::from_str(body)
        .map_err(|e| DbError::Query(format!("解析 TDengine JSON 响应失败: {e}")))?;

    let desc = v
        .get("desc")
        .and_then(Json::as_str)
        .unwrap_or("未知错误")
        .to_string();
    // 2.x 错误形状
    if v.get("status").and_then(Json::as_str) == Some("error") {
        return Err(classify_td_error(&desc));
    }
    // 3.x 错误形状（code 存在且非 0）
    if let Some(code) = v.get("code").and_then(Json::as_i64) {
        if code != 0 {
            return Err(classify_td_error(&format!("[{code}] {desc}")));
        }
    }

    let columns: Vec<String> = if let Some(meta) = v.get("column_meta").and_then(Json::as_array) {
        // 3.x: [[name, type, length], ...]
        meta.iter()
            .filter_map(|col| {
                col.as_array()
                    .and_then(|c| c.first())
                    .and_then(Json::as_str)
                    .map(str::to_string)
            })
            .collect()
    } else if let Some(head) = v.get("head").and_then(Json::as_array) {
        // 2.x: [name, ...]
        head.iter()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect()
    } else {
        Vec::new()
    };
    let rows: Vec<Vec<Json>> = v
        .get("data")
        .and_then(Json::as_array)
        .map(|data| {
            data.iter()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();

    if columns.len() == 1 && columns[0] == "affected_rows" {
        let affected = rows
            .first()
            .and_then(|r| r.first())
            .and_then(Json::as_u64)
            .unwrap_or(0);
        return Ok(QueryResult::affected(affected));
    }
    Ok(QueryResult::new(columns, rows))
}

/// TDengine 错误分类：认证类描述归连接错误，其余归查询错误。
fn classify_td_error(desc: &str) -> DbError {
    let lower = desc.to_ascii_lowercase();
    if lower.contains("auth")
        || lower.contains("password")
        || lower.contains("permission")
        || lower.contains("invalid user")
    {
        DbError::Connection(desc.to_string())
    } else {
        DbError::Query(desc.to_string())
    }
}

/// 从 QueryResult 抽第一列字符串（SHOW DATABASES/TABLES、DESCRIBE 用）。
fn first_column(result: &QueryResult) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Json::as_str).map(str::to_string))
        .collect()
}

/// 库 → 表 → 列组树（输入已按库组织好，kind 区分超级表/普通表）。
fn build_tree(databases: Vec<(String, Vec<(String, String, Vec<String>)>)>) -> Vec<TreeNode> {
    databases
        .into_iter()
        .map(|(db, tables)| {
            TreeNode::new(db, "database").with_children(
                tables
                    .into_iter()
                    .map(|(table, kind, cols)| {
                        let engine = if kind == "stable" { "超级表" } else { "普通表" };
                        let stats = TableStats {
                            engine: Some(engine.to_string()),
                            ..Default::default()
                        };
                        TreeNode::new(table, kind)
                            .with_column_count(cols.len() as u64)
                            .with_stats(Some(stats))
                            .with_children(
                                cols.into_iter()
                                    .map(|c| TreeNode::new(c, "column"))
                                    .collect(),
                            )
                    })
                    .collect(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 请求执行
// ---------------------------------------------------------------------------

/// 在指定默认库上下文（None 则无）执行一条 SQL。
async fn run_sql(
    client: &reqwest::Client,
    p: &ConnectionParams,
    database: Option<&str>,
    sql: &str,
) -> Result<QueryResult> {
    let (user, password) = credentials(p);
    let resp = client
        .post(rest_sql_url(p, database)?)
        .basic_auth(user, Some(password))
        .body(sql.to_string())
        .send()
        .await
        .map_err(transport_err)?;
    let status = resp.status();
    let body = resp.text().await.map_err(transport_err)?;
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        // 认证失败时响应体未必是 TDengine JSON，直接归连接错误
        let detail: String = body.trim().chars().take(300).collect();
        return Err(DbError::Connection(format!("HTTP {status}: {detail}")));
    }
    // 其余状态（含 400）响应体仍是 TDengine JSON，交给 parse_response
    // 按 code/desc 分类；解析不了再报 HTTP 状态。
    match parse_response(&body) {
        Ok(result) if status.is_success() => Ok(result),
        Ok(_) => Err(DbError::Query(format!(
            "HTTP {status}: {}",
            body.trim().chars().take(300).collect::<String>()
        ))),
        Err(e) => Err(e),
    }
}

/// 默认库：`database` 字段（填了才有）。
fn default_database(p: &ConnectionParams) -> Option<&str> {
    p.database
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[async_trait]
impl DbDriver for TdengineDriver {
    fn kind(&self) -> &'static str {
        "tdengine"
    }

    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        let client = client(p)?;
        run_sql(&client, p, default_database(p), TEST_SQL)
            .await
            .map(|_| ())
    }

    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let client = client(p)?;
        let databases = run_sql(&client, p, None, SHOW_DATABASES_SQL).await?;
        let mut tree_input: Vec<(String, Vec<(String, String, Vec<String>)>)> = Vec::new();
        for db in first_column(&databases) {
            if SYSTEM_DATABASES.contains(&db.as_str()) {
                continue;
            }
            // 普通表/子表 + 超级表，合并去重（保持 SHOW 顺序，标注 kind）
            let mut table_names: Vec<(String, String)> = Vec::new();
            for (show, kind) in [(SHOW_TABLES_SQL, "table"), (SHOW_STABLES_SQL, "stable")] {
                let result = run_sql(&client, p, Some(&db), show).await?;
                for name in first_column(&result) {
                    if !table_names.iter().any(|(n, _)| n == &name) {
                        table_names.push((name, kind.to_string()));
                    }
                }
            }
            let mut tables: Vec<(String, String, Vec<String>)> = Vec::new();
            for (table, kind) in table_names {
                let desc = run_sql(&client, p, None, &describe_sql(&db, &table)).await?;
                tables.push((table, kind, first_column(&desc)));
            }
            tree_input.push((db, tables));
        }
        // 库名排序与其它驱动一致（表序保留 SHOW 顺序）
        tree_input.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(build_tree(tree_input))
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
            .filter(|s| !s.is_empty())
            .or_else(|| default_database(p))
            .ok_or_else(|| DbError::Query("未指定数据库（schema）".to_string()))?;
        validate_ident(schema)?;
        let client = client(p)?;
        let count = run_sql(&client, p, None, &count_sql(schema, table)).await?;
        let total = count
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(Json::as_i64)
            .unwrap_or(0);
        let result = run_sql(&client, p, None, &page_sql(schema, table, page, page_size)).await?;
        Ok(TablePage::new(result.columns, result.rows, total))
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let client = client(p)?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            results.push(run_sql(&client, p, default_database(p), stmt).await?);
        }
        Ok(results)
    }

    async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let client = client(p)?;
        let result = run_sql(
            &client,
            p,
            None,
            "SELECT name FROM information_schema.ins_databases ORDER BY name",
        )
        .await?;
        Ok(first_column(&result)
            .into_iter()
            .filter(|db| !SYSTEM_DATABASES.contains(&db.as_str()))
            .map(|db| TreeNode::new(db, "database").lazy())
            .collect())
    }

    async fn list_tables(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        _schema: Option<&str>,
    ) -> Result<Vec<TreeNode>> {
        let db = database
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| default_database(p))
            .ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
        validate_ident(db)?;
        let client = client(p)?;
        let lit = db.replace('\'', "''");
        // 超级表与子表/普通表分开列：stable_name 非空为子表。
        // 注释/创建时间列个别版本缺失时回退基础查询，注释如实留空不拖垮列表。
        let tables_full = format!(
            "SELECT table_name, stable_name, table_comment, create_time \
             FROM information_schema.ins_tables WHERE db_name = '{lit}' ORDER BY table_name");
        let tables_basic = format!(
            "SELECT table_name, stable_name FROM information_schema.ins_tables \
             WHERE db_name = '{lit}' ORDER BY table_name");
        let result = match run_sql(&client, p, None, &tables_full).await {
            Ok(r) => r,
            Err(_) => run_sql(&client, p, None, &tables_basic).await?,
        };
        let stables_full = format!(
            "SELECT stable_name, table_comment, create_time \
             FROM information_schema.ins_stables WHERE db_name = '{lit}' ORDER BY stable_name");
        let stables_basic = format!(
            "SELECT stable_name FROM information_schema.ins_stables \
             WHERE db_name = '{lit}' ORDER BY stable_name");
        let stables = match run_sql(&client, p, None, &stables_full).await {
            Ok(r) => r,
            Err(_) => run_sql(&client, p, None, &stables_basic).await?,
        };
        // 字段数：ins_columns 按表聚合（含超级表时一并带上）
        let col_counts: std::collections::HashMap<String, u64> = run_sql(
            &client, p, None,
            &format!("SELECT table_name, COUNT(*) FROM information_schema.ins_columns \
                      WHERE db_name = '{lit}' GROUP BY table_name"),
        ).await.map(|r| r.rows.iter().filter_map(|row| {
            let name = row.first()?.as_str()?.to_string();
            let n = row.get(1).and_then(|v| v.as_u64()
                .or_else(|| v.as_str().and_then(|t| t.parse().ok())))?;
            Some((name, n))
        }).collect()).unwrap_or_default();
        let text = |row: &Vec<Json>, i: usize| row.get(i).and_then(Json::as_str)
            .map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let mut nodes: Vec<TreeNode> = Vec::new();
        for row in &stables.rows {
            let Some(name) = text(row, 0) else { continue };
            let stats = TableStats {
                engine: Some("超级表".to_string()),
                create_time: text(row, 2),
                ..Default::default()
            };
            let mut node = TreeNode::new(name.clone(), "stable").lazy()
                .with_stats(Some(stats));
            if let Some(n) = col_counts.get(&name) { node.column_count = Some(*n); }
            node.comment = text(row, 1);
            nodes.push(node);
        }
        for row in &result.rows {
            let Some(name) = text(row, 0) else { continue };
            let stable = text(row, 1).unwrap_or_default();
            let engine = if stable.is_empty() {
                "普通表".to_string()
            } else {
                format!("子表（超级表 {stable}）")
            };
            let stats = TableStats {
                engine: Some(engine),
                create_time: text(row, 3),
                ..Default::default()
            };
            let mut node = TreeNode::new(name.clone(), "table").lazy()
                .with_stats(Some(stats));
            if let Some(n) = col_counts.get(&name) { node.column_count = Some(*n); }
            node.comment = text(row, 2);
            nodes.push(node);
        }
        Ok(nodes)
    }

    async fn list_columns(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        _schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<TreeNode>> {
        let db = database
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| default_database(p))
            .ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
        validate_ident(db)?;
        validate_ident(table)?;
        let client = client(p)?;
        let result = run_sql(
            &client,
            p,
            None,
            &format!(
                "SELECT col_name, col_type, col_source FROM information_schema.ins_columns \
                 WHERE db_name = '{}' AND table_name = '{}'",
                db.replace('\'', "''"),
                table.replace('\'', "''")
            ),
        )
        .await?;
        Ok(result
            .rows
            .iter()
            .filter_map(|row| {
                let name = row.first()?.as_str()?;
                let ty = row.get(1).and_then(Json::as_str).unwrap_or_default();
                let source = row.get(2).and_then(Json::as_str).unwrap_or_default();
                let mut node = TreeNode::new(name, "column");
                node.comment = Some(if source.eq_ignore_ascii_case("tag") {
                    format!("{ty}（标签）")
                } else {
                    ty.to_string()
                });
                Some(node)
            })
            .collect())
    }

    async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
        let client = client(p)?;
        // 探活并确认当前库可用
        run_sql(&client, p, default_database(p), TEST_SQL).await?;
        let server_id = format!(
            "tdengine-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        Ok(Box::new(TdengineSession {
            client,
            params: p.clone(),
            server_id,
            database: default_database(p).map(str::to_string),
            buffer: None,
            connected: true,
        }))
    }

    async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
        // server_id 为 ins_queries 的 query_id（数字）时直接 KILL；
        // 为会话登记 id 时按登记的正在执行 SQL 在 ins_queries 匹配
        let client = client(p)?;
        if let Ok(id) = server_id.trim().parse::<i64>() {
            run_sql(&client, p, None, &format!("KILL QUERY {id}")).await?;
            return Ok(true);
        }
        let sql = RUNNING_SQL
            .lock()
            .unwrap()
            .get(server_id.trim())
            .cloned()
            .ok_or_else(|| {
                DbError::Query(format!("会话 {server_id} 无正在执行的语句，无法中止"))
            })?;
        let queries = run_sql(
            &client,
            p,
            None,
            "SELECT query_id, sql FROM performance_schema.ins_queries",
        )
        .await?;
        let needle: String = sql.chars().take(60).collect();
        for row in &queries.rows {
            let text = row.get(1).and_then(Json::as_str).unwrap_or_default();
            if text.contains(&needle) {
                let id = row
                    .first()
                    .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
                    .ok_or_else(|| DbError::Query("ins_queries 未返回 query_id".into()))?;
                run_sql(&client, p, None, &format!("KILL QUERY {id}")).await?;
                return Ok(true);
            }
        }
        Err(DbError::Query(
            "ins_queries 中未找到该会话的语句（可能已结束）".into(),
        ))
    }

    async fn execute_limited(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let client = client(p)?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            // 服务端限行：无 LIMIT 的 SELECT 追加 LIMIT limit+1 探行
            let upper = stmt.to_ascii_uppercase();
            let limited_sql;
            let effective = if upper.trim_start().starts_with("SELECT")
                && !upper.contains(" LIMIT ")
            {
                limited_sql = format!("{stmt} LIMIT {}", limit + 1);
                &limited_sql
            } else {
                stmt
            };
            let mut result = run_sql(&client, p, default_database(p), effective).await?;
            if result.rows.len() > limit {
                result.rows.truncate(limit);
                result.truncated = true;
                result.row_limit = Some(limit);
            }
            results.push(result);
        }
        Ok(results)
    }
}

/// 正在执行语句登记（会话 id -> SQL），供 cancel 匹配 ins_queries。
static RUNNING_SQL: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 固定会话：钉住当前库；TDengine 无事务，BEGIN 后写语句进缓冲，
/// COMMIT 逐条真执行并逐条报告，ROLLBACK 丢弃缓冲（补偿批语义，
/// 已执行部分不假装可回滚）。
struct TdengineSession {
    client: reqwest::Client,
    params: ConnectionParams,
    server_id: String,
    database: Option<String>,
    buffer: Option<Vec<String>>,
    connected: bool,
}

#[async_trait]
impl lm_db::DbSession for TdengineSession {
    fn server_id(&self) -> Option<String> {
        Some(self.server_id.clone())
    }
    fn kind(&self) -> &'static str {
        "tdengine"
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "tdengine".to_string(),
            server_id: Some(self.server_id.clone()),
            database: self.database.clone(),
            schema: None,
            in_transaction: self.buffer.is_some(),
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            let upper = stmt.trim_start().to_ascii_uppercase();
            if upper.starts_with("BEGIN") {
                if self.buffer.is_some() {
                    return Err(DbError::Query("已在补偿批中，不能重复 BEGIN".into()));
                }
                self.buffer = Some(Vec::new());
                results.push(QueryResult::affected(0));
                continue;
            }
            if upper.starts_with("ROLLBACK") {
                let discarded = self.buffer.take().map(|b| b.len()).unwrap_or(0);
                let mut result = QueryResult::affected(discarded as u64);
                result.columns = vec![format!("已丢弃缓冲语句 {discarded} 条")];
                results.push(result);
                continue;
            }
            if upper.starts_with("COMMIT") {
                let buffered = self.buffer.take().unwrap_or_default();
                let mut affected = 0u64;
                for (i, buffered_stmt) in buffered.iter().enumerate() {
                    RUNNING_SQL
                        .lock()
                        .unwrap()
                        .insert(self.server_id.clone(), buffered_stmt.clone());
                    let outcome = run_sql(
                        &self.client,
                        &self.params,
                        self.database.as_deref(),
                        buffered_stmt,
                    )
                    .await;
                    RUNNING_SQL.lock().unwrap().remove(&self.server_id);
                    match outcome {
                        Ok(result) => affected += result.affected,
                        Err(e) => {
                            return Err(DbError::Query(format!(
                                "补偿批第 {} 条执行失败（前 {} 条已生效、不可回滚）: {e}",
                                i + 1,
                                i
                            )));
                        }
                    }
                }
                results.push(QueryResult::affected(affected));
                continue;
            }
            if upper.starts_with("USE ") {
                if let Some(db) = stmt[3..].trim().trim_matches('`').split_whitespace().next() {
                    self.database = Some(db.trim_matches('`').to_string());
                }
                results.push(QueryResult::affected(0));
                continue;
            }
            let is_write = !lm_db::is_read_query(stmt);
            if is_write && self.buffer.is_some() {
                self.buffer.as_mut().unwrap().push(stmt.clone());
                results.push(QueryResult::affected(0));
                continue;
            }
            RUNNING_SQL
                .lock()
                .unwrap()
                .insert(self.server_id.clone(), stmt.clone());
            let outcome =
                run_sql(&self.client, &self.params, self.database.as_deref(), stmt).await;
            RUNNING_SQL.lock().unwrap().remove(&self.server_id);
            results.push(outcome?);
        }
        Ok(results)
    }
    async fn ping(&mut self) -> Result<()> {
        run_sql(&self.client, &self.params, self.database.as_deref(), TEST_SQL).await?;
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        self.buffer = None;
        RUNNING_SQL.lock().unwrap().remove(&self.server_id);
        self.connected = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ConnectionParams {
        ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn kind_and_url_building() {
        assert_eq!(TdengineDriver.kind(), "tdengine");
        assert_eq!(base_url(&params()).unwrap(), "http://127.0.0.1:6041");
        assert_eq!(
            rest_sql_url(&params(), None).unwrap(),
            "http://127.0.0.1:6041/rest/sql"
        );
        assert_eq!(
            rest_sql_url(&params(), Some("power")).unwrap(),
            "http://127.0.0.1:6041/rest/sql/power"
        );
        assert_eq!(
            rest_sql_url(&params(), Some("my db")).unwrap(),
            "http://127.0.0.1:6041/rest/sql/my%20db"
        );

        let p = ConnectionParams {
            host: Some("https://td.example.com/".to_string()),
            port: Some(6042),
            ..Default::default()
        };
        assert_eq!(
            rest_sql_url(&p, None).unwrap(),
            "https://td.example.com:6042/rest/sql"
        );

        let v6 = ConnectionParams {
            host: Some("::1".to_string()),
            ..Default::default()
        };
        assert_eq!(base_url(&v6).unwrap(), "http://[::1]:6041");
        assert!(matches!(
            base_url(&ConnectionParams::default()),
            Err(DbError::Connection(_))
        ));
    }

    #[test]
    fn credentials_defaults() {
        assert_eq!(credentials(&params()), ("root", "taosdata"));
        let p = ConnectionParams {
            username: Some("app".to_string()),
            ..Default::default()
        };
        assert_eq!(credentials(&p), ("app", ""));
        let p = ConnectionParams {
            username: Some("app".to_string()),
            password: Some("secret".to_string()),
            ..Default::default()
        };
        assert_eq!(credentials(&p), ("app", "secret"));
    }

    #[test]
    fn sql_building() {
        assert_eq!(TEST_SQL, "SELECT server_version()");
        assert_eq!(describe_sql("power", "meters"), "DESCRIBE `power`.`meters`");
        assert_eq!(
            count_sql("power", "meters"),
            "SELECT COUNT(*) FROM `power`.`meters`"
        );
        assert_eq!(
            page_sql("power", "meters", 2, 20),
            "SELECT * FROM `power`.`meters` LIMIT 20 OFFSET 20"
        );
        assert_eq!(
            page_sql("power", "meters", 0, 0),
            "SELECT * FROM `power`.`meters` LIMIT 50 OFFSET 0"
        );
        assert_eq!(quote_ident("a`b"), "`a``b`");
    }

    #[test]
    fn parse_v3_and_v2_responses() {
        // 3.x 查询
        let r = parse_response(
            r#"{"code":0,"column_meta":[["ts","TIMESTAMP",8],["current","FLOAT",4]],
                "data":[["2026-12-20 10:00:00.000",10.3]],"rows":1}"#,
        )
        .unwrap();
        assert_eq!(r.columns, vec!["ts", "current"]);
        assert_eq!(r.rows[0][1], serde_json::json!(10.3));

        // 3.x INSERT affected_rows
        let r = parse_response(
            r#"{"code":0,"column_meta":[["affected_rows","INT",4]],"data":[[5]],"rows":1}"#,
        )
        .unwrap();
        assert_eq!(r.affected, 5);
        assert!(r.columns.is_empty());

        // 3.x 错误
        match parse_response(r#"{"code":9728,"desc":"Table does not exist"}"#) {
            Err(DbError::Query(msg)) => assert!(msg.contains("9728"), "{msg}"),
            other => panic!("应为 Query，实际 {other:?}"),
        }
        // 认证类错误归连接错误
        assert!(matches!(
            parse_response(r#"{"code":8963,"desc":"Authentication failure"}"#),
            Err(DbError::Connection(_))
        ));

        // 2.x 查询与错误
        let r = parse_response(
            r#"{"status":"succ","head":["name"],"data":[["power"]],"rows":1}"#,
        )
        .unwrap();
        assert_eq!(r.columns, vec!["name"]);
        assert_eq!(r.rows[0][0], serde_json::json!("power"));
        assert!(matches!(
            parse_response(r#"{"status":"error","code":123,"desc":"syntax error"}"#),
            Err(DbError::Query(_))
        ));
        assert!(parse_response("not json").is_err());
    }

    #[test]
    fn build_tree_shape() {
        let tree = build_tree(vec![(
            "power".to_string(),
            vec![(
                "meters".to_string(),
                "stable".to_string(),
                vec!["ts".to_string(), "current".to_string()],
            )],
        )]);
        assert_eq!(tree[0].name, "power");
        assert_eq!(tree[0].kind, "database");
        assert_eq!(tree[0].children[0].name, "meters");
        assert_eq!(tree[0].children[0].kind, "stable");
        assert_eq!(tree[0].children[0].column_count, Some(2));
        assert_eq!(tree[0].children[0].children[1].name, "current");
        assert_eq!(tree[0].children[0].children[1].kind, "column");
    }

    #[tokio::test]
    async fn unreachable_server_is_connection_error() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(59993),
            ..Default::default()
        };
        let err = TdengineDriver.test_connection(&p).await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
        );
        let err = TdengineDriver.execute(&p, "SELECT 1").await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "execute 不可达必须返回连接错误，实际: {err:?}"
        );
    }

    #[tokio::test]
    async fn table_page_without_database_rejected_before_connect() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(59993),
            ..Default::default()
        };
        let err = TdengineDriver.table_page(&p, None, "meters", 1, 10).await;
        assert!(matches!(err, Err(DbError::Query(_))));
    }
}
