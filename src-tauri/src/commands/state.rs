//! 命令层分组：state（由 lib.rs 按功能拆分，行为不变）。

use crate::*;


/// 运行中的 MCP 服务句柄（最小 JSON-RPC over HTTP，见 ai_mcp_* 命令）。
pub struct McpHandle {
    pub(crate) port: u16,
    pub(crate) allow_sql: bool,
    pub(crate) allow_terminal: bool,
    /// 鉴权 token（与连接库 secret_setting 里保存的一致；重置时同步更新）。
    pub(crate) token: Arc<Mutex<String>>,
    /// 已 initialize 的会话表（后续请求必须携带有效 Mcp-Session-Id）。
    pub(crate) sessions: McpSessions,
    pub(crate) asset_allowlist: Option<Vec<String>>,
    pub(crate) ssh_mode: String,
    pub(crate) command_allowlist: Vec<String>,
    pub(crate) rate: Arc<Mutex<std::collections::VecDeque<std::time::Instant>>>,
    pub(crate) semaphore: Arc<tokio::sync::Semaphore>,
    pub(crate) shutdown: Arc<std::sync::atomic::AtomicBool>,
}

/// 全局状态：字段均为 Arc，AppState 可 Clone——托盘常驻时窗口隐藏不销毁进程，
/// 隧道（tunnels）/ MCP（mcp）/ 后端健康巡检任务持有同一份状态随进程存活，
/// hide 窗口不影响它们。命令层 State 与 setup 里克隆给巡检任务的是同一批 Arc。
#[derive(Clone)]
pub struct AppState {
    pub(crate) store: Arc<Mutex<Option<AssetStore>>>,
    pub(crate) terminals: Arc<Mutex<HashMap<String, TerminalHandle>>>,
    pub(crate) execs: Arc<Mutex<HashMap<String, lm_docker::ExecWriter>>>,
    /// 运行中的本地终端 PTY 会话：session_id -> 会话（关标签/断开时移除并 kill）。
    pub(crate) local_terminals: Arc<Mutex<HashMap<String, Arc<lm_remote::local_terminal::LocalTerminalSession>>>>,
    /// Docker 客户端缓存：连接 id -> (参数指纹, 客户端)。
    /// SSH 跳板隧道随客户端存活，复用即免每次重建 SSH+转发+ping。
    pub(crate) docker_clients: Arc<Mutex<HashMap<String, (String, Arc<lm_docker::DockerClient>, std::time::Instant)>>>,
    /// SSH 连接缓存：连接 id -> (参数指纹, 连接, 最近使用)，exec/metrics/SFTP/终端共用。
    /// 空闲超过 30 分钟淘汰（下次操作自动重连），见 ssh_conn_state。
    pub(crate) ssh_conns: Arc<Mutex<HashMap<String, (String, Arc<lm_ssh::SshConnection>, std::time::Instant)>>>,
    /// 元数据树缓存（TTL 60 秒，DDL/连接删改时失效）。
    pub(crate) metadata_cache: Arc<lm_db::MetadataCache>,
    /// 运行中的 SSH 隧道：隧道配置 id -> 句柄（停隧道时移除并 stop）。
    pub(crate) tunnels: Arc<Mutex<HashMap<String, lm_ssh::TunnelHandle>>>,
    /// 运行中的 compose 命令取消标志：compose 文件路径 -> 标志。
    pub(crate) compose_cancels: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// 运行中的 AI 对话取消标志：request_id -> 标志。
    pub(crate) ai_cancels: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// 运行中的文件传输取消信号：transfer_id -> 信号（transfer_cancel 置位）。
    pub(crate) transfer_cancels: Arc<Mutex<HashMap<String, lm_ssh::TransferCancel>>>,
    /// 运行中的 MCP 服务（未启动为 None）。
    pub(crate) mcp: Arc<Mutex<Option<McpHandle>>>,
    /// 全量健康检测进行中标志：后端巡检与手动「检测全部」共用，防重复并发探活。
    pub(crate) health_checking_all: Arc<std::sync::atomic::AtomicBool>,
    /// db_execute 并发限制（设置「连接池大小」）：连接键 -> (池大小, 信号量)。
    /// 池大小变更时换新信号量，已在执行的查询仍持旧信号量许可自然收尾。
    pub(crate) db_semaphores: Arc<Mutex<HashMap<String, (usize, Arc<tokio::sync::Semaphore>)>>>,
    /// 数据库 SSH 隧道/代理本地转发注册表：指纹键 -> 转发条目。
    /// 同一连接复用同一本地端口（驱动连接池缓存靠参数指纹，
    /// 端口变化会失效）；连接删改/清缓存时停转发。
    pub(crate) db_transports: Arc<Mutex<HashMap<String, DbTransportEntry>>>,
    /// 资源监控状态（本机采集器/历史库/采样器/远程差分缓存）。
    pub(crate) monitor: MonitorState,
    /// Telnet 长连接会话：session_id -> 会话。
    pub(crate) telnet_sessions: Arc<Mutex<HashMap<String, Arc<lm_remote::sessions::TelnetSession>>>>,
    /// 串口长连接会话：session_id -> 会话。
    pub(crate) serial_sessions: Arc<Mutex<HashMap<String, Arc<lm_remote::sessions::SerialSession>>>>,
    /// Docker 长任务/日志 follow 取消标志：task_id -> 标志。
    pub(crate) docker_task_cancels: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// 隧道监督任务取消标志：tunnel_id -> 标志（手动停止置位防拉起）。
    pub(crate) tunnel_supervisors: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// 传输任务持久化队列（唯一任务存储，重启恢复 interrupted）。
    pub(crate) transfer_queue: Arc<Mutex<lm_transfer::TransferQueue>>,
}

