//! 命令层分组：mcp（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

// 最小 MCP 服务：JSON-RPC 2.0 over HTTP（手写 HTTP 解析，tokio TcpListener）。
// 只监听 127.0.0.1；工具按开关暴露：list_assets 恒有，db_query 只读
// 需 allow_sql，ssh_exec 需 allow_terminal。连接信息不含密码。
// 鉴权：每请求必须带 Authorization: Bearer <token>（或 X-Mcp-Token），
// token 随机生成并加密存连接库（secret_setting mcp_token）；Host 必须为
// 本机地址、Origin（若有）必须为本机来源，挡 DNS rebinding 与浏览器
// 跨站 POST；initialize 后发随机 Mcp-Session-Id，后续请求必须携带有效
// 会话。危险终端命令拦截，工具执行 30 秒超时。
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
pub struct McpStatus {
    pub running: bool,
    /// 运行中实际监听端口；未运行时为 None（保存的端口看 config_port）。
    pub port: Option<u16>,
    /// 保存的监听端口（重启/解锁自动恢复时用这个）。
    pub config_port: u16,
    /// 开关是否持久化为启用（解锁连接库后自动恢复启动）。
    pub enabled: bool,
    pub allow_sql: bool,
    pub allow_terminal: bool,
    /// 连接白名单：None=全部暴露，Some=仅这些连接 id。
    pub asset_allowlist: Option<Vec<String>>,
    /// ssh_exec 模式：approval（弹窗审批）/ allowlist（命令前缀白名单）。
    pub ssh_mode: String,
    pub command_allowlist: Vec<String>,
    pub session_count: usize,
    pub sessions: Vec<McpSessionInfo>,
    /// 当前实际暴露的工具名（随开关动态）。
    pub tools: Vec<String>,
}

#[derive(Serialize, Clone)]
pub struct McpSessionInfo {
    pub id_prefix: String,
    pub client: String,
    pub created_ms: i64,
    pub last_seen_ms: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct McpSession {
    pub(crate) client: String,
    pub(crate) created_ms: i64,
    pub(crate) last_seen_ms: i64,
}

pub(crate) fn mcp_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 会话表：id -> 会话（24 小时过期、LRU 淘汰，见 mcp_session_touch）。
pub(crate) type McpSessions = Arc<Mutex<std::collections::HashMap<String, McpSession>>>;
pub(crate) const MCP_SESSION_TTL_MS: i64 = 24 * 3600 * 1000;
pub(crate) const MCP_SESSION_CAP: usize = 64;
/// 速率上限：每分钟请求数（全局，防本地进程滥用）。
pub(crate) const MCP_RATE_PER_MIN: usize = 240;
/// 并发上限：同时执行的请求数。
pub(crate) const MCP_CONCURRENCY: usize = 8;

pub(crate) fn mcp_default_ssh_mode() -> String { "approval".to_string() }

/// MCP 配置持久化键（连接库 settings 表，JSON；不含 token，token 走
/// secret_setting 加密存 mcp_token）。
pub(crate) const MCP_CONFIG_KEY: &str = "mcp_config";
/// MCP 调用记录持久化键（settings 表 JSON 数组，最新在前，封顶条数）。
pub(crate) const MCP_LOG_KEY: &str = "mcp_call_log";
pub(crate) const MCP_LOG_CAP: usize = 200;
pub(crate) const MCP_DEFAULT_PORT: u16 = 18765;

/// 持久化的 MCP 配置：端口 + 两个权限开关 + 是否启用（自动恢复）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct McpConfig {
    pub(crate) port: u16,
    pub(crate) allow_sql: bool,
    pub(crate) allow_terminal: bool,
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) asset_allowlist: Option<Vec<String>>,
    #[serde(default = "mcp_default_ssh_mode")]
    pub(crate) ssh_mode: String,
    #[serde(default)]
    pub(crate) command_allowlist: Vec<String>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            port: MCP_DEFAULT_PORT,
            allow_sql: false,
            allow_terminal: false,
            enabled: false,
            asset_allowlist: None,
            ssh_mode: mcp_default_ssh_mode(),
            command_allowlist: Vec::new(),
        }
    }
}

pub(crate) fn mcp_config_load(store: &AssetStore) -> McpConfig {
    store
        .setting_get(MCP_CONFIG_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<McpConfig>(&raw).ok())
        .map(|mut cfg| {
            if cfg.port == 0 {
                cfg.port = MCP_DEFAULT_PORT;
            }
            cfg
        })
        .unwrap_or_default()
}

pub(crate) fn mcp_config_save_store(store: &AssetStore, config: &McpConfig) -> Result<(), String> {
    let raw = serde_json::to_string(config).map_err(friendly)?;
    store.setting_set(MCP_CONFIG_KEY, &raw).map_err(friendly)
}

