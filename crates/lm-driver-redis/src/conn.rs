use super::*;

pub(crate) fn timeout_of(p: &ConnectionParams) -> Duration {
    p.connect_timeout(DEFAULT_TIMEOUT_MS / 1000)
}

/// Redis 连接模式（高级页 redisMode / extra.mode）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedisMode {
    Single,
    Sentinel,
    Cluster,
}

pub fn redis_mode(p: &ConnectionParams) -> Result<RedisMode> {
    let raw = p
        .config()
        .get("redisMode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| {
            p.extra_str("mode")
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        })
        .map(|v| v.to_ascii_lowercase());
    match raw.as_deref() {
        None | Some("单机") | Some("single") | Some("standalone") => Ok(RedisMode::Single),
        Some("哨兵") | Some("sentinel") => Ok(RedisMode::Sentinel),
        Some("集群") | Some("cluster") => Ok(RedisMode::Cluster),
        Some(other) => Err(DbError::Connection(format!(
            "Redis 连接模式不合法: {other}（应为 单机 / 哨兵 / 集群）"
        ))),
    }
}

pub(crate) fn cfg_str(p: &ConnectionParams, key: &str) -> Option<String> {
    p.config()
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// 种子节点列表：主机/端口为第一节点，extra.sentinel_nodes /
/// extra.cluster_nodes（["host:port"] 或 [{host,port}]）与
/// config.clusterNodes 表补其余节点，去重保序。
pub fn seed_nodes(p: &ConnectionParams) -> Result<Vec<(String, u16)>> {
    let mut nodes: Vec<(String, u16)> = Vec::new();
    if let Ok(host) = p.require_host() {
        nodes.push((host.to_string(), p.port_or(DEFAULT_PORT)));
    }
    let mut push = |host: &str, port: u16| {
        let node = (host.trim().to_string(), port);
        if !node.0.is_empty() && port != 0 && !nodes.contains(&node) {
            nodes.push(node);
        }
    };
    for key in ["sentinel_nodes", "cluster_nodes", "nodes"] {
        if let Some(rows) = p.extra.get(key).and_then(Value::as_array) {
            for row in rows {
                match row {
                    Value::String(text) => {
                        if let Some((host, port)) = text.rsplit_once(':') {
                            if let Ok(port) = port.trim().parse::<u16>() {
                                push(host, port);
                            }
                        }
                    }
                    Value::Object(_) => {
                        if let Some(host) = row.get("host").and_then(Value::as_str) {
                            let port = row
                                .get("port")
                                .and_then(|v| {
                                    v.as_u64()
                                        .or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
                                })
                                .filter(|port| (1..=65535).contains(port))
                                .unwrap_or(u64::from(DEFAULT_PORT)) as u16;
                            push(host, port);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(rows) = p.config().get("clusterNodes").and_then(Value::as_array) {
        for row in rows {
            // kv 表行既可能是 {host, port}，也可能是通用 {name, value}
            let host = row
                .get("host")
                .or_else(|| row.get("name"))
                .and_then(Value::as_str);
            if let Some(host) = host {
                let port = row
                    .get("port")
                    .or_else(|| row.get("value"))
                    .and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
                    })
                    .filter(|port| (1..=65535).contains(port))
                    .unwrap_or(u64::from(DEFAULT_PORT)) as u16;
                push(host, port);
            }
        }
    }
    if nodes.is_empty() {
        return Err(DbError::Connection("未填写主机地址".into()));
    }
    Ok(nodes)
}

/// DB 编号：优先 `extra.db` / `extra.db_index` / 参数表 db，
/// 其次 `database` 里的数字。
pub fn db_index(p: &ConnectionParams) -> u8 {
    if let Some(db) = p
        .extra
        .get("db")
        .or_else(|| p.extra.get("db_index"))
        .and_then(Value::as_u64)
        .filter(|db| *db <= u64::from(u8::MAX))
    {
        return db as u8;
    }
    if let Some((_, value)) = p
        .params_table()
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("db"))
    {
        if let Ok(db) = value.trim().parse::<u8>() {
            return db;
        }
    }
    p.database
        .as_deref()
        .and_then(|d| d.trim().trim_start_matches("db").parse::<u8>().ok())
        .unwrap_or(0)
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn node_url(
    p: &ConnectionParams,
    host: &str,
    port: u16,
    username: Option<&str>,
    password: Option<&str>,
    db: Option<u8>,
    include_password: bool,
) -> String {
    let ssl = p.ssl_config(false);
    let scheme = if ssl.enabled { "rediss" } else { "redis" };
    let mut url = format!("{scheme}://");
    match (username.filter(|u| !u.is_empty()), password) {
        (Some(user), Some(pwd)) => {
            let pwd = if include_password {
                percent_encode(pwd)
            } else {
                "******".to_string()
            };
            url.push_str(&format!("{}:{pwd}@", percent_encode(user)));
        }
        (None, Some(pwd)) => {
            let pwd = if include_password {
                percent_encode(pwd)
            } else {
                "******".to_string()
            };
            url.push_str(&format!(":{pwd}@"));
        }
        (Some(user), None) => url.push_str(&format!("{}@", percent_encode(user))),
        (None, None) => {}
    }
    if host.contains(':') && !host.starts_with('[') {
        url.push_str(&format!("[{host}]"));
    } else {
        url.push_str(host);
    }
    url.push_str(&format!(":{port}"));
    if let Some(db) = db {
        url.push_str(&format!("/{db}"));
    }
    if ssl.enabled && ssl.verify == lm_db::SslVerify::RequiredNoVerify {
        // redis crate 的不校验标记是 URL fragment；带 db 时 /<db>#insecure，
        // 无 db 时需 /#insecure（否则 fragment 前无路径）。
        url.push_str(if db.is_some() { "#insecure" } else { "/#insecure" });
    }
    url
}

/// 由连接参数拼 Redis URL（纯函数，可单测）。密码默认打码。
/// 哨兵/集群模式返回第一种子节点 URL（展示用）。
pub fn build_url(p: &ConnectionParams, include_password: bool) -> Result<String> {
    if let Some(url) = p.extra_str("url").or_else(|| p.extra_str("uri")) {
        if p.transport_needed()? {
            return Err(DbError::Unsupported(
                "Redis extra.url 完整连接串与 SSH 隧道/代理不能组合（串内主机无法经转发改写），请改用主机/端口字段".into(),
            ));
        }
        return Ok(url.to_string());
    }
    let host = p.require_host()?;
    Ok(node_url(
        p,
        host,
        p.port_or(DEFAULT_PORT),
        p.username.as_deref(),
        p.password.as_deref(),
        Some(db_index(p)),
        include_password,
    ))
}

/// SSL 证书材料（CA/客户端证书路径读文件）；无证书返回 None。
pub(crate) fn tls_certificates(p: &ConnectionParams) -> Result<Option<redis::TlsCertificates>> {
    let ssl = p.ssl_config(false);
    if !ssl.enabled {
        return Ok(None);
    }
    // 不支持的口令先于文件存在性报错：文件还没填对时也先说清口令这条路不通
    if ssl.key_password.is_some() {
        return Err(DbError::Unsupported(
            "Redis 驱动（rustls）不支持加密的 Client Key 口令，请先解密私钥文件后使用".into(),
        ));
    }
    if ssl.cert.is_some() != ssl.key.is_some() {
        return Err(DbError::Connection(
            "Redis Client Cert 与 Client Key 必须成对填写".into(),
        ));
    }
    if ssl.ca.is_none() && ssl.cert.is_none() {
        return Ok(None);
    }
    ssl.check_cert_files("Redis")?;
    let read = |path: &str, what: &str| {
        std::fs::read(path)
            .map_err(|e| DbError::Connection(format!("Redis 读取 {what} 失败 {path}: {e}")))
    };
    Ok(Some(redis::TlsCertificates {
        client_tls: match (&ssl.cert, &ssl.key) {
            (Some(cert), Some(key)) => Some(redis::ClientTlsConfig {
                client_cert: read(cert, "Client Cert")?,
                client_key: read(key, "Client Key")?,
            }),
            _ => None,
        },
        root_cert: match &ssl.ca {
            Some(ca) => Some(read(ca, "CA 证书")?),
            None => None,
        },
    }))
}

/// 统一连接类型：单机/哨兵为 MultiplexedConnection，集群为
/// ClusterConnection；都实现 ConnectionLike，命令层无感知。
#[derive(Clone)]
pub(crate) enum RedisConn {
    Single(MultiplexedConnection),
    Cluster(redis::cluster_async::ClusterConnection),
}

impl ConnectionLike for RedisConn {
    fn req_packed_command<'a>(
        &'a mut self,
        cmd: &'a redis::Cmd,
    ) -> redis::RedisFuture<'a, RedisValue> {
        match self {
            RedisConn::Single(conn) => conn.req_packed_command(cmd),
            RedisConn::Cluster(conn) => conn.req_packed_command(cmd),
        }
    }

    fn req_packed_commands<'a>(
        &'a mut self,
        cmd: &'a redis::Pipeline,
        offset: usize,
        count: usize,
    ) -> redis::RedisFuture<'a, Vec<RedisValue>> {
        match self {
            RedisConn::Single(conn) => conn.req_packed_commands(cmd, offset, count),
            RedisConn::Cluster(conn) => conn.req_packed_commands(cmd, offset, count),
        }
    }

    fn get_db(&self) -> i64 {
        match self {
            RedisConn::Single(conn) => conn.get_db(),
            RedisConn::Cluster(conn) => conn.get_db(),
        }
    }
}

/// 连接缓存（按连接 id/参数指纹复用）。
pub(crate) static CONN_CACHE: std::sync::LazyLock<ConnCache<RedisConn>> =
    std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存连接（连接被删改、连接出错时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
    CONN_CACHE.evict(p)
}