/// 一条数据库本地转发（SSH 隧道和/或代理，链式时两者都有）。
pub(crate) struct DbTransportEntry {
    pub(crate) local_port: u16,
    pub(crate) asset_id: String,
    pub(crate) ssh_asset_id: Option<String>,
    pub(crate) _tunnel: Option<lm_ssh::TunnelHandle>,
    pub(crate) _proxy: Option<lm_db::transport::ProxyForwardHandle>,
    pub(crate) _ssh_conn: Option<Arc<lm_ssh::SshConnection>>,
}

impl AppState {
    pub(crate) fn new() -> Self {
        Self {
            store: Arc::new(Mutex::new(None)),
            terminals: Arc::new(Mutex::new(HashMap::new())),
            execs: Arc::new(Mutex::new(HashMap::new())),
            local_terminals: Arc::new(Mutex::new(HashMap::new())),
            docker_clients: Arc::new(Mutex::new(HashMap::new())),
            ssh_conns: Arc::new(Mutex::new(HashMap::new())),
            tunnels: Arc::new(Mutex::new(HashMap::new())),
            compose_cancels: Arc::new(Mutex::new(HashMap::new())),
            ai_cancels: Arc::new(Mutex::new(HashMap::new())),
            transfer_cancels: Arc::new(Mutex::new(HashMap::new())),
            mcp: Arc::new(Mutex::new(None)),
            health_checking_all: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            db_semaphores: Arc::new(Mutex::new(HashMap::new())),
            db_transports: Arc::new(Mutex::new(HashMap::new())),
            metadata_cache: Arc::new(lm_db::MetadataCache::new()),
            monitor: MonitorState::new(),
            telnet_sessions: Arc::new(Mutex::new(HashMap::new())),
            serial_sessions: Arc::new(Mutex::new(HashMap::new())),
            docker_task_cancels: Arc::new(Mutex::new(HashMap::new())),
            tunnel_supervisors: Arc::new(Mutex::new(HashMap::new())),
            transfer_queue: Arc::new(Mutex::new(load_transfer_queue())),
        }
    }
}

pub(crate) fn store_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("assets.db")
}

pub(crate) fn with_store<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&AssetStore) -> Result<T, String>,
) -> Result<T, String> {
    with_store_state(state.inner(), f)
}

