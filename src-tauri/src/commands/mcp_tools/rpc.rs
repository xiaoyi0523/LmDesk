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
pub(crate) async fn mcp_handle_rpc(body: &str, ctx: &McpContext) -> Option<(String, bool)> {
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
        "initialize" => ok(serde_json::json!({
            "protocolVersion": params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05"),
            "capabilities": {"tools": {}, "resources": {}, "prompts": {}},
            "serverInfo": {"name": "LmDesk", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => ok(serde_json::json!({})),
        "tools/list" => ok(serde_json::json!({"tools": mcp_tools(ctx)})),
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
            ok(serde_json::json!({
                "content": [{"type": "text", "text": text}],
                "isError": is_error,
            }))
        }
        "resources/list" => ok(serde_json::json!({"resources": mcp_resources(ctx)})),
        "resources/templates/list" => ok(serde_json::json!({
            "resourceTemplates": [
                {"uriTemplate": "lmdesk://assets/{asset_id}", "name": "连接详情", "mimeType": "application/json"},
                {"uriTemplate": "lmdesk://assets/{asset_id}/schema", "name": "数据库表结构（需允许数据读取）", "mimeType": "application/json"},
            ]
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            match mcp_read_resource(uri, ctx).await {
                Ok(result) => ok(result),
                Err((code, message)) => err(code, message),
            }
        }
        "prompts/list" => ok(serde_json::json!({"prompts": mcp_prompts()})),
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

