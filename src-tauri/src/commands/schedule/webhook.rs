use super::*;

// ---------- S18 Webhook 监听：完整读 body / 去重 / 卸载 / 状态区分 ----------
pub(crate) const WEBHOOK_MAX_BODY: usize = 256 * 1024;
pub(crate) const WEBHOOK_MAX_HEADER: usize = 16 * 1024;
pub(crate) const WEBHOOK_READ_TIMEOUT_SECS: u64 = 10;
#[derive(Debug, PartialEq)]
pub(crate) enum WebhookParse {
    NeedMore,
    Error(u16, String),
    Ok(WebhookRequest),
}
#[derive(Debug, PartialEq)]
pub(crate) struct WebhookRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: StdHashMap<String, String>,
    pub body: Vec<u8>,
}
/// 增量解析：header 上限、Content-Length 边界、chunked 解码、
/// body 大小上限都在这里判定；数据不全返回 NeedMore 继续读，
/// 不再一次 read(64KB) 就当完整请求。
pub(crate) fn parse_webhook_request(buf: &[u8]) -> WebhookParse {
    let header_end = match buf.windows(4)
        .position(|w| w == b"\r\n\r\n") {
        Some(pos) => pos + 4,
        None => {
            if buf.len() > WEBHOOK_MAX_HEADER {
                return WebhookParse::Error(431, "请求头过大".into());
            }
            return WebhookParse::NeedMore;
        }
    };
    if header_end > WEBHOOK_MAX_HEADER {
        return WebhookParse::Error(431, "请求头过大".into());
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("");
    if method.is_empty() || target.is_empty() {
        return WebhookParse::Error(400, "请求行无效".into());
    }
    if method != "POST" && method != "GET" {
        return WebhookParse::Error(405, "仅支持 GET/POST".into());
    }
    let mut headers: StdHashMap<String, String> = StdHashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                if let Some(prev) = headers.get(&key) {
                    if prev != &val {
                        return WebhookParse::Error(400,
                            "Content-Length 不一致".into());
                    }
                }
            }
            headers.insert(key, val);
        }
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let raw_body = &buf[header_end..];
    let chunked = headers.get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let body = if chunked {
        match decode_chunked(raw_body) {
            Ok(Some(b)) => b,
            Ok(None) => return WebhookParse::NeedMore,
            Err(e) => return WebhookParse::Error(400, e),
        }
    } else if let Some(cl) = headers.get("content-length") {
        let Ok(len) = cl.parse::<usize>() else {
            return WebhookParse::Error(400, "Content-Length 无效".into());
        };
        if len > WEBHOOK_MAX_BODY {
            return WebhookParse::Error(413,
                format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
        }
        if raw_body.len() < len { return WebhookParse::NeedMore; }
        raw_body[..len].to_vec()
    } else if method == "POST" {
        return WebhookParse::Error(411,
            "缺少 Content-Length".into());
    } else {
        Vec::new()
    };
    if body.len() > WEBHOOK_MAX_BODY {
        return WebhookParse::Error(413,
            format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
    }
    WebhookParse::Ok(WebhookRequest { method, path, query, headers, body })
}
pub(super) fn decode_chunked(buf: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(line_end) = buf[pos..].windows(2)
            .position(|w| w == b"\r\n").map(|i| pos + i) else {
            return Ok(None);
        };
        let size_text = String::from_utf8_lossy(&buf[pos..line_end])
            .into_owned();
        let size = usize::from_str_radix(
            size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "chunk 大小无效".to_string())?;
        let data_start = line_end + 2;
        if size == 0 {
            // 终止 chunk 后可跟 trailer，以空行结束；数据不全先等
            if buf.len() < data_start + 2 { return Ok(None); }
            return Ok(Some(out));
        }
        if out.len() + size > WEBHOOK_MAX_BODY {
            return Err(format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
        }
        if buf.len() < data_start + size + 2 { return Ok(None); }
        if &buf[data_start + size..data_start + size + 2] != b"\r\n" {
            return Err("chunk 边界无效".into());
        }
        out.extend_from_slice(&buf[data_start..data_start + size]);
        pos = data_start + size + 2;
    }
}
/// 事件 ID：优先请求头，其次 payload 的 event_id/id 字段。
pub(crate) fn webhook_event_id(req: &WebhookRequest,
    payload: &Value) -> Option<String> {
    for key in ["x-lmdesk-event-id", "x-event-id", "idempotency-key"] {
        if let Some(v) = req.headers.get(key) {
            if !v.trim().is_empty() { return Some(v.trim().to_string()); }
        }
    }
    for key in ["event_id", "id"] {
        if let Some(v) = payload.get(key) {
            if let Some(s) = v.as_str() {
                if !s.trim().is_empty() { return Some(s.trim().to_string()); }
            } else if let Some(n) = v.as_i64() {
                return Some(n.to_string());
            }
        }
    }
    None
}
/// 事件去重登记（纯函数）：同 schedule 同 event_id 第二次返回
/// false；每任务保留最近 200 个事件 ID。
pub(crate) fn claim_webhook_event_value(root: &mut Value,
    schedule_id: &str, event_id: &str, now: i64) -> bool {
    if !root.is_object() { *root = json!({}); }
    let all = root.as_object_mut().expect("object")
        .entry("webhook_events".to_string())
        .or_insert_with(|| json!({}));
    if !all.is_object() { *all = json!({}); }
    let mine = all.as_object_mut().expect("object")
        .entry(schedule_id.to_string()).or_insert_with(|| json!({}));
    if !mine.is_object() { *mine = json!({}); }
    let map = mine.as_object_mut().expect("object");
    if map.contains_key(event_id) { return false; }
    map.insert(event_id.to_string(), json!(now));
    if map.len() > 200 {
        let mut entries: Vec<(i64, String)> = map.iter()
            .map(|(k, v)| (v.as_i64().unwrap_or(0), k.clone())).collect();
        entries.sort();
        for (_, k) in entries.into_iter().take(map.len() - 200) {
            map.remove(&k);
        }
    }
    true
}
pub(super) fn webhook_listeners()
    -> &'static StdMutex<StdHashMap<u16, tokio::task::AbortHandle>> {
    static MAP: OnceLock<StdMutex<StdHashMap<u16, tokio::task::AbortHandle>>> =
        OnceLock::new();
    MAP.get_or_init(|| StdMutex::new(StdHashMap::new())) }