/// 同 with_store，但收 &AppState：后端巡检任务没有命令层 State 时用。
pub(crate) fn with_store_state<T>(
    state: &AppState,
    f: impl FnOnce(&AssetStore) -> Result<T, String>,
) -> Result<T, String> {
    let guard = state.store.lock().map_err(friendly)?;
    let store = guard
        .as_ref()
        .ok_or_else(|| "连接库未解锁，请先输入主密码".to_string())?;
    f(store)
}

/// 错误信息中文友好化：常见英文底层错误（连接拒绝/超时/认证/DNS/TLS 等）
/// 前置中文说明，原始错误保留在括号里便于排查；已是中文可读的原样返回。
/// 错误双语载荷（错误码 + 中文 + 英文）：命令层仍返回中文 String 不变，
/// 需要英文/错误码的调用方（未来前端 i18n）用此转换，见 lm_core::error_i18n。
#[allow(dead_code)]
pub(crate) fn error_bilingual(e: impl std::fmt::Display) -> lm_core::BilingualError {
    lm_core::translate_message(&friendly(e))
}

/// 传输队列持久化路径与加载（running/verifying -> interrupted 可续传）。
pub(crate) fn transfer_queue_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("transfers.json")
}
pub(crate) fn load_transfer_queue() -> lm_transfer::TransferQueue {
    lm_transfer::TransferQueue::load(&transfer_queue_path())
}
pub(crate) fn save_transfer_queue(state: &AppState) {
    if let Ok(queue) = state.transfer_queue.lock() {
        if let Err(e) = queue.save(&transfer_queue_path()) {
            eprintln!("[LmDesk] 传输队列保存失败: {e}");
        }
    }
}

pub(crate) fn friendly(e: impl std::fmt::Display) -> String {
    let msg = e.to_string();
    // 主机密钥结构化错误原样透传，前端解析弹窗（不改写）
    if msg.starts_with("HOST_KEY_UNKNOWN:") || msg.starts_with("HOST_KEY_CHANGED:") {
        return msg;
    }
    let lower = msg.to_lowercase();
    let hint = if lower.contains("connection refused") {
        "连接被拒绝（目标服务未启动或端口不对）"
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "连接或请求超时（检查网络与目标服务状态）"
    } else if lower.contains("no such file or directory") {
        "文件或目录不存在"
    } else if lower.contains("permission denied") {
        "权限不足（检查账号权限或文件权限）"
    } else if lower.contains("password authentication failed")
        || lower.contains("access denied")
        || lower.contains("authentication failed")
        || lower.contains("wrongpass")
        || lower.contains("noauth")
        || lower.contains("login incorrect")
    {
        "认证失败（检查用户名与密码）"
    } else if lower.contains("name or service not known")
        || lower.contains("failed to lookup")
        || lower.contains("nodename nor servname")
        || lower.contains("dns")
    {
        "域名解析失败（检查主机地址与网络）"
    } else if lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("connection closed")
        || lower.contains("unexpected eof")
    {
        "连接被中断（目标服务可能已重启或网络不稳定）"
    } else if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        "TLS/证书错误（检查加密设置与证书）"
    } else if lower.contains("poisoned") {
        "内部状态异常，请重启应用"
    } else if lower.contains("address already in use") {
        "端口已被占用"
    } else {
        return msg;
    };
    format!("{hint}（原始错误：{msg}）")
}

/// FNV-1a 哈希（缓存指纹用，密码不以明文进指纹）。
pub(crate) fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 连接缓存键：有连接 id 用 id，否则用参数指纹（未落盘连接）。
pub(crate) fn asset_cache_key(asset: &Asset, fingerprint: &str) -> String {
    if asset.id.trim().is_empty() {
        format!("params:{fingerprint}")
    } else {
        format!("asset:{}", asset.id)
    }
}