/// 清空全部缓存连接（切换连接库时调用）。
pub fn clear_connection_cache() {
    CONN_CACHE.clear()
}

pub(crate) async fn connect(p: &ConnectionParams) -> Result<RedisConn> {
    connect_inner(p, true).await
}

/// 独立新连接（会话用，不进缓存共享）。
pub(crate) async fn connect_fresh(p: &ConnectionParams) -> Result<RedisConn> {
    connect_inner(p, false).await
}

async fn connect_inner(p: &ConnectionParams, use_cache: bool) -> Result<RedisConn> {
    p.ensure_transport_resolved("Redis")?;
    // 参数表：仅 db 可下发，其余明确报错
    p.validated_params("Redis", &["db"])?;
    if let Some(encoding) = p.config_encoding() { lm_db::validate_encoding(&encoding)?; }
    let mode = redis_mode(p)?;
    if mode != RedisMode::Single && p.transport_needed()? && !p.transport_resolved() {
        return Err(DbError::Unsupported(
            "Redis 哨兵/集群模式与 SSH 隧道/代理组合需要应用层先建动态隧道并给出节点地址改写表（extra.transport_node_map）".into(),
        ));
    }
    if mode == RedisMode::Sentinel && p.transport_resolved() {
        // 哨兵经转发查询主节点，地址经改写表映射后直连转发口
        return connect_sentinel_via_map(p).await;
    }
    if mode == RedisMode::Cluster && p.transport_resolved() && node_map(p).is_empty() {
        return Err(DbError::Unsupported(
            "Redis 集群经隧道需要 extra.transport_node_map 给出全部主节点改写地址（CLUSTER SLOTS/MOVED 返回真实地址，无改写表会绕过转发）".into(),
        ));
    }
    if mode == RedisMode::Cluster && db_index(p) != 0 {
        return Err(DbError::Connection(
            "Redis 集群模式只能使用 db0，请把数据库编号改为 0".into(),
        ));
    }
    if use_cache {
        if let Some(mut conn) = CONN_CACHE.get(p) {
            // 缓存连接可能已死（服务端重启、连接被服务端杀、创建它的
            // runtime 已退出）：复用前 PING 校验，失败失效并落到下方
            // 重连。否则死连接会在空闲 TTL 内一直报 broken pipe
            // （真服务矩阵 live_smoke 双测试同进程复现）。
            let ping = tokio::time::timeout(
                Duration::from_secs(2),
                redis::cmd("PING").query_async::<String>(&mut conn),
            )
            .await;
            if matches!(ping, Ok(Ok(ref pong)) if pong == "PONG") {
                return Ok(conn);
            }
            CONN_CACHE.evict(p);
        }
    }
    let timeout = timeout_of(p);
    let config = redis::AsyncConnectionConfig::new()
        .set_connection_timeout(timeout)
        .set_response_timeout(timeout);
    let certs = tls_certificates(p)?;
    let ssl = p.ssl_config(false);
    let conn = match mode {
        RedisMode::Single => {
            let url = build_url(p, true)?;
            let client = match &certs {
                Some(certs) => redis::Client::build_with_tls(url.as_str(), certs.clone()),
                None => redis::Client::open(url.as_str()),
            }
            .map_err(|e| DbError::Connection(format!("解析 Redis URL 失败: {e}")))?;
            RedisConn::Single(
                client
                    .get_multiplexed_async_connection_with_config(&config)
                    .await
                    .map_err(|e| DbError::Connection(format!("连接 Redis 失败: {e}")))?,
            )
        }
        RedisMode::Sentinel => {
            let service_name = cfg_str(p, "sentinelName")
                .or_else(|| p.extra_str("sentinel_master").map(str::to_string))
                .ok_or_else(|| {
                    DbError::Connection(
                        "Redis 哨兵模式未填主节点名称（高级页「主节点名称」，如 mymaster）".into(),
                    )
                })?;
            // 常规账号/密码 = 哨兵节点认证；主节点用户/密码 = 数据节点
            // 认证，未填时回退常规账号/密码。
            let master_user = cfg_str(p, "sentinelUser").or_else(|| {
                p.username
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(str::to_string)
            });
            let master_pass = p
                .config()
                .get("sentinelPassword")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .or_else(|| p.password.clone());
            let addrs: Vec<redis::ConnectionAddr> = seed_nodes(p)?
                .into_iter()
                .map(|(host, port)| {
                    if ssl.enabled {
                        redis::ConnectionAddr::TcpTls {
                            host,
                            port,
                            insecure: ssl.verify == lm_db::SslVerify::RequiredNoVerify,
                            tls_params: None,
                        }
                    } else {
                        redis::ConnectionAddr::Tcp(host, port)
                    }
                })
                .collect();
            let mut builder = redis::sentinel::SentinelClientBuilder::new(
                addrs,
                service_name,
                redis::sentinel::SentinelServerType::Master,
            )
            .map_err(|e| DbError::Connection(format!("构建 Redis 哨兵客户端失败: {e}")))?
            .set_client_to_redis_db(i64::from(db_index(p)));
            if let Some(user) = &master_user {
                builder = builder.set_client_to_redis_username(user.clone());
            }
            if let Some(pass) = &master_pass {
                builder = builder.set_client_to_redis_password(pass.clone());
            }
            if let Some(user) = p.username.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                builder = builder.set_client_to_sentinel_username(user.to_string());
            }
            if let Some(pass) = &p.password {
                builder = builder.set_client_to_sentinel_password(pass.clone());
            }
            if ssl.enabled {
                let tls_mode = if ssl.verify == lm_db::SslVerify::RequiredNoVerify {
                    redis::TlsMode::Insecure
                } else {
                    redis::TlsMode::Secure
                };
                builder = builder
                    .set_client_to_redis_tls_mode(tls_mode)
                    .set_client_to_sentinel_tls_mode(tls_mode);
                if let Some(certs) = &certs {
                    builder = builder
                        .set_client_to_redis_certificates(certs.clone())
                        .set_client_to_sentinel_certificates(certs.clone());
                }
            }
            let mut sentinel = builder
                .build()
                .map_err(|e| DbError::Connection(format!("构建 Redis 哨兵客户端失败: {e}")))?;
            RedisConn::Single(
                sentinel
                    .get_async_connection_with_config(&config)
                    .await
                    .map_err(|e| {
                        DbError::Connection(format!(
                            "经哨兵连接 Redis 主节点失败（检查哨兵地址/主节点名称/认证）: {e}"
                        ))
                    })?,
            )
        }
        RedisMode::Cluster => {
            let nodes: Vec<String> = seed_nodes(p)?
                .into_iter()
                .map(|(host, port)| rewrite_node(p, &host, port))
                .map(|(host, port)| {
                    node_url(
                        p,
                        &host,
                        port,
                        p.username.as_deref(),
                        p.password.as_deref(),
                        None,
                        true,
                    )
                })
                .collect();
            let mut builder = redis::cluster::ClusterClientBuilder::new(nodes)
                .connection_timeout(timeout)
                .response_timeout(timeout);
            if ssl.enabled {
                builder = builder.tls(if ssl.verify == lm_db::SslVerify::RequiredNoVerify {
                    redis::TlsMode::Insecure
                } else {
                    redis::TlsMode::Secure
                });
                if let Some(certs) = &certs {
                    builder = builder.certs(certs.clone());
                }
            }
            let client = builder
                .build()
                .map_err(|e| DbError::Connection(format!("构建 Redis 集群客户端失败: {e}")))?;
            RedisConn::Cluster(client.get_async_connection().await.map_err(|e| {
                DbError::Connection(format!(
                    "连接 Redis 集群失败（检查种子节点/认证/集群状态）: {e}"
                ))
            })?)
        }
    };
    if use_cache {
        Ok(CONN_CACHE.insert(p, conn))
    } else {
        Ok(conn)
    }
}


