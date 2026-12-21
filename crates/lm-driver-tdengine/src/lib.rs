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
    QueryResult, Result, TablePage, TreeNode,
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
    if let Some(encoding) = p.config_encoding() {
        if encoding != "UTF-8" {
            return Err(DbError::Unsupported(format!(
                "TDengine 只支持 UTF-8 编码，不支持 {encoding}"
            )));
        }
    }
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

/// 库 → 表 → 列组树（输入已按库组织好）。
fn build_tree(databases: Vec<(String, Vec<(String, Vec<String>)>)>) -> Vec<TreeNode> {
    databases
        .into_iter()
        .map(|(db, tables)| {
            TreeNode::new(db, "database").with_children(
                tables
                    .into_iter()
                    .map(|(table, cols)| {
                        TreeNode::new(table, "table").with_children(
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
        let mut tree_input: Vec<(String, Vec<(String, Vec<String>)>)> = Vec::new();
        for db in first_column(&databases) {
            if SYSTEM_DATABASES.contains(&db.as_str()) {
                continue;
            }
            // 普通表/子表 + 超级表，合并去重（保持 SHOW 顺序）
            let mut table_names: Vec<String> = Vec::new();
            for show in [SHOW_TABLES_SQL, SHOW_STABLES_SQL] {
                let result = run_sql(&client, p, Some(&db), show).await?;
                for name in first_column(&result) {
                    if !table_names.contains(&name) {
                        table_names.push(name);
                    }
                }
            }
            let mut tables: Vec<(String, Vec<String>)> = Vec::new();
            for table in table_names {
                let desc = run_sql(&client, p, None, &describe_sql(&db, &table)).await?;
                tables.push((table, first_column(&desc)));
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
                vec!["ts".to_string(), "current".to_string()],
            )],
        )]);
        assert_eq!(tree[0].name, "power");
        assert_eq!(tree[0].kind, "database");
        assert_eq!(tree[0].children[0].name, "meters");
        assert_eq!(tree[0].children[0].kind, "table");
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
