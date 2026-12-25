//! Agent 工具调用循环：OpenAI tools/function calling 多轮执行。
//!
//! 流程：模型流式输出（正文/推理/工具参数分片）→ 有 tool_calls 就
//! 逐个判定审批（只读直接执行、危险等用户确认、超时拒绝）→ 执行
//! 结果以 role=tool 回填 → 下一轮，直到模型不再调工具或步数上限
//! （默认 10 轮工具执行，之后强制无工具收尾一轮防死循环）。
//! 全程经 [`AgentEvent`] 把卡片数据推给前端；`cancel` 置位即停
//! （等模型/等审批/等工具时都尽快返回 [`AiError::Cancelled`]）。

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::tools::{
    classify_tool, tool_definitions, validate_tool_args, ApprovalDecision, ToolDef,
};
use crate::tool_compact::{
    compact_history, internal_tool_defs, truncate_history, CompactState, FETCH_DEFAULT_CHARS,
};
use crate::{
    build_request_payload_with_tools, build_tool_round_payload,
    input_token_budget, tool_schema_tokens, AiClient, AiError, ChatDelta, ChatMessage,
    ModelConfig, Result, ToolCall, Usage,
};

/// 工具执行结果：回填给模型的文本 + 给前端的卡片数据。
#[derive(Debug, Clone, Default)]
pub struct ToolOutcome {
    /// 回填 role=tool 的内容（过长会在循环里截断）。
    pub content: String,
    /// 是否为错误结果（模型据此改道，前端卡片标红）。
    pub is_error: bool,
    /// 结构化卡片数据（图表/文件变更/diff/隧道等），随 tool_result 事件发出；
    /// 也可以用 [`ToolOutcome::with_event`] 发独立的 chart/fileChanges 等事件。
    pub card: Option<Value>,
    /// 执行中产生的独立事件（chart / fileChanges / diff / ssh-tunnel / todo 等），
    /// 循环会在 tool_result 之前逐个发出。
    pub events: Vec<AgentEvent>,
    /// 本结果数据的真实来源资产 id（A11）：执行器按实际目标填写，
    /// 无法识别/混合来源留 None。原文豁免只认这个字段，不认模型参数。
    pub source_asset_id: Option<String>,
    /// 执行器断言本结果数据全部来自 `source_asset_id`、可申请原文
    /// 豁免（默认 false）。最终是否豁免还要该 id 命中
    /// [`AgentOptions::raw_exempt_asset_ids`]；两者缺一律脱敏。
    pub raw_exempt_allowed: bool,
}

impl ToolOutcome {
    pub fn ok(content: impl Into<String>) -> Self {
        ToolOutcome {
            content: content.into(),
            ..Default::default()
        }
    }
    pub fn error(content: impl Into<String>) -> Self {
        ToolOutcome {
            content: content.into(),
            is_error: true,
            ..Default::default()
        }
    }
    pub fn with_card(mut self, card: Value) -> Self {
        self.card = Some(card);
        self
    }
    pub fn with_event(mut self, event: AgentEvent) -> Self {
        self.events.push(event);
        self
    }
    /// 标注数据来源资产（A11）；`raw_exempt_allowed=true` 表示执行器
    /// 断言数据全部来自该资产、可申请原文豁免（仍需命中豁免名单）。
    pub fn with_source_asset(mut self, asset_id: impl Into<String>, raw_exempt_allowed: bool) -> Self {
        self.source_asset_id = Some(asset_id.into());
        self.raw_exempt_allowed = raw_exempt_allowed;
        self
    }
}

/// 工具执行器（应用层实现：数据库/SSH/Docker/SCP/隧道等；
/// 本地文件/Shell/网络可复用 [`crate::local`]）。
/// 用手写 Pin<Box<dyn Future>> 避免给 lm-ai 引 async-trait 依赖。
pub trait ToolExecutor: Send + Sync {
    /// 执行一个工具。实现方应自己做超时与结果截断的下限保护；
    /// 循环层另有 tool_timeout 兜底。返回 Err(String) 等价 error 结果。
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = std::result::Result<ToolOutcome, String>> + Send + 'a>>;

    /// 审批判定：缺省按 [`classify_tool`]；应用层可叠加上下文
    /// （如连接只读模式直接 Block 写操作、已信任的连接放行等）。
    fn approval(&self, name: &str, args: &Value) -> ApprovalDecision {
        classify_tool(name, args)
    }
}