/// 批量取 TYPE+TTL：单机/哨兵走 pipeline 一次往返；集群 pipeline
/// 跨槽会被 redis crate 直接拒绝（CrossSlot），逐个发。单键失败
/// 记 ("none", -2)，调用方按已消失跳过/展示。
pub(crate) async fn type_ttl_batch(
    conn: &mut RedisConn,
    keys: &[String],
) -> Result<Vec<(String, i64)>> {
    if matches!(conn, RedisConn::Cluster(_)) {
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            let kind: String = redis::cmd("TYPE")
                .arg(key)
                .query_async(&mut *conn)
                .await
                .unwrap_or_else(|_| "none".into());
            let ttl: i64 = if kind == "none" {
                -2
            } else {
                redis::cmd("TTL")
                    .arg(key)
                    .query_async(&mut *conn)
                    .await
                    .unwrap_or(-2)
            };
            out.push((kind, ttl));
        }
        return Ok(out);
    }
    let mut pipe = redis::pipe();
    for key in keys {
        pipe.cmd("TYPE").arg(key);
        pipe.cmd("TTL").arg(key);
    }
    let replies: Vec<RedisValue> = pipe.query_async(conn).await.map_err(query_err)?;
    Ok(keys
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let kind = match replies.get(i * 2) {
                Some(RedisValue::BulkString(b)) => String::from_utf8_lossy(b).into_owned(),
                Some(RedisValue::SimpleString(s)) => s.clone(),
                _ => "none".to_string(),
            };
            let ttl = match replies.get(i * 2 + 1) {
                Some(RedisValue::Int(n)) => *n,
                _ => -2,
            };
            (kind, ttl)
        })
        .collect())
}

