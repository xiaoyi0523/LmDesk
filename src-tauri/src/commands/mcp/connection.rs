use super::*;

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