/// 按启用任务的 webhook 端口对账监听器：新端口启动、已禁用/
/// 删除任务的端口卸载（abort），不再只增不减。
pub(super) fn ensure_webhook_listeners<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, pipelines: &[&lm_core::Schedule]) {
    let mut desired = std::collections::HashSet::new();
    for sch in pipelines {
        if let Some(triggers) = spec_of(sch).get("triggers") .and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let port = t.pointer("/config/port") .and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                if port > 0 { desired.insert(port); } } } }
    let mut to_start = Vec::new();
    if let Ok(mut map) = webhook_listeners().lock() {
        let stale: Vec<u16> = map.keys()
            .filter(|p| !desired.contains(p)).copied().collect();
        for port in stale {
            if let Some(handle) = map.remove(&port) {
                handle.abort();
                audit_event(state, "schedule", "webhook_listen_stopped",
                    lm_core::AuditResult::Completed, &port.to_string(),
                    &format!("Webhook 监听 127.0.0.1:{port} 已卸载（无启用任务）"));
            }
        }
        for port in &desired {
            if !map.contains_key(port) { to_start.push(*port); }
        }
    }
    for port in to_start {
        let (app, state) = (app.clone(), state.clone());
        // tokio::spawn 的 JoinHandle 有 abort_handle，禁用时卸载
        let handle = tokio::spawn(async move {
            let listener = match tokio::net::TcpListener::bind( ("127.0.0.1", port)).await { Ok(l) => l, Err(e) => {
                    audit_event(&state, "schedule", "webhook_listen_failed", lm_core::AuditResult::Failed, &port.to_string(),
                        &format!("Webhook 监听 127.0.0.1:{port} 失败：{e}"));
                    if let Ok(mut map) = webhook_listeners().lock() {
                        map.remove(&port);
                    }
                    return; } }; loop {
                let Ok((socket, _)) = listener.accept().await else { break; };
                let (app, state) = (app.clone(), state.clone()); tokio::spawn(async move {
                    handle_webhook_conn(&app, &state, port, socket).await;
                }); } });
        if let Ok(mut map) = webhook_listeners().lock() {
            // 启动期间可能已被卸载对账移除，避免僵尸登记
            if desired.contains(&port) {
                map.insert(port, handle.abort_handle());
            } else {
                handle.abort();
            }
        } } }