pub(crate) fn ssh_fingerprint(asset: &Asset) -> String {
    let cfg = asset.extra.get("config");
    let cfg_str = |key: &str| {
        cfg.and_then(|c| c.get(key))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
    };
    format!(
        "{}|{}|{}|{:016x}|{}|{:016x}|{}|{}|{}|{}|{:016x}",
        asset.host.as_deref().unwrap_or_default(),
        asset.port.unwrap_or(22),
        asset.username.as_deref().unwrap_or_default(),
        fnv1a(asset.password.as_deref().unwrap_or_default().as_bytes()),
        asset
            .extra
            .get("private_key_path")
            .and_then(|v| v.as_str())
            .unwrap_or_default(),
        fnv1a(
            asset
                .extra
                .get("private_key_pem")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .as_bytes()
        ),
        cfg_str("authMode"),
        cfg_str("credentialId"),
        cfg_str("agentSocket"),
        format!("{:016x}", fnv1a(format!("{:?}{:?}", asset.extra.get("config").and_then(|c| c.get("jumpHosts")), asset.extra.get("config").and_then(|c| c.get("proxyJump"))).as_bytes())),
        fnv1a(cfg_str("mfaCode").as_bytes()),
    )
}

pub(crate) fn docker_fingerprint(asset: &Asset) -> String {
    // DockerParams 含 SSH 凭证，序列化后哈希，不留明文
    let json = serde_json::to_string(&docker_params(asset)).unwrap_or_default();
    format!("{:016x}", fnv1a(json.as_bytes()))
}

/// 取缓存的 SSH 连接：指纹一致且会话存活才复用，否则新建并替换。
pub(crate) async fn ssh_conn(
    state: &State<'_, AppState>,
    asset: &Asset,
) -> Result<Arc<lm_ssh::SshConnection>, String> {
    ssh_conn_state(state.inner(), asset).await
}

pub(crate) async fn ssh_conn_state(
    state: &AppState,
    asset: &Asset,
) -> Result<Arc<lm_ssh::SshConnection>, String> {
    let params = ssh_params_with_settings_state(state, asset)?;
    let fingerprint = format!(
        "{}|timeout={}|keepalive={}",
        ssh_fingerprint(asset),
        params.connect_timeout_secs,
        params.keepalive_interval_secs
    );
    let key = asset_cache_key(asset, &fingerprint);
    if let Ok(mut guard) = state.ssh_conns.lock() {
        // 空闲回收：30 分钟未用的连接淘汰释放（服务端连接数/隧道）
        let now = std::time::Instant::now();
        guard.retain(|_, (_, _, last_used)| {
            now.duration_since(*last_used) < lm_db::CONN_CACHE_IDLE_TTL
        });
        if let Some((stored, conn, last_used)) = guard.get_mut(&key) {
            if *stored == fingerprint && conn.is_alive() {
                *last_used = now;
                return Ok(conn.clone());
            }
        }
    }
    let conn = Arc::new(
        lm_ssh::SshConnection::connect(&params)
            .await
            .map_err(friendly)?,
    );
    if let Ok(mut guard) = state.ssh_conns.lock() {
        guard.insert(key, (fingerprint, conn.clone(), std::time::Instant::now()));
    }
    Ok(conn)
}

/// 取缓存的 Docker 客户端（含 SSH 跳板隧道）：指纹一致且 ping 通才复用，
/// ping 不通（隧道断/daemon 重启）淘汰重连一次。
pub(crate) async fn docker_client_cached(
    state: &AppState,
    asset: &Asset,
) -> Result<Arc<lm_docker::DockerClient>, String> {
    let fingerprint = docker_fingerprint(asset);
    let key = asset_cache_key(asset, &fingerprint);
    let cached = state.docker_clients.lock().ok().and_then(|mut guard| {
        // 空闲回收：30 分钟未用的客户端（含 SSH 跳板隧道）淘汰释放
        let now = std::time::Instant::now();
        guard.retain(|_, (_, _, last_used)| {
            now.duration_since(*last_used) < lm_db::CONN_CACHE_IDLE_TTL
        });
        guard.get(&key).cloned()
    });
    if let Some((stored, client, _)) = cached {
        if stored == fingerprint && client.ping().await.is_ok() {
            if let Ok(mut guard) = state.docker_clients.lock() {
                if let Some(entry) = guard.get_mut(&key) {
                    entry.2 = std::time::Instant::now();
                }
            }
            return Ok(client);
        }
        if let Ok(mut guard) = state.docker_clients.lock() {
            guard.remove(&key);
        }
    }
    let client = Arc::new(
        lm_docker::DockerClient::connect(&docker_params(asset))
            .await
            .map_err(friendly)?,
    );
    if let Ok(mut guard) = state.docker_clients.lock() {
        guard.insert(
            key,
            (fingerprint, client.clone(), std::time::Instant::now()),
        );
    }
    Ok(client)
}

