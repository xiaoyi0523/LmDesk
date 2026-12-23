//! ClickHouse 驱动（原生 TCP 协议 9000 + HTTP 8123 回退）
//!
//! 协议选择：`extra.protocol`/`extra.config.protocol` 可显式设
//! `native`/`http`/`auto`；auto 时按端口判定（9000/9440 原生、
//! 8123/8443 HTTP），原生连接失败自动回退同主机 HTTP 8123。
//! 原生协议实现见 [`native`] 模块；HTTP 路径如下。
//!
//! 直接用 reqwest 调 ClickHouse HTTP 接口，不引入 clickhouse crate：
//! - 查询类语句带 `default_format=JSON`，响应含 `meta`（列名/类型）与
//!   `data`（行对象），空结果也能拿到列名；用户 SQL 自带 `FORMAT` 时
//!   以用户写的为准（`default_format` 只作默认）。
//! - 写类语句不带 `default_format`（避免干扰 `INSERT ... VALUES`），
//!   影响行数从响应头 `X-ClickHouse-Summary` 的 `written_rows` 取。
//! - 认证走 HTTP Basic（默认用户 `default`）；`database` 作为
//!   `?database=` 参数传，`extra.scheme` 可设 `https`（默认 `http`），
//!   `extra.ssl_verify=false` 时跳过自签名证书校验。
//! - reqwest 关掉默认特性（无 system-proxy）且 builder 显式
//!   `no_proxy()`，不读 egress 代理环境变量，本地/内网地址直连。

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
    is_read_query, normalize_page, page_offset, split_sql_statements, ConnectionParams, DbDriver,
    DbError, QueryResult, Result, TablePage, TableStats, TreeNode,
};
use serde_json::Value as Json;

/// 原生 TCP 协议（9000）实现。
pub mod native;

/// ClickHouse 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct ClickhouseDriver;

const DEFAULT_PORT: u16 = 8123;
const NATIVE_PORT: u16 = 9000;
const DEFAULT_USER: &str = "default";
/// 元数据树中隐藏的系统库。
const SYSTEM_DATABASES: &str = "('system', 'information_schema', 'INFORMATION_SCHEMA')";

fn host(p: &ConnectionParams) -> Result<&str> {
    p.require_host()
}

/// scheme：`extra.scheme` 优先，其次看 host 是否带 `http(s)://` 前缀，默认 http。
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

/// 去掉 host 上的 scheme 前缀与尾部斜杠，IPv6 自动加方括号。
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

/// 基础地址：`{scheme}://{host}:{port}`（不含路径与查询串）。
pub fn base_url(p: &ConnectionParams) -> Result<String> {
    Ok(format!(
        "{}://{}:{}",
        scheme(p),
        host_part(host(p)?),
        p.port_or(DEFAULT_PORT)
    ))
}

