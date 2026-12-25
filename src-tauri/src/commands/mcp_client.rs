//! 外部 MCP client（只读限权）：连接用户在设置里配置的外部 MCP
//! server（Streamable HTTP / stdio），列工具并只读调用。
//! 权限与内置 Agent 同一策略层：已知工具走 lm_ai::classify_tool，
//! 只有 Direct 放行；外部工具看 annotations.readOnlyHint 与名称
//! 动词，写/破坏/含糊一律拦截（fail closed），不给审批绕过——
//! 需要写操作时回外部客户端或应用内既有审批链执行。
//! 配置（含请求头/环境变量值）经 secret_setting 加密落连接库，
//! 前端只拿到请求头名称，永不回传值。每次操作独立 initialize，
//! 不长驻会话；调用前先 tools/list 复核工具注解，防配置漂移。

use crate::*;

pub(crate) const MCP_CLIENT_CONFIG_KEY: &str = "mcp_client_config";
const RPC_TIMEOUT_SECS: u64 = 30;
const RESULT_MAX_CHARS: usize = 200_000;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(crate) struct McpClientServer {
    #[serde(default)]
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) name: String,
    /// http | stdio
    #[serde(default)]
    pub(crate) transport: String,
    #[serde(default)]
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) command: String,
    #[serde(default)]
    pub(crate) args: Vec<String>,
    /// 请求头（仅 http）：值加密保存，前端不可见
    #[serde(default)]
    pub(crate) headers: Vec<McpClientHeader>,
    /// 环境变量（仅 stdio）：值加密保存，前端不可见
    #[serde(default)]
    pub(crate) env: Vec<McpClientHeader>,
    #[serde(default = "default_true")]
    pub(crate) enabled: bool,
}

fn default_true() -> bool { true }

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(crate) struct McpClientHeader {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) value: String,
}

/// 前端视图：请求头/环境变量只给名称，不给值。
#[derive(Serialize, Clone, Debug)]
pub struct McpClientServerView {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub url: String,
    pub command: String,
    pub args: Vec<String>,
    pub header_names: Vec<String>,
    pub env_names: Vec<String>,
    pub enabled: bool,
}

impl From<&McpClientServer> for McpClientServerView {
    fn from(s: &McpClientServer) -> Self {
        Self {
            id: s.id.clone(), name: s.name.clone(),
            transport: s.transport.clone(), url: s.url.clone(),
            command: s.command.clone(), args: s.args.clone(),
            header_names: s.headers.iter().map(|h| h.name.clone()).collect(),
            env_names: s.env.iter().map(|h| h.name.clone()).collect(),
            enabled: s.enabled,
        }
    }
}

fn load_servers(store: &AssetStore) -> Vec<McpClientServer> {
    store.secret_setting_get(MCP_CLIENT_CONFIG_KEY).ok().flatten()
        .and_then(|raw| serde_json::from_str::<Vec<McpClientServer>>(&raw).ok())
        .unwrap_or_default()
}

fn validate_server(s: &McpClientServer) -> Result<(), String> {
    if s.name.trim().is_empty() {
        return Err("外部 MCP 服务名称不能为空".into());
    }
    match s.transport.as_str() {
        "http" => {
            let url = s.url.trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(format!("外部 MCP 服务「{}」的地址需以 http:// 或 https:// 开头", s.name));
            }
        }
        "stdio" => {
            if s.command.trim().is_empty() {
                return Err(format!("外部 MCP 服务「{}」未填启动命令", s.name));
            }
        }
        other => return Err(format!("未知 MCP 传输方式：{other}（http/stdio）")),
    }
    Ok(())
}

/// 配置列表（连接库未解锁时报错，不回退明文）。
#[tauri::command]
pub(crate) fn ai_mcp_client_config_get(
    state: State<'_, AppState>,
) -> Result<Vec<McpClientServerView>, String> {
    with_store(&state, |s| Ok(load_servers(s).iter().map(Into::into).collect()))
}