/// 连接库未解锁时返回默认配置（设置页仍可展示默认值）。
pub(crate) fn mcp_config_load_state(state: &AppState) -> McpConfig {
    state
        .store
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(mcp_config_load))
        .unwrap_or_default()
}

/// 一条 MCP 调用记录（落连接库持久化，设置页「调用记录」分区展示）。
/// 只记方法/工具/连接/参数摘要/成败/耗时/结果字数，不记结果正文与 token。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct McpCallLog {
    pub id: String,
    pub ts_ms: i64,
    pub method: String,
    pub tool: Option<String>,
    pub asset_id: Option<String>,
    pub asset_name: Option<String>,
    pub summary: String,
    pub ok: bool,
    pub duration_ms: u64,
    pub result_chars: usize,
    #[serde(default)]
    pub client: String,
}

impl McpCallLog {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        method: &str,
        tool: Option<String>,
        asset_id: Option<String>,
        asset_name: Option<String>,
        summary: String,
        ok: bool,
        duration_ms: u64,
        result_chars: usize,
    ) -> Self {
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Self {
            id: mcp_random_hex(8),
            ts_ms,
            method: method.to_string(),
            tool,
            asset_id,
            asset_name,
            summary: summary.chars().take(300).collect(),
            ok,
            duration_ms,
            result_chars,
            client: String::new(),
        }
    }
}

pub(crate) fn mcp_log_load(store: &AssetStore) -> Vec<McpCallLog> {
    store
        .setting_get(MCP_LOG_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<McpCallLog>>(&raw).ok())
        .unwrap_or_default()
}

/// 追加一条调用记录（最新在前，封顶 MCP_LOG_CAP 条，旧的丢弃）。
/// 调用方须已持有 store 锁（AppState.store）以串行化读-改-写。
pub(crate) fn mcp_log_append_store(store: &AssetStore, entry: McpCallLog) -> Result<(), String> {
    let mut logs = mcp_log_load(store);
    logs.insert(0, entry);
    logs.truncate(MCP_LOG_CAP);
    let raw = serde_json::to_string(&logs).map_err(friendly)?;
    store.setting_set(MCP_LOG_KEY, &raw).map_err(friendly)
}

/// 调用记录列表（最新在前，limit 缺省 100、上限 MCP_LOG_CAP）。
#[tauri::command]
pub(crate) fn ai_mcp_log_list(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<McpCallLog>, String> {
    let limit = limit.unwrap_or(100).clamp(1, MCP_LOG_CAP);
    with_store(&state, |s| {
        let mut logs = mcp_log_load(s);
        logs.truncate(limit);
        Ok(logs)
    })
}

/// 清空调用记录，返回清掉的条数。
#[tauri::command]
pub(crate) fn ai_mcp_log_clear(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| {
        let count = mcp_log_load(s).len();
        s.setting_set(MCP_LOG_KEY, "[]").map_err(friendly)?;
        Ok(count)
    })
}

/// 保存 MCP 端口/权限开关（不启动服务；运行中不允许改，先停用）。
/// enabled 状态保持不变：启用过则解锁后仍按新配置自动恢复。
#[tauri::command]
pub(crate) fn ai_mcp_config_save(
    state: State<'_, AppState>,
    port: u16,
    allow_sql: bool,
    allow_terminal: bool,
    asset_allowlist: Option<Option<Vec<String>>>,
    ssh_mode: Option<String>,
    command_allowlist: Option<Vec<String>>,
) -> Result<McpStatus, String> {
    if port == 0 {
        return Err("MCP 端口需在 1–65535 之间".to_string());
    }
    {
        let guard = state.mcp.lock().map_err(friendly)?;
        if guard.is_some() {
            return Err("MCP 服务运行中，改端口或权限前请先停用".to_string());
        }
    }
    with_store(&state, |s| {
        let mut config = mcp_config_load(s);
        config.port = port;
        config.allow_sql = allow_sql;
        config.allow_terminal = allow_terminal;
        if let Some(list) = asset_allowlist { config.asset_allowlist = list; }
        if let Some(mode) = ssh_mode { config.ssh_mode = if mode == "allowlist" { mode } else { mcp_default_ssh_mode() }; }
        if let Some(list) = command_allowlist { config.command_allowlist = list; }
        mcp_config_save_store(s, &config)
    })?;
    Ok(mcp_status_of(state.inner()))
}

