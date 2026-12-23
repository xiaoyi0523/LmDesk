use super::*;

/// 工具调用 index 上限（A15）：index 必须 < 64，超限视为异常响应
/// 报错、不执行（防按模型给的 index 无上限扩展 Vec 撑爆内存）。
pub const MAX_TOOL_CALL_INDEX: usize = 64;
/// SSE 单行字节上限（A15）。
pub const MAX_SSE_LINE_BYTES: usize = 4 * 1024 * 1024;
/// SSE / 非流式响应总字节上限（A15）。
pub const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
/// 单个工具调用 arguments 累计字节上限（A15）。
pub const MAX_TOOL_ARGUMENTS_BYTES: usize = 4 * 1024 * 1024;
/// 一轮全部工具调用 arguments 总字节上限（A15）。
pub const MAX_TOTAL_TOOL_ARGUMENTS_BYTES: usize = 8 * 1024 * 1024;
/// 正文/推理各自累计字节上限（A15，总响应上限之外的第二道）。
pub const MAX_CONTENT_BYTES: usize = 8 * 1024 * 1024;

fn incomplete_stream_error(detail: &str) -> AiError {
    AiError::Parse(format!(
        "流不完整：{detail}。本轮结果已丢弃，其中工具调用未执行，请重试"
    ))
}

/// OpenAI 兼容客户端。内部 reqwest::Client 可克隆复用。
#[derive(Debug, Clone)]
pub struct AiClient {
    pub(crate) http: reqwest::Client,
}

impl Default for AiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AiClient {
    pub fn new() -> Self {
        AiClient {
            http: Self::build_http(None).expect("构建 AI HTTP 客户端失败"),
        }
    }