/// 保存配置全量列表。请求头/环境变量值留空表示保留已存值
/// （按服务 id + 名称匹配），前端永不接触已存值。
#[tauri::command]
pub(crate) fn ai_mcp_client_config_save(
    state: State<'_, AppState>,
    servers: Vec<McpClientServer>,
) -> Result<Vec<McpClientServerView>, String> {
    if servers.len() > 20 {
        return Err("外部 MCP 服务最多配置 20 个".into());
    }
    with_store(&state, |store| {
        let old = load_servers(store);
        let mut out: Vec<McpClientServer> = Vec::new();
        for mut s in servers {
            if s.id.trim().is_empty() {
                s.id = uuid::Uuid::new_v4().to_string();
            }
            if out.iter().any(|x: &McpClientServer| x.id == s.id) {
                return Err(format!("外部 MCP 服务 id 重复：{}", s.id));
            }
            validate_server(&s)?;
            let prev = old.iter().find(|x| x.id == s.id);
            let retain = |items: &mut Vec<McpClientHeader>,
                          prev_items: Option<&Vec<McpClientHeader>>| {
                items.retain(|h| !h.name.trim().is_empty());
                for h in items.iter_mut() {
                    if h.value.is_empty() {
                        if let Some(p) = prev_items
                            .and_then(|list| list.iter().find(|x| x.name == h.name)) {
                            h.value = p.value.clone();
                        }
                    }
                }
            };
            retain(&mut s.headers, prev.map(|p| &p.headers));
            retain(&mut s.env, prev.map(|p| &p.env));
            out.push(s);
        }
        let raw = serde_json::to_string(&out).map_err(friendly)?;
        store.secret_setting_set(MCP_CLIENT_CONFIG_KEY, &raw).map_err(friendly)?;
        Ok(out.iter().map(Into::into).collect())
    })
}

fn find_server(state: &AppState, server_id: &str) -> Result<McpClientServer, String> {
    let server = with_store_state(state, |s| {
        load_servers(s).into_iter().find(|x| x.id == server_id)
            .ok_or_else(|| "外部 MCP 服务不存在，请先在设置中配置".to_string())
    })?;
    if !server.enabled {
        return Err(format!("外部 MCP 服务「{}」已停用", server.name));
    }
    validate_server(&server)?;
    Ok(server)
}

// ---------- 只读权限策略（与内置 Agent 同一策略层） ----------

const WRITE_VERBS: &[&str] = &[
    "create", "update", "delete", "remove", "write", "insert", "drop",
    "execute", "exec", "run", "send", "upload", "move", "copy", "rename",
    "modify", "set", "kill", "restart", "stop", "start", "deploy",
    "publish", "push", "apply", "truncate", "alter", "grant", "revoke",
    "edit", "add", "put", "post", "patch", "destroy", "purge", "clear",
];
const READ_VERBS: &[&str] = &[
    "get", "list", "read", "search", "query", "fetch", "describe",
    "show", "status", "count", "check", "view", "find", "lookup",
    "inspect", "explain", "preview", "export", "download", "info",
];

