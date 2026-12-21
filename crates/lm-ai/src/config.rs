use super::*;

/// 一条自定义请求头（值可能含令牌，只在后端与加密设置里出现，
/// 给前端的版本只报名称，见 [`PublicModelConfig::custom_header_names`]）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CustomHeader {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
}

/// 一条模型配置（含密钥，只在后端内存与加密设置里出现，
/// 给前端的版本见 [`PublicModelConfig`]）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// OpenAI 兼容接口根地址，如 `https://api.openai.com/v1`。
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default = "default_stream")]
    pub stream: bool,
    /// 模型上下文窗口（token）；空 = [`DEFAULT_CONTEXT_WINDOW`]。
    #[serde(default)]
    pub context_window: Option<u32>,
    /// 自定义请求头（随每请求发送，值按密钥对待不回前端）。
    #[serde(default)]
    pub custom_headers: Vec<CustomHeader>,
    /// HTTP/HTTPS 代理，如 `http://127.0.0.1:7890`（可带账号密码，
    /// 按密钥对待不回前端）；空 = 直连。
    #[serde(default)]
    pub proxy: String,
}

impl ModelConfig {
    /// 实际生效的上下文窗口。
    pub fn effective_context_window(&self) -> u32 {
        self.context_window
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_CONTEXT_WINDOW)
    }
}

pub(crate) fn default_stream() -> bool {
    true
}

impl Default for ModelConfig {
    fn default() -> Self {
        ModelConfig {
            id: String::new(),
            name: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            temperature: None,
            max_tokens: None,
            stream: true,
            context_window: None,
            custom_headers: Vec::new(),
            proxy: String::new(),
        }
    }
}

/// 给前端看的模型配置：不含密钥，只报是否已配置密钥。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicModelConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub stream: bool,
    pub has_api_key: bool,
    pub context_window: Option<u32>,
    /// 已配置的自定义请求头名称（值不回前端，编辑时留空保留旧值）。
    pub custom_header_names: Vec<String>,
    /// 是否已配置代理；`proxy_display` 为去掉账号密码后的展示串。
    pub proxy_set: bool,
    pub proxy_display: String,
}

/// 代理地址展示串：去掉 userinfo（账号密码），只留 scheme://host[:port][/path]。
pub fn redact_proxy(proxy: &str) -> String {
    let p = proxy.trim();
    if p.is_empty() {
        return String::new();
    }
    if let Some((scheme, rest)) = p.split_once("://") {
        let authority = rest.split('/').next().unwrap_or("");
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let path = &rest[authority.len()..];
        format!("{scheme}://{host}{path}")
    } else {
        // 无 scheme 的串可能是 host:port，不含凭据才原样展示
        if p.contains('@') {
            p.rsplit('@').next().unwrap_or("").to_string()
        } else {
            p.to_string()
        }
    }
}

impl From<&ModelConfig> for PublicModelConfig {
    fn from(c: &ModelConfig) -> Self {
        PublicModelConfig {
            id: c.id.clone(),
            name: c.name.clone(),
            base_url: c.base_url.clone(),
            model: c.model.clone(),
            temperature: c.temperature,
            max_tokens: c.max_tokens,
            stream: c.stream,
            has_api_key: !c.api_key.trim().is_empty(),
            context_window: c.context_window,
            custom_header_names: c
                .custom_headers
                .iter()
                .map(|h| h.name.trim().to_string())
                .filter(|n| !n.is_empty())
                .collect(),
            proxy_set: !c.proxy.trim().is_empty(),
            proxy_display: redact_proxy(&c.proxy),
        }
    }
}

/// 一条对话消息（role: system / user / assistant）。
/// `images` 为 base64 data URL（`data:image/png;base64,...`），仅 user
/// 消息有意义；组装请求时转 OpenAI 兼容 `image_url` 多模态分段。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