/// 生成随机十六进制串（token / 会话 id 用，OsRng）。
pub(crate) fn mcp_random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 读 MCP token，不存在则生成并加密落盘。连接库未解锁时报错
/// （token 必须加密保管，不落明文）。
pub(crate) fn mcp_token_ensure(state: &AppState) -> Result<String, String> {
    with_store_state(state, |s| {
        match s.secret_setting_get("mcp_token").map_err(friendly)? {
            Some(token) if token.trim().len() >= 32 => Ok(token),
            _ => {
                let token = mcp_random_hex(32);
                s.secret_setting_set("mcp_token", &token).map_err(friendly)?;
                Ok(token)
            }
        }
    })
}

/// 取当前 MCP token（设置页显示/复制用；不存在则生成）。
#[tauri::command]
pub(crate) fn ai_mcp_token_get(state: State<'_, AppState>) -> Result<String, String> {
    mcp_token_ensure(state.inner())
}

/// 重置 MCP token：旧 token 立即失效，运行中服务同步更新并清空会话。
#[tauri::command]
pub(crate) fn ai_mcp_token_reset(state: State<'_, AppState>) -> Result<String, String> {
    let token = mcp_random_hex(32);
    with_store(&state, |s| {
        s.secret_setting_set("mcp_token", &token).map_err(friendly)
    })?;
    if let Ok(guard) = state.mcp.lock() {
        if let Some(handle) = guard.as_ref() {
            if let Ok(mut current) = handle.token.lock() {
                *current = token.clone();
            }
            if let Ok(mut sessions) = handle.sessions.lock() {
                sessions.clear();
            }
        }
    }
    Ok(token)
}

/// 常量时间比较（token 校验防时序侧信道）。
pub(crate) fn mcp_token_matches(expected: &str, provided: &str) -> bool {
    let (a, b) = (expected.as_bytes(), provided.as_bytes());
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// 从请求头取某字段（大小写不敏感）。
pub(crate) fn mcp_header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

/// Host 是否本机地址（127.0.0.1 / localhost / [::1]，可带端口）。
pub(crate) fn mcp_host_is_local(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

/// Origin（若有）是否本机来源。
pub(crate) fn mcp_origin_is_local(origin: &str) -> bool {
    let origin = origin.trim().to_ascii_lowercase();
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| {
            origin == *prefix
                || origin
                    .strip_prefix(prefix)
                    .map(|rest| rest.starts_with(':') || rest.starts_with('/'))
                    .unwrap_or(false)
        })
}

/// MCP 请求鉴权：Host/Origin 本机校验 + Bearer token 校验。
/// 返回 Err((HTTP 状态, 说明))。
pub(crate) fn mcp_authorize(headers: &str, expected_token: &str) -> Result<(), (&'static str, String)> {
    match mcp_header(headers, "host") {
        Some(host) if mcp_host_is_local(host) => {}
        _ => {
            return Err((
                "403 Forbidden",
                "Host 不是本机地址，已拒绝（防 DNS rebinding）".to_string(),
            ))
        }
    }
    if let Some(origin) = mcp_header(headers, "origin") {
        if !mcp_origin_is_local(origin) {
            return Err((
                "403 Forbidden",
                "Origin 不是本机来源，已拒绝跨站请求".to_string(),
            ));
        }
    }
    let provided = mcp_header(headers, "authorization")
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            if scheme.eq_ignore_ascii_case("bearer") {
                Some(token.trim())
            } else {
                None
            }
        })
        .or_else(|| mcp_header(headers, "x-mcp-token"));
    match provided {
        Some(token) if mcp_token_matches(expected_token, token) => Ok(()),
        _ => Err((
            "401 Unauthorized",
            "缺少或错误的 MCP token，请在请求头带 Authorization: Bearer <token>（token 在设置 → AI → MCP 查看）"
                .to_string(),
        )),
    }
}

pub(crate) fn mcp_tool_names(allow_sql: bool, allow_terminal: bool) -> Vec<String> {
    let ctx: McpContext = McpContext {
        state: AppState::new(),
        allow_sql,
        allow_terminal,
        assets: Ok(Vec::new()),
        row_limit: 1000,
        ssh_mode: mcp_default_ssh_mode(),
        command_allowlist: Vec::new(),
        app: None,
        client: String::new(),
    };
    mcp_tools(&ctx).iter().filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect()
}