/// 查询 URL：根路径 + `database`（填了才带）+ 查询类语句的
/// `default_format=JSON`。
pub fn query_url(p: &ConnectionParams, read: bool) -> Result<String> {
    let mut params: Vec<String> = Vec::new();
    if let Some(db) = p
        .database
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        params.push(format!("database={}", percent_encode(db)));
    }
    if read {
        params.push("default_format=JSON".to_string());
    }
    // 参数表：ClickHouse 设置以查询参数真下发（如 max_execution_time、
    // readonly、join_use_nulls）；名字须为标识符，保留名不许覆盖，
    // 未知设置由服务端如实报错。
    for (name, value) in p.params_table() {
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || name.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return Err(DbError::Connection(format!(
                "ClickHouse 参数名不合法: {name}（应为设置名，如 max_execution_time）"
            )));
        }
        if matches!(name.as_str(), "database" | "default_format" | "user" | "password" | "query") {
            return Err(DbError::Connection(format!(
                "ClickHouse 参数 {name} 为保留名，不能在参数表里覆盖"
            )));
        }
        params.push(format!("{}={}", percent_encode(&name), percent_encode(&value)));
    }
    if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
    let base = base_url(p)?;
    if params.is_empty() {
        Ok(format!("{base}/"))
    } else {
        Ok(format!("{base}/?{}", params.join("&")))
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
    p.ensure_transport_resolved("ClickHouse")?;
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("ClickHouse")?;
    let skip_verify = (ssl.enabled && ssl.verify == lm_db::SslVerify::RequiredNoVerify)
        || p.extra.get("ssl_verify").and_then(Json::as_bool) == Some(false)
        || p.extra_str("ssl_verify") == Some("false");
    if ssl.enabled && ssl.verify == lm_db::SslVerify::VerifyFull && p.transport_resolved()
        && p.config().get("tlsServerName").and_then(Json::as_str).map(str::trim).filter(|s| !s.is_empty()).is_none()
    {
        return Err(DbError::Unsupported(
            "ClickHouse TLS 校验（证书主机名）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1；请改用不校验、填 TLS server name，或直连".into(),
        ));
    }
    if ssl.enabled && ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "ClickHouse 驱动（reqwest/rustls）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    if ssl.enabled && ssl.cert.is_some() != ssl.key.is_some() {
        return Err(DbError::Connection(
            "ClickHouse Client Cert 与 Client Key 必须成对填写".into(),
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
                DbError::Connection(format!("ClickHouse 读取 CA 证书失败 {ca}: {e}"))
            })?;
            let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("ClickHouse CA 证书解析失败 {ca}: {e}"))
            })?;
            builder = builder.add_root_certificate(cert);
        }
        if let (Some(cert_path), Some(key_path)) = (&ssl.cert, &ssl.key) {
            let mut pem = std::fs::read(cert_path).map_err(|e| {
                DbError::Connection(format!("ClickHouse 读取 Client Cert 失败 {cert_path}: {e}"))
            })?;
            pem.extend_from_slice(&std::fs::read(key_path).map_err(|e| {
                DbError::Connection(format!("ClickHouse 读取 Client Key 失败 {key_path}: {e}"))
            })?);
            let identity = reqwest::Identity::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("ClickHouse Client Cert/Key 解析失败: {e}"))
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

/// HTTP 状态错误：401/403 是认证问题归连接错误，其余归查询错误，
/// 响应体（ClickHouse 的 `Code: N. DB::Exception: ...`）截断后带上。
fn status_err(status: reqwest::StatusCode, body: &str) -> DbError {
    let detail: String = body.trim().chars().take(500).collect();
    let msg = format!("HTTP {status}: {detail}");
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        DbError::Connection(msg)
    } else {
        DbError::Query(msg)
    }
}

/// ClickHouse 标识符引用：反引号包裹，内部 `\` 与反引号用反斜杠转义
/// （与 MySQL 的双写规则不同，不能用 lm_db::quote_ident 的 Backtick）。
fn quote_ident(ident: &str) -> String {
    format!("`{}`", ident.replace('\\', "\\\\").replace('`', "\\`"))
}