/// 节点地址改写表：extra.transport_node_map = {"真实host:port": "转发host:port"}。
pub(crate) fn node_map(p: &ConnectionParams) -> std::collections::HashMap<String, (String, u16)> {
    let mut out = std::collections::HashMap::new();
    if let Some(map) = p.extra.get("transport_node_map").and_then(Value::as_object) {
        for (real, forwarded) in map {
            if let Some(text) = forwarded.as_str() {
                if let Some((host, port)) = text.rsplit_once(':') {
                    if let Ok(port) = port.trim().parse::<u16>() {
                        out.insert(real.clone(), (host.trim().to_string(), port));
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn rewrite_node(
    p: &ConnectionParams,
    host: &str,
    port: u16,
) -> (String, u16) {
    node_map(p)
        .get(&format!("{host}:{port}"))
        .cloned()
        .unwrap_or_else(|| (host.to_string(), port))
}

/// 哨兵 + 隧道：经转发口问哨兵主节点地址，改写后连主节点转发口。
async fn connect_sentinel_via_map(p: &ConnectionParams) -> Result<RedisConn> {
    let service_name = cfg_str(p, "sentinelName")
        .or_else(|| p.extra_str("sentinel_master").map(str::to_string))
        .ok_or_else(|| {
            DbError::Connection("Redis 哨兵模式未填主节点名称".into())
        })?;
    let timeout = timeout_of(p);
    let config = redis::AsyncConnectionConfig::new()
        .set_connection_timeout(timeout)
        .set_response_timeout(timeout);
    let mut last_err: Option<DbError> = None;
    for (host, port) in seed_nodes(p)? {
        let (host, port) = rewrite_node(p, &host, port);
        let url = node_url(p, &host, port, p.username.as_deref(), p.password.as_deref(), None, true);
        let sentinel_client = match redis::Client::open(url.as_str()) {
            Ok(client) => client,
            Err(e) => {
                last_err = Some(DbError::Connection(e.to_string()));
                continue;
            }
        };
        let mut sentinel_conn = match sentinel_client
            .get_multiplexed_async_connection_with_config(&config)
            .await
        {
            Ok(conn) => conn,
            Err(e) => {
                last_err = Some(DbError::Connection(format!("连接哨兵失败: {e}")));
                continue;
            }
        };
        let master: std::result::Result<Vec<String>, _> = redis::cmd("SENTINEL")
            .arg("get-master-addr-by-name")
            .arg(&service_name)
            .query_async(&mut sentinel_conn)
            .await;
        let master = match master {
            Ok(master) if master.len() == 2 => master,
            Ok(_) => {
                last_err = Some(DbError::Connection(format!(
                    "哨兵未找到主节点 {service_name}"
                )));
                continue;
            }
            Err(e) => {
                last_err = Some(DbError::Connection(format!("哨兵查询主节点失败: {e}")));
                continue;
            }
        };
        let master_port: u16 = master[1].parse().unwrap_or(DEFAULT_PORT);
        let (master_host, master_port) = rewrite_node(p, &master[0], master_port);
        if master_host == master[0] && master_port == master[1].parse().unwrap_or(DEFAULT_PORT)
            && !node_map(p).contains_key(&format!("{}:{}", master[0], master[1]))
        {
            return Err(DbError::Unsupported(format!(
                "哨兵主节点 {}:{} 不在 transport_node_map 改写表中，无法经隧道连接",
                master[0], master[1]
            )));
        }
        let master_user = cfg_str(p, "sentinelUser").or_else(|| {
            p.username.as_deref().map(str::trim).filter(|u| !u.is_empty()).map(str::to_string)
        });
        let master_pass = p
            .config()
            .get("sentinelPassword")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or_else(|| p.password.clone());
        let url = node_url(
            p,
            &master_host,
            master_port,
            master_user.as_deref(),
            master_pass.as_deref(),
            Some(db_index(p)),
            true,
        );
        let client = redis::Client::open(url.as_str())
            .map_err(|e| DbError::Connection(format!("解析 Redis URL 失败: {e}")))?;
        let conn = client
            .get_multiplexed_async_connection_with_config(&config)
            .await
            .map_err(|e| DbError::Connection(format!("经隧道连接 Redis 主节点失败: {e}")))?;
        return Ok(RedisConn::Single(conn));
    }
    Err(last_err.unwrap_or_else(|| DbError::Connection("哨兵节点不可达".into())))
}