    pub(crate) fn build_http(proxy: Option<&str>) -> Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            // 流式生成可能持续数分钟，总超时放宽到 10 分钟，
            // 中途取消靠 cancel 标志轮询打断。
            .timeout(Duration::from_secs(600))
            .pool_idle_timeout(Duration::from_secs(90));
        match proxy.map(str::trim).filter(|v| !v.is_empty()) {
            Some(url) => {
                validate_proxy(url)?;
                let proxy = reqwest::Proxy::all(url).map_err(|e| {
                    AiError::Invalid(format!("代理地址不合法：{}", scrub(&e.to_string(), url)))
                })?;
                builder = builder.proxy(proxy);
            }
            // 不读代理环境变量：本地/内网中转地址也能直达
            None => builder = builder.no_proxy(),
        }
        builder
            .build()
            .map_err(|e| AiError::Network(format!("构建 AI HTTP 客户端失败：{e}")))
    }

    /// 按模型配置取 HTTP 客户端：配了代理就新建带代理的（每请求一次，
    /// 桌面端调用频率低），没配就复用直连客户端。
    fn http_for(&self, config: &ModelConfig) -> Result<reqwest::Client> {
        if config.proxy.trim().is_empty() {
            Ok(self.http.clone())
        } else {
            Self::build_http(Some(&config.proxy))
        }
    }

    fn request(
        &self,
        method: reqwest::Method,
        config: &ModelConfig,
        path: &str,
    ) -> Result<reqwest::RequestBuilder> {
        validate_custom_headers(&config.custom_headers)?;
        let base = normalize_base_url(&config.base_url)?;
        let mut req = self
            .http_for(config)?
            .request(method, format!("{base}{path}"));
        let key = config.api_key.trim();
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        for h in &config.custom_headers {
            let name = h.name.trim();
            if name.is_empty() {
                continue;
            }
            req = req.header(name, h.value.trim());
        }
        Ok(req)
    }

    /// 测试连接：GET /models，返回模型数与延迟。
    pub async fn test_connection(&self, config: &ModelConfig) -> Result<TestOutcome> {
        let started = Instant::now();
        let resp = self
            .request(reqwest::Method::GET, config, "/models")?
            .send()
            .await
            .map_err(|e| network_error(&e, config))?;
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| network_error(&e, config))?;
        if !status.is_success() {
            return Err(http_error(status.as_u16(), &body, config));
        }
        let value: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| AiError::Parse(format!("模型列表不是合法 JSON：{e}")))?;
        let models: Vec<String> = value
            .get("data")
            .and_then(|d| d.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Ok(TestOutcome {
            model_count: models.len(),
            models,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// 对话（流式或整包由 `config.stream` 决定）。
    /// 流式时每收到一段增量就回调 `on_delta`；`cancel` 置位后尽快
    /// 返回 [`AiError::Cancelled`]（等待响应/数据时 200ms 轮询一次）。
    pub async fn chat_stream<F: FnMut(&str)>(
        &self,
        config: &ModelConfig,
        messages: &[ChatMessage],
        cancel: Arc<AtomicBool>,
        mut on_delta: F,
    ) -> Result<ChatOutcome> {
        self.chat_stream_events(config, messages, cancel, |d| {
            if let ChatDelta::Content(text) = d {
                on_delta(&text);
            }
        })
        .await
    }

    /// 同 [`Self::chat_stream`]，但增量分正文/推理两类回调
    /// （`reasoning_content` 不混进正文）。
    pub async fn chat_stream_events<F: FnMut(ChatDelta)>(
        &self,
        config: &ModelConfig,
        messages: &[ChatMessage],
        cancel: Arc<AtomicBool>,
        on_delta: F,
    ) -> Result<ChatOutcome> {
        if config.model.trim().is_empty() {
            return Err(AiError::Invalid(
                "未填写模型名，请先在 AI 设置里配置模型".to_string(),
            ));
        }
        let payload = build_request_payload(config, messages)?;
        self.chat_payload(config, payload, cancel, on_delta).await
    }

    /// 发送一份已组装好的 chat/completions 请求体（工具循环用：
    /// payload 含 tools 与 role=tool 历史）。流式/整包由 config.stream
    /// 决定，增量经 on_delta 回调（含工具参数分片）。
    pub async fn chat_payload<F: FnMut(ChatDelta)>(
        &self,
        config: &ModelConfig,
        payload: serde_json::Value,
        cancel: Arc<AtomicBool>,
        mut on_delta: F,
    ) -> Result<ChatOutcome> {
        if config.model.trim().is_empty() {
            return Err(AiError::Invalid(
                "未填写模型名，请先在 AI 设置里配置模型".to_string(),
            ));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(AiError::Cancelled);
        }
        let send_fut = self
            .request(reqwest::Method::POST, config, "/chat/completions")?
            .json(&payload)
            .send();
        let mut resp = await_cancellable(send_fut, &cancel)
            .await?
            .map_err(|e| network_error(&e, config))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(http_error(status.as_u16(), &body, config));
        }
        if config.stream {
            self.read_sse(&mut resp, config, &cancel, &mut on_delta)
                .await
        } else {
            let body = self.read_body_capped(&mut resp, config, &cancel).await?;
            let outcome = parse_completion(&body, config)?;
            if !outcome.reasoning_content.is_empty() {
                on_delta(ChatDelta::Reasoning(outcome.reasoning_content.clone()));
            }
            if !outcome.content.is_empty() {
                on_delta(ChatDelta::Content(outcome.content.clone()));
            }
            for (index, call) in outcome.tool_calls.iter().enumerate() {
                on_delta(ChatDelta::ToolCallArgs {
                    index,
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments_delta: call.arguments.clone(),
                });
            }
            Ok(outcome)
        }
    }

    /// 非流式整包：分块读并限总字节（A15），取消可打断。
    async fn read_body_capped(
        &self,
        resp: &mut reqwest::Response,
        config: &ModelConfig,
        cancel: &Arc<AtomicBool>,
    ) -> Result<String> {
        let mut body: Vec<u8> = Vec::new();
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(AiError::Cancelled);
            }
            match tokio::time::timeout(Duration::from_millis(200), resp.chunk()).await {
                Ok(Ok(Some(bytes))) => {
                    if body.len() + bytes.len() > MAX_RESPONSE_BYTES {
                        return Err(AiError::Parse(format!(
                            "模型响应超过 {} 字节上限，已丢弃",
                            MAX_RESPONSE_BYTES
                        )));
                    }
                    body.extend_from_slice(&bytes);
                }
                Ok(Ok(None)) => break,
                Ok(Err(e)) => return Err(network_error(&e, config)),
                Err(_) => continue,
            }
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    /// 解析 SSE 流：`data:` 行、`[DONE]` 结束、
    /// `choices[0].delta.content` 增量、末尾 chunk 的 `usage`。
    /// 数据按字节缓冲、按行切分，chunk 边界切在行中间也能拼回。
    ///
    /// 完成状态机（A05）：必须有明确完成信号才算完整回合——
    /// `finish_reason` 非空或 `[DONE]`，两者有一即可（供应商差异兼容）；
    /// EOF 时两者皆无判流不完整并报错，调用方不得执行其中工具
    /// （断网/截断时 JSON 暂时有效也不等于调用已完成）。
    /// 字节上限（A15）：单行/总缓冲超限报错，不无限攒内存。
    async fn read_sse<F: FnMut(ChatDelta)>(
        &self,
        resp: &mut reqwest::Response,
        config: &ModelConfig,
        cancel: &Arc<AtomicBool>,
        on_delta: &mut F,
    ) -> Result<ChatOutcome> {
        let mut outcome = ChatOutcome::default();
        let mut buffer: Vec<u8> = Vec::new();
        let mut total_bytes: usize = 0;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(AiError::Cancelled);
            }
            let chunk = match tokio::time::timeout(Duration::from_millis(200), resp.chunk())
                .await
            {
                Ok(Ok(Some(bytes))) => bytes,
                Ok(Ok(None)) => break,
                Ok(Err(e)) => return Err(network_error(&e, config)),
                Err(_) => continue, // 超时轮询取消标志
            };
            total_bytes += chunk.len();
            if total_bytes > MAX_RESPONSE_BYTES {
                return Err(incomplete_stream_error(&format!(
                    "响应超过 {MAX_RESPONSE_BYTES} 字节上限"
                )));
            }
            buffer.extend_from_slice(&chunk);
            // 处理所有完整行（偏移推进、整批压实，避免逐行 drain 复制）
            let mut start = 0usize;
            while let Some(rel) = buffer[start..].iter().position(|b| *b == b'\n') {
                let end = start + rel;
                if end - start > MAX_SSE_LINE_BYTES {
                    return Err(incomplete_stream_error(&format!(
                        "SSE 单行超过 {MAX_SSE_LINE_BYTES} 字节上限"
                    )));
                }
                let line = String::from_utf8_lossy(&buffer[start..end]).into_owned();
                start = end + 1;
                if handle_sse_line(line.trim(), &mut outcome, on_delta, config)? {
                    return Ok(outcome); // [DONE]：明确完成信号
                }
            }
            buffer.drain(..start);
            if buffer.len() > MAX_SSE_LINE_BYTES {
                return Err(incomplete_stream_error(&format!(
                    "SSE 单行超过 {MAX_SSE_LINE_BYTES} 字节上限"
                )));
            }
        }
        // EOF：处理残留的最后一行（无换行结尾）
        if !buffer.is_empty() {
            let line = String::from_utf8_lossy(&buffer).into_owned();
            if handle_sse_line(line.trim(), &mut outcome, on_delta, config)? {
                return Ok(outcome); // 残行是 [DONE]
            }
        }
        // 无 [DONE] 时必须有非空 finish_reason 才算完整回合
        match outcome.finish_reason.as_deref() {
            Some(reason) if !reason.trim().is_empty() => Ok(outcome),
            _ => Err(incomplete_stream_error(
                "连接结束但未收到 finish_reason 或 [DONE]",
            )),
        }
    }
}