/// 一次审批请求（发给前端审批卡的数据）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub tool_call_id: String,
    pub name: String,
    pub arguments: Value,
    /// 中文原因（为什么需要确认）。
    pub reason: String,
}

/// 审批通道（应用层实现：发事件给前端、等确认/拒绝命令回填）。
pub trait Approver: Send + Sync {
    /// 等待用户决定：true=批准执行，false=拒绝。超时由循环层控制
    /// （超时按拒绝处理并回填模型）。
    fn approve<'a>(
        &'a self,
        request: &'a ApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

/// 永远批准 / 永远拒绝的审批器（测试与无头场景用）。
pub struct StaticApprover(pub bool);
impl Approver for StaticApprover {
    fn approve<'a>(
        &'a self,
        _request: &'a ApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        let value = self.0;
        Box::pin(async move { value })
    }
}

/// Agent 事件流（序列化后经 Tauri event 推前端，`kind` 即卡片标签）：
/// thinking / content / tool_start / tool_args / tool_result /
/// approval_request / approval_resolved / chart / fileChanges /
/// diff / ssh-tunnel / todo / step / done / error。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum AgentEvent {
    /// 推理增量（thinking 卡）。
    #[serde(rename = "thinking")]
    Thinking { delta: String },
    /// 正文增量。
    #[serde(rename = "content")]
    Content { delta: String },
    /// 一轮模型调用开始（step 从 1 起）。
    #[serde(rename = "step")]
    Step { step: usize, max_steps: usize },
    /// 工具参数分片（工具卡实时拼参数，arguments_delta 为增量片段）。
    #[serde(rename = "tool_args")]
    ToolArgs {
        index: usize,
        tool_call_id: String,
        name: String,
        arguments_delta: String,
    },
    /// 工具开始执行（参数已拼完整）。
    #[serde(rename = "tool_start")]
    ToolStart {
        tool_call_id: String,
        name: String,
        arguments: Value,
    },
    /// 工具执行完毕。
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_call_id: String,
        name: String,
        /// 结果预览（截断版，完整结果只回填模型）。
        content: String,
        is_error: bool,
        duration_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        card: Option<Value>,
    },
    /// 等待用户审批（前端弹审批卡，用户点确认/拒绝后经命令回填）。
    #[serde(rename = "approval_request")]
    ApprovalRequest {
        approval_id: String,
        tool_call_id: String,
        name: String,
        arguments: Value,
        reason: String,
        timeout_secs: u64,
    },
    /// 审批已决（approved=false 含拒绝与超时，timed_out 区分）。
    #[serde(rename = "approval_resolved")]
    ApprovalResolved {
        approval_id: String,
        tool_call_id: String,
        name: String,
        approved: bool,
        timed_out: bool,
    },
    /// 图表卡（render_chart）。
    #[serde(rename = "chart")]
    Chart { chart: Value },
    /// 文件变更卡（write/edit/delete/move/copy/mkdir/scp 的变更清单）。
    #[serde(rename = "fileChanges")]
    FileChanges { changes: Value },
    /// diff 卡（edit/write 的 unified diff）。
    #[serde(rename = "diff")]
    Diff { path: String, diff: String },
    /// SSH 隧道卡（启动/停止/状态）。
    #[serde(rename = "ssh-tunnel")]
    SshTunnel { tunnel: Value },
    /// 任务清单卡（todo_write）。
    #[serde(rename = "todo")]
    Todo { todos: Value },
    /// 全部结束。
    #[serde(rename = "done")]
    Done {
        steps: usize,
        tool_calls: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
        /// 最后一轮模型调用的 usage（A16：上下文占用按它算，usage 为全轮累计）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_usage: Option<Usage>,
        /// stop=模型自然结束，step_limit=步数上限强制收尾，cancelled=用户停止。
        stopped_reason: String,
        /// 省 token 三招本轮省下的字符数（压缩+去重+结构索引）。
        #[serde(default)]
        saved_chars: usize,
    },
    /// 出错结束。
    #[serde(rename = "error")]
    Error { message: String },
}