fn name_tokens(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch == '_' || ch == '-' || ch == '.' || ch == '/' {
            if !cur.is_empty() { tokens.push(cur.to_lowercase()); cur = String::new(); }
        } else if ch.is_ascii_uppercase() && !cur.is_empty()
            && cur.chars().last().map(|c| c.is_ascii_lowercase()).unwrap_or(false) {
            tokens.push(cur.to_lowercase());
            cur = ch.to_string();
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() { tokens.push(cur.to_lowercase()); }
    tokens
}

/// 判定外部工具在只读 client 下是否可调用。返回 (放行, 中文原因)。
/// 已知内置工具名走 classify_tool 同一策略；注解与名称互相制衡，
/// 任一信号指向写操作即拦截，含糊不清同样拦截。
pub(crate) fn classify_external_tool(
    tool: &serde_json::Value,
    args: &serde_json::Value,
) -> (bool, String) {
    let name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if name.is_empty() {
        return (false, "工具缺少名称，已拦截".into());
    }
    // 参数层：SQL/命令文本是写操作时与内置工具同口径拦截
    for key in ["sql", "query", "statement"] {
        if let Some(text) = args.get(key).and_then(|v| v.as_str()) {
            if lm_core::ai_policy::sql_text_is_write(text) {
                return (false, format!("工具 {name} 的 {key} 参数含写 SQL，只读模式已拦截"));
            }
        }
    }
    for key in ["command", "cmd", "shell"] {
        if let Some(text) = args.get(key).and_then(|v| v.as_str()) {
            if lm_core::ai_policy::shell_text_is_write(text) {
                return (false, format!("工具 {name} 的 {key} 参数含写命令，只读模式已拦截"));
            }
        }
    }
    let ann = tool.get("annotations");
    let read_only_hint = ann.and_then(|a| a.get("readOnlyHint")).and_then(|v| v.as_bool());
    let destructive = ann.and_then(|a| a.get("destructiveHint"))
        .and_then(|v| v.as_bool()).unwrap_or(false);
    if destructive {
        return (false, format!("工具 {name} 标注为破坏性操作，只读模式已拦截"));
    }
    let tokens = name_tokens(name);
    let has_write_verb = tokens.iter().any(|t| WRITE_VERBS.contains(&t.as_str()));
    // 已知工具名：与内置 Agent 同一 classify_tool 策略
    match lm_ai::classify_tool(name, args) {
        lm_ai::ApprovalDecision::Direct => {
            if read_only_hint == Some(false) || has_write_verb {
                return (false, format!("工具 {name} 与只读标注冲突，只读模式已拦截"));
            }
            return (true, "内置只读工具策略放行".into());
        }
        lm_ai::ApprovalDecision::Approve(reason) => {
            return (false, format!("工具 {name} 需审批（{reason}），只读模式已拦截"));
        }
        lm_ai::ApprovalDecision::Block(_) => {}
    }
    if read_only_hint == Some(false) {
        return (false, format!("工具 {name} 未标注只读（readOnlyHint=false），只读模式已拦截"));
    }
    if has_write_verb {
        return (false, format!("工具 {name} 名称含写操作动词，只读模式已拦截"));
    }
    if read_only_hint == Some(true) {
        return (true, "服务标注 readOnlyHint=true".into());
    }
    if tokens.iter().any(|t| READ_VERBS.contains(&t.as_str())) {
        return (true, "名称为只读动词且无写信号".into());
    }
    (false, format!("工具 {name} 无法确认只读（无注解且名称含糊），只读模式已拦截"))
}

// ---------- JSON-RPC 传输（http / stdio） ----------

fn rpc_request(id: u64, method: &str, params: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn initialize_params() -> serde_json::Value {
    serde_json::json!({
        "protocolVersion": "2024-11-05",
        "capabilities": {},
        "clientInfo": {"name": "LmDesk", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn rpc_result(resp: &serde_json::Value, method: &str) -> Result<serde_json::Value, String> {
    if let Some(err) = resp.get("error") {
        let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
        return Err(format!("外部 MCP {method} 返回错误：{msg}"));
    }
    resp.get("result").cloned()
        .ok_or_else(|| format!("外部 MCP {method} 响应缺少 result"))
}

/// 解析 HTTP 响应体：纯 JSON / JSON 数组 / SSE（data: 行）都认，
/// 按 id 找对应响应。
fn parse_rpc_body(body: &str, want_id: u64) -> Option<serde_json::Value> {
    let trimmed = body.trim();
    if trimmed.is_empty() { return None; }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        match v {
            serde_json::Value::Array(items) => items.into_iter()
                .find(|item| item.get("id").and_then(|i| i.as_u64()) == Some(want_id)),
            other => Some(other),
        }
    } else {
        let mut found = None;
        for line in trimmed.lines() {
            if let Some(data) = line.trim().strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(data.trim()) {
                    if v.get("id").and_then(|i| i.as_u64()) == Some(want_id) {
                        found = Some(v);
                    }
                }
            }
        }
        found
    }
}

async fn http_rpc(
    server: &McpClientServer,
    requests: &[serde_json::Value],
) -> Result<Vec<serde_json::Value>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(RPC_TIMEOUT_SECS))
        .build().map_err(friendly)?;
    let mut session_id: Option<String> = None;
    let mut out = Vec::new();
    for req in requests {
        let mut builder = client.post(server.url.trim())
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .json(req);
        for h in &server.headers {
            builder = builder.header(h.name.trim(), h.value.as_str());
        }
        if let Some(sid) = &session_id {
            builder = builder.header("Mcp-Session-Id", sid.as_str());
        }
        let resp = builder.send().await
            .map_err(|e| format!("连接外部 MCP 服务「{}」失败：{}", server.name, friendly(e)))?;
        if let Some(sid) = resp.headers().get("mcp-session-id")
            .and_then(|v| v.to_str().ok()) {
            session_id = Some(sid.to_string());
        }
        let status = resp.status();
        let body = resp.text().await.map_err(friendly)?;
        if req.get("id").is_none() {
            continue; // 通知无响应体（202）
        }
        if !status.is_success() {
            return Err(format!("外部 MCP 服务「{}」返回 HTTP {}：{}",
                server.name, status.as_u16(),
                body.chars().take(300).collect::<String>()));
        }
        let want_id = req.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let parsed = parse_rpc_body(&body, want_id)
            .ok_or_else(|| format!("外部 MCP 服务「{}」响应无法解析", server.name))?;
        out.push(parsed);
    }
    Ok(out)
}

fn stdio_rpc(
    server: &McpClientServer,
    requests: &[serde_json::Value],
) -> Result<Vec<serde_json::Value>, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut cmd = std::process::Command::new(server.command.trim());
    cmd.args(&server.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for e in &server.env {
        cmd.env(e.name.trim(), &e.value);
    }
    let mut child = cmd.spawn()
        .map_err(|e| format!("启动外部 MCP 服务「{}」失败：{e}", server.name))?;
    let mut stdin = child.stdin.take().ok_or("外部 MCP 子进程 stdin 不可用")?;
    let stdout = child.stdout.take().ok_or("外部 MCP 子进程 stdout 不可用")?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => { if tx.send(l).is_err() { break; } }
                Err(_) => break,
            }
        }
    });
    let mut out = Vec::new();
    let result = (|| -> Result<(), String> {
        for req in requests {
            writeln!(stdin, "{req}").map_err(|e| format!("写入外部 MCP 子进程失败：{e}"))?;
            stdin.flush().map_err(friendly)?;
            let Some(want_id) = req.get("id").and_then(|v| v.as_u64()) else {
                continue;
            };
            let deadline = std::time::Instant::now()
                + std::time::Duration::from_secs(RPC_TIMEOUT_SECS);
            loop {
                let remain = deadline.saturating_duration_since(std::time::Instant::now());
                if remain.is_zero() {
                    return Err(format!("外部 MCP 服务「{}」响应超时（{RPC_TIMEOUT_SECS} 秒）", server.name));
                }
                match rx.recv_timeout(remain) {
                    Ok(line) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            if v.get("id").and_then(|i| i.as_u64()) == Some(want_id) {
                                out.push(v);
                                break;
                            }
                        }
                    }
                    Err(_) => return Err(format!(
                        "外部 MCP 服务「{}」无响应或已退出", server.name)),
                }
            }
        }
        Ok(())
    })();
    let _ = child.kill();
    let _ = child.wait();
    result?;
    Ok(out)
}

