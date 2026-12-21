use super::*;

// ---------------------------------------------------------------------------
// token 估算与历史截断（无分词器依赖的保守估算：宁可多算不少算，
// 避免把请求撑爆上下文；真实用量以服务端 usage 为准）
// ---------------------------------------------------------------------------

/// 估算一段文本的 token 数：ASCII 约 4 字符/token（代码/JSON 更密按
/// 3.3 算），非 ASCII（中文等）约 1 字符/token。
pub fn estimate_tokens_text(text: &str) -> u64 {
    let mut tokens = 0f64;
    for ch in text.chars() {
        if ch.is_ascii() {
            tokens += if ch.is_ascii_whitespace() { 0.25 } else { 0.3 };
        } else {
            tokens += 1.0;
        }
    }
    tokens.ceil() as u64
}

/// 估算一条消息的 token 数（含 role 开销与图片：每张按 1200 计，
/// 与主流多模态模型 1024px 图的量级一致）。
pub fn estimate_tokens_message(msg: &ChatMessage) -> u64 {
    4 + estimate_tokens_text(&msg.content) + msg.images.len() as u64 * 1200
}

pub fn estimate_tokens(messages: &[ChatMessage]) -> u64 {
    messages.iter().map(estimate_tokens_message).sum()
}

/// 按 token 预算截断历史：system 消息全保留（自身超预算时截其文本并
/// 标注），其余从最新往回装、装不下的较早消息省略并插入一条说明；
/// 最后一条消息永远保留（本轮输入不能丢）。不拆散到以 assistant
/// 开头（其对应 user 已被省略时一并省略，除非它就是最后一条）。
pub fn truncate_messages(messages: &[ChatMessage], budget_tokens: u64) -> Vec<ChatMessage> {
    if estimate_tokens(messages) <= budget_tokens {
        return messages.to_vec();
    }
    let (systems, rest): (Vec<&ChatMessage>, Vec<&ChatMessage>) =
        messages.iter().partition(|m| m.role == "system");
    let mut out: Vec<ChatMessage> = Vec::new();
    let mut used: u64 = 0;
    // system 至少留一半预算给对话；单个 system 超限就截文本
    let system_budget = (budget_tokens / 2).max(256);
    for sys in &systems {
        let cost = estimate_tokens_message(sys);
        if used + cost <= system_budget || out.is_empty() && cost <= budget_tokens {
            used += cost;
            out.push((*sys).clone());
        } else {
            let room = system_budget.saturating_sub(used);
            if room > 64 {
                // 按估算比例截字符（中文 1 字≈1 token，ASCII 3.3 字≈1）
                let keep_chars = (room as usize).saturating_mul(2);
                let mut text: String = sys.content.chars().take(keep_chars).collect();
                text.push_str("\n…（上下文过长，表结构等内容已截断）");
                let truncated = ChatMessage::system(text);
                used += estimate_tokens_message(&truncated);
                out.push(truncated);
            }
        }
    }
    // 从最新往回装
    let mut kept_rev: Vec<ChatMessage> = Vec::new();
    let mut omitted = 0usize;
    for (i, msg) in rest.iter().enumerate().rev() {
        let is_last = i + 1 == rest.len();
        let cost = estimate_tokens_message(msg);
        if is_last || used + cost <= budget_tokens {
            used += cost;
            kept_rev.push((*msg).clone());
        } else {
            omitted += 1;
        }
    }
    kept_rev.reverse();
    // 开头是孤儿 assistant（对应 user 已省略）则去掉，最后一条除外
    while kept_rev.len() > 1 && kept_rev[0].role == "assistant" {
        kept_rev.remove(0);
        omitted += 1;
    }
    if omitted > 0 {
        out.push(ChatMessage::system(format!(
            "（历史消息过长，已省略较早的 {omitted} 条；如需引用更早内容请重新说明）"
        )));
    }
    out.extend(kept_rev);
    out
}

/// 校验一张图片 data URL：只收 png/jpeg/webp/gif 的 base64 data URL，
/// 限大小。返回 Err 时文案可直接给用户看。
pub fn validate_image_data_url(url: &str) -> Result<()> {
    let ok_prefix = [
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/webp;base64,",
        "data:image/gif;base64,",
    ]
    .iter()
    .any(|p| url.starts_with(p));
    if !ok_prefix {
        return Err(AiError::Invalid(
            "图片格式不支持（仅 png/jpeg/webp/gif 的 base64 图片）".to_string(),
        ));
    }
    if url.len() > MAX_IMAGE_DATA_URL_CHARS {
        return Err(AiError::Invalid(
            "图片过大（单张上限约 7.5MB），请压缩后再发".to_string(),
        ));
    }
    let b64 = url.split(',').nth(1).unwrap_or("");
    if b64.len() < 16
        || !b64
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\n' | b'\r'))
    {
        return Err(AiError::Invalid("图片数据损坏（base64 不合法）".to_string()));
    }
    Ok(())
}

/// 校验自定义请求头：名称合法、不覆盖 Authorization/Host/Content-Length
/// （密钥与传输头由客户端管理），值不含换行。
pub fn validate_custom_headers(headers: &[CustomHeader]) -> Result<()> {
    for h in headers {
        let name = h.name.trim();
        if name.is_empty() && h.value.trim().is_empty() {
            continue;
        }
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(AiError::Invalid(format!("自定义请求头名称不合法：{name}")));
        }
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "authorization" | "host" | "content-length" | "content-type"
        ) {
            return Err(AiError::Invalid(format!(
                "自定义请求头不能覆盖 {name}（密钥与传输头由应用管理）"
            )));
        }
        if h.value.contains(['\r', '\n']) {
            return Err(AiError::Invalid(format!(
                "自定义请求头 {name} 的值不能含换行"
            )));
        }
    }
    Ok(())
}