/// 失效某连接的全部缓存连接（Docker/SSH + 对应数据库驱动连接池）。
/// `kind` 为 None 时失效全部驱动（删除连接时种类未知）。
pub(crate) fn evict_asset_caches(state: &State<'_, AppState>, asset_id: &str, kind: Option<AssetKind>) {
    state.metadata_cache.invalidate_asset(asset_id);
    // P01：连接删改后分页列元信息/总数缓存一并失效
    lm_db::invalidate_page_cache_asset(asset_id);
    // DB-07：kind=None 为删除/彻底清除，工作台会话一并失效；
    // 配置变更（Some）走会话指纹校验，有未提交事务时先拦截不静默丢
    if kind.is_none() {
        wb_evict_sessions_for_asset(asset_id);
    }
    // 监控删源清理（MON-03）：远程差分基线/历史节流随连接删改失效
    state.monitor.evict_source(asset_id);
    if !asset_id.trim().is_empty() {
        if let Ok(mut guard) = state.db_transports.lock() {
            guard.retain(|_, e| e.asset_id != asset_id && e.ssh_asset_id.as_deref() != Some(asset_id));
        }
        let key = format!("asset:{asset_id}");
        if let Ok(mut guard) = state.docker_clients.lock() {
            guard.remove(&key);
        }
        if let Ok(mut guard) = state.ssh_conns.lock() {
            guard.remove(&key);
        }
    }
    let params = ConnectionParams {
        asset_id: Some(asset_id.to_string()),
        ..Default::default()
    };
    match kind {
        Some(AssetKind::Mysql) => {
            lm_driver_mysql::evict_cached_connection(&params);
        }
        Some(AssetKind::Postgres) => {
            lm_driver_postgres::evict_cached_connection(&params);
        }
        Some(AssetKind::Sqlite) => {
            lm_driver_sqlite::evict_cached_connection(&params);
        }
        Some(AssetKind::Duckdb) => {
            lm_driver_duckdb::evict_cached_connection(&params);
        }
        Some(AssetKind::SqlServer) => {
            lm_driver_sqlserver::evict_cached_connection(&params);
        }
        Some(AssetKind::Mongo) => {
            lm_driver_mongo::evict_cached_connection(&params);
        }
        Some(AssetKind::Redis) => {
            lm_driver_redis::evict_cached_connection(&params);
        }
        Some(AssetKind::Clickhouse) => {
            lm_driver_clickhouse::evict_cached_connection(&params);
        }
        Some(AssetKind::Elasticsearch) => {
            lm_driver_elasticsearch::evict_cached_connection(&params);
        }
        Some(AssetKind::Cassandra) => {
            lm_driver_cassandra::evict_cached_connection(&params);
        }
        Some(AssetKind::Doris) => {
            lm_driver_doris::evict_cached_connection(&params);
        }
        Some(AssetKind::Starrocks) => {
            lm_driver_starrocks::evict_cached_connection(&params);
        }
        Some(AssetKind::Tdengine) => {
            lm_driver_tdengine::evict_cached_connection(&params);
        }
        Some(_) => {}
        None => {
            lm_driver_mysql::evict_cached_connection(&params);
            lm_driver_postgres::evict_cached_connection(&params);
            lm_driver_sqlite::evict_cached_connection(&params);
            lm_driver_duckdb::evict_cached_connection(&params);
            lm_driver_sqlserver::evict_cached_connection(&params);
            lm_driver_mongo::evict_cached_connection(&params);
            lm_driver_redis::evict_cached_connection(&params);
            lm_driver_clickhouse::evict_cached_connection(&params);
            lm_driver_elasticsearch::evict_cached_connection(&params);
            lm_driver_cassandra::evict_cached_connection(&params);
            lm_driver_doris::evict_cached_connection(&params);
            lm_driver_starrocks::evict_cached_connection(&params);
            lm_driver_tdengine::evict_cached_connection(&params);
        }
    }
}

