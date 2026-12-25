use super::*;

pub(crate) fn host(p: &ConnectionParams) -> &str {
    p.host
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .unwrap_or(DEFAULT_HOST)
}

pub(crate) fn username(p: &ConnectionParams) -> &str {
    p.username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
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

/// 构造 DSN：`mysql://user:pass@host:port/database`（MySQL 协议），
/// 用户名/密码/库名均百分号编码，IPv6 主机自动加方括号。
pub fn dsn(p: &ConnectionParams) -> String {
    let host = host(p);
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let mut out = format!("mysql://{}", percent_encode(username(p)));
    if let Some(password) = p.password.as_deref().filter(|s| !s.is_empty()) {
        out.push(':');
        out.push_str(&percent_encode(password));
    }
    out.push_str(&format!("@{}:{}", host_part, p.port_or(DEFAULT_PORT)));
    if let Some(db) = p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push('/');
        out.push_str(&percent_encode(db));
    }
    out
}

/// 参数表支持的会话变量（SET SESSION 真下发）。
pub(crate) const SESSION_PARAMS: &[&str] = &[
    "query_timeout", "exec_mem_limit", "parallel_fragment_exec_instance_num",
    "enable_profile", "sql_mode", "time_zone", "wait_timeout",
    "group_concat_max_len", "foreign_key_checks", "autocommit",
    "character_set_client", "character_set_connection", "character_set_results",
    "collation_connection", "charset", "collation",
];

pub(crate) fn connect_options<C: MysqlCompatConfig>(p: &ConnectionParams) -> Result<(MySqlConnectOptions, Vec<(String, String)>)> {
    p.ensure_transport_resolved(C::NAME)?;
    let mut options = MySqlConnectOptions::new()
        .host(host(p))
        .port(p.port_or(DEFAULT_PORT))
        .username(username(p))
        .statement_cache_capacity(0)
        .pipes_as_concat(false)
        .no_engine_substitution(false)
        .timezone(None)
        .set_names(false);
    if let Some(password) = p.password.as_deref() {
        options = options.password(password);
    }
    if let Some(db) = p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        options = options.database(db);
    }
    let ssl = p.ssl_config(false);
    ssl.check_cert_files(C::NAME)?;
    let ssl_mode = if p.config().get("sslEnabled").is_some() {
        if !ssl.enabled {
            // FE 默认明文，关闭即 Disabled（见 crate 文档）
            MySqlSslMode::Disabled
        } else {
            match ssl.verify {
                SslVerify::VerifyCa => MySqlSslMode::VerifyCa,
                SslVerify::VerifyFull => MySqlSslMode::VerifyIdentity,
                _ => MySqlSslMode::Required,
            }
        }
    } else {
        match p.extra_str("ssl_mode") {
            Some("preferred") | Some("prefer") => MySqlSslMode::Preferred,
            Some("required") | Some("require") => MySqlSslMode::Required,
            Some("verify_ca") => MySqlSslMode::VerifyCa,
            Some("verify_identity") => MySqlSslMode::VerifyIdentity,
            _ => MySqlSslMode::Disabled,
        }
    };
    options = options.ssl_mode(ssl_mode);
    if ssl.enabled {
        if ssl.key_password.is_some() {
            return Err(DbError::Unsupported(
                format!("{} 驱动（sqlx）不支持加密的 Client Key 口令，请先解密私钥文件后使用", C::NAME),
            ));
        }
        if ssl.cert.is_some() != ssl.key.is_some() {
            return Err(DbError::Connection(
                format!("{} Client Cert 与 Client Key 必须成对填写", C::NAME),
            ));
        }
        if ssl.verify == SslVerify::VerifyFull && p.transport_resolved() {
            return Err(DbError::Unsupported(
                format!("{} VerifyFull（证书主机名校验）与 SSH 隧道/代理转发不能组合，请改用 VerifyCA 或直连", C::NAME),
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
    if let Some(encoding) = p.config_encoding() {
        lm_db::validate_encoding(&encoding)?;
        // Doris/StarRocks FE 走 MySQL 协议 charset 协商（gbk/latin1 等）
        let charset = match encoding.to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" => "utf8mb4".to_string(),
            "latin1" | "iso-8859-1" => "latin1".to_string(),
            other => other.replace('-', ""),
        };
        options = options.charset(&charset);
    }
    let mut session_vars = Vec::new();
    for (name, value) in p.validated_params(C::NAME, SESSION_PARAMS)? {
        match name.to_ascii_lowercase().as_str() {
            "charset" => options = options.charset(&value),
            "collation" => options = options.collation(&value),
            "time_zone" => options = options.timezone(Some(value)),
            _ => session_vars.push((name, value)),
        }
    }
    Ok((options, session_vars))
}

pub(crate) fn conn_err<C: MysqlCompatConfig>(e: sqlx::Error) -> DbError {
    DbError::Connection(format!("{} 连接失败: {e}", C::NAME))
}

/// 连接池缓存由配置注入（见 [`MysqlCompatConfig::pool_cache`]）。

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
pub(crate) async fn connect<C: MysqlCompatConfig>(p: &ConnectionParams) -> Result<PoolConnection<MySql>> {
    p.ensure_transport_resolved(C::NAME)?;
    // P09 single-flight：同资产+指纹并发 miss 只建一个池
    let pool = C::pool_cache()
        .get_or_create(p, || async {
            let (options, session_vars) = connect_options::<C>(p)?;
    let mut pool_options = MySqlPoolOptions::new()
        .max_connections(p.pool_size_or_default())
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        .acquire_timeout(p.connect_timeout(5));
    if !session_vars.is_empty() {
        pool_options = pool_options.after_connect(move |conn, _meta| {
            let session_vars = session_vars.clone();
            Box::pin(async move {
                for (name, value) in &session_vars {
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
            pool.acquire().await.map_err(conn_err::<C>)?;
            Ok::<_, DbError>(pool)
        })
        .await?;
    pool.acquire().await.map_err(|e| {
        C::pool_cache().evict(p);
        conn_err::<C>(e)
    })
}