pub(crate) fn mcp_status_of(state: &AppState) -> McpStatus {
    let config = mcp_config_load_state(state);
    let guard = state.mcp.lock().ok();
    match guard.as_ref().and_then(|g| g.as_ref()) {
        Some(h) => {
            let now = mcp_now_ms();
            let mut sessions: Vec<McpSessionInfo> = h.sessions.lock().map(|map| {
                map.iter().filter(|(_, v)| now - v.last_seen_ms < MCP_SESSION_TTL_MS).map(|(id, v)| McpSessionInfo {
                    id_prefix: id.chars().take(8).collect(),
                    client: v.client.clone(),
                    created_ms: v.created_ms,
                    last_seen_ms: v.last_seen_ms,
                }).collect()
            }).unwrap_or_default();
            sessions.sort_by_key(|x| std::cmp::Reverse(x.last_seen_ms));
            McpStatus {
                running: true,
                port: Some(h.port),
                config_port: h.port,
                enabled: true,
                allow_sql: h.allow_sql,
                allow_terminal: h.allow_terminal,
                asset_allowlist: h.asset_allowlist.clone(),
                ssh_mode: h.ssh_mode.clone(),
                command_allowlist: h.command_allowlist.clone(),
                session_count: sessions.len(),
                sessions,
                tools: mcp_tool_names(h.allow_sql, h.allow_terminal),
            }
        }
        None => McpStatus {
            running: false,
            port: None,
            config_port: config.port,
            enabled: config.enabled,
            allow_sql: config.allow_sql,
            allow_terminal: config.allow_terminal,
            asset_allowlist: config.asset_allowlist.clone(),
            ssh_mode: config.ssh_mode.clone(),
            command_allowlist: config.command_allowlist.clone(),
            session_count: 0,
            sessions: Vec::new(),
            tools: mcp_tool_names(config.allow_sql, config.allow_terminal),
        },
    }
}

/// 启动 MCP 服务（port 传 0 自动选空闲端口，实际端口看返回状态）。
/// 启动成功即把端口/权限/启用状态持久化：重启解锁连接库后自动恢复。
#[tauri::command]
pub(crate) async fn ai_mcp_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    port: u16,
    allow_sql: bool,
    allow_terminal: bool,
    asset_allowlist: Option<Option<Vec<String>>>,
    ssh_mode: Option<String>,
    command_allowlist: Option<Vec<String>>,
) -> Result<McpStatus, String> {
    let saved = mcp_config_load_state(state.inner());
    mcp_start_inner(app, state.inner(), port, allow_sql, allow_terminal,
        asset_allowlist.unwrap_or(saved.asset_allowlist),
        ssh_mode.unwrap_or(saved.ssh_mode),
        command_allowlist.unwrap_or(saved.command_allowlist)).await
}

pub(crate) async fn mcp_start_inner<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &AppState,
    port: u16,
    allow_sql: bool,
    allow_terminal: bool,
    asset_allowlist: Option<Vec<String>>,
    ssh_mode: String,
    command_allowlist: Vec<String>,
) -> Result<McpStatus, String> {
    {
        let guard = state.mcp.lock().map_err(friendly)?;
        if let Some(h) = guard.as_ref() {
            return Err(format!(
                "MCP 服务已在运行（端口 {}），请先停止再重新启动",
                h.port
            ));
        }
    }
    // token 加密存连接库：未解锁不启动，避免无鉴权裸奔
    let token = mcp_token_ensure(state)
        .map_err(|e| format!("MCP 启动需要先解锁连接库（token 加密保管）：{e}"))?;
    let token = Arc::new(Mutex::new(token));
    let sessions: McpSessions = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let rate = Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let semaphore = Arc::new(tokio::sync::Semaphore::new(MCP_CONCURRENCY));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| friendly(format!("MCP 服务启动失败（端口 {port}）：{e}")))?;
    let actual_port = listener.local_addr().map_err(friendly)?.port();
    // 持久化端口（自动选口时存实际端口）/权限/启用，保存失败不启动，
    // 避免「以为已持久化、重启却没恢复」。
    with_store_state(state, |store| {
        mcp_config_save_store(
            store,
            &McpConfig {
                port: actual_port,
                allow_sql,
                allow_terminal,
                enabled: true,
                asset_allowlist: asset_allowlist.clone(),
                ssh_mode: ssh_mode.clone(),
                command_allowlist: command_allowlist.clone(),
            },
        )
    })?;
    let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_task = shutdown.clone();
    let token_task = token.clone();
    let sessions_task = sessions.clone();
    let rate_task = rate.clone();
    let semaphore_task = semaphore.clone();
    let allowlist_task = asset_allowlist.clone();
    let ssh_mode_task = ssh_mode.clone();
    let cmd_allow_task = command_allowlist.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            if shutdown_task.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            match tokio::time::timeout(
                std::time::Duration::from_millis(200),
                listener.accept(),
            )
            .await
            {
                Ok(Ok((socket, _))) => {
                    let app_conn = app.clone();
                    let auth = McpAuth {
                        token: token_task.clone(),
                        sessions: sessions_task.clone(),
                        asset_allowlist: allowlist_task.clone(),
                        ssh_mode: ssh_mode_task.clone(),
                        command_allowlist: cmd_allow_task.clone(),
                        rate: rate_task.clone(),
                        semaphore: semaphore_task.clone(),
                    };
                    tauri::async_runtime::spawn(async move {
                        mcp_handle_connection(socket, app_conn, allow_sql, allow_terminal, auth)
                            .await;
                    });
                }
                Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    });
    *state.mcp.lock().map_err(friendly)? = Some(McpHandle {
        port: actual_port,
        allow_sql,
        allow_terminal,
        token,
        sessions,
        shutdown,
        asset_allowlist,
        ssh_mode,
        command_allowlist,
        rate,
        semaphore,
    });
    Ok(mcp_status_of(state))
}