/// 清空全部连接缓存（解锁/切换连接库、导入连接后调用）。
pub(crate) fn clear_connection_caches(state: &State<'_, AppState>) {
    state.metadata_cache.clear();
    if let Ok(mut guard) = state.db_transports.lock() {
        guard.clear();
    }
    if let Ok(mut guard) = state.docker_clients.lock() {
        guard.clear();
    }
    if let Ok(mut guard) = state.ssh_conns.lock() {
        guard.clear();
    }
    lm_driver_mysql::clear_connection_cache();
    lm_driver_postgres::clear_connection_cache();
    lm_driver_sqlite::clear_connection_cache();
    lm_driver_duckdb::clear_connection_cache();
    lm_driver_sqlserver::clear_connection_cache();
    lm_driver_mongo::clear_connection_cache();
    lm_driver_redis::clear_connection_cache();
    lm_driver_clickhouse::clear_connection_cache();
    lm_driver_elasticsearch::clear_connection_cache();
    lm_driver_cassandra::clear_connection_cache();
    lm_driver_doris::clear_connection_cache();
    lm_driver_starrocks::clear_connection_cache();
    lm_driver_tdengine::clear_connection_cache();
}


/// 数据库默认端口（连接未填端口时转发目标用；与各驱动默认值一致）。
pub(crate) fn db_default_port(kind: AssetKind) -> Option<u16> {
    Some(match kind {
        AssetKind::Mysql | AssetKind::Doris | AssetKind::Starrocks => {
            if matches!(kind, AssetKind::Mysql) { 3306 } else { 9030 }
        }
        AssetKind::Postgres => 5432,
        AssetKind::Redis => 6379,
        AssetKind::Mongo => 27017,
        AssetKind::SqlServer => 1433,
        AssetKind::Elasticsearch => 9200,
        AssetKind::Clickhouse => 8123,
        AssetKind::Tdengine => 6041,
        AssetKind::Cassandra => 9042,
        _ => return None,
    })
}