/// Agent 循环选项。
#[derive(Debug, Clone)]
pub struct AgentOptions {
    /// 【已废弃，A11】旧会话级原文豁免开关：保留字段仅为调用方兼容，
    /// 不再单独作为全豁免开关——置 true 也不会跳过脱敏。原文豁免改走
    /// [`AgentOptions::raw_exempt_asset_ids`] + [`ToolOutcome::source_asset_id`]
    /// 逐结果判定。
    pub raw_result_exempt: bool,
    /// 原文豁免资产 id 名单（A11，默认空）：只有工具结果的
    /// `source_asset_id` 命中名单且执行器标了 `raw_exempt_allowed`
    /// 才跳过脱敏，其余一律脱敏。命中审计由应用层记录。
    pub raw_exempt_asset_ids: Vec<String>,
    /// 工具执行轮数上限（防死循环），默认 10。
    pub max_steps: usize,
    /// 单轮工具调用数上限（A04/A15），默认 16，实际钳制在 1..=64；
    /// 超限的调用不执行、回填错误结果明示。
    pub max_tool_calls_per_round: usize,
    /// 本次 run 工具总执行数上限（A04）：0 = 自动
    /// （`max_steps × max_tool_calls_per_round`，默认值）；>0 为显式上限。
    /// 达到上限后不再执行新调用并强制收尾（stopped_reason=tool_limit）。
    pub max_total_tool_executions: usize,
    /// 单次审批等待超时（秒），超时按拒绝，默认 120。
    pub approval_timeout_secs: u64,
    /// 单个工具执行超时（秒）兜底，默认 300（bash 自带更短的超时参数）。
    pub tool_timeout_secs: u64,
    /// 只暴露这些工具（None=全部 36 个）。
    pub enabled_tools: Option<Vec<String>>,
    /// 回填模型的单条工具结果字符上限，默认 100_000。
    pub tool_result_cap_chars: usize,
    /// 省 token 三招开关（工具输出压缩+重复去重+结构索引），默认开。
    /// 关时工具结果原样回填（仅 cap 截断），不注入内部工具。
    pub compact_tool_results: bool,
}

impl Default for AgentOptions {
    fn default() -> Self {
        AgentOptions {
            raw_result_exempt: false,
            raw_exempt_asset_ids: Vec::new(),
            max_steps: 10,
            max_tool_calls_per_round: 16,
            max_total_tool_executions: 0,
            approval_timeout_secs: 120,
            tool_timeout_secs: 300,
            enabled_tools: None,
            tool_result_cap_chars: 100_000,
            compact_tool_results: true,
        }
    }
}

/// Agent 循环结果。
#[derive(Debug, Clone, Default)]
pub struct AgentOutcome {
    /// 最终一轮的正文（各轮正文经事件流已逐段发出，这里只留收尾轮）。
    pub content: String,
    /// 全部轮次正文拼接（落库用）。
    pub full_content: String,
    pub reasoning_content: String,
    pub usage: Option<Usage>,
    /// 最后一轮 usage（A16，上下文占用口径）。
    pub last_usage: Option<Usage>,
    /// 实际执行的模型轮数（含收尾轮）。
    pub steps: usize,
    /// 实际执行的工具调用数（被拒/拦截也算一次判定，不算执行——见 executed）。
    pub tool_calls: usize,
    pub executed_tool_calls: usize,
    /// stop / step_limit / cancelled。
    pub stopped_reason: String,
    /// 省 token 三招本轮省下的字符数。
    pub saved_chars: usize,
}

fn cap_text(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_string();
    }
    let mut out: String = text.chars().take(cap).collect();
    out.push_str("\n（结果过长已截断）");
    out
}

fn add_usage(total: &mut Option<Usage>, next: Option<Usage>) {
    if let Some(u) = next {
        let entry = total.get_or_insert_with(Usage::default);
        entry.prompt_tokens += u.prompt_tokens;
        entry.completion_tokens += u.completion_tokens;
        entry.total_tokens += u.total_tokens;
        if let Some(r) = u.reasoning_tokens {
            entry.reasoning_tokens = Some(entry.reasoning_tokens.unwrap_or(0) + r);
        }
    }
}