/// 停止 MCP 服务（监听在约 200ms 内关闭、端口释放）。
/// 同时把持久化开关置为停用（端口/权限保留），解锁后不再自动恢复。
#[tauri::command]
pub(crate) fn ai_mcp_stop(state: State<'_, AppState>) -> Result<McpStatus, String> {
    let stopped = state.mcp.lock().map_err(friendly)?.take();
    if let Some(handle) = &stopped {
        handle
            .shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    // 停用落盘失败不挡停止本身（连接库未解锁时无处可存）
    let _ = with_store(&state, |store| {
        let mut config = mcp_config_load(store);
        if let Some(handle) = &stopped {
            config.port = handle.port;
            config.allow_sql = handle.allow_sql;
            config.allow_terminal = handle.allow_terminal;
            config.asset_allowlist = handle.asset_allowlist.clone();
            config.ssh_mode = handle.ssh_mode.clone();
            config.command_allowlist = handle.command_allowlist.clone();
        }
        config.enabled = false;
        mcp_config_save_store(store, &config)
    });
    Ok(mcp_status_of(state.inner()))
}

#[tauri::command]
pub(crate) fn ai_mcp_status(state: State<'_, AppState>) -> Result<McpStatus, String> {
    Ok(mcp_status_of(state.inner()))
}

/// MCP 工具执行上下文：开关 + 本次请求时的连接快照
/// （连接库未解锁时 assets 为 Err，工具返回友好错误）。
pub(crate) struct McpContext<R: tauri::Runtime = tauri::Wry> {
    /// 应用状态（数据库隧道/代理转发解析用，与命令层同一份）。
    pub(crate) state: AppState,
    pub(crate) allow_sql: bool,
    pub(crate) allow_terminal: bool,
    pub(crate) assets: Result<Vec<Asset>, String>,
    /// db_query 结果行数上限（与设置页单次查询上限一致）。
    pub(crate) row_limit: usize,
    pub(crate) ssh_mode: String,
    pub(crate) command_allowlist: Vec<String>,
    pub(crate) app: Option<tauri::AppHandle<R>>,
    pub(crate) client: String,
}

/// MCP 鉴权共享状态：当前 token + 已 initialize 的会话集合。
#[derive(Clone)]
pub(crate) struct McpAuth {
    pub(crate) token: Arc<Mutex<String>>,
    pub(crate) sessions: McpSessions,
    pub(crate) asset_allowlist: Option<Vec<String>>,
    pub(crate) ssh_mode: String,
    pub(crate) command_allowlist: Vec<String>,
    pub(crate) rate: Arc<Mutex<std::collections::VecDeque<std::time::Instant>>>,
    pub(crate) semaphore: Arc<tokio::sync::Semaphore>,
}

/// 清空全部 MCP 会话（设置页手动踢掉所有客户端）。
#[tauri::command]
pub(crate) fn ai_mcp_sessions_clear(state: State<'_, AppState>) -> Result<usize, String> {
    let guard = state.mcp.lock().map_err(friendly)?;
    match guard.as_ref() {
        Some(h) => {
            let mut sessions = h.sessions.lock().map_err(friendly)?;
            let n = sessions.len();
            sessions.clear();
            Ok(n)
        }
        None => Ok(0),
    }
}

/// 测试连接自检：本机对运行中的 MCP 发 initialize + tools/list + ping，
/// 返回每步结果（设置页展示，配错不用去客户端看报错）。
#[tauri::command]
pub(crate) async fn ai_mcp_self_test(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let (port, token) = {
        let guard = state.mcp.lock().map_err(friendly)?;
        let h = guard.as_ref().ok_or("MCP 服务未运行，请先启用")?;
        (h.port, h.token.lock().map(|t| t.clone()).unwrap_or_default())
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(friendly)?;
    let url = format!("http://127.0.0.1:{port}/mcp");
    let mut steps = Vec::new();
    let init = client.post(&url).bearer_auth(&token)
        .header("Accept", "application/json, text/event-stream")
        .json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"LmDesk 自检","version":"1"}}}))
        .send().await.map_err(friendly)?;
    let session = init.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let init_ok = init.status().is_success() && !session.is_empty();
    steps.push(serde_json::json!({"step":"initialize","ok":init_ok,"detail":format!("HTTP {}", init.status())}));
    if !init_ok {
        return Ok(serde_json::json!({"ok":false,"steps":steps}));
    }
    for (id, method) in [(2, "tools/list"), (3, "ping")] {
        let resp = client.post(&url).bearer_auth(&token)
            .header("Mcp-Session-Id", &session)
            .json(&serde_json::json!({"jsonrpc":"2.0","id":id,"method":method}))
            .send().await.map_err(friendly)?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        let detail = if method == "tools/list" {
            format!("{} 个工具", body.pointer("/result/tools").and_then(|t| t.as_array()).map(|a| a.len()).unwrap_or(0))
        } else { format!("HTTP {status}") };
        steps.push(serde_json::json!({"step":method,"ok":status.is_success(),"detail":detail}));
    }
    // 自检会话用完即删，不占会话表
    let _ = client.delete(&url).bearer_auth(&token).header("Mcp-Session-Id", &session).send().await;
    let ok = steps.iter().all(|s| s["ok"].as_bool() == Some(true));
    Ok(serde_json::json!({"ok":ok,"steps":steps}))
}