fn qualified(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

/// 校验标识符（schema/表名）：非空且不含分号/控制字符。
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

/// 是否查询类语句（在 lm_db::is_read_query 基础上补 ClickHouse 的
/// EXISTS / CHECK）。查询类走 `default_format=JSON` 解析结果集。
fn is_query(sql: &str) -> bool {
    if is_read_query(sql) {
        return true;
    }
    let keyword: String = sql
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(keyword.as_str(), "exists" | "check")
}

// ---------------------------------------------------------------------------
// SQL 构建（纯函数，便于单测）
// ---------------------------------------------------------------------------

fn databases_sql() -> String {
    format!(
        "SELECT name FROM system.databases WHERE name NOT IN {SYSTEM_DATABASES} ORDER BY name"
    )
}

/// 表目录列：database, name, engine, sorting_key, partition_key, primary_key,
/// storage_policy, is_temporary, total_rows, total_bytes, comment。
const TABLE_COLUMNS: &str = "database, name, engine, sorting_key, partition_key, \
    primary_key, storage_policy, is_temporary, total_rows, total_bytes, comment";

fn tables_sql() -> String {
    format!(
        "SELECT {TABLE_COLUMNS} FROM system.tables \
         WHERE database NOT IN {SYSTEM_DATABASES} ORDER BY database, name"
    )
}

/// system.tables 行 -> (database, 带统计的表节点)。
fn table_nodes(result: &QueryResult) -> Vec<(String, TreeNode)> {
    let text = |r: &Vec<Json>, i: usize| {
        r.get(i).and_then(Json::as_str).map(str::trim)
            .filter(|v| !v.is_empty()).map(str::to_string)
    };
    let num = |r: &Vec<Json>, i: usize| {
        r.get(i).and_then(|v| v.as_u64()
            .or_else(|| v.as_str().and_then(|t| TableStats::parse_u64_text(Some(t)))))
    };
    result.rows.iter().filter_map(|r| {
        let db = text(r, 0)?;
        let name = text(r, 1)?;
        let engine = text(r, 2).unwrap_or_default();
        let kind = if engine.to_ascii_lowercase().contains("view") { "view" } else { "table" };
        let stats = TableStats {
            table_rows: num(r, 8),
            data_length: num(r, 9),
            engine: TableStats::clean_text(Some(engine)),
            primary_key: text(r, 5),
            sort_key: text(r, 3),
            partition_key: text(r, 4),
            storage_policy: text(r, 6),
            is_temporary: r.get(7).and_then(|v| v.as_bool()
                .or_else(|| v.as_u64().map(|n| n != 0))
                .or_else(|| v.as_str().map(|t| t == "1" || t.eq_ignore_ascii_case("true")))),
            ..Default::default()
        };
        let mut node = TreeNode::new(name, kind).lazy().with_stats(Some(stats));
        node.comment = text(r, 10);
        Some((db, node))
    }).collect()
}

fn columns_sql() -> String {
    format!(
        "SELECT database, table, name FROM system.columns \
         WHERE database NOT IN {SYSTEM_DATABASES} ORDER BY database, table, position"
    )
}

fn count_sql(schema: &str, table: &str) -> String {
    format!("SELECT count() AS c FROM {}", qualified(schema, table))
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

/// 解析 `FORMAT JSON` 响应：`meta[].name` 为列，`data[]` 为行对象。
/// 注意 ClickHouse 把 UInt64/Int64 等以字符串形式输出，原样保留不丢精度。
fn parse_json_response(body: &str) -> Result<QueryResult> {
    let v: Json = serde_json::from_str(body)
        .map_err(|e| DbError::Query(format!("解析 ClickHouse JSON 响应失败: {e}")))?;
    let columns: Vec<String> = v
        .get("meta")
        .and_then(Json::as_array)
        .map(|meta| {
            meta.iter()
                .filter_map(|m| m.get("name").and_then(Json::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<Vec<Json>> = v
        .get("data")
        .and_then(Json::as_array)
        .map(|data| {
            data.iter()
                .map(|row| {
                    columns
                        .iter()
                        .map(|c| row.get(c).cloned().unwrap_or(Json::Null))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(QueryResult::new(columns, rows))
}

/// 从 `X-ClickHouse-Summary` 头（JSON）取 `written_rows` 作为影响行数。
fn parse_summary_affected(summary: Option<&str>) -> u64 {
    summary
        .and_then(|s| serde_json::from_str::<Json>(s).ok())
        .and_then(|v| {
            v.get("written_rows").and_then(|n| {
                n.as_u64()
                    .or_else(|| n.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
        })
        .unwrap_or(0)
}

/// 元数据三组查询结果（库名 / (库,表,引擎) / (库,表,列)）组树。
fn build_tree(
    databases: Vec<String>,
    tables: Vec<(String, TreeNode)>,
    columns: Vec<(String, String, String)>,
) -> Vec<TreeNode> {
    // database -> table -> (node, columns)
    let mut tree: BTreeMap<String, BTreeMap<String, (TreeNode, Vec<String>)>> = BTreeMap::new();
    for db in databases {
        tree.entry(db).or_default();
    }
    for (db, node) in tables {
        tree.entry(db)
            .or_default()
            .entry(node.name.clone())
            .or_insert_with(|| (node, Vec::new()));
    }
    for (db, table, column) in columns {
        if let Some(entry) = tree.get_mut(&db).and_then(|t| t.get_mut(&table)) {
            entry.1.push(column);
        }
    }
    tree.into_iter()
        .map(|(db, tables)| {
            TreeNode::new(db, "database").with_children(
                tables
                    .into_iter()
                    .map(|(_table, (mut node, cols))| {
                        node.has_children = !cols.is_empty();
                        node.column_count = Some(cols.len() as u64);
                        node.children = cols.into_iter()
                            .map(|c| TreeNode::new(c, "column"))
                            .collect();
                        node
                    })
                    .collect(),
            )
        })
        .collect()
}

/// 从 QueryResult 里按列下标抽字符串列（元数据查询用）。
fn string_column(result: &QueryResult, idx: usize) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|r| r.get(idx).and_then(Json::as_str).map(str::to_string))
        .collect()
}

fn string_triples(result: &QueryResult) -> Vec<(String, String, String)> {
    result
        .rows
        .iter()
        .filter_map(|r| {
            Some((
                r.first()?.as_str()?.to_string(),
                r.get(1)?.as_str()?.to_string(),
                r.get(2)?.as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 请求执行
// ---------------------------------------------------------------------------

/// 执行一条 SQL 并返回统一结果。查询类解析 JSON 结果集；
/// 写类返回 summary 里的影响行数。
async fn run_sql(client: &reqwest::Client, p: &ConnectionParams, sql: &str) -> Result<QueryResult> {
    run_sql_ctx(client, p, sql, None, None).await
}

/// 带 HTTP 会话上下文执行：session_id 使 SET/临时表/事务跨请求保持，
/// query_id 供 KILL QUERY 中止定位。
async fn run_sql_ctx(
    client: &reqwest::Client,
    p: &ConnectionParams,
    sql: &str,
    session_id: Option<&str>,
    query_id: Option<&str>,
) -> Result<QueryResult> {
    let read = is_query(sql);
    let username = p
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(DEFAULT_USER);
    let mut url = query_url(p, read)?;
    for (name, value) in [("session_id", session_id), ("query_id", query_id)] {
        if let Some(value) = value {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(&format!("{name}={}", percent_encode(value)));
        }
    }
    // HTTP 压缩 opt-in：extra.compression=gzip|zstd|lz4 时请求服务端压缩响应
    let http_compression = p
        .extra_str("compression")
        .or_else(|| p.config().get("compression").and_then(Json::as_str))
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .filter(|v| matches!(v.as_str(), "gzip" | "zstd" | "lz4"));
    if http_compression.is_some() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str("enable_http_compression=1");
    }
    let mut request = client
        .post(url)
        .basic_auth(username, p.password.as_deref());
    if let Some(method) = &http_compression {
        request = request.header(reqwest::header::ACCEPT_ENCODING, method.as_str());
    }
    let resp = request
        .body(sql.to_string())
        .send()
        .await
        .map_err(transport_err)?;
    let status = resp.status();
    let summary = resp
        .headers()
        .get("x-clickhouse-summary")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.map_err(transport_err)?;
    if !status.is_success() {
        return Err(status_err(status, &body));
    }
    if read {
        if body.trim().is_empty() {
            return Ok(QueryResult::default());
        }
        parse_json_response(&body)
    } else {
        Ok(QueryResult::affected(parse_summary_affected(
            summary.as_deref(),
        )))
    }
}

/// 协议选择：显式 native/http/auto；auto 按端口判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Native,
    Http,
    Auto,
}

pub fn protocol_of(p: &ConnectionParams) -> Protocol {
    let raw = p
        .extra_str("protocol")
        .map(str::to_string)
        .or_else(|| {
            p.config()
                .get("protocol")
                .and_then(Json::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            p.extra
                .get("native")
                .and_then(Json::as_bool)
                .map(|native| if native { "native".into() } else { "http".into() })
        });
    match raw.as_deref().map(str::trim) {
        Some("native") | Some("tcp") | Some("原生") | Some("原生协议") => Protocol::Native,
        Some("http") | Some("https") | Some("HTTP") => Protocol::Http,
        _ => Protocol::Auto,
    }
}

/// auto 模式实际走哪条：端口 9000/9440 原生，其余 HTTP。
fn effective_protocol(p: &ConnectionParams) -> Protocol {
    match protocol_of(p) {
        Protocol::Auto => match p.port {
            Some(9000) | Some(9440) => Protocol::Native,
            _ => Protocol::Http,
        },
        explicit => explicit,
    }
}

fn native_params(p: &ConnectionParams) -> Result<native::NativeParams> {
    p.ensure_transport_resolved("ClickHouse")?;
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("ClickHouse")?;
    if ssl.enabled && ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "ClickHouse 原生 TLS 不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    let tls = if ssl.enabled || p.port == Some(9440) {
        Some(native::NativeTls {
            ca: ssl.ca.clone(),
            cert: ssl.cert.clone(),
            key: ssl.key.clone(),
            skip_verify: ssl.verify == lm_db::SslVerify::RequiredNoVerify
                || p.extra.get("ssl_verify").and_then(Json::as_bool) == Some(false)
                || p.extra_str("ssl_verify") == Some("false"),
            server_name: p
                .config()
                .get("tlsServerName")
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string),
        })
    } else {
        None
    };
    let compression = native::Compression::parse(
        p.extra_str("compression")
            .or_else(|| p.config().get("compression").and_then(Json::as_str)),
    )?;
    // 参数表作原生 Settings 真下发（名字校验与 HTTP 路径一致）
    let mut settings = Vec::new();
    for (name, value) in p.params_table() {
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || name.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return Err(DbError::Connection(format!(
                "ClickHouse 参数名不合法: {name}（应为设置名，如 max_execution_time）"
            )));
        }
        settings.push((name, value));
    }
    if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
    let host = host_part(host(p)?);
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&host)
        .to_string();
    let connect_timeout = p.connect_timeout(5);
    Ok(native::NativeParams {
        host,
        port: p.port_or(NATIVE_PORT),
        database: p
            .database
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .unwrap_or("default")
            .to_string(),
        user: p
            .username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .unwrap_or(DEFAULT_USER)
            .to_string(),
        password: p.password.clone().unwrap_or_default(),
        settings,
        connect_timeout,
        query_timeout: Duration::from_secs(60).max(connect_timeout),
        tls,
        compression,
    })
}

/// 一次操作内的执行器：原生会话复用一条 TCP 连接跑多条 SQL；
/// auto 模式原生连接失败时回退 HTTP（同主机 8123，https 配置时 8443）。
enum Runner {
    Http {
        client: reqwest::Client,
        params: ConnectionParams,
    },
    Native {
        session: native::NativeSession,
    },
}

impl Runner {
    async fn open(p: &ConnectionParams) -> Result<Self> {
        match effective_protocol(p) {
            Protocol::Http => Ok(Runner::Http {
                client: client(p)?,
                params: p.clone(),
            }),
            Protocol::Native => {
                let native = native_params(p);
                let connect_result = match native {
                    Ok(params) => native::NativeSession::connect(&params).await,
                    Err(e) => Err(e),
                };
                match connect_result {
                    Ok(session) => Ok(Runner::Native { session }),
                    Err(e) => {
                        if protocol_of(p) == Protocol::Auto {
                            // HTTP 回退：同主机默认 HTTP 端口
                            let mut fallback = p.clone();
                            fallback.port = Some(
                                p.extra
                                    .get("http_port")
                                    .and_then(Json::as_u64)
                                    .and_then(|v| u16::try_from(v).ok())
                                    .unwrap_or(DEFAULT_PORT),
                            );
                            match client(&fallback) {
                                Ok(client) => Ok(Runner::Http {
                                    client,
                                    params: fallback,
                                }),
                                Err(_) => Err(e),
                            }
                        } else {
                            Err(e)
                        }
                    }
                }
            }
            Protocol::Auto => unreachable!("effective_protocol 已消解 Auto"),
        }
    }

    async fn run(&mut self, sql: &str) -> Result<QueryResult> {
        self.run_ctx(sql, None, None).await
    }

    async fn run_ctx(
        &mut self,
        sql: &str,
        session_id: Option<&str>,
        query_id: Option<&str>,
    ) -> Result<QueryResult> {
        match self {
            Runner::Http { client, params } => {
                run_sql_ctx(client, params, sql, session_id, query_id).await
            }
            Runner::Native { session } => match query_id {
                Some(id) => session.query_with_id(sql, id).await,
                None => session.query(sql).await,
            },
        }
    }

    async fn run_limited(&mut self, sql: &str, limit: usize) -> Result<QueryResult> {
        match self {
            Runner::Native { session } => session.query_limited(sql, limit).await,
            Runner::Http { client, params } => {
                run_sql_limited_http(client, params, sql, limit).await
            }
        }
    }
}

/// HTTP 流式限行：FORMAT JSONEachRow 逐块读行，取满 limit+1 即
/// 断开响应释放服务端游标；列名取首行对象键序（JSONEachRow 无
/// meta，空结果列名为空——与 FORMAT JSON 的差异如实保留）。
async fn run_sql_limited_http(
    client: &reqwest::Client,
    p: &ConnectionParams,
    sql: &str,
    limit: usize,
) -> Result<QueryResult> {
    let username = p
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(DEFAULT_USER);
    let mut url = query_url(p, false)?;
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str("default_format=JSONEachRow");
    let mut resp = client
        .post(url)
        .basic_auth(username, p.password.as_deref())
        .body(sql.to_string())
        .send()
        .await
        .map_err(transport_err)?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(status_err(status, &body));
    }
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Json>> = Vec::new();
    let mut truncated = false;
    let mut buf: Vec<u8> = Vec::new();
    'outer: while let Some(chunk) = resp.chunk().await.map_err(transport_err)? {
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let value: Json = serde_json::from_str(line)
                .map_err(|e| DbError::Query(format!("解析 JSONEachRow 失败: {e}")))?;
            if columns.is_empty() {
                if let Some(obj) = value.as_object() {
                    columns = obj.keys().cloned().collect();
                }
            }
            if rows.len() > limit {
                truncated = true;
                break 'outer;
            }
            rows.push(
                columns
                    .iter()
                    .map(|c| value.get(c).cloned().unwrap_or(Json::Null))
                    .collect(),
            );
        }
    }
    if rows.len() > limit {
        rows.truncate(limit);
        truncated = true;
    }
    let mut result = QueryResult::new(columns, rows);
    result.truncated = truncated;
    if truncated {
        result.row_limit = Some(limit);
    }
    Ok(result)
}

#[async_trait]
impl DbDriver for ClickhouseDriver {
    fn kind(&self) -> &'static str {
        "clickhouse"
    }

    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        let mut runner = Runner::open(p).await?;
        if let Runner::Native { session } = &mut runner {
            session.ping().await?;
        }
        runner.run("SELECT 1").await.map(|_| ())
    }

    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let mut runner = Runner::open(p).await?;
        let databases = runner.run(&databases_sql()).await?;
        let tables = runner.run(&tables_sql()).await?;
        let columns = runner.run(&columns_sql()).await?;
        Ok(build_tree(
            string_column(&databases, 0),
            table_nodes(&tables),
            string_triples(&columns),
        ))
    }

    async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let mut runner = Runner::open(p).await?;
        let databases = runner.run(&databases_sql()).await?;
        Ok(string_column(&databases, 0).into_iter()
            .map(|n| TreeNode::new(n, "database").lazy()).collect())
    }
    async fn list_tables(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
        let db = database.map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("default");
        validate_ident(db)?;
        let mut runner = Runner::open(p).await?;
        let tables = runner.run(&format!(
            "SELECT {TABLE_COLUMNS} FROM system.tables WHERE database = '{}' ORDER BY name",
            db.replace('\'', "\\'"))).await?;
        let cols = runner.run(&format!(
            "SELECT table, count() FROM system.columns WHERE database = '{}' GROUP BY table",
            db.replace('\'', "\\'"))).await?;
        let counts: std::collections::HashMap<String, u64> = cols.rows.iter().filter_map(|r| {
            Some((r.first()?.as_str()?.to_string(),
                  r.get(1).and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))?))
        }).collect();
        Ok(table_nodes(&tables).into_iter().map(|(_db, mut node)| {
            node.column_count = Some(*counts.get(&node.name).unwrap_or(&0));
            node.has_children = node.column_count.unwrap_or(0) > 0;
            node
        }).collect())
    }
    async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
        let db = database.map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("default");
        validate_ident(db)?; validate_ident(table)?;
        let mut runner = Runner::open(p).await?;
        let cols = runner.run(&format!(
            "SELECT name FROM system.columns WHERE database = '{}' AND table = '{}' ORDER BY position",
            db.replace('\'', "\\'"), table.replace('\'', "\\'"))).await?;
        Ok(string_column(&cols, 0).into_iter().map(|n| TreeNode::new(n, "column")).collect())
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
            .or_else(|| {
                p.database
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("default");
        validate_ident(schema)?;
        let mut runner = Runner::open(p).await?;
        let count = runner.run(&count_sql(schema, table)).await?;
        let total = count
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
            })
            .unwrap_or(0);
        let result = runner.run(&page_sql(schema, table, page, page_size)).await?;
        Ok(TablePage::new(result.columns, result.rows, total))
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut runner = Runner::open(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            results.push(runner.run(stmt).await?);
        }
        Ok(results)
    }

    async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
        let runner = Runner::open(p).await?;
        let session_id = format!(
            "lmdesk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        Ok(Box::new(ClickhouseSession {
            runner,
            params: p.clone(),
            session_id,
            database: p.database.clone(),
            in_transaction: false,
            connected: true,
            seq: 0,
        }))
    }

    async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
        // server_id 为会话的 query_id 前缀登记值（见 ClickhouseSession）
        let query_id = server_id.trim();
        if query_id.is_empty()
            || !query_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DbError::Query(format!("会话标识不合法: {server_id:?}")));
        }
        let mut runner = Runner::open(p).await?;
        runner
            .run(&format!("KILL QUERY WHERE query_id = '{query_id}'"))
            .await?;
        Ok(true)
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
        let mut runner = Runner::open(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            if is_query(stmt) {
                results.push(runner.run_limited(stmt, limit).await?);
            } else {
                results.push(runner.run(stmt).await?);
            }
        }
        Ok(results)
    }
}