/// 等待 future，期间轮询取消标志；取消返回 Err(Cancelled)。
async fn await_cancel<T>(
    fut: impl Future<Output = T>,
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

static APPROVAL_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 运行 Agent 工具循环。`messages` 为完整对话（含 system 与本轮 user，
/// 组装方式同普通对话）；事件经 `on_event` 同步回调（应用层转 Tauri event）。
#[allow(clippy::too_many_arguments)]
pub async fn run_agent<F: FnMut(AgentEvent)>(
    client: &AiClient,
    config: &ModelConfig,
    messages: &[ChatMessage],
    executor: &dyn ToolExecutor,
    approver: &dyn Approver,
    options: &AgentOptions,
    cancel: Arc<AtomicBool>,
    mut on_event: F,
) -> Result<AgentOutcome> {
    let mut tools: Vec<ToolDef> = tool_definitions(options.enabled_tools.as_deref());
    if options.compact_tool_results {
        tools.extend(internal_tool_defs());
    }
    // 省 token 三招状态（单次 run 内）：结果仓/去重追踪/结构索引
    let mut compact_state = CompactState::new();
    let max_steps = options.max_steps.max(1);
    // 单轮/总执行上限（A04）：总上限 0 = max_steps × 单轮上限
    let max_per_round = options.max_tool_calls_per_round.clamp(1, 64);
    let max_total_executions = if options.max_total_tool_executions > 0 {
        options.max_total_tool_executions
    } else {
        max_steps.saturating_mul(max_per_round)
    };
    // 输入 token 预算（A06 真上限，扣输出预留与工具 schema）
    let budget_tokens = input_token_budget(config, tool_schema_tokens(&tools))?;
    // 首轮 payload 按预算截断历史（仍超预算报错不发送）
    let first_payload = build_request_payload_with_tools(config, messages, &tools)?;
    let mut messages_json: Vec<Value> = first_payload
        .get("messages")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    // 省 token：历史先压缩/去重（超长 tool 结果、重复内容、重复长段落），
    // 省下的字符计入 outcome；首轮 payload 按压缩后历史重组。
    let mut history_saved = 0usize;
    if options.compact_tool_results {
        history_saved = compact_history(&mut messages_json, &mut compact_state.store);
    }
    let first_payload = if history_saved > 0 {
        build_tool_round_payload(config, &messages_json, &tools)
    } else {
        first_payload
    };
    // 本轮目标 = 首轮最后一条 user，工具轮截断时永不丢弃（A06）
    let goal_message: Option<Value> = messages_json
        .iter()
        .rev()
        .find(|m| m.get("role").and_then(|v| v.as_str()) == Some("user"))
        .cloned();

    let mut outcome = AgentOutcome::default();
    outcome.saved_chars = history_saved;
    let mut step = 0usize;
    loop {
        if cancel.load(Ordering::SeqCst) {
            outcome.stopped_reason = "cancelled".to_string();
            on_event(AgentEvent::Done {
                steps: outcome.steps,
                tool_calls: outcome.tool_calls,
                usage: outcome.usage,
                last_usage: outcome.last_usage,
                stopped_reason: "cancelled".to_string(),
                saved_chars: outcome.saved_chars,
            });
            return Err(AiError::Cancelled);
        }
        step += 1;
        // 收尾轮：步数到限或总执行数到限（A04）。收尾轮不给工具定义，
        // 模型仍返回 tool_calls 也一律不执行（见下方判定）。
        let execution_limit_hit = outcome.executed_tool_calls >= max_total_executions;
        let final_round = step > max_steps || execution_limit_hit;
        on_event(AgentEvent::Step {
            step: step.min(max_steps + 1),
            max_steps,
        });
        // 历史按输入 token 预算截断（A06）：保 system+本轮目标+最近轮次
        if step > 1 {
            if let Err(e) = truncate_history(&mut messages_json, budget_tokens, goal_message.as_ref()) {
                on_event(AgentEvent::Error { message: e.to_string() });
                return Err(e);
            }
        }
        let payload = if step == 1 {
            first_payload.clone()
        } else if final_round {
            // 步数上限：不再给工具，强制模型基于已有结果收尾
            build_tool_round_payload(config, &messages_json, &[])
        } else {
            build_tool_round_payload(config, &messages_json, &tools)
        };
        let mut round_content = String::new();
        let round = {
            let mut emit = |delta: ChatDelta| match delta {
                ChatDelta::Content(text) => {
                    round_content.push_str(&text);
                    on_event(AgentEvent::Content { delta: text });
                }
                ChatDelta::Reasoning(text) => {
                    on_event(AgentEvent::Thinking { delta: text });
                }
                ChatDelta::ToolCallArgs {
                    index,
                    id,
                    name,
                    arguments_delta,
                } => {
                    on_event(AgentEvent::ToolArgs {
                        index,
                        tool_call_id: id,
                        name,
                        arguments_delta,
                    });
                }
            };
            match client
                .chat_payload(config, payload, cancel.clone(), &mut emit)
                .await
            {
                Ok(round) => round,
                Err(e) => {
                    if matches!(e, AiError::Cancelled) {
                        outcome.stopped_reason = "cancelled".to_string();
                        on_event(AgentEvent::Done {
                            steps: outcome.steps,
                            tool_calls: outcome.tool_calls,
                            usage: outcome.usage,
                last_usage: outcome.last_usage,
                            stopped_reason: "cancelled".to_string(),
                            saved_chars: outcome.saved_chars,
                        });
                    } else {
                        on_event(AgentEvent::Error {
                            message: e.to_string(),
                        });
                    }
                    return Err(e);
                }
            }
        };
        outcome.steps = step;
        outcome.content = round.content.clone();
        if !round_content.is_empty() {
            if !outcome.full_content.is_empty() {
                outcome.full_content.push('\n');
            }
            outcome.full_content.push_str(&round_content);
        }
        outcome.reasoning_content.push_str(&round.reasoning_content);
        if round.usage.is_some() { outcome.last_usage = round.usage; }
        add_usage(&mut outcome.usage, round.usage);

        // 无工具调用（或收尾轮）：结束
        let mut calls: Vec<ToolCall> = round
            .tool_calls
            .into_iter()
            .filter(|c| !c.name.trim().is_empty())
            .collect();
        // 空 tool_call.id 本地生成稳定 ID 并回填 assistant 轮（9）
        for (i, c) in calls.iter_mut().enumerate() {
            if c.id.trim().is_empty() { c.id = format!("call_{step}_{i}"); }
        }
        // finish_reason=length/content_filter：回合被截断/拦截，
        // 即使带 tool_calls 也不执行（A05，流式与非流式同口径；
        // 流不完整无完成信号的情况已在 client 层报错）。
        let finish_reason = round.finish_reason.clone().unwrap_or_default();
        let truncated_finish = matches!(finish_reason.as_str(), "length" | "content_filter");
        if truncated_finish && !calls.is_empty() {
            let names: Vec<String> = calls.iter().map(|c| c.name.clone()).collect();
            outcome.tool_calls += calls.len();
            on_event(AgentEvent::Content { delta: format!(
                "\n（模型输出被截断/拦截 finish_reason={finish_reason}，以下工具调用未执行：{}）",
                names.join("、")) });
            outcome.stopped_reason = "incomplete".to_string();
            on_event(AgentEvent::Done { steps: outcome.steps,
                tool_calls: outcome.tool_calls, usage: outcome.usage,
                last_usage: outcome.last_usage,
                stopped_reason: "incomplete".to_string(), saved_chars: outcome.saved_chars });
            return Ok(outcome);
        }
        if final_round && !calls.is_empty() {
            // 收尾轮仍调工具：一律不执行，明示未执行清单（A04）
            let names: Vec<String> = calls.iter().map(|c| c.name.clone()).collect();
            outcome.tool_calls += calls.len();
            let (reason, label) = if execution_limit_hit && step <= max_steps {
                ("tool_limit", "工具总执行数上限")
            } else {
                ("step_limit", "步数上限")
            };
            on_event(AgentEvent::Content { delta: format!(
                "\n（{label}，以下工具调用未执行：{}）", names.join("、")) });
            outcome.stopped_reason = reason.to_string();
            on_event(AgentEvent::Done { steps: outcome.steps,
                tool_calls: outcome.tool_calls, usage: outcome.usage,
                last_usage: outcome.last_usage,
                stopped_reason: reason.to_string(), saved_chars: outcome.saved_chars });
            return Ok(outcome);
        }
        if calls.is_empty() {
            outcome.stopped_reason = if truncated_finish {
                "incomplete".to_string()
            } else if final_round && step > 1 {
                if execution_limit_hit && step <= max_steps {
                    "tool_limit".to_string()
                } else {
                    "step_limit".to_string()
                }
            } else {
                "stop".to_string()
            };
            on_event(AgentEvent::Done {
                steps: outcome.steps,
                tool_calls: outcome.tool_calls,
                usage: outcome.usage,
                last_usage: outcome.last_usage,
                stopped_reason: outcome.stopped_reason.clone(),
                saved_chars: outcome.saved_chars,
            });
            return Ok(outcome);
        }

        // assistant 轮回填（含 reasoning_content：DeepSeek 等推理模型
        // 工具循环要求把推理带回去，缺了会报错）
        let mut assistant = json!({
            "role": "assistant",
            "content": if round.content.is_empty() { Value::Null } else { json!(round.content) },
            "tool_calls": calls.iter().map(|c| c.to_openai()).collect::<Vec<_>>(),
        });
        if !round.reasoning_content.is_empty() {
            assistant["reasoning_content"] = json!(round.reasoning_content);
        }
        messages_json.push(assistant);

        for (index, call) in calls.iter().enumerate() {
            outcome.tool_calls += 1;
            let call_id = if call.id.trim().is_empty() {
                format!("call_{step}_{index}")
            } else {
                call.id.clone()
            };
            let started = Instant::now();
            let emit_result = |on_event: &mut F,
                                   content: &str,
                                   is_error: bool,
                                   card: Option<Value>| {
                on_event(AgentEvent::ToolResult {
                    tool_call_id: call_id.clone(),
                    name: call.name.clone(),
                    content: cap_text(content, 4000),
                    is_error,
                    duration_ms: started.elapsed().as_millis() as u64,
                    card,
                });
            };
            // 单轮/总执行上限（A04）：超限不执行，回填错误明示
            if index >= max_per_round {
                let text = format!(
                    "工具 {} 未执行：单轮工具调用上限 {max_per_round}，本轮第 {} 个调用超限",
                    call.name,
                    index + 1
                );
                emit_result(&mut on_event, &text, true, None);
                messages_json.push(json!({"role":"tool","tool_call_id":call_id,"content":text}));
                continue;
            }
            if outcome.executed_tool_calls >= max_total_executions {
                let text = format!(
                    "工具 {} 未执行：本次任务工具总执行上限 {max_total_executions} 已达到",
                    call.name
                );
                emit_result(&mut on_event, &text, true, None);
                messages_json.push(json!({"role":"tool","tool_call_id":call_id,"content":text}));
                continue;
            }
            // 执行层核对有效工具集合（A04/A15）：不在本轮暴露名单内
            // （未启用/不存在/模型幻觉）一律拒绝，不进审批与执行。
            let Some(tool_def) = tools.iter().find(|t| t.name == call.name) else {
                let text = format!("工具 {} 未启用或不存在，已拒绝执行", call.name);
                emit_result(&mut on_event, &text, true, None);
                messages_json.push(json!({"role":"tool","tool_call_id":call_id,"content":text}));
                continue;
            };
            // 参数解析
            let mut args = match call.args_json() {
                Ok(args) => args,
                Err(e) => {
                    emit_result(&mut on_event, &e, true, None);
                    messages_json.push(json!({
                        "role": "tool", "tool_call_id": call_id, "content": e,
                    }));
                    continue;
                }
            };
            // 剥离模型伪造的内部标记（__approved_private 等只能审批后注入）
            if let Some(obj) = args.as_object_mut() {
                obj.retain(|k, _| !k.starts_with("__"));
            }
            // 参数 schema 校验（A15）：required/类型/enum/未知参数，
            // 不合规不执行、回填错误让模型修正（审批前判定）。
            if let Err(text) = validate_tool_args(tool_def, &args) {
                emit_result(&mut on_event, &text, true, None);
                messages_json.push(json!({
                    "role": "tool", "tool_call_id": call_id, "content": text,
                }));
                continue;
            }
            // 省 token 内部工具：循环层自理（只读），不经应用层执行器与审批。
            if options.compact_tool_results
                && (call.name == "fetch_tool_result" || call.name == "schema_index")
            {
                on_event(AgentEvent::ToolStart {
                    tool_call_id: call_id.clone(),
                    name: call.name.clone(),
                    arguments: args.clone(),
                });
                outcome.executed_tool_calls += 1;
                let (text, is_error) = if call.name == "fetch_tool_result" {
                    let ref_id = args.get("ref_id").and_then(|v| v.as_str()).unwrap_or("");
                    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let limit = args
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as usize)
                        .unwrap_or(FETCH_DEFAULT_CHARS);
                    match compact_state.store.fetch(ref_id, offset, limit) {
                        Some(text) => (text, false),
                        None => (
                            format!("引用 {ref_id} 不存在或已淘汰（结果仓只保留最近若干条），请重新执行原工具获取。"),
                            true,
                        ),
                    }
                } else {
                    let asset_id = args.get("asset_id").and_then(|v| v.as_str()).unwrap_or("");
                    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                    let schema = args.get("schema").and_then(|v| v.as_str()).unwrap_or("");
                    if !compact_state.index.is_probed(asset_id, schema)
                        && compact_state.index.table_count(asset_id) == 0
                    {
                        // 未探测：经执行器探测一次建索引（审批口径同 list_db_objects）
                        let probe_args = json!({"asset_id": asset_id, "schema": schema});
                        match executor.approval("list_db_objects", &probe_args) {
                            ApprovalDecision::Direct => {
                                let probed = await_cancel(
                                    tokio::time::timeout(
                                        Duration::from_secs(options.tool_timeout_secs.max(1)),
                                        executor.execute("list_db_objects", &probe_args),
                                    ),
                                    &cancel,
                                )
                                .await;
                                match probed {
                                    Ok(Ok(Ok(out))) if !out.is_error => {
                                        let (redacted, _) =
                                            lm_core::guard::redact_full(&out.content, &[]);
                                        compact_state.index.ingest_metadata_tree(
                                            asset_id, schema, &redacted,
                                        );
                                    }
                                    Ok(Ok(Ok(out))) => {
                                        emit_result(&mut on_event, &out.content, true, None);
                                        messages_json.push(json!({
                                            "role": "tool", "tool_call_id": call_id,
                                            "content": out.content,
                                        }));
                                        continue;
                                    }
                                    Ok(Ok(Err(message))) => {
                                        emit_result(&mut on_event, &message, true, None);
                                        messages_json.push(json!({
                                            "role": "tool", "tool_call_id": call_id,
                                            "content": message,
                                        }));
                                        continue;
                                    }
                                    Ok(Err(_)) => {
                                        let text = "结构探测超时，请改用 list_db_objects 直接查看。".to_string();
                                        emit_result(&mut on_event, &text, true, None);
                                        messages_json.push(json!({
                                            "role": "tool", "tool_call_id": call_id,
                                            "content": text,
                                        }));
                                        continue;
                                    }
                                    Err(e) => {
                                        outcome.stopped_reason = "cancelled".to_string();
                                        on_event(AgentEvent::Done {
                                            steps: outcome.steps,
                                            tool_calls: outcome.tool_calls,
                                            usage: outcome.usage,
                                            last_usage: outcome.last_usage,
                                            stopped_reason: "cancelled".to_string(),
                                            saved_chars: outcome.saved_chars,
                                        });
                                        return Err(e);
                                    }
                                }
                            }
                            ApprovalDecision::Block(reason) => {
                                let text = format!("结构探测被拦截：{reason}");
                                emit_result(&mut on_event, &text, true, None);
                                messages_json.push(json!({
                                    "role": "tool", "tool_call_id": call_id, "content": text,
                                }));
                                continue;
                            }
                            ApprovalDecision::Approve(_) => {
                                let text = "该连接结构探测需要审批，请直接调用 list_db_objects 走正常审批流程。".to_string();
                                emit_result(&mut on_event, &text, true, None);
                                messages_json.push(json!({
                                    "role": "tool", "tool_call_id": call_id, "content": text,
                                }));
                                continue;
                            }
                        }
                    }
                    (compact_state.index.query(asset_id, query), false)
                };
                emit_result(&mut on_event, &text, is_error, None);
                messages_json.push(json!({
                    "role": "tool", "tool_call_id": call_id, "content": text,
                }));
                continue;
            }
            // 审批判定
            let mut approved_by_user = false;
            match executor.approval(&call.name, &args) {
                ApprovalDecision::Block(reason) => {
                    let text = format!("工具 {} 已被拦截：{reason}", call.name);
                    emit_result(&mut on_event, &text, true, None);
                    messages_json.push(json!({
                        "role": "tool", "tool_call_id": call_id, "content": text,
                    }));
                    continue;
                }
                ApprovalDecision::Approve(reason) => {
                    let approval_id = format!(
                        "approval-{}-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0),
                        APPROVAL_COUNTER.fetch_add(1, Ordering::SeqCst)
                    );
                    let request = ApprovalRequest {
                        approval_id: approval_id.clone(),
                        tool_call_id: call_id.clone(),
                        name: call.name.clone(),
                        arguments: args.clone(),
                        reason: reason.clone(),
                    };
                    on_event(AgentEvent::ApprovalRequest {
                        approval_id: approval_id.clone(),
                        tool_call_id: call_id.clone(),
                        name: call.name.clone(),
                        arguments: args.clone(),
                        reason,
                        timeout_secs: options.approval_timeout_secs,
                    });
                    let waited = await_cancel(
                        tokio::time::timeout(
                            Duration::from_secs(options.approval_timeout_secs.max(1)),
                            approver.approve(&request),
                        ),
                        &cancel,
                    )
                    .await;
                    let (approved, timed_out) = match waited {
                        Ok(Ok(approved)) => (approved, false),
                        Ok(Err(_)) => (false, true),
                        Err(e) => {
                            // 停止生成：审批未决直接中断整轮
                            on_event(AgentEvent::ApprovalResolved {
                                approval_id,
                                tool_call_id: call_id.clone(),
                                name: call.name.clone(),
                                approved: false,
                                timed_out: false,
                            });
                            outcome.stopped_reason = "cancelled".to_string();
                            on_event(AgentEvent::Done {
                                steps: outcome.steps,
                                tool_calls: outcome.tool_calls,
                                usage: outcome.usage,
                last_usage: outcome.last_usage,
                                stopped_reason: "cancelled".to_string(),
                                saved_chars: outcome.saved_chars,
                            });
                            return Err(e);
                        }
                    };
                    on_event(AgentEvent::ApprovalResolved {
                        approval_id,
                        tool_call_id: call_id.clone(),
                        name: call.name.clone(),
                        approved,
                        timed_out,
                    });
                    approved_by_user = approved;
                    if !approved {
                        let text = if timed_out {
                            format!(
                                "用户未在 {} 秒内确认，工具 {} 已按拒绝处理，未执行。请换一种不需要该操作的方式，或说明为什么需要它。",
                                options.approval_timeout_secs, call.name
                            )
                        } else {
                            format!(
                                "用户拒绝了工具 {} 的执行。不要重试同一操作，换一种方式或向用户说明。",
                                call.name
                            )
                        };
                        emit_result(&mut on_event, &text, true, None);
                        messages_json.push(json!({
                            "role": "tool", "tool_call_id": call_id, "content": text,
                        }));
                        continue;
                    }
                }
                ApprovalDecision::Direct => {}
            }

            if approved_by_user && call.name == "webfetch" {
                if let Some(obj) = args.as_object_mut() {
                    obj.insert("__approved_private".into(), json!(true));
                }
            }
            on_event(AgentEvent::ToolStart {
                tool_call_id: call_id.clone(),
                name: call.name.clone(),
                arguments: args.clone(),
            });
            outcome.executed_tool_calls += 1;
            let executed = await_cancel(
                tokio::time::timeout(
                    Duration::from_secs(options.tool_timeout_secs.max(1)),
                    executor.execute(&call.name, &args),
                ),
                &cancel,
            )
            .await;
            let tool_outcome = match executed {
                Ok(Ok(Ok(out))) => out,
                Ok(Ok(Err(message))) => ToolOutcome::error(message),
                Ok(Err(_elapsed)) => ToolOutcome::error(format!(
                    "工具 {} 执行超时（{} 秒），已中止等待",
                    call.name, options.tool_timeout_secs
                )),
                Err(e) => {
                    outcome.stopped_reason = "cancelled".to_string();
                    on_event(AgentEvent::Done {
                        steps: outcome.steps,
                        tool_calls: outcome.tool_calls,
                        usage: outcome.usage,
                last_usage: outcome.last_usage,
                        stopped_reason: "cancelled".to_string(),
                        saved_chars: outcome.saved_chars,
                    });
                    return Err(e);
                }
            };
            // 执行器独立事件（chart/fileChanges/diff/ssh-tunnel/todo）先发
            for event in &tool_outcome.events {
                on_event(event.clone());
            }
            // 原文豁免逐结果判定（A11）：来源资产命中豁免名单且执行器
            // 断言数据全部来自该资产才跳过脱敏；旧 raw_result_exempt
            // 会话级开关不再单独生效，来源不明/混合来源一律脱敏。
            let raw_exempt = tool_outcome.raw_exempt_allowed
                && tool_outcome.source_asset_id.as_deref().is_some_and(|source| {
                    let source = lm_core::safety::normalize_id(source);
                    options
                        .raw_exempt_asset_ids
                        .iter()
                        .any(|id| lm_core::safety::normalize_id(id) == source)
                });
            let (redacted, hits) = if raw_exempt {
                (tool_outcome.content.clone(), Vec::new())
            } else {
                lm_core::guard::redact_full(&tool_outcome.content, &[])
            };
            let processed = if options.compact_tool_results {
                let text = compact_state.process(
                    &call.name,
                    &args,
                    step,
                    &redacted,
                    tool_outcome.is_error,
                );
                outcome.saved_chars = history_saved + compact_state.saved_chars;
                text
            } else {
                redacted.clone()
            };
            let mut content = cap_text(&processed, options.tool_result_cap_chars);
            if !hits.is_empty() {
                let desc: Vec<String> = hits.iter()
                    .map(|(c, n)| format!("{c}×{n}")).collect();
                content.push_str(&format!("\n（回填前已脱敏：{}）", desc.join("、")));
            }
            emit_result(
                &mut on_event,
                &content,
                tool_outcome.is_error,
                tool_outcome.card.clone(),
            );
            messages_json.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": content,
            }));
        }
    }
}