impl ChatMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        ChatMessage {
            role: role.into(),
            content: content.into(),
            images: Vec::new(),
        }
    }
    pub fn system(content: impl Into<String>) -> Self {
        Self::new("system", content)
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self::new("user", content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new("assistant", content)
    }
    /// 带图片的用户消息（data URL 列表）。
    pub fn user_with_images(content: impl Into<String>, images: Vec<String>) -> Self {
        let mut m = Self::user(content);
        m.images = images;
        m
    }
    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.images = images;
        self
    }
}

/// token 用量（服务端不返回时为 None）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    /// 推理 token（服务端在 completion_tokens_details 里给出时才有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

impl Usage {
    pub(crate) fn from_json(v: &serde_json::Value) -> Option<Usage> {
        if !v.is_object() {
            return None;
        }
        let get = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        Some(Usage {
            prompt_tokens: get("prompt_tokens"),
            completion_tokens: get("completion_tokens"),
            total_tokens: get("total_tokens"),
            reasoning_tokens: v
                .get("completion_tokens_details")
                .and_then(|d| d.get("reasoning_tokens"))
                .and_then(|x| x.as_u64()),
        })
    }
}

/// 流式增量：正文、推理（reasoning_content）、工具调用参数分片
/// 分开回传，UI 分开展示（工具卡实时拼参数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatDelta {
    Content(String),
    Reasoning(String),
    /// 工具调用增量：index 为本轮第几个调用，arguments_delta 为
    /// JSON 参数字符串的增量片段（拼完整后才是合法 JSON）。
    ToolCallArgs {
        index: usize,
        id: String,
        name: String,
        arguments_delta: String,
    },
}

/// 模型发起的一次工具调用（function calling）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// 参数 JSON 字符串（模型原样输出，可能不是合法 JSON，执行前需解析校验）。
    pub arguments: String,
}

impl ToolCall {
    /// 解析参数 JSON；空串按 {} 处理，非法 JSON 返回 Err 说明。
    pub fn args_json(&self) -> std::result::Result<serde_json::Value, String> {
        let raw = self.arguments.trim();
        if raw.is_empty() {
            return Ok(serde_json::json!({}));
        }
        serde_json::from_str(raw)
            .map_err(|e| format!("工具 {} 的参数不是合法 JSON：{e}", self.name))
    }

    /// 转回 OpenAI assistant 消息里的 tool_calls 元素（回填历史用）。
    pub fn to_openai(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "type": "function",
            "function": {"name": self.name, "arguments": self.arguments},
        })
    }
}

/// 一次对话的完整结果。
#[derive(Debug, Clone, Default)]
pub struct ChatOutcome {
    pub content: String,
    /// 模型推理过程（reasoning_content / reasoning），无则为空串。
    pub reasoning_content: String,
    pub usage: Option<Usage>,
    /// 本轮模型发起的工具调用（无工具调用时为空）。
    pub tool_calls: Vec<ToolCall>,
    /// choices[0].finish_reason（stop / tool_calls / length 等）。
    pub finish_reason: Option<String>,
}

/// 测试连接结果。
#[derive(Debug, Clone)]
pub struct TestOutcome {
    pub model_count: usize,
    pub models: Vec<String>,
    pub latency_ms: u64,
}

/// AI 客户端错误。Display 均为中文友好文案，且保证不含 api_key。
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("{0}")]
    Invalid(String),
    #[error("{message}")]
    Http { status: u16, message: String },
    #[error("{0}")]
    Network(String),
    #[error("请求超时（模型服务响应太慢或网络不通，可稍后重试）")]
    Timeout,
    #[error("已取消")]
    Cancelled,
    #[error("解析模型响应失败：{0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, AiError>;

/// 把文本里出现的密钥打码（服务端偶尔会在错误体里回显请求内容）。
pub(crate) fn scrub(text: &str, api_key: &str) -> String {
    let key = api_key.trim();
    if key.len() >= 4 {
        text.replace(key, "***")
    } else {
        text.to_string()
    }
}

