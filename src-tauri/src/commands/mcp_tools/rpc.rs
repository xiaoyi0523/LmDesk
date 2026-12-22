use crate::*;

/// 由请求/响应体组一条调用记录：参数摘要只取关键字段并截断，
/// SQL/命令原文最多留 160 字，不记结果正文（只记字数）与 token。
pub(crate) fn mcp_log_entry_for(
    body: &str,
    response: &str,
    asset_names: &std::collections::HashMap<String, String>,
    elapsed: std::time::Duration,
) -> McpCallLog {
    let request: serde_json::Value =
        serde_json::from_str(body).unwrap_or(serde_json::json!({}));
    let method = request
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let params = request.get("params").cloned().unwrap_or(serde_json::json!({}));
    let args = params.get("arguments").cloned().unwrap_or(serde_json::json!({}));
    let tool = params
        .get("name")
        .and_then(|n| n.as_str())
        .map(str::to_string);
    let asset_id = args
        .get("asset_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let asset_name = asset_id
        .as_ref()
        .and_then(|id| asset_names.get(id).cloned());
    let pick = |key: &str| {
        args.get(key).and_then(|v| v.as_str()).map(|t| {
            // SQL/命令里的字符串字面量可能含敏感值，摘要里脱敏后再截断
            mcp_redact_literals(t).chars().take(160).collect::<String>()
        })
    };
    let summary = match method.as_str() {
        "tools/call" => pick("sql")
            .or_else(|| pick("command"))
            .or_else(|| pick("key"))
            .or_else(|| pick("pattern"))
            .or_else(|| pick("container_id"))
            .or_else(|| pick("path"))
            .or_else(|| pick("schema"))
            .unwrap_or_default(),
        "resources/read" => params
            .get("uri")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(160)
            .collect(),
        "prompts/get" => tool.clone().unwrap_or_default(),
        _ => String::new(),
    };
    let parsed: serde_json::Value =
        serde_json::from_str(response).unwrap_or(serde_json::json!({}));
    let ok = parsed.get("error").is_none()
        && parsed
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(|v| v.as_bool())
            != Some(true);
    McpCallLog::new(
        &method,
        tool,
        asset_id,
        asset_name,
        summary,
        ok,
        elapsed.as_millis() as u64,
        response.chars().count(),
    )
}

/// 把单/双引号字符串字面量替换为 '?'（调用记录摘要脱敏用）。
pub(crate) fn mcp_redact_literals(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' || c == '"' {
            out.push(c);
            out.push('?');
            for inner in chars.by_ref() {
                if inner == c {
                    break;
                }
            }
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// 处理一条 JSON-RPC 请求，返回 (响应 JSON, 是否 initialize)；
/// 通知类消息返回 None。支持 initialize / ping / tools/list / tools/call。
pub(crate) const MCP_SUPPORTED_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// 分页：cursor 为偏移量字符串，返回 (页, nextCursor)。
pub(crate) fn mcp_page<T: Clone>(items: &[T], params: &serde_json::Value, size: usize) -> Result<(Vec<T>, Option<String>), String> {
    let offset = match params.get("cursor").and_then(|v| v.as_str()) {
        None | Some("") => 0,
        Some(c) => c.parse::<usize>().map_err(|_| "无效的分页 cursor".to_string())?,
    };
    if offset > items.len() { return Err("分页 cursor 超出范围".to_string()); }
    let end = (offset + size).min(items.len());
    let next = if end < items.len() { Some(end.to_string()) } else { None };
    Ok((items[offset..end].to_vec(), next))
}

pub(crate) async fn mcp_handle_rpc<R: tauri::Runtime>(body: &str, ctx: &McpContext<R>) -> Option<(String, bool)> {
    // JSON-RPC batch：数组逐条处理，通知不回，全部通知则 202
    if let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(body) {
        if items.is_empty() {
            return Some((serde_json::json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request: 空 batch"}}).to_string(), false));
        }
        let mut responses = Vec::new();
        let mut any_init = false;
        for item in &items {
            if let Some((resp, is_init)) = Box::pin(mcp_handle_rpc_single(&item.to_string(), ctx)).await {
                any_init = any_init || is_init;
                responses.push(serde_json::from_str::<serde_json::Value>(&resp).unwrap_or_default());
            }
        }
        if responses.is_empty() { return None; }
        return Some((serde_json::Value::Array(responses).to_string(), any_init));
    }
    mcp_handle_rpc_single(body, ctx).await
}

async fn mcp_handle_rpc_single<R: tauri::Runtime>(body: &str, ctx: &McpContext<R>) -> Option<(String, bool)> {
    let request: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => {
            return Some((
                serde_json::json!({
                    "jsonrpc": "2.0", "id": null,
                    "error": {"code": -32700, "message": "Parse error"}
                })
                .to_string(),
                false,
            ));
        }
    };
    let id = request.get("id").cloned();
    let method = request
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_none() {
        return None; // notifications/initialized 等通知不回响应
    }
    let id = id.unwrap();
    let params = request.get("params").cloned().unwrap_or(serde_json::json!({}));
    let ok = |result: serde_json::Value| {
        Some((
            serde_json::json!({"jsonrpc": "2.0", "id": id.clone(), "result": result}).to_string(),
            method == "initialize",
        ))
    };
    let err = |code: i64, message: String| {
        Some((
            serde_json::json!({
                "jsonrpc": "2.0", "id": id.clone(),
                "error": {"code": code, "message": message}
            })
            .to_string(),
            false,
        ))
    };
    match method.as_str() {
        "initialize" => {
            // 版本协商：客户端版本受支持则回该版本，否则回最新支持版
            let requested = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
            let version = if MCP_SUPPORTED_VERSIONS.contains(&requested) { requested } else { MCP_SUPPORTED_VERSIONS[0] };
            ok(serde_json::json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": {"listChanged": false},
                    "resources": {"listChanged": false, "subscribe": false},
                    "prompts": {"listChanged": false},
                },
                "serverInfo": {"name": "LmDesk", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "LmDesk 只读 MCP 服务：数据工具只读，写操作请回应用内；ssh_exec 需用户审批或命中命令白名单。",
            }))
        }
        "ping" => ok(serde_json::json!({})),
                "tools/list" => match mcp_page(&mcp_tools(ctx), &params, 50) {
            Ok((page, next)) => {
                let mut result = serde_json::json!({"tools": page});
                if let Some(next) = next { result["nextCursor"] = serde_json::json!(next); }
                ok(result)
            }
            Err(e) => err(-32602, e),
        },
        "tools/call" if crate::settings_backend::app_locked() => {
            err(-32000, "LmDesk 已锁定，MCP 工具调用暂停；请先在应用中解锁".to_string())
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            let (text, is_error) = mcp_call_tool(&name, &args, ctx).await;
            let mut result = serde_json::json!({
                "content": [{"type": "text", "text": text}],
                "isError": is_error,
            });
            // 结构化结果：文本是 JSON 时同步给 structuredContent 供新版客户端渲染
            if !is_error {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    result["structuredContent"] = match value {
                        serde_json::Value::Object(_) => value,
                        other => serde_json::json!({"result": other}),
                    };
                }
            }
            ok(result)
        }
                "resources/list" => match mcp_page(&mcp_resources(ctx), &params, 50) {
            Ok((page, next)) => {
                let mut result = serde_json::json!({"resources": page});
                if let Some(next) = next { result["nextCursor"] = serde_json::json!(next); }
                ok(result)
            }
            Err(e) => err(-32602, e),
        },
        "resources/templates/list" => ok(serde_json::json!({
            "resourceTemplates": [
                {"uriTemplate": "lmdesk://assets/{asset_id}", "name": "连接详情", "mimeType": "application/json"},
                {"uriTemplate": "lmdesk://assets/{asset_id}/schema", "name": "数据库表结构（需允许数据读取）", "mimeType": "application/json"},
            ]
        })),
        "resources/read" if crate::settings_backend::app_locked() => {
            err(-32000, "LmDesk 已锁定，MCP 资源读取暂停；请先在应用中解锁".to_string())
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            match mcp_read_resource(uri, ctx).await {
                Ok(result) => ok(result),
                Err((code, message)) => err(code, message),
            }
        }
                "prompts/list" => match mcp_page(&mcp_prompts(), &params, 50) {
            Ok((page, next)) => {
                let mut result = serde_json::json!({"prompts": page});
                if let Some(next) = next { result["nextCursor"] = serde_json::json!(next); }
                ok(result)
            }
            Err(e) => err(-32602, e),
        },
        "prompts/get" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            match mcp_get_prompt(name, &args) {
                Ok(result) => ok(result),
                Err(message) => err(-32602, message),
            }
        }
        _ => err(-32601, format!("Method not found: {method}")),
    }
}