async fn rpc_sequence(
    server: &McpClientServer,
    tail: Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let mut requests = vec![
        rpc_request(1, "initialize", initialize_params()),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    requests.extend(tail);
    if server.transport == "stdio" {
        let server = server.clone();
        tokio::task::spawn_blocking(move || stdio_rpc(&server, &requests))
            .await.map_err(friendly)?
    } else {
        http_rpc(server, &requests).await
    }
}

async fn list_tools(server: &McpClientServer) -> Result<Vec<serde_json::Value>, String> {
    let responses = rpc_sequence(server,
        vec![rpc_request(2, "tools/list", serde_json::json!({}))]).await?;
    let init = responses.first().ok_or("外部 MCP initialize 无响应")?;
    rpc_result(init, "initialize")?;
    let listed = responses.get(1).ok_or("外部 MCP tools/list 无响应")?;
    let result = rpc_result(listed, "tools/list")?;
    Ok(result.get("tools").and_then(|v| v.as_array()).cloned().unwrap_or_default())
}

#[derive(Serialize, Clone, Debug)]
pub struct McpClientToolView {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub read_only: bool,
    pub policy_reason: String,
}

/// 连接外部服务并列工具，附只读策略判定（不执行任何工具）。
#[tauri::command]
pub(crate) async fn ai_mcp_client_tools(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<Vec<McpClientToolView>, String> {
    let server = find_server(state.inner(), &server_id)?;
    let tools = list_tools(&server).await?;
    Ok(tools.iter().map(|tool| {
        let (read_only, policy_reason) =
            classify_external_tool(tool, &serde_json::json!({}));
        McpClientToolView {
            name: tool.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
            description: tool.get("description").and_then(|v| v.as_str())
                .unwrap_or("").chars().take(500).collect(),
            input_schema: tool.get("inputSchema").cloned()
                .unwrap_or_else(|| serde_json::json!({})),
            read_only,
            policy_reason,
        }
    }).collect())
}

#[derive(Serialize, Clone, Debug)]
pub struct McpClientCallResult {
    pub server_name: String,
    pub tool: String,
    pub policy_reason: String,
    pub is_error: bool,
    pub truncated: bool,
    pub result: serde_json::Value,
}

/// 只读调用外部工具：先 tools/list 复核注解与策略，写工具直接拦截
/// 不发出调用；放行后 tools/call，结果封顶并落审计（不记参数原文）。
#[tauri::command]
pub(crate) async fn ai_mcp_client_call(
    state: State<'_, AppState>,
    server_id: String,
    tool: String,
    args: serde_json::Value,
) -> Result<McpClientCallResult, String> {
    let server = find_server(state.inner(), &server_id)?;
    let tools = list_tools(&server).await?;
    let found = tools.iter()
        .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(tool.as_str()))
        .ok_or_else(|| format!("外部 MCP 服务「{}」没有工具 {tool}", server.name))?;
    let (allowed, reason) = classify_external_tool(found, &args);
    if !allowed {
        audit_event(state.inner(), "mcp_client", "mcp_client_call_blocked",
            lm_core::AuditResult::Cancelled, &server.id,
            &format!("外部 MCP 只读拦截：{} / {tool}（{reason}）", server.name));
        return Err(reason);
    }
    let responses = rpc_sequence(&server, vec![rpc_request(2, "tools/call",
        serde_json::json!({"name": tool, "arguments": args}))]).await?;
    let resp = responses.get(1).ok_or("外部 MCP tools/call 无响应")?;
    let mut result = rpc_result(resp, "tools/call")?;
    let is_error = result.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut truncated = false;
    if result.to_string().chars().count() > RESULT_MAX_CHARS {
        truncated = true;
        result = serde_json::json!({
            "truncated": true,
            "preview": result.to_string().chars().take(RESULT_MAX_CHARS).collect::<String>(),
        });
    }
    audit_event(state.inner(), "mcp_client", "mcp_client_call",
        if is_error { lm_core::AuditResult::Failed } else { lm_core::AuditResult::Completed },
        &server.id,
        &format!("外部 MCP 只读调用：{} / {tool}（{reason}）", server.name));
    Ok(McpClientCallResult {
        server_name: server.name, tool, policy_reason: reason,
        is_error, truncated, result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, ann: Option<serde_json::Value>) -> serde_json::Value {
        let mut t = serde_json::json!({"name": name, "description": ""});
        if let Some(a) = ann { t["annotations"] = a; }
        t
    }

    #[test]
    fn external_tool_policy_read_only() {
        let empty = serde_json::json!({});
        // 注解放行 / 注解拒绝 / 破坏性拦截
        assert!(classify_external_tool(&tool("fetch_page",
            Some(serde_json::json!({"readOnlyHint": true}))), &empty).0);
        assert!(!classify_external_tool(&tool("fetch_page",
            Some(serde_json::json!({"readOnlyHint": false}))), &empty).0);
        assert!(!classify_external_tool(&tool("get_thing",
            Some(serde_json::json!({"readOnlyHint": true, "destructiveHint": true}))), &empty).0);
        // 名称写动词拦截，即使谎称只读
        assert!(!classify_external_tool(&tool("delete_user",
            Some(serde_json::json!({"readOnlyHint": true}))), &empty).0);
        assert!(!classify_external_tool(&tool("createIssue", None), &empty).0);
        // 无注解只读动词放行，含糊拦截
        assert!(classify_external_tool(&tool("search_docs", None), &empty).0);
        assert!(!classify_external_tool(&tool("frobnicate", None), &empty).0);
        // 已知工具走 classify_tool：只读放行、写 SQL 拦截
        assert!(classify_external_tool(&tool("list_assets", None), &empty).0);
        assert!(!classify_external_tool(&tool("execute_sql", None),
            &serde_json::json!({"sql": "DELETE FROM t"})).0);
        assert!(classify_external_tool(&tool("execute_sql", None),
            &serde_json::json!({"sql": "SELECT 1"})).0);
        // 参数层写 SQL 拦截（未知工具也一样）
        assert!(!classify_external_tool(&tool("query_db",
            Some(serde_json::json!({"readOnlyHint": true}))),
            &serde_json::json!({"sql": "UPDATE t SET a=1"})).0);
    }

    #[test]
    fn parse_rpc_body_json_and_sse() {
        let v = parse_rpc_body(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#, 2).unwrap();
        assert_eq!(v["id"], 2);
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n";
        let v = parse_rpc_body(sse, 2).unwrap();
        assert!(v["result"]["tools"].is_array());
        assert!(parse_rpc_body("", 2).is_none());
    }
}