/// 等待 future 期间轮询取消标志。
pub(crate) async fn await_cancellable<T>(
    fut: impl std::future::Future<Output = T>,
    cancel: &Arc<AtomicBool>,
) -> Result<T> {
    tokio::pin!(fut);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(AiError::Cancelled);
        }
        match tokio::time::timeout(Duration::from_millis(200), &mut fut).await {
            Ok(v) => return Ok(v),
            Err(_) => continue,
        }
    }
}

/// arguments 累计上限检查（A15）：单调用与全轮总长。
fn check_arguments_cap(outcome: &ChatOutcome, index: usize, add: usize) -> Result<()> {
    let current = outcome
        .tool_calls
        .get(index)
        .map(|c| c.arguments.len())
        .unwrap_or(0);
    if current + add > MAX_TOOL_ARGUMENTS_BYTES {
        return Err(incomplete_stream_error(&format!(
            "单个工具 arguments 超过 {MAX_TOOL_ARGUMENTS_BYTES} 字节上限"
        )));
    }
    let total: usize = outcome.tool_calls.iter().map(|c| c.arguments.len()).sum();
    if total + add > MAX_TOTAL_TOOL_ARGUMENTS_BYTES {
        return Err(incomplete_stream_error(&format!(
            "本轮工具 arguments 总长超过 {MAX_TOTAL_TOOL_ARGUMENTS_BYTES} 字节上限"
        )));
    }
    Ok(())
}

