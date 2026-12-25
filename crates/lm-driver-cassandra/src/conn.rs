use super::*;

pub(crate) fn host(p: &ConnectionParams) -> &str {
    p.host
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .unwrap_or(DEFAULT_HOST)
}

pub(crate) fn username(p: &ConnectionParams) -> Option<&str> {
    p.username.as_deref().map(str::trim).filter(|u| !u.is_empty())
}

pub(crate) fn keyspace(p: &ConnectionParams) -> Option<&str> {
    p.database.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// 接触点列表：`extra.contact_points`（字符串数组，如 `["10.0.0.1:9042"]`）
/// 优先，否则用 `host:port` 单接触点。IPv6 主机自动加方括号。
pub(crate) fn contact_points(p: &ConnectionParams) -> Vec<String> {
    if let Some(points) = p.extra.get("contact_points").and_then(Json::as_array) {
        let points: Vec<String> = points
            .iter()
            .filter_map(Json::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !points.is_empty() {
            return points;
        }
    }
    let host = host(p);
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    vec![format!("{}:{}", host_part, p.port_or(DEFAULT_PORT))]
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

/// 构造 DSN：`cassandra://user:pass@host:port/keyspace`，
/// 用户名/密码/keyspace 均百分号编码，IPv6 主机自动加方括号。
pub fn dsn(p: &ConnectionParams) -> String {
    let mut out = String::from("cassandra://");
    if let Some(user) = username(p) {
        out.push_str(&percent_encode(user));
        if let Some(password) = p.password.as_deref().filter(|s| !s.is_empty()) {
            out.push(':');
            out.push_str(&percent_encode(password));
        }
        out.push('@');
    }
    out.push_str(&contact_points(p)[0]);
    if let Some(ks) = keyspace(p) {
        out.push('/');
        out.push_str(&percent_encode(ks));
    }
    out
}

/// 校验标识符（keyspace/表名）：非空且不含分号、双引号与控制字符；
/// 引用时再用双引号包裹（CQL 标识符引用）。
pub(crate) fn validate_ident(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name
            .chars()
            .any(|c| c == ';' || c == '"' || c == '\0' || c == '\n' || c == '\r')
    {
        return Err(DbError::Query(format!("非法标识符: {name:?}")));
    }
    Ok(())
}

pub(crate) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 字符串字面量内联（元数据查询的 keyspace/表名过滤）：单引号翻倍转义。
pub(crate) fn string_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// 构造 SessionBuilder（与建连分离，便于单测参数构建）。
pub(crate) fn session_builder(p: &ConnectionParams) -> Result<SessionBuilder> {
    p.ensure_transport_resolved("Cassandra")?;
    let ssl = p.ssl_config(false);
    ssl.check_cert_files("Cassandra")?;
    if ssl.enabled && ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "Cassandra 驱动（rustls）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    if ssl.enabled && ssl.cert.is_some() != ssl.key.is_some() {
        return Err(DbError::Connection(
            "Cassandra Client Cert 与 Client Key 必须成对填写".into(),
        ));
    }
    if p.transport_resolved()
        && p.extra.get("contact_points").and_then(Json::as_array).is_some_and(|a| !a.is_empty())
    {
        return Err(DbError::Unsupported(
            "Cassandra extra.contact_points 多接触点与 SSH 隧道/代理转发不能组合（接触点会绕过转发直连），请只用主机/端口单接触点经转发".into(),
        ));
    }
    if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
    // 参数表：datacenter / keyspace / tcp_nodelay 真下发，其余报错
    let params = p.validated_params(
        "Cassandra",
        &["datacenter", "keyspace", "tcp_nodelay", "keepalive_interval_secs"],
    )?;
    let param = |name: &str| {
        params
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let mut builder = SessionBuilder::new()
        .known_nodes(contact_points(p))
        .connection_timeout(p.connect_timeout(5));
    if let Some(user) = username(p) {
        builder = builder.user(user, p.password.as_deref().unwrap_or_default());
    }
    let ks = param("keyspace").or_else(|| keyspace(p).map(str::to_string));
    if let Some(ks) = ks {
        validate_ident(&ks).map_err(|e| match e {
            DbError::Query(msg) => DbError::Connection(msg),
            other => other,
        })?;
        builder = builder.use_keyspace(ks, true);
    }
    let dc = param("datacenter").or_else(|| {
        p.extra_str("datacenter")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });
    if let Some(dc) = dc {
        builder = builder.prefer_datacenter(dc);
    }
    if let Some(v) = param("tcp_nodelay") {
        builder = builder.tcp_nodelay(matches!(v.as_str(), "true" | "1"));
    }
    if ssl.enabled {
        builder = builder.tls_context(Some(tls_context(&ssl)?));
    }
    if let Some(v) = param("keepalive_interval_secs") {
        let secs: u64 = v.parse().map_err(|_| {
            DbError::Connection(format!("Cassandra 参数 keepalive_interval_secs 不合法: {v}"))
        })?;
        builder = builder.keepalive_interval(Duration::from_secs(secs));
    }
    Ok(builder)
}

/// 会话缓存（按连接 id/参数指纹复用 Session，内部连接池自带重连）。
pub(crate) static SESSION_CACHE: std::sync::LazyLock<ConnCache<std::sync::Arc<Session>>> =
    std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存会话（连接被删改时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
    // paging state 与会话绑定，连接失效时一并清（宁可重新逐页走）
    if let Ok(mut guard) = PAGING_CACHE.lock() {
        guard.clear();
    }
    SESSION_CACHE.evict(p)
}

/// 清空全部缓存会话（切换连接库时调用）。
pub fn clear_connection_cache() {
    if let Ok(mut guard) = PAGING_CACHE.lock() {
        guard.clear();
    }
    SESSION_CACHE.clear()
}

/// 取会话：优先缓存，未命中才新建（连接超时 5 秒）。
pub(crate) async fn connect(p: &ConnectionParams) -> Result<std::sync::Arc<Session>> {
    p.ensure_transport_resolved("Cassandra")?;
    // P09 single-flight：同资产+指纹并发 miss 只建一个会话
    SESSION_CACHE
        .get_or_create(p, || async {
            let session = session_builder(p)?
                .build()
                .await
                .map_err(|e| DbError::Connection(format!("Cassandra 连接失败: {e}")))?;
            Ok::<_, DbError>(std::sync::Arc::new(session))
        })
        .await
}

/// 顺序翻页的 paging state 缓存：键为连接标识+keyspace+表+页大小，
/// 值为 (下一页页码, paging state)。导出/顺序浏览时直接续走，
/// 避免每页从头扫描；第 1 页永远重新开始并刷新缓存。缓存只是
/// 位置提示：表数据在翻页间变化时与无缓存逐页走一样不保证快照
/// 一致。容量封顶，超限整体清空（简单且无陈旧状态累积）。
pub(crate) static PAGING_CACHE: std::sync::LazyLock<
    std::sync::Mutex<
        std::collections::HashMap<String, (u32, scylla::response::PagingState)>,
    >,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(crate) fn paging_cache_key(
    p: &ConnectionParams,
    ks: &str,
    table: &str,
    page_size: u32,
) -> String {
    let conn = match p.asset_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => format!("asset:{id}"),
        None => format!(
            "{}:{}:{}",
            host(p),
            p.port_or(DEFAULT_PORT),
            username(p).unwrap_or_default()
        ),
    };
    format!("{conn}|{ks}|{table}|{page_size}")
}

/// 执行一条 CQL 并转成统一结果：带行填 columns/rows，否则 affected=0。
pub(crate) async fn run_cql(session: &Session, cql: &str) -> Result<QueryResult> {
    let result = session
        .query_unpaged(cql, &[])
        .await
        .map_err(|e| DbError::Query(e.to_string()))?;
    scylla_result_to_query(result)
}


/// rustls TLS 上下文：CA 校验（或系统根）/ 客户端证书 / 跳过校验
/// （RequiredNoVerify 时用危险校验器，主机名校验随之关闭）。
pub(crate) fn tls_context(
    ssl: &lm_db::SslConfig,
) -> Result<scylla::client::session::TlsContext> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let mut roots = rustls::RootCertStore::empty();
    match &ssl.ca {
        Some(ca) => {
            let pem = std::fs::read(ca).map_err(|e| {
                DbError::Connection(format!("Cassandra 读取 CA 证书失败 {ca}: {e}"))
            })?;
            for cert in rustls_pemfile::certs(&mut pem.as_slice()) {
                let cert = cert.map_err(|e| {
                    DbError::Connection(format!("Cassandra CA 证书解析失败 {ca}: {e}"))
                })?;
                roots.add(cert).map_err(|e| {
                    DbError::Connection(format!("Cassandra CA 证书不合法 {ca}: {e}"))
                })?;
            }
        }
        None => {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
    }
    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    let config = match (&ssl.cert, &ssl.key) {
        (Some(cert_path), Some(key_path)) => {
            let cert_pem = std::fs::read(cert_path).map_err(|e| {
                DbError::Connection(format!("Cassandra 读取 Client Cert 失败 {cert_path}: {e}"))
            })?;
            let certs: Vec<CertificateDer<'static>> =
                rustls_pemfile::certs(&mut cert_pem.as_slice())
                    .collect::<std::result::Result<_, _>>()
                    .map_err(|e| {
                        DbError::Connection(format!("Cassandra Client Cert 解析失败: {e}"))
                    })?;
            let key_pem = std::fs::read(key_path).map_err(|e| {
                DbError::Connection(format!("Cassandra 读取 Client Key 失败 {key_path}: {e}"))
            })?;
            let key: PrivateKeyDer<'static> =
                rustls_pemfile::private_key(&mut key_pem.as_slice())
                    .map_err(|e| {
                        DbError::Connection(format!("Cassandra Client Key 解析失败: {e}"))
                    })?
                    .ok_or_else(|| {
                        DbError::Connection("Cassandra Client Key 文件无私钥".into())
                    })?;
            builder.with_client_auth_cert(certs, key).map_err(|e| {
                DbError::Connection(format!("Cassandra Client Cert/Key 不匹配: {e}"))
            })?
        }
        _ => builder.with_no_client_auth(),
    };
    let mut config = config;
    if ssl.verify == lm_db::SslVerify::RequiredNoVerify {
        config
            .dangerous()
            .set_certificate_verifier(std::sync::Arc::new(NoVerify));
    }
    Ok(scylla::client::session::TlsContext::from(std::sync::Arc::new(config)))
}

/// 跳过证书校验的校验器（仅 RequiredNoVerify 显式选择时）。
#[derive(Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