/// 连接参数转发解析：启用 SSH 隧道和/或代理时建立（或复用）本地
/// 转发，把 host/port 改写为 127.0.0.1:<本地端口> 并标记
/// extra.transport_resolved，驱动据此放行；未启用原样返回。
/// 两者都启用时链式：代理 -> SSH 主机 -> SSH 隧道 -> 数据库。
/// 不支持的组合（本地文件库、Redis 哨兵/集群、Mongo SRV/多节点/
/// 完整连接串、Cassandra 多接触点）明确报错，绝不静默直连。
pub(crate) async fn resolve_db_params(state: &AppState, asset: &Asset) -> Result<ConnectionParams, String> {
    let mut params = ConnectionParams::from(asset);
    // 连接池大小设置真下发驱动池（审计四-24），不再只是并发信号量
    params.pool_size = parse_setting_u64(
        read_global_setting(state, "setting:database/连接/连接池大小").as_deref(),
    )
    .and_then(|n| u32::try_from(n).ok())
    .filter(|n| *n > 0);
    let ssh_id = params.ssh_tunnel_id().map_err(friendly)?;
    let proxy = params.proxy_config().map_err(friendly)?;
    if ssh_id.is_none() && proxy.is_none() {
        return Ok(params);
    }
    let label = asset.kind.as_str();
    if matches!(asset.kind, AssetKind::Sqlite | AssetKind::Duckdb) {
        return Err(format!(
            "{label} 是本地文件库，不支持 SSH 隧道/代理，请关闭高级页隧道与代理页"
        ));
    }
    let cfg = params.config().clone();
    let cfg_str = |k: &str| cfg.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if asset.kind == AssetKind::Redis {
        let mode = cfg_str("redisMode");
        if !mode.is_empty() && mode != "单机" {
            return Err(format!(
                "Redis {mode}模式与 SSH 隧道/代理不能组合（节点发现会绕过转发直连），请改单机模式经转发，或关闭隧道/代理直连{mode}"
            ));
        }
        if params.extra.get("url").and_then(|v| v.as_str()).is_some_and(|u| !u.trim().is_empty()) {
            return Err("Redis extra.url 完整连接串与 SSH 隧道/代理不能组合（串内主机无法经转发改写），请改用主机/端口字段".into());
        }
    }
    if asset.kind == AssetKind::Mongo {
        if cfg.get("srvMode").and_then(|v| v.as_bool()) == Some(true) {
            return Err("MongoDB SRV 模式与 SSH 隧道/代理不能组合（SRV 解析出的节点会绕过转发），请关闭 SRV 改主机/端口经转发".into());
        }
        if cfg.get("clusterNodes").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty()) {
            return Err("MongoDB 集群节点表（多主机）与 SSH 隧道/代理不能组合（其余节点会绕过转发），请只保留单主机经转发".into());
        }
        if params.extra.get("uri").and_then(|v| v.as_str()).is_some_and(|u| !u.trim().is_empty()) {
            return Err("MongoDB extra.uri 完整连接串与 SSH 隧道/代理不能组合（串内主机无法经转发改写），请改用主机/端口字段".into());
        }
    }
    if asset.kind == AssetKind::Cassandra
        && params.extra.get("contact_points").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty())
    {
        return Err("Cassandra extra.contact_points 多接触点与 SSH 隧道/代理不能组合（接触点会绕过转发），请只用主机/端口单接触点经转发".into());
    }
    let target_host = params
        .host
        .clone()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .ok_or_else(|| format!("{label} 连接缺少主机，无法建立隧道/代理转发"))?;
    let target_port = params
        .port
        .filter(|p| *p != 0)
        .or_else(|| db_default_port(asset.kind))
        .ok_or_else(|| format!("{label} 连接缺少端口，无法建立隧道/代理转发"))?;

    // 指纹键：同连接同目标同转发配置复用同一本地端口。
    let proxy_fp = proxy.as_ref().map(|p| {
        format!(
            "{:?}|{}|{}|{}|{:016x}",
            p.mode,
            p.host,
            p.port,
            p.username.as_deref().unwrap_or_default(),
            fnv1a(p.password.as_deref().unwrap_or_default().as_bytes())
        )
    }).unwrap_or_default();
    let key = format!(
        "{}|{}|{}:{}|ssh={}|proxy={}",
        asset_cache_key(asset, &format!("{:016x}", fnv1a(format!("{params:?}").as_bytes()))),
        label,
        target_host,
        target_port,
        ssh_id.as_deref().unwrap_or_default(),
        proxy_fp
    );
    let rewrite = |params: &mut ConnectionParams, local_port: u16| {
        if let Some(obj) = params.extra.as_object_mut() {
            obj.insert("transport_resolved".into(), serde_json::json!(true));
            obj.insert("transport_original_host".into(), serde_json::json!(target_host));
            obj.insert("transport_original_port".into(), serde_json::json!(target_port));
        }
        params.host = Some("127.0.0.1".into());
        params.port = Some(local_port);
    };
    if let Ok(guard) = state.db_transports.lock() {
        if let Some(entry) = guard.get(&key) {
            let local_port = entry.local_port;
            rewrite(&mut params, local_port);
            return Ok(params);
        }
    }

    // 取 SSH 连接资产（隧道时）
    let ssh_asset = match &ssh_id {
        Some(id) => {
            let found = with_store_state(state, |store| {
                store.get(id).map_err(|e| e.to_string())
            })?;
            let found = found.ok_or_else(|| {
                format!("SSH 隧道所选连接不存在（id={id}，可能已被删除），请在高级页重新选择")
            })?;
            if found.kind != AssetKind::Ssh {
                return Err(format!(
                    "SSH 隧道所选连接「{}」不是 SSH 连接（类型 {}），请重新选择",
                    found.name,
                    found.kind.as_str()
                ));
            }
            Some(found)
        }
        None => None,
    };

    let mut entry = DbTransportEntry {
        local_port: 0,
        asset_id: asset.id.clone(),
        ssh_asset_id: ssh_id.clone(),
        _tunnel: None,
        _proxy: None,
        _ssh_conn: None,
    };
    match (&ssh_asset, &proxy) {
        (Some(ssh_asset), Some(proxy)) => {
            // 链式：代理转发到 SSH 主机，SSH 经本地口连入，再隧道到数据库
            let ssh_host = ssh_asset.host.clone().filter(|h| !h.trim().is_empty())
                .ok_or("SSH 隧道连接缺少主机")?;
            let ssh_port = ssh_asset.port.filter(|p| *p != 0).unwrap_or(22);
            lm_db::transport::probe_proxy(proxy, &ssh_host, ssh_port)
                .await
                .map_err(|e| format!("代理预检失败（代理连不上 SSH 主机 {ssh_host}:{ssh_port}）：{}", friendly(e)))?;
            let proxy_fwd = lm_db::transport::start_proxy_forward(proxy, &ssh_host, ssh_port)
                .await
                .map_err(friendly)?;
            let mut ssh_p = ssh_params_with_settings_state(state, ssh_asset)?;
            ssh_p.host = "127.0.0.1".into();
            ssh_p.port = proxy_fwd.local_addr().port();
            let conn = Arc::new(lm_ssh::SshConnection::connect(&ssh_p).await.map_err(|e| {
                format!("经代理连接 SSH 主机 {ssh_host}:{ssh_port} 失败：{}", friendly(e))
            })?);
            let tunnel = conn.clone()
                .start_local_tunnel("127.0.0.1:0", &target_host, target_port)
                .await
                .map_err(|e| format!("SSH 隧道建立失败（目标 {target_host}:{target_port}）：{}", friendly(e)))?;
            entry.local_port = tunnel.local_addr().map(|a| a.port()).unwrap_or(0);
            entry._tunnel = Some(tunnel);
            entry._proxy = Some(proxy_fwd);
            entry._ssh_conn = Some(conn);
        }
        (Some(ssh_asset), None) => {
            let conn = ssh_conn_state(state, ssh_asset).await.map_err(|e| {
                format!("SSH 隧道连接「{}」失败：{e}", ssh_asset.name)
            })?;
            let tunnel = conn.clone()
                .start_local_tunnel("127.0.0.1:0", &target_host, target_port)
                .await
                .map_err(|e| format!("SSH 隧道建立失败（目标 {target_host}:{target_port}）：{}", friendly(e)))?;
            entry.local_port = tunnel.local_addr().map(|a| a.port()).unwrap_or(0);
            entry._tunnel = Some(tunnel);
            entry._ssh_conn = Some(conn);
        }
        (None, Some(proxy)) => {
            lm_db::transport::probe_proxy(proxy, &target_host, target_port)
                .await
                .map_err(|e| format!("代理预检失败（代理连不上目标 {target_host}:{target_port}）：{}", friendly(e)))?;
            let proxy_fwd = lm_db::transport::start_proxy_forward(proxy, &target_host, target_port)
                .await
                .map_err(friendly)?;
            entry.local_port = proxy_fwd.local_addr().port();
            entry._proxy = Some(proxy_fwd);
        }
        (None, None) => unreachable!(),
    }
    if entry.local_port == 0 {
        return Err("本地转发建立失败（未取得本地端口）".into());
    }
    let local_port = entry.local_port;
    if let Ok(mut guard) = state.db_transports.lock() {
        // 并发下已有同键转发则复用先到者，本条目 drop 即停
        if let Some(existing) = guard.get(&key) {
            let existing_port = existing.local_port;
            rewrite(&mut params, existing_port);
            return Ok(params);
        }
        guard.insert(key, entry);
    }
    rewrite(&mut params, local_port);
    Ok(params)
}