/// 处理一行 SSE；返回 true 表示收到 `[DONE]` 应结束。
pub(crate) fn handle_sse_line<F: FnMut(ChatDelta)>(
    line: &str,
    outcome: &mut ChatOutcome,
    on_delta: &mut F,
    config: &ModelConfig,
) -> Result<bool> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(false); // event:/id:/注释/空行忽略
    };
    let data = data.trim();
    if data.is_empty() {
        return Ok(false);
    }
    if data == "[DONE]" {
        return Ok(true);
    }
    let value: serde_json::Value = match serde_json::from_str(data) {
        Ok(v) => v,
        Err(_) => return Ok(false), // 个别服务的心跳/非 JSON 行忽略
    };
    if let Some(err) = value.get("error") {
        if !err.is_null() {
            let detail = extract_error_detail(data);
            return Err(AiError::Network(format!(
                "模型服务返回错误：{}",
                scrub_config(detail.trim(), config)
            )));
        }
    }
    if let Some(usage) = value.get("usage").and_then(Usage::from_json) {
        outcome.usage = Some(usage);
    }
    if let Some(reason) = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("finish_reason"))
        .and_then(|r| r.as_str())
        .filter(|r| !r.trim().is_empty())
    {
        outcome.finish_reason = Some(reason.to_string());
    }
    if let Some(delta) = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("delta"))
    {
        // 工具调用增量：按 index 拼 id/name/arguments 分片
        if let Some(calls) = delta.get("tool_calls").and_then(|v| v.as_array()) {
            for item in calls {
                // index 上限（A15）：负数/非整数/≥64 一律判异常响应，
                // 不按模型给的 index 无上限扩展 Vec。
                let index = match item.get("index") {
                    None => 0,
                    Some(v) => match v.as_u64() {
                        Some(i) if (i as usize) < MAX_TOOL_CALL_INDEX => i as usize,
                        _ => {
                            return Err(incomplete_stream_error(&format!(
                                "工具调用 index 越界（{v}，上限 {MAX_TOOL_CALL_INDEX}）"
                            )))
                        }
                    },
                };
                while outcome.tool_calls.len() <= index {
                    outcome.tool_calls.push(ToolCall::default());
                }
                let call = &mut outcome.tool_calls[index];
                if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                    if id.len() > 512 {
                        return Err(incomplete_stream_error("工具调用 id 过长"));
                    }
                    if !id.is_empty() {
                        call.id = id.to_string();
                    }
                }
                let func = item.get("function");
                if let Some(name) = func
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
                {
                    if !name.is_empty() {
                        if call.name.len() + name.len() > 256 {
                            return Err(incomplete_stream_error("工具名过长"));
                        }
                        call.name.push_str(name);
                    }
                }
                let mut args_delta = String::new();
                if let Some(args) = func
                    .and_then(|f| f.get("arguments"))
                    .and_then(|v| v.as_str())
                {
                    check_arguments_cap(outcome, index, args.len())?;
                    outcome.tool_calls[index].arguments.push_str(args);
                    args_delta = args.to_string();
                }
                let call = &outcome.tool_calls[index];
                on_delta(ChatDelta::ToolCallArgs {
                    index,
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments_delta: args_delta,
                });
            }
        }
        // 旧式 function_call 增量（个别兼容服务）
        if let Some(func) = delta.get("function_call") {
            if outcome.tool_calls.is_empty() {
                outcome.tool_calls.push(ToolCall::default());
            }
            let call = &mut outcome.tool_calls[0];
            if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                if !name.is_empty() {
                    call.name.push_str(name);
                }
            }
            let mut args_delta = String::new();
            if let Some(args) = func.get("arguments").and_then(|v| v.as_str()) {
                check_arguments_cap(outcome, 0, args.len())?;
                outcome.tool_calls[0].arguments.push_str(args);
                args_delta = args.to_string();
            }
            let call = &outcome.tool_calls[0];
            on_delta(ChatDelta::ToolCallArgs {
                index: 0,
                id: call.id.clone(),
                name: call.name.clone(),
                arguments_delta: args_delta,
            });
        }
        // 推理增量：DeepSeek 等用 reasoning_content，个别中转用 reasoning
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta.get(key).and_then(|c| c.as_str()) {
                if !text.is_empty() {
                    if outcome.reasoning_content.len() + text.len() > MAX_CONTENT_BYTES {
                        return Err(incomplete_stream_error("推理内容超过字节上限"));
                    }
                    outcome.reasoning_content.push_str(text);
                    on_delta(ChatDelta::Reasoning(text.to_string()));
                }
                break;
            }
        }
        if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
            if !text.is_empty() {
                if outcome.content.len() + text.len() > MAX_CONTENT_BYTES {
                    return Err(incomplete_stream_error("正文超过字节上限"));
                }
                outcome.content.push_str(text);
                on_delta(ChatDelta::Content(text.to_string()));
            }
        }
    }
    Ok(false)
}

