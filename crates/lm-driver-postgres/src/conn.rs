use super::*;

pub(crate) fn host(p: &ConnectionParams) -> &str {
p.host
.as_deref()
.map(str::trim)
.filter(|h|!h.is_empty())
.unwrap_or(DEFAULT_HOST)
}

pub(crate) fn username(p: &ConnectionParams) -> &str {
p.username
.as_deref()
.map(str::trim)
.filter(|u|!u.is_empty())
.unwrap_or(DEFAULT_USER)
}

/// URL 百分号编码（保留 unreserved 字符）。
pub(crate) fn percent_encode(s: &str) -> String {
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

/// 构造 DSN：`postgres://user:pass@host:port/database`，
/// 用户名/密码/库名均百分号编码，IPv6 主机自动加方括号。
pub fn dsn(p: &ConnectionParams) -> String {
let host = host(p);
let host_part = if host.contains(':') &&!host.starts_with('[') {
format!("[{host}]")
} else {
host.to_string()
};
let mut out = format!("postgres://{}", percent_encode(username(p)));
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

/// 参数表支持的启动参数（-c name=value 真下发）。
pub(crate) const STARTUP_PARAMS: &[&str] = &[
    "search_path", "statement_timeout", "lock_timeout",
    "idle_in_transaction_session_timeout", "application_name",
    "client_encoding", "timezone", "datestyle", "extra_float_digits",
    "default_transaction_isolation", "default_transaction_read_only",
    "row_security", "geqo", "work_mem", "maintenance_work_mem",
    "effective_cache_size", "random_page_cost", "seq_page_cost",
    "cpu_tuple_cost", "default_statistics_target", "plan_cache_mode",
];

pub(crate) fn connect_options(p: &ConnectionParams) -> Result<PgConnectOptions> {
    p.ensure_transport_resolved("PostgreSQL")?;
    let mut options = PgConnectOptions::new()
        .host(host(p))
        .port(p.port_or(DEFAULT_PORT))
        .username(username(p))
        .application_name("lmdesk");
    if let Some(password) = p.password.as_deref() {
        options = options.password(password);
    }
    if let Some(db) = p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        options = options.database(db);
    }
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("PostgreSQL")?;
    let ssl_mode = if p.config().get("sslEnabled").is_some() {
        if !ssl.enabled {
            PgSslMode::Prefer
        } else {
            match ssl.verify {
                SslVerify::VerifyCa => PgSslMode::VerifyCa,
                SslVerify::VerifyFull => PgSslMode::VerifyFull,
                _ => PgSslMode::Require,
            }
        }
    } else {
        match p.extra_str("ssl_mode") {
            Some("disable") | Some("disabled") => PgSslMode::Disable,
            Some("require") | Some("required") => PgSslMode::Require,
            Some("verify_ca") => PgSslMode::VerifyCa,
            Some("verify_full") | Some("verify_identity") => PgSslMode::VerifyFull,
            _ => PgSslMode::Prefer,
        }
    };
    options = options.ssl_mode(ssl_mode);
    if ssl.enabled {
        if ssl.key_password.is_some() {
            return Err(DbError::Unsupported(
                "PostgreSQL 驱动（sqlx）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
            ));
        }
        if ssl.cert.is_some() != ssl.key.is_some() {
            return Err(DbError::Connection(
                "PostgreSQL Client Cert 与 Client Key 必须成对填写".into(),
            ));
        }
        if ssl.verify == SslVerify::VerifyFull && p.transport_resolved() {
            return Err(DbError::Unsupported(
                "PostgreSQL VerifyFull（证书主机名校验）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1，主机名校验必然失败；请改用 VerifyCA 或直连".into(),
            ));
        }
        if let Some(ca) = &ssl.ca {
            options = options.ssl_root_cert(ca);
        }
        if let Some(cert) = &ssl.cert {
            options = options.ssl_client_cert(cert);
        }
        if let Some(key) = &ssl.key {
            options = options.ssl_client_key(key);
        }
    }
    // 启动参数：参数表 + 默认 Schema(search_path) + 编码(client_encoding)
    let mut startup: Vec<(String, String)> = Vec::new();
    for (name, value) in p.validated_params("PostgreSQL", STARTUP_PARAMS)? {
        if value.chars().any(char::is_whitespace) {
            return Err(DbError::Connection(format!(
                "PostgreSQL 参数 {name} 的值不能含空白（启动参数限制）: {value}"
            )));
        }
        startup.push((name, value));
    }
    let has = |v: &Vec<(String,String)>, n: &str| v.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
    if !has(&startup, "search_path") {
        if let Some(schema) = p
            .config()
            .get("defaultSchema")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if schema.chars().any(char::is_whitespace) {
                return Err(DbError::Connection(format!(
                    "PostgreSQL 默认 Schema 不能含空白: {schema}"
                )));
            }
            startup.push(("search_path".into(), schema.to_string()));
        }
    }
    if !has(&startup, "client_encoding") {
        if let Some(encoding) = p.config_encoding() {
            let client_encoding = match encoding.as_str() {
                "UTF-8" => "UTF8",
                "GBK" => "GBK",
                "Latin1" => "LATIN1",
                other => {
                    return Err(DbError::Unsupported(format!(
                        "PostgreSQL 不支持编码 {other}（支持 UTF-8 / GBK / Latin1）"
                    )))
                }
            };
            startup.push(("client_encoding".into(), client_encoding.into()));
        }
    }
    if !startup.is_empty() {
        options = options.options(startup);
    }
    Ok(options)
}

pub(crate) fn conn_err(e: sqlx::Error) -> DbError {
    DbError::Connection(format!("PostgreSQL 连接失败: {e}"))
}

/// 连接池缓存（按连接 id/参数指纹复用，免每次 TCP+TLS+认证握手）。
pub(crate) static POOL_CACHE: std::sync::LazyLock<ConnCache<Pool<Postgres>>> =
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
pub(crate) async fn connect(p: &ConnectionParams) -> Result<PoolConnection<Postgres>> {
    p.ensure_transport_resolved("PostgreSQL")?;
    // P09 single-flight：同资产+指纹并发 miss 只建一个池
    let pool = POOL_CACHE
        .get_or_create(p, || async {
            let pool = PgPoolOptions::new()
        .max_connections(p.pool_size_or_default())
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        .acquire_timeout(p.connect_timeout(5))
                .connect_lazy_with(connect_options(p)?);
            pool.acquire().await.map_err(conn_err)?;
            Ok::<_, DbError>(pool)
        })
        .await?;
    pool.acquire().await.map_err(|e| {
        POOL_CACHE.evict(p);
        conn_err(e)
    })
}

