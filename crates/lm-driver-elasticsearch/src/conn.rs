use super::*;

pub(crate) fn scheme(p: &ConnectionParams) -> &'static str {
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

pub(crate) fn host_part(raw: &str) -> String {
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

/// URL 百分号编码（保留 unreserved 与索引名常用字符 `*`、`,`）。
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'*'
            | b',' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 基础地址：`{scheme}://{host}:{port}`。
pub fn base_url(p: &ConnectionParams) -> Result<String> {
    // TLS server name 填了则 URL 主机用它（SNI/证书校验名），
    // TCP 目标由 client() 的 resolve 映射回真实主机。
    let host = match p
        .config()
        .get("tlsServerName")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => host_part(name),
        None => host_part(p.require_host()?),
    };
    Ok(format!("{}://{}:{}", scheme(p), host, p.port_or(DEFAULT_PORT)))
}

/// 拼完整 URL：`path` 以 `/` 开头，路径段已由调用方编码。
/// 高级页 Base path 真拼入；参数表（通用查询参数白名单）真下发。
pub(crate) fn url(p: &ConnectionParams, path: &str) -> Result<String> {
    let base_path = p
        .config()
        .get("basePath")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("/{}", s.trim_matches('/')))
        .unwrap_or_default();
    let mut out = format!("{}{}{}", base_url(p)?, base_path, path);
    let params = p.validated_params(
        "Elasticsearch",
        &[
            "pretty", "human", "error_trace", "filter_path", "timeout",
            "master_timeout", "ignore_unavailable", "allow_no_indices",
            "expand_wildcards",
        ],
    )?;
    if !params.is_empty() {
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(
            &params
                .iter()
                .map(|(name, value)| {
                    format!("{}={}", percent_encode(name), percent_encode(value))
                })
                .collect::<Vec<_>>()
                .join("&"),
        );
    }
    if let Some(encoding) = p.config_encoding() {
        if encoding != "UTF-8" {
            return Err(DbError::Unsupported(format!(
                "Elasticsearch 只支持 UTF-8 编码，不支持 {encoding}"
            )));
        }
    }
    Ok(out)
}

/// 索引过滤（`database` 字段）：填了就只看该索引/模式。
pub(crate) fn index_filter(p: &ConnectionParams) -> Option<&str> {
    p.database
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn indices_path(p: &ConnectionParams) -> String {
    match index_filter(p) {
        Some(index) => format!(
            "/_cat/indices/{}?format=json&h=index",
            percent_encode(index)
        ),
        None => "/_cat/indices?format=json&h=index".to_string(),
    }
}

pub(crate) fn mapping_path(p: &ConnectionParams) -> String {
    match index_filter(p) {
        Some(index) => format!("/{}/_mapping", percent_encode(index)),
        None => "/_mapping".to_string(),
    }
}

pub(crate) fn search_path(index: &str) -> String {
    format!("/{}/_search", percent_encode(index))
}

/// HTTP 客户端缓存：reqwest::Client 内含连接池，按 ssl_verify 分两档
/// 全局复用（keep-alive 连接跨操作保留，免每次 TCP/TLS 握手）。
/// 客户端不绑定主机/认证，故无需按连接区分。
pub(crate) static CLIENT_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, reqwest::Client>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 失效缓存的 HTTP 客户端（接口与其它驱动统一；HTTP 无长连接状态，
/// 连接删改无需调用，保留给命令层统一清理）。
pub fn evict_cached_connection(_p: &ConnectionParams) -> bool {
    if let Ok(mut guard) = CURSOR_CACHE.lock() {
        guard.clear();
    }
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
    if let Ok(mut guard) = CURSOR_CACHE.lock() {
        guard.clear();
    }
    if let Ok(mut guard) = CLIENT_CACHE.lock() {
        guard.clear();
    }
}

pub(crate) fn client(p: &ConnectionParams) -> Result<reqwest::Client> {
    p.ensure_transport_resolved("Elasticsearch")?;
    let ssl = p.ssl_config(true);
    ssl.check_cert_files("Elasticsearch")?;
    let skip_verify = (ssl.enabled && ssl.verify == lm_db::SslVerify::RequiredNoVerify)
        || p.extra.get("ssl_verify").and_then(Json::as_bool) == Some(false)
        || p.extra_str("ssl_verify") == Some("false");
    if ssl.enabled && ssl.verify == lm_db::SslVerify::VerifyFull && p.transport_resolved()
        && p.config().get("tlsServerName").and_then(Json::as_str).map(str::trim).filter(|s| !s.is_empty()).is_none()
    {
        return Err(DbError::Unsupported(
            "Elasticsearch TLS 校验（证书主机名）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1；请改用不校验、填 TLS server name，或直连".into(),
        ));
    }
    if ssl.enabled && ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "Elasticsearch 驱动（reqwest/rustls）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    if ssl.enabled && ssl.cert.is_some() != ssl.key.is_some() {
        return Err(DbError::Connection(
            "Elasticsearch Client Cert 与 Client Key 必须成对填写".into(),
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
    let cache_key = format!(
        "{cache_key}|{}|{}:{}",
        p.config().get("tlsServerName").and_then(Json::as_str).unwrap_or_default(),
        p.host.as_deref().unwrap_or_default(),
        p.port_or(DEFAULT_PORT)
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
                DbError::Connection(format!("Elasticsearch 读取 CA 证书失败 {ca}: {e}"))
            })?;
            let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("Elasticsearch CA 证书解析失败 {ca}: {e}"))
            })?;
            builder = builder.add_root_certificate(cert);
        }
        if let (Some(cert_path), Some(key_path)) = (&ssl.cert, &ssl.key) {
            let mut pem = std::fs::read(cert_path).map_err(|e| {
                DbError::Connection(format!("Elasticsearch 读取 Client Cert 失败 {cert_path}: {e}"))
            })?;
            pem.extend_from_slice(&std::fs::read(key_path).map_err(|e| {
                DbError::Connection(format!("Elasticsearch 读取 Client Key 失败 {key_path}: {e}"))
            })?);
            let identity = reqwest::Identity::from_pem(&pem).map_err(|e| {
                DbError::Connection(format!("Elasticsearch Client Cert/Key 解析失败: {e}"))
            })?;
            builder = builder.identity(identity);
        }
    }
    if let Some(name) = p
        .config()
        .get("tlsServerName")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        use std::net::ToSocketAddrs;
        let real_host = p.require_host()?;
        let addr = (real_host, p.port_or(DEFAULT_PORT))
            .to_socket_addrs()
            .map_err(|e| {
                DbError::Connection(format!(
                    "Elasticsearch 解析真实主机 {real_host} 失败: {e}"
                ))
            })?
            .next()
            .ok_or_else(|| {
                DbError::Connection(format!(
                    "Elasticsearch 真实主机 {real_host} 无可用地址"
                ))
            })?;
        builder = builder.resolve(name, addr);
    }
    let built = builder
        .build()
        .map_err(|e| DbError::Connection(format!("构建 HTTP 客户端失败: {e}")))?;
    if let Ok(mut guard) = CLIENT_CACHE.lock() {
        guard.insert(cache_key, built.clone());
    }
    Ok(built)
}