/// 固定会话：HTTP 用 session_id 上下文（SET/临时表/实验事务跨请求
/// 保持），原生钉住 TCP 连接；每条语句带 query_id 供服务端中止。
struct ClickhouseSession {
    runner: Runner,
    params: ConnectionParams,
    session_id: String,
    database: Option<String>,
    in_transaction: bool,
    connected: bool,
    seq: u64,
}

#[async_trait]
impl lm_db::DbSession for ClickhouseSession {
    fn server_id(&self) -> Option<String> {
        // 登记最近一条语句的 query_id（中止按此定位）
        Some(format!("{}-{}", self.session_id, self.seq))
    }
    fn kind(&self) -> &'static str {
        "clickhouse"
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "clickhouse".to_string(),
            server_id: self.server_id(),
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
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            let upper = stmt.trim_start().to_ascii_uppercase();
            if upper.starts_with("BEGIN") && !self.in_transaction {
                // 实验事务需先打开会话级设置
                self.seq += 1;
                let qid = format!("{}-{}", self.session_id, self.seq);
                self.runner
                    .run_ctx(
                        "SET allow_experimental_transactions = 1",
                        Some(&self.session_id),
                        Some(&qid),
                    )
                    .await?;
            }
            self.seq += 1;
            let qid = format!("{}-{}", self.session_id, self.seq);
            let result = self
                .runner
                .run_ctx(stmt, Some(&self.session_id), Some(&qid))
                .await?;
            results.push(result);
            if upper.starts_with("BEGIN") {
                self.in_transaction = true;
            } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
                self.in_transaction = false;
            } else if upper.starts_with("USE ") {
                if let Some(db) = stmt[3..].trim().trim_matches('`').split_whitespace().next() {
                    self.database = Some(db.trim_matches('`').to_string());
                }
            }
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
        assert_eq!(ClickhouseDriver.kind(), "clickhouse");
        assert_eq!(base_url(&params()).unwrap(), "http://127.0.0.1:8123");
        assert_eq!(
            query_url(&params(), true).unwrap(),
            "http://127.0.0.1:8123/?default_format=JSON"
        );
        assert_eq!(query_url(&params(), false).unwrap(), "http://127.0.0.1:8123/");

        let p = ConnectionParams {
            host: Some("https://ch.example.com/".to_string()),
            port: Some(8443),
            database: Some("my db".to_string()),
            ..Default::default()
        };
        assert_eq!(
            query_url(&p, true).unwrap(),
            "https://ch.example.com:8443/?database=my%20db&default_format=JSON"
        );

        let v6 = ConnectionParams {
            host: Some("::1".to_string()),
            ..Default::default()
        };
        assert_eq!(base_url(&v6).unwrap(), "http://[::1]:8123");

        // extra.scheme 覆盖 host 前缀
        let mut p = params();
        p.extra = serde_json::json!({"scheme": "https"});
        assert_eq!(base_url(&p).unwrap(), "https://127.0.0.1:8123");

        assert!(matches!(
            base_url(&ConnectionParams::default()),
            Err(DbError::Connection(_))
        ));
    }

    #[test]
    fn sql_building() {
        assert!(databases_sql().contains("system.databases"));
        assert!(tables_sql().contains("system.tables"));
        assert!(columns_sql().contains("system.columns"));
        assert_eq!(
            count_sql("app", "events"),
            "SELECT count() AS c FROM `app`.`events`"
        );
        assert_eq!(
            page_sql("app", "events", 3, 50),
            "SELECT * FROM `app`.`events` LIMIT 50 OFFSET 100"
        );
        // page/page_size 归一化
        assert_eq!(
            page_sql("app", "events", 0, 0),
            "SELECT * FROM `app`.`events` LIMIT 50 OFFSET 0"
        );
        // 标识符转义：反斜杠与反引号
        assert_eq!(quote_ident("a`b\\c"), "`a\\`b\\\\c`");
        assert!(is_query("SELECT 1"));
        assert!(is_query("EXISTS TABLE t"));
        assert!(!is_query("INSERT INTO t VALUES (1)"));
        assert!(!is_query("ALTER TABLE t DELETE WHERE x = 1"));
    }

    #[test]
    fn parse_format_json_response() {
        let body = r#"{"meta":[{"name":"id","type":"UInt64"},{"name":"name","type":"String"}],
            "data":[{"id":"42","name":"a"},{"id":"43","name":null}],"rows":2}"#;
        let r = parse_json_response(body).unwrap();
        assert_eq!(r.columns, vec!["id", "name"]);
        assert_eq!(r.rows.len(), 2);
        // UInt64 以字符串原样保留
        assert_eq!(r.rows[0][0], serde_json::json!("42"));
        assert_eq!(r.rows[1][1], Json::Null);

        // 空结果仍有列名
        let r = parse_json_response(r#"{"meta":[{"name":"id","type":"UInt64"}],"data":[],"rows":0}"#)
            .unwrap();
        assert_eq!(r.columns, vec!["id"]);
        assert!(r.rows.is_empty());

        assert!(parse_json_response("not json").is_err());
    }

    #[test]
    fn parse_summary_and_tree() {
        assert_eq!(
            parse_summary_affected(Some(r#"{"read_rows":"0","written_rows":"7"}"#)),
            7
        );
        assert_eq!(parse_summary_affected(None), 0);
        assert_eq!(parse_summary_affected(Some("garbage")), 0);

        let tree = build_tree(
            vec!["app".to_string(), "empty".to_string()],
            vec![
                ("app".into(), TreeNode::new("events", "table")),
                ("app".into(), TreeNode::new("v_events", "view")),
            ],
            vec![
                ("app".into(), "events".into(), "id".into()),
                ("app".into(), "events".into(), "ts".into()),
            ],
        );
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].name, "app");
        assert_eq!(tree[0].kind, "database");
        assert_eq!(tree[0].children[0].name, "events");
        assert_eq!(tree[0].children[0].kind, "table");
        assert_eq!(tree[0].children[0].children.len(), 2);
        assert_eq!(tree[0].children[0].children[1].kind, "column");
        assert_eq!(tree[0].children[1].kind, "view");
        assert!(tree[1].children.is_empty());
    }

    #[test]
    fn table_nodes_carry_system_tables_stats() {
        let result = QueryResult::new(
            vec![],
            vec![vec![
                Json::from("report_db"), Json::from("ods_orders"), Json::from("MergeTree"),
                Json::from("(user_id, created_at)"), Json::from("toYYYYMM(created_at)"),
                Json::from("user_id"), Json::from("default"), Json::from(0),
                Json::from("12840220"), Json::from("4509715660"), Json::from("订单明细"),
            ], vec![
                Json::from("report_db"), Json::from("v_daily"), Json::from("View"),
                Json::from(""), Json::from(""), Json::from(""), Json::from(""),
                Json::from(0), Json::Null, Json::Null, Json::from(""),
            ]],
        );
        let nodes = table_nodes(&result);
        let stats = nodes[0].1.stats.as_ref().expect("stats");
        assert_eq!(stats.engine.as_deref(), Some("MergeTree"));
        assert_eq!(stats.table_rows, Some(12840220));
        assert_eq!(stats.data_length, Some(4509715660));
        assert_eq!(stats.primary_key.as_deref(), Some("user_id"));
        assert_eq!(stats.sort_key.as_deref(), Some("(user_id, created_at)"));
        assert_eq!(stats.partition_key.as_deref(), Some("toYYYYMM(created_at)"));
        assert_eq!(stats.storage_policy.as_deref(), Some("default"));
        assert_eq!(stats.is_temporary, Some(false));
        assert_eq!(nodes[0].1.comment.as_deref(), Some("订单明细"));
        assert_eq!(nodes[1].1.kind, "view");
        assert_eq!(nodes[1].1.stats.as_ref().and_then(|s| s.table_rows), None);
    }

    #[tokio::test]
    async fn unreachable_server_is_connection_error() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(59991),
            ..Default::default()
        };
        let err = ClickhouseDriver.test_connection(&p).await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
        );
        let err = ClickhouseDriver.execute(&p, "SELECT 1").await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "execute 不可达必须返回连接错误，实际: {err:?}"
        );
    }

    #[tokio::test]
    async fn invalid_table_name_rejected_before_connect() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(59991),
            ..Default::default()
        };
        let err = ClickhouseDriver
            .table_page(&p, None, "t; DROP TABLE t", 1, 10)
            .await;
        assert!(matches!(err, Err(DbError::Query(_))));
    }
}