/// 校验代理地址：仅 http/https（SOCKS 未引入依赖，明确报错不假装支持）。
pub fn validate_proxy(proxy: &str) -> Result<()> {
    let p = proxy.trim();
    if p.is_empty() {
        return Ok(());
    }
    let Some((scheme, rest)) = p.split_once("://") else {
        return Err(AiError::Invalid(
            "代理地址需带 scheme，如 http://127.0.0.1:7890".to_string(),
        ));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => {}
        "socks5" | "socks5h" | "socks" => {
            return Err(AiError::Invalid(
                "暂不支持 SOCKS 代理，请填 HTTP/HTTPS 代理（如 http://127.0.0.1:7890）"
                    .to_string(),
            ));
        }
        _ => {
            return Err(AiError::Invalid(format!(
                "代理 scheme 不支持：{scheme}（仅 http/https）"
            )));
        }
    }
    if rest.trim_matches('/').is_empty() {
        return Err(AiError::Invalid("代理地址缺少主机".to_string()));
    }
    Ok(())
}

/// 一条消息转 OpenAI 兼容 JSON：无图时 content 为字符串，有图时为
/// `[{type:text},{type:image_url,image_url:{url,detail}}]` 多模态数组。
pub(crate) fn message_to_json(msg: &ChatMessage) -> Result<serde_json::Value> {
    if msg.images.is_empty() {
        return Ok(serde_json::json!({"role": msg.role, "content": msg.content}));
    }
    if msg.images.len() > MAX_IMAGES_PER_MESSAGE {
        return Err(AiError::Invalid(format!(
            "单条消息最多带 {MAX_IMAGES_PER_MESSAGE} 张图片"
        )));
    }
    let mut parts: Vec<serde_json::Value> = Vec::new();
    if !msg.content.trim().is_empty() {
        parts.push(serde_json::json!({"type": "text", "text": msg.content}));
    }
    for url in &msg.images {
        validate_image_data_url(url)?;
        parts.push(serde_json::json!({
            "type": "image_url",
            "image_url": {"url": url, "detail": "auto"},
        }));
    }
    Ok(serde_json::json!({"role": msg.role, "content": parts}))
}

/// 组装 chat/completions 请求体：先按上下文窗口预算截断历史
/// （预算 = 窗口 - 预留输出 max_tokens - 512 余量），再转多模态 JSON。
pub fn build_request_payload(
    config: &ModelConfig,
    messages: &[ChatMessage],
) -> Result<serde_json::Value> {
    let window = config.effective_context_window() as u64;
    let reserve = config.max_tokens.filter(|m| *m > 0).unwrap_or(4096) as u64;
    let budget = if reserve + 512 >= window {
        (window / 2).max(1024)
    } else {
        window - reserve - 512
    };
    let truncated = truncate_messages(messages, budget);
    let mut msgs = Vec::with_capacity(truncated.len());
    for m in &truncated {
        msgs.push(message_to_json(m)?);
    }
    let mut payload = serde_json::json!({
        "model": config.model.trim(),
        "messages": msgs,
        "stream": config.stream,
    });
    if let Some(t) = config.temperature {
        payload["temperature"] = serde_json::json!(t);
    }
    if let Some(m) = config.max_tokens {
        if m > 0 {
            payload["max_tokens"] = serde_json::json!(m);
        }
    }
    if config.stream {
        payload["stream_options"] = serde_json::json!({"include_usage": true});
    }
    Ok(payload)
}


/// 同 [`build_request_payload`]，但带 OpenAI `tools` 定义
/// （`tool_choice: "auto"`）。工具循环首轮用它组装（含历史截断）。
pub fn build_request_payload_with_tools(
    config: &ModelConfig,
    messages: &[ChatMessage],
    tools: &[crate::ToolDef],
) -> Result<serde_json::Value> {
    let mut payload = build_request_payload(config, messages)?;
    attach_tools(&mut payload, tools);
    Ok(payload)
}

/// 把工具定义挂到请求体上（tools 为空时不挂，等价普通对话）。
pub fn attach_tools(payload: &mut serde_json::Value, tools: &[crate::ToolDef]) {
    if tools.is_empty() {
        return;
    }
    payload["tools"] = serde_json::Value::Array(tools.iter().map(|t| t.to_openai()).collect());
    payload["tool_choice"] = serde_json::json!("auto");
}

/// 工具循环后续轮次的请求体：messages 已是 OpenAI 原始 JSON 数组
/// （含 assistant tool_calls 与 role=tool 结果），不再做历史截断
/// （截断会拆散 tool_calls/tool 配对导致服务端报错）。
pub fn build_tool_round_payload(
    config: &ModelConfig,
    messages_json: &[serde_json::Value],
    tools: &[crate::ToolDef],
) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "model": config.model.trim(),
        "messages": messages_json,
        "stream": config.stream,
    });
    if let Some(t) = config.temperature {
        payload["temperature"] = serde_json::json!(t);
    }
    if let Some(m) = config.max_tokens {
        if m > 0 {
            payload["max_tokens"] = serde_json::json!(m);
        }
    }
    if config.stream {
        payload["stream_options"] = serde_json::json!({"include_usage": true});
    }
    attach_tools(&mut payload, tools);
    payload
}