pub(crate) fn with_auth(
    req: reqwest::RequestBuilder,
    p: &ConnectionParams,
) -> reqwest::RequestBuilder {
    if let Some(key) = p.extra_str("api_key").filter(|k| !k.is_empty()) {
        return req.header(reqwest::header::AUTHORIZATION, format!("ApiKey {key}"));
    }
    match p
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(user) => req.basic_auth(user, p.password.as_deref()),
        None => req,
    }
}

pub(crate) fn transport_err(e: reqwest::Error) -> DbError {
    DbError::Connection(format!("网络请求失败（检查主机/端口/网络）: {e}"))
}

/// HTTP 状态错误：401/403 归连接错误（认证），其余归查询错误；
/// ES 错误体是 JSON，尽量抽 `error.reason` / `error.type` 展示。
pub(crate) fn status_err(status: reqwest::StatusCode, body: &str) -> DbError {
    let detail = serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|v| {
            let err = v.get("error")?;
            match err {
                Json::String(s) => Some(s.clone()),
                _ => {
                    let reason = err.get("reason").and_then(Json::as_str);
                    let ty = err.get("type").and_then(Json::as_str);
                    match (ty, reason) {
                        (Some(t), Some(r)) => Some(format!("{t}: {r}")),
                        (None, Some(r)) => Some(r.to_string()),
                        (Some(t), None) => Some(t.to_string()),
                        (None, None) => None,
                    }
                }
            }
        })
        .unwrap_or_else(|| body.trim().chars().take(500).collect());
    let msg = format!("HTTP {status}: {detail}");
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        DbError::Connection(msg)
    } else {
        DbError::Query(msg)
    }
}

/// 发请求并解析 JSON 响应体。
pub(crate) async fn request_json(
    p: &ConnectionParams,
    req: reqwest::RequestBuilder,
) -> Result<Json> {
    let resp = with_auth(req, p).send().await.map_err(transport_err)?;
    let status = resp.status();
    let body = resp.text().await.map_err(transport_err)?;
    if !status.is_success() {
        return Err(status_err(status, &body));
    }
    if body.trim().is_empty() {
        return Ok(Json::Null);
    }
    serde_json::from_str(&body)
        .map_err(|e| DbError::Query(format!("解析 Elasticsearch JSON 响应失败: {e}")))
}