/// 解析非流式整包响应。
pub(crate) fn parse_completion(body: &str, config: &ModelConfig) -> Result<ChatOutcome> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| AiError::Parse(format!("响应不是合法 JSON：{e}")))?;
    if let Some(err) = value.get("error") {
        if !err.is_null() {
            let detail = extract_error_detail(body);
            return Err(AiError::Network(format!(
                "模型服务返回错误：{}",
                scrub_config(detail.trim(), config)
            )));
        }
    }
    let message = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .ok_or_else(|| AiError::Parse("响应缺少 choices[0].message".to_string()))?;
    let content = match message.get("content") {
        Some(serde_json::Value::String(s)) => s.clone(),
        // 部分兼容实现返回分段数组 [{type:"text",text:"..."}]
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    let reasoning_content = ["reasoning_content", "reasoning"]
        .iter()
        .find_map(|k| message.get(k).and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(|v| v.as_array()) {
        if calls.len() > MAX_TOOL_CALL_INDEX {
            return Err(incomplete_stream_error(&format!(
                "单轮工具调用数 {} 超过上限 {MAX_TOOL_CALL_INDEX}",
                calls.len()
            )));
        }
        for item in calls {
            let func = item.get("function");
            tool_calls.push(ToolCall {
                id: item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                name: func
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                arguments: match func.and_then(|f| f.get("arguments")) {
                    Some(serde_json::Value::String(t)) => t.clone(),
                    Some(other) => other.to_string(),
                    None => String::new(),
                },
            });
        }
    } else if let Some(func) = message.get("function_call") {
        tool_calls.push(ToolCall {
            id: String::new(),
            name: func
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            arguments: func
                .get("arguments")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        });
    }
    // arguments 长度上限（A15，非流式同口径）
    let total_args: usize = tool_calls.iter().map(|c| c.arguments.len()).sum();
    if tool_calls
        .iter()
        .any(|c| c.arguments.len() > MAX_TOOL_ARGUMENTS_BYTES)
        || total_args > MAX_TOTAL_TOOL_ARGUMENTS_BYTES
    {
        return Err(incomplete_stream_error("工具 arguments 超过字节上限"));
    }
    if content.len() > MAX_CONTENT_BYTES || reasoning_content.len() > MAX_CONTENT_BYTES {
        return Err(incomplete_stream_error("正文/推理超过字节上限"));
    }
    Ok(ChatOutcome {
        content,
        reasoning_content,
        usage: value.get("usage").and_then(Usage::from_json),
        tool_calls,
        finish_reason: value
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("finish_reason"))
            .and_then(|r| r.as_str())
            .filter(|r| !r.trim().is_empty())
            .map(str::to_string),
    })
}