/// 校验并刷新会话（过期删除、LRU 触摸）；返回客户端名。
pub(crate) fn mcp_session_touch(auth: &McpAuth, session_id: &str) -> Option<String> {
    let now = mcp_now_ms();
    let mut sessions = auth.sessions.lock().ok()?;
    sessions.retain(|_, v| now - v.last_seen_ms < MCP_SESSION_TTL_MS);
    let session = sessions.get_mut(session_id)?;
    session.last_seen_ms = now;
    Some(session.client.clone())
}

/// 新建会话（满员按 last_seen LRU 淘汰最旧，不误踢活跃客户端）。
pub(crate) fn mcp_session_create(auth: &McpAuth, client: String) -> String {
    let session_id = mcp_random_hex(16);
    let now = mcp_now_ms();
    if let Ok(mut sessions) = auth.sessions.lock() {
        sessions.retain(|_, v| now - v.last_seen_ms < MCP_SESSION_TTL_MS);
        while sessions.len() >= MCP_SESSION_CAP {
            let victim = sessions.iter().min_by_key(|(_, v)| v.last_seen_ms).map(|(k, _)| k.clone());
            match victim { Some(v) => { sessions.remove(&v); } None => break }
        }
        sessions.insert(session_id.clone(), McpSession { client, created_ms: now, last_seen_ms: now });
    }
    session_id
}

/// 速率检查：滑动窗口每分钟 MCP_RATE_PER_MIN 次。
pub(crate) fn mcp_rate_ok(auth: &McpAuth) -> bool {
    let now = std::time::Instant::now();
    if let Ok(mut hits) = auth.rate.lock() {
        while hits.front().map(|t| now.duration_since(*t).as_secs() >= 60).unwrap_or(false) {
            hits.pop_front();
        }
        if hits.len() >= MCP_RATE_PER_MIN { return false; }
        hits.push_back(now);
        true
    } else { false }
}