pub(super) async fn handle_webhook_conn<R: tauri::Runtime>(app: &tauri::AppHandle<R>,
    state: &AppState, port: u16, mut socket: tokio::net::TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // 总时限内完整读到 Content-Length/chunked 边界
    let read_all = async {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match parse_webhook_request(&buf) {
                WebhookParse::Ok(req) => return Ok(req),
                WebhookParse::Error(status, msg) => {
                    return Err((status, msg));
                }
                WebhookParse::NeedMore => {}
            }
            if buf.len() > WEBHOOK_MAX_HEADER + WEBHOOK_MAX_BODY + 8192 {
                return Err((413, "请求过大".to_string()));
            }
            match socket.read(&mut chunk).await {
                Ok(0) => {
                    // 对端关闭：再解析一次，不完整如实 400
                    return match parse_webhook_request(&buf) {
                        WebhookParse::Ok(req) => Ok(req),
                        WebhookParse::Error(status, msg) => {
                            Err((status, msg))
                        }
                        WebhookParse::NeedMore => Err((400,
                            "请求不完整（body 未读满 Content-Length）"
                                .to_string())),
                    };
                }
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) => return Err((400, format!("读取请求失败：{e}"))),
            }
        }
    };
    let (status, body) = match tokio::time::timeout(
        std::time::Duration::from_secs(WEBHOOK_READ_TIMEOUT_SECS),
        read_all).await {
        Ok(Ok(req)) => handle_webhook(app, state, port, &req),
        Ok(Err((status, msg))) => (status,
            json!({ "ok": false, "status": "error", "error": msg })
                .to_string()),
        Err(_) => (408, json!({ "ok": false, "status": "error",
            "error": "请求读取超时" }).to_string()),
    };
    let resp = format!("HTTP/1.1 {status}\r\nContent-Type: \
        application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = socket.write_all(resp.as_bytes()).await;
    let _ = socket.shutdown().await;
}
pub(super) fn handle_webhook<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, port: u16, req: &WebhookRequest) -> (u16, String) {
    let token_header = req.headers.get("x-lmdesk-token")
        .cloned().unwrap_or_default();
    let token_query = req.query.split('&')
        .find_map(|kv| kv.strip_prefix("token=")) .unwrap_or("").to_string();
    let body_text = String::from_utf8_lossy(&req.body).into_owned();
    let payload: Value = serde_json::from_str(&body_text)
        .unwrap_or_else(|_| json!({ "raw": body_text }));
    let event_id = webhook_event_id(req, &payload);
    let schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    // 含已禁用任务一起匹配，才能把「禁用被跳过」与「无此触发器」
    // 区分开返回，而不是一律 404 或假报 fired
    for sch in schedules.iter().filter(|x| is_pipeline(x)) {
        let spec = spec_of(sch);
        if let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
                if cfg.get("port").and_then(|v| v.as_u64()).unwrap_or(0)
                    != u64::from(port) { continue; }
                let expect_path = { let p = s(&cfg, "path");
                    if p.is_empty() { format!("/hook/{}", sch.id) } else { p } };
                if req.path != expect_path { continue; }
                let expect_token = s(&cfg, "token");
                if !expect_token.is_empty() && token_header != expect_token
                    && token_query != expect_token {
                    return (401, json!({ "ok": false, "status": "error",
                        "error": "token 不匹配" }).to_string()); }
                if !sch.enabled {
                    return (200, json!({ "ok": true, "fired": false,
                        "status": "skipped", "reason": "disabled",
                        "schedule_id": sch.id,
                        "event_id": event_id }).to_string());
                }
                // 事件去重：带 event_id 的重复投递不重复触发；
                // 去重登记落盘失败 fail-closed 返回 503 不触发
                if let Some(eid) = &event_id {
                    let now = now_secs();
                    let (sid, eid2) = (sch.id.clone(), eid.clone());
                    match update_schedule_state(state, |root| {
                        claim_webhook_event_value(root, &sid, &eid2, now)
                    }) {
                        Ok(true) => {}
                        Ok(false) => return (200, json!({ "ok": true,
                            "fired": false, "status": "duplicate",
                            "duplicate": true, "schedule_id": sch.id,
                            "event_id": eid }).to_string()),
                        Err(e) => return (503, json!({ "ok": false,
                            "status": "error",
                            "error": format!("事件去重登记失败，未触发：{e}"),
                            "schedule_id": sch.id,
                            "event_id": eid }).to_string()),
                    }
                }
                let fired = fire_trigger(app, state, sch, "webhook", &cfg,
                    json!({ "webhook": payload, "event_id": event_id }));
                return (200, json!({ "ok": true, "fired": fired,
                    "status": if fired { "fired" } else { "skipped" },
                    "reason": if fired { "" } else { "cooldown" },
                    "schedule_id": sch.id,
                    "event_id": event_id }).to_string()); } } }
    (404, json!({ "ok": false, "status": "error",
        "error": "无匹配的 webhook 触发器" }).to_string()) }