/// 打码配置里的全部秘密：api_key、自定义请求头的值、代理密码。
pub(crate) fn scrub_config(text: &str, config: &ModelConfig) -> String {
    let mut out = scrub(text, &config.api_key);
    for h in &config.custom_headers {
        out = scrub(&out, &h.value);
    }
    // 代理 userinfo 里的密码段
    if let Some((_, rest)) = config.proxy.split_once("://") {
        if let Some((userinfo, _)) = rest.split_once('@') {
            if let Some((_, password)) = userinfo.split_once(':') {
                out = scrub(&out, password);
            }
        }
    }
    out
}

/// 规范化 base_url：去尾斜杠、容忍用户粘贴了完整的
/// `.../chat/completions` 或 `.../models`、缺 scheme 时补 https。
pub(crate) fn normalize_base_url(raw: &str) -> Result<String> {
    let mut url = raw.trim().trim_end_matches('/').to_string();
    for suffix in ["/chat/completions", "/models"] {
        if let Some(stripped) = url.strip_suffix(suffix) {
            url = stripped.trim_end_matches('/').to_string();
            break;
        }
    }
    if url.is_empty() {
        return Err(AiError::Invalid(
            "未填写接口地址（base_url），请先在 AI 设置里配置模型".to_string(),
        ));
    }
    if !url.contains("://") {
        // 本地地址默认 http，其余 https
        let host = url.split('/').next().unwrap_or("");
        let is_local = host.starts_with("localhost")
            || host.starts_with("127.")
            || host.starts_with("[::1]");
        url = format!("{}://{url}", if is_local { "http" } else { "https" });
    }
    Ok(url)
}

/// HTTP 状态码 → 中文友好错误（detail 为服务端错误信息，已打码截断）。
pub(crate) fn http_error(status: u16, body: &str, config: &ModelConfig) -> AiError {
    let detail = extract_error_detail(body);
    let detail = scrub_config(&detail, config);
    let detail: String = detail.chars().take(300).collect();
    let hint = match status {
        400 => "请求参数有误（检查模型名与参数）",
        401 => "API 密钥无效或未授权（检查密钥是否填对、是否过期）",
        403 => "无权访问（密钥权限不足或该模型未开通）",
        404 => "接口地址或模型不存在（检查 base_url 是否带 /v1、模型名是否正确）",
        408 => "请求超时（稍后重试）",
        429 => "请求被限流或额度不足（稍后重试或检查账户额度）",
        500..=599 => "模型服务内部错误（稍后重试）",
        _ => "请求失败",
    };
    let message = if detail.trim().is_empty() {
        format!("{hint}（HTTP {status}）")
    } else {
        format!("{hint}（HTTP {status}：{}）", detail.trim())
    };
    AiError::Http { status, message }
}

/// 从错误响应体里提取可读信息：优先 OpenAI 风格 error.message。
pub(crate) fn extract_error_detail(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return msg.to_string();
        }
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            return msg.to_string();
        }
        if let Some(msg) = v.get("error").and_then(|e| e.as_str()) {
            return msg.to_string();
        }
    }
    body.trim().to_string()
}

/// reqwest 传输层错误 → 中文友好错误（不带密钥：错误串只含 URL，
/// 再 scrub 一遍兜底）。
pub(crate) fn network_error(e: &reqwest::Error, config: &ModelConfig) -> AiError {
    if e.is_timeout() {
        return AiError::Timeout;
    }
    let raw = scrub_config(&e.to_string(), config);
    let lower = raw.to_lowercase();
    let hint = if lower.contains("connection refused") {
        "连接被拒绝（接口地址的服务未启动或端口不对）"
    } else if lower.contains("dns") || lower.contains("failed to lookup") {
        "域名解析失败（检查接口地址与网络）"
    } else if e.is_connect() {
        "连接失败（检查接口地址、网络与服务状态）"
    } else if lower.contains("certificate") || lower.contains("tls") {
        "TLS/证书错误（检查接口地址是否为 https、证书是否有效）"
    } else {
        "网络请求失败"
    };
    AiError::Network(format!("{hint}（原始错误：{raw}）"))
}