pub(crate) async fn mcp_handle_connection<R: tauri::Runtime>(
    mut socket: tokio::net::TcpStream,
    app: tauri::AppHandle<R>,
    allow_sql: bool,
    allow_terminal: bool,
    auth: McpAuth,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // keep-alive：一条连接循环处理多个请求，直到客户端关闭或要求 close
    let mut buf: Vec<u8> = Vec::new();
    'conn: loop {
        // 读请求头
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if buf.len() > 64 * 1024 { return; }
            let mut tmp = [0u8; 4096];
            match tokio::time::timeout(std::time::Duration::from_secs(30), socket.read(&mut tmp)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return,
                Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let first_line = headers.lines().next().unwrap_or("").to_string();
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let keep_alive = !mcp_header(&headers, "connection")
            .map(|v| v.to_ascii_lowercase().contains("close"))
            .unwrap_or(false);
        let respond = |status: &str, body: &str, extra: &str| {
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: {}\r\n\r\n{body}",
                body.len(),
                if keep_alive { "keep-alive" } else { "close" }
            )
        };
        macro_rules! reply {
            ($status:expr, $body:expr, $extra:expr) => {{
                let _ = socket.write_all(respond($status, $body, $extra).as_bytes()).await;
                buf.drain(..header_end);
                if !keep_alive { return; }
                continue 'conn;
            }};
        }
        if path != "/mcp" && path != "/" {
            reply!("404 Not Found", r#"{"error":"路径不存在，请 POST 到 /mcp"}"#, "");
        }
        // 鉴权（DELETE/GET 也要过）
        let expected_token = auth.token.lock().map(|g| g.clone()).unwrap_or_default();
        if let Err((status, message)) = mcp_authorize(&headers, &expected_token) {
            // 鉴权失败限频落记录（防爆破无痕迹，又不被刷爆：靠速率窗口）
            if mcp_rate_ok(&auth) {
                use tauri::Manager as _;
                let state = app.state::<AppState>();
                let mut entry = McpCallLog::new("auth_failed", None, None, None, message.clone(), false, 0, 0);
                entry.client = "未知客户端".to_string();
                let _ = with_store(&state, |store| mcp_log_append_store(store, entry));
            }
            let body = serde_json::json!({"error": message}).to_string();
            reply!(status, &body, "");
        }
        if method == "GET" {
            // Streamable HTTP：本服务无服务端推送，规范允许 405
            reply!("405 Method Not Allowed", r#"{"error":"本服务不支持 SSE 推送，请用 POST"}"#, "Allow: POST, DELETE\r\n");
        }
        if method == "DELETE" {
            let session_id = mcp_header(&headers, "mcp-session-id").unwrap_or("").to_string();
            let removed = auth.sessions.lock().map(|mut m| m.remove(&session_id).is_some()).unwrap_or(false);
            if removed {
                reply!("200 OK", r#"{"ok":true}"#, "");
            } else {
                reply!("404 Not Found", r#"{"error":"会话不存在"}"#, "");
            }
        }
        if method != "POST" {
            reply!("405 Method Not Allowed", r#"{"error":"MCP 端点只接受 POST/DELETE"}"#, "Allow: POST, DELETE\r\n");
        }
        // 速率 + 并发上限
        if !mcp_rate_ok(&auth) {
            reply!("429 Too Many Requests", r#"{"error":"请求过于频繁，请稍后再试"}"#, "Retry-After: 60\r\n");
        }
        let _permit = match auth.semaphore.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => reply!("429 Too Many Requests", r#"{"error":"并发请求过多，请稍后再试"}"#, "Retry-After: 5\r\n"),
        };
        // 读请求体：Content-Length 或 chunked
        let chunked = mcp_header(&headers, "transfer-encoding")
            .map(|v| v.to_ascii_lowercase().contains("chunked"))
            .unwrap_or(false);
        let body_bytes: Vec<u8>;
        if chunked {
            let mut rest = buf.split_off(header_end);
            let decoded = loop {
                match mcp_decode_chunked(&rest) {
                    Some((body, consumed)) => {
                        buf = rest.split_off(consumed);
                        break Some(body);
                    }
                    None => {
                        if rest.len() > 1024 * 1024 + 64 * 1024 { break None; }
                        let mut tmp = [0u8; 8192];
                        match tokio::time::timeout(std::time::Duration::from_secs(10), socket.read(&mut tmp)).await {
                            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break None,
                            Ok(Ok(n)) => rest.extend_from_slice(&tmp[..n]),
                        }
                    }
                }
            };
            match decoded {
                Some(b) if b.len() <= 1024 * 1024 => body_bytes = b,
                _ => {
                    let _ = socket.write_all(respond("413 Payload Too Large", r#"{"error":"请求体过大或分块编码不完整"}"#, "").as_bytes()).await;
                    return;
                }
            }
        } else {
            let content_length: usize = mcp_header(&headers, "content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if content_length > 1024 * 1024 {
                let _ = socket.write_all(respond("413 Payload Too Large", r#"{"error":"请求体过大"}"#, "").as_bytes()).await;
                return;
            }
            while buf.len() < header_end + content_length {
                let mut tmp = [0u8; 8192];
                match tokio::time::timeout(std::time::Duration::from_secs(10), socket.read(&mut tmp)).await {
                    Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                    Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
                }
            }
            let take = content_length.min(buf.len().saturating_sub(header_end));
            body_bytes = buf[header_end..header_end + take].to_vec();
            buf.drain(..header_end + take);
        }
        let body = String::from_utf8_lossy(&body_bytes).to_string();

        // 方法集合（batch 数组也算）：非 initialize 必须带有效会话
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        let methods: Vec<String> = match &parsed {
            serde_json::Value::Array(items) => items.iter()
                .filter_map(|v| v.get("method").and_then(|m| m.as_str()).map(str::to_string)).collect(),
            v => v.get("method").and_then(|m| m.as_str()).map(|m| vec![m.to_string()]).unwrap_or_default(),
        };
        let has_initialize = methods.iter().any(|m| m == "initialize");
        let needs_session = methods.iter().any(|m| m != "initialize");
        let mut client_name = String::new();
        if needs_session {
            let session_id = mcp_header(&headers, "mcp-session-id").unwrap_or("");
            match mcp_session_touch(&auth, session_id) {
                Some(client) => client_name = client,
                None => {
                    let body = serde_json::json!({
                        "error": "会话无效或已过期，请先 initialize 并在后续请求携带 Mcp-Session-Id"
                    }).to_string();
                    let _ = socket.write_all(respond("404 Not Found", &body, "").as_bytes()).await;
                    if !keep_alive { return; }
                    continue 'conn;
                }
            }
        }
        if has_initialize {
            let info = match &parsed {
                serde_json::Value::Array(items) => items.iter().find(|v| v.get("method").and_then(|m| m.as_str()) == Some("initialize")),
                v => Some(v),
            };
            if let Some(info) = info.and_then(|v| v.pointer("/params/clientInfo")) {
                let name = info.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let version = info.get("version").and_then(|v| v.as_str()).unwrap_or("");
                client_name = format!("{name} {version}").trim().to_string();
            }
        }

        let (assets, row_limit, app_state) = {
            use tauri::Manager as _;
            let state = app.state::<AppState>();
            let all = with_store(&state, |s| s.list(None).map_err(friendly));
            // 连接白名单过滤：未勾选的连接对 MCP 完全不可见
            let filtered = match (&auth.asset_allowlist, all) {
                (Some(list), Ok(items)) => Ok(items.into_iter().filter(|a| list.contains(&a.id)).collect()),
                (_, other) => other,
            };
            (filtered, query_row_limit(&state), state.inner().clone())
        };
        let asset_names: std::collections::HashMap<String, String> = assets
            .as_ref()
            .map(|list| list.iter().map(|a| (a.id.clone(), a.name.clone())).collect())
            .unwrap_or_default();
        let ctx = McpContext {
            state: app_state,
            allow_sql,
            allow_terminal,
            assets,
            row_limit,
            ssh_mode: auth.ssh_mode.clone(),
            command_allowlist: auth.command_allowlist.clone(),
            app: Some(app.clone()),
            client: client_name.clone(),
        };
        let started = std::time::Instant::now();
        let rpc_result = mcp_handle_rpc(&body, &ctx).await;
        // 调用记录：tools/call、resources/read、prompts/get（batch 逐条记）
        if let Some((response, _)) = &rpc_result {
            let bodies: Vec<String> = match &parsed {
                serde_json::Value::Array(items) => items.iter().map(|v| v.to_string()).collect(),
                _ => vec![body.clone()],
            };
            for single in &bodies {
                let method = serde_json::from_str::<serde_json::Value>(single).ok()
                    .and_then(|v| v.get("method").and_then(|m| m.as_str()).map(str::to_string))
                    .unwrap_or_default();
                if matches!(method.as_str(), "tools/call" | "resources/read" | "prompts/get") {
                    let mut entry = mcp_log_entry_for(single, response, &asset_names, started.elapsed());
                    entry.client = client_name.clone();
                    use tauri::Manager as _;
                    let state = app.state::<AppState>();
                    let _ = with_store(&state, |store| mcp_log_append_store(store, entry));
                }
            }
        }
        match rpc_result {
            Some((response, is_initialize)) => {
                let extra = if is_initialize {
                    let session_id = mcp_session_create(&auth, client_name.clone());
                    format!("Mcp-Session-Id: {session_id}\r\n")
                } else { String::new() };
                let _ = socket.write_all(respond("200 OK", &response, &extra).as_bytes()).await;
            }
            None => {
                let _ = socket.write_all(respond("202 Accepted", "", "").as_bytes()).await;
            }
        }
        if !keep_alive { return; }
    }
}

/// 解码 chunked 传输编码：完整时返回 (body, 消耗字节数)，不完整返回 None。
pub(crate) fn mcp_decode_chunked(data: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut body = Vec::new();
    let mut pos = 0usize;
    loop {
        let line_end = data[pos..].windows(2).position(|w| w == b"\r\n")? + pos;
        let size_text = std::str::from_utf8(&data[pos..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        let chunk_start = line_end + 2;
        if size == 0 {
            // 结尾 0 块后跟 CRLF（或 trailer 行，简化：找到空行）
            let mut end = chunk_start;
            loop {
                if data.len() < end + 2 { return None; }
                if &data[end..end + 2] == b"\r\n" { return Some((body, end + 2)); }
                let next = data[end..].windows(2).position(|w| w == b"\r\n")? + end;
                end = next + 2;
            }
        }
        if data.len() < chunk_start + size + 2 { return None; }
        body.extend_from_slice(&data[chunk_start..chunk_start + size]);
        if &data[chunk_start + size..chunk_start + size + 2] != b"\r\n" { return None; }
        pos = chunk_start + size + 2;
        if body.len() > 1024 * 1024 { return Some((body, pos)); }
    }
}
