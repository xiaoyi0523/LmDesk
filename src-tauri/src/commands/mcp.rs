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
}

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
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            port: MCP_DEFAULT_PORT,
            allow_sql: false,
            allow_terminal: false,
            enabled: false,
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

pub(crate) fn mcp_status_of(state: &AppState) -> McpStatus {
    let config = mcp_config_load_state(state);
    match state.mcp.lock() {
        Ok(guard) => match guard.as_ref() {
            Some(h) => McpStatus {
                running: true,
                port: Some(h.port),
                config_port: h.port,
                enabled: true,
                allow_sql: h.allow_sql,
                allow_terminal: h.allow_terminal,
            },
            None => McpStatus {
                running: false,
                port: None,
                config_port: config.port,
                enabled: config.enabled,
                allow_sql: config.allow_sql,
                allow_terminal: config.allow_terminal,
            },
        },
        Err(_) => McpStatus {
            running: false,
            port: None,
            config_port: config.port,
            enabled: config.enabled,
            allow_sql: config.allow_sql,
            allow_terminal: config.allow_terminal,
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
) -> Result<McpStatus, String> {
    mcp_start_inner(app, state.inner(), port, allow_sql, allow_terminal).await
}

pub(crate) async fn mcp_start_inner<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &AppState,
    port: u16,
    allow_sql: bool,
    allow_terminal: bool,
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
    let sessions = Arc::new(Mutex::new(std::collections::HashSet::new()));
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
            },
        )
    })?;
    let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_task = shutdown.clone();
    let token_task = token.clone();
    let sessions_task = sessions.clone();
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
pub(crate) struct McpContext {
    /// 应用状态（数据库隧道/代理转发解析用，与命令层同一份）。
    pub(crate) state: AppState,
    pub(crate) allow_sql: bool,
    pub(crate) allow_terminal: bool,
    pub(crate) assets: Result<Vec<Asset>, String>,
    /// db_query 结果行数上限（与设置页单次查询上限一致）。
    pub(crate) row_limit: usize,
}

/// MCP 鉴权共享状态：当前 token + 已 initialize 的会话集合。
#[derive(Clone)]
pub(crate) struct McpAuth {
    pub(crate) token: Arc<Mutex<String>>,
    pub(crate) sessions: Arc<Mutex<std::collections::HashSet<String>>>,
}

pub(crate) async fn mcp_handle_connection<R: tauri::Runtime>(
    mut socket: tokio::net::TcpStream,
    app: tauri::AppHandle<R>,
    allow_sql: bool,
    allow_terminal: bool,
    auth: McpAuth,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // 读请求头
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        match tokio::time::timeout(std::time::Duration::from_secs(10), socket.read(&mut tmp))
            .await
        {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.len() > 64 * 1024 {
                    return;
                }
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            }
        }
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let first_line = headers.lines().next().unwrap_or("").to_string();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let respond = |status: &str, body: &str, extra: &str| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
            body.len()
        )
    };
    if method != "POST" {
        let body = r#"{"error":"MCP 端点只接受 POST"}"#;
        let _ = socket
            .write_all(respond("405 Method Not Allowed", body, "").as_bytes())
            .await;
        return;
    }
    if path != "/mcp" && path != "/" {
        let body = r#"{"error":"路径不存在，请 POST 到 /mcp"}"#;
        let _ = socket
            .write_all(respond("404 Not Found", body, "").as_bytes())
            .await;
        return;
    }
    // 鉴权：Host/Origin 本机校验 + Bearer token（无 token 一律拒绝）
    let expected_token = auth
        .token
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    if let Err((status, message)) = mcp_authorize(&headers, &expected_token) {
        let body = serde_json::json!({"error": message}).to_string();
        let _ = socket
            .write_all(respond(status, &body, "").as_bytes())
            .await;
        return;
    }
    let content_length: usize = headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    if content_length > 1024 * 1024 {
        let body = r#"{"error":"请求体过大"}"#;
        let _ = socket
            .write_all(respond("413 Payload Too Large", body, "").as_bytes())
            .await;
        return;
    }
    while buf.len() < header_end + content_length {
        match tokio::time::timeout(std::time::Duration::from_secs(10), socket.read(&mut tmp))
            .await
        {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = String::from_utf8_lossy(&buf[header_end..]).to_string();

    // 会话校验：initialize 之外必须携带已 initialize 的 Mcp-Session-Id
    let rpc_method = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("method")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let is_initialize = rpc_method == "initialize";
    if !is_initialize {
        let session_id = mcp_header(&headers, "mcp-session-id").unwrap_or("");
        let valid = !session_id.is_empty()
            && auth
                .sessions
                .lock()
                .map(|sessions| sessions.contains(session_id))
                .unwrap_or(false);
        if !valid {
            let body = serde_json::json!({
                "error": "会话无效或已过期，请先 initialize 并在后续请求携带 Mcp-Session-Id"
            })
            .to_string();
            let _ = socket
                .write_all(respond("404 Not Found", &body, "").as_bytes())
                .await;
            return;
        }
    }

    let (assets, row_limit, app_state) = {
        use tauri::Manager as _;
        let state = app.state::<AppState>();
        (
            with_store(&state, |s| s.list(None).map_err(friendly)),
            query_row_limit(&state),
            state.inner().clone(),
        )
    };
    // 调用记录：只记 tools/call、resources/read、prompts/get（鉴权/会话
    // 拒绝不落库，防未授权请求刷爆记录；initialize/ping/list 不记）。
    let loggable = matches!(
        rpc_method.as_str(),
        "tools/call" | "resources/read" | "prompts/get"
    );
    let asset_names: std::collections::HashMap<String, String> = assets
        .as_ref()
        .map(|list| {
            list.iter()
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let ctx = McpContext {
        state: app_state,
        allow_sql,
        allow_terminal,
        assets,
        row_limit,
    };
    let started = std::time::Instant::now();
    let rpc_result = mcp_handle_rpc(&body, &ctx).await;
    if loggable {
        if let Some((response, _)) = &rpc_result {
            let entry = mcp_log_entry_for(&body, response, &asset_names, started.elapsed());
            use tauri::Manager as _;
            let state = app.state::<AppState>();
            // 记录失败不影响调用本身；写在回响应之前，客户端收到即已落库
            let _ = with_store(&state, |store| mcp_log_append_store(store, entry));
        }
    }
    match rpc_result {
        Some((response, is_initialize)) => {
            let extra = if is_initialize {
                let session_id = mcp_random_hex(16);
                if let Ok(mut sessions) = auth.sessions.lock() {
                    // C11: 容量满时淘汰一个最旧会话，不清空全部（会话为 HashSet，摘任意一个）
                    if sessions.len() >= 64 {
                        if let Some(victim) = sessions.iter().next().cloned() {
                            sessions.remove(&victim);
                        }
                    }
                    sessions.insert(session_id.clone());
                }
                format!("Mcp-Session-Id: {session_id}\r\n")
            } else {
                String::new()
            };
            let extra = extra.as_str();
            let _ = socket
                .write_all(respond("200 OK", &response, extra).as_bytes())
                .await;
        }
        None => {
            // 通知类消息（无 id）：202 无响应体
            let _ = socket
                .write_all(respond("202 Accepted", "", "").as_bytes())
                .await;
        }
    }
}
