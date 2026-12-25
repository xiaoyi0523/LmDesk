//! AI Agent 命令：工具调用循环入口（ai_agent_stream）、审批回填
//! （ai_tool_approve）、工具清单（ai_tools_list）。
//!
//! 事件走 `ai-agent-data`：载荷为 {request_id, kind, ...}，kind 含
//! thinking/content/step/tool_args/tool_start/tool_result/
//! approval_request/approval_resolved/chart/fileChanges/diff/
//! ssh-tunnel/todo/done/error，前端按 kind 渲染工具卡。
//! 停止生成复用 ai_chat_cancel（同一 request_id 取消标志表）。

use crate::commands::ai_tools::AiToolExecutor;
use crate::*;

use lm_ai::{AgentEvent, AgentOptions, Approver, ApprovalRequest};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};

/// 一次审批的记录（A12）：always 规则只能绑定到真实已批准的审批
/// 参数；已拒绝/已超时的审批不得建规则。
#[derive(Clone)]
struct ApprovalRecord {
    name: String,
    arguments: serde_json::Value,
    created_at: i64,
    decided: Option<bool>,
    decided_at: Option<i64>,
    expired: bool,
}

/// 审批注册表：等待中的审批 + 早到的决定（前端在审批器注册前
/// 就点了确认时先存决定，审批器注册时直接取走，防竞态丢决定）
/// + 审批记录（A12 规则绑定/超时拒绝校验）。
/// 早到决定有效期（秒）：只覆盖「审批事件已发出、审批器尚未注册」
/// 的竞态窗口，过期决定不得在很久以后被同 id 审批误取。
const EARLY_DECISION_TTL_SECS: i64 = 300;

struct ApprovalRegistry {
    waiters: HashMap<String, tokio::sync::oneshot::Sender<bool>>,
    /// 早到决定：approval_id -> (决定, 到期时间戳秒)。
    early: HashMap<String, (bool, i64)>,
    records: HashMap<String, ApprovalRecord>,
}

fn approval_registry() -> &'static Mutex<ApprovalRegistry> {
    static REGISTRY: OnceLock<Mutex<ApprovalRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(ApprovalRegistry {
            waiters: HashMap::new(),
            early: HashMap::new(),
            records: HashMap::new(),
        })
    })
}

fn now_secs_i64() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 记录审批决定的结果：已决/已过期不可改写，未知 id 不冒充已记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecisionRecord {
    Recorded,
    AlreadyDecided,
    Expired,
    Unknown,
}

/// 记录审批决定（幂等）：仅未决且未过期的记录可写入；重复点击、
/// 超时后迟到的决定一律不改写原终局（always 规则绑定靠它判定）。
fn record_approval_decision(registry: &mut ApprovalRegistry, id: &str,
    approved: bool) -> DecisionRecord {
    match registry.records.get_mut(id) {
        None => DecisionRecord::Unknown,
        Some(record) if record.expired => DecisionRecord::Expired,
        Some(record) if record.decided.is_some() => DecisionRecord::AlreadyDecided,
        Some(record) => {
            record.decided = Some(approved);
            record.decided_at = Some(now_secs_i64());
            DecisionRecord::Recorded
        }
    }
}

/// 暂存早到决定（带过期）：先清过期项，超量时清最旧一批，
/// 不再整表清空误伤其他待生效决定。
fn stash_early_decision(registry: &mut ApprovalRegistry, id: String,
    approved: bool, now: i64) {
    registry.early.retain(|_, (_, expires_at)| *expires_at > now);
    if registry.early.len() >= 64 && !registry.early.contains_key(&id) {
        let mut by_expiry: Vec<(String, i64)> = registry.early.iter()
            .map(|(k, (_, exp))| (k.clone(), *exp)).collect();
        by_expiry.sort_by_key(|(_, exp)| *exp);
        for (old, _) in by_expiry.into_iter().take(32) {
            registry.early.remove(&old);
        }
    }
    registry.early.insert(id, (approved, now + EARLY_DECISION_TTL_SECS));
}

/// 取走早到决定：已过期的决定视为不存在（审批正常等待新决定）。
fn take_early_decision(registry: &mut ApprovalRegistry, id: &str,
    now: i64) -> Option<bool> {
    match registry.early.remove(id) {
        Some((decision, expires_at)) if expires_at > now => Some(decision),
        _ => None,
    }
}

/// 前端确认/拒绝一个审批。返回是否命中等待中的审批
/// （未命中时决定会被暂存，审批器注册后立即生效）。
/// 审计口径：只有真正写入未决记录的决定记 ai_approve/ai_reject
/// 终局；未知 id（审批器尚未注册的竞态）只记 Unknown 的暂存审计，
/// 不冒充 Completed；已决/已过期的重复决定不改写、记 ignored。
#[tauri::command]
pub(crate) fn ai_tool_approve(state: State<'_, AppState>, approval_id: String,
    approved: bool) -> Result<bool, String> {
    let mut guard = approval_registry().lock().map_err(friendly)?;
    match record_approval_decision(&mut guard, &approval_id, approved) {
        DecisionRecord::Recorded => {
            let tool = guard.records.get(&approval_id)
                .map(|r| r.name.clone()).unwrap_or_default();
            drop(guard);
            audit_event(state.inner(), "ai",
                if approved { "ai_approve" } else { "ai_reject" },
                if approved { lm_core::AuditResult::Completed }
                else { lm_core::AuditResult::Cancelled },
                &approval_id,
                &format!("用户{}工具调用 {tool}",
                    if approved { "批准" } else { "拒绝" }));
            let mut guard = approval_registry().lock().map_err(friendly)?;
            if let Some(sender) = guard.waiters.remove(&approval_id) {
                let _ = sender.send(approved);
                return Ok(true);
            }
            // 记录已存在但 waiter 尚未挂上（注册竞态）：暂存待取，
            // 决定已落记录，审批器注册时按记录/暂存生效。
            stash_early_decision(&mut guard, approval_id, approved,
                now_secs_i64());
            Ok(false)
        }
        DecisionRecord::Unknown => {
            stash_early_decision(&mut guard, approval_id.clone(), approved,
                now_secs_i64());
            drop(guard);
            audit_event(state.inner(), "ai",
                if approved { "ai_approve_early" } else { "ai_reject_early" },
                lm_core::AuditResult::Unknown, &approval_id,
                "审批尚未注册，决定已暂存待生效（未记为已批准终局）");
            Ok(false)
        }
        DecisionRecord::AlreadyDecided | DecisionRecord::Expired => {
            let expired = guard.records.get(&approval_id)
                .is_some_and(|r| r.expired);
            drop(guard);
            audit_event(state.inner(), "ai", "ai_approval_decision_ignored",
                lm_core::AuditResult::Cancelled, &approval_id,
                if expired { "审批已超时过期，迟到决定已忽略、不改写终局" }
                else { "审批已有决定，重复决定已忽略、不改写终局" });
            Ok(false)
        }
    }
}

/// 全部 36 个工具定义（前端工具卡/设置页展示用）。
#[tauri::command]
pub(crate) fn ai_tools_list() -> Result<Vec<lm_ai::ToolDef>, String> {
    Ok(lm_ai::tool_definitions(None))
}

struct TauriApprover {
    /// 审计落库用（超时/取消未决审批补审计）；None 时只标过期。
    state: Option<AppState>,
}

/// 审批等待清理守卫：超时/取消丢弃 future 时也把 waiter 摘掉防泄漏，
/// 并把未决审批标 expired（A12：超时审批不得建 always 规则），
/// 同时补一条审计——此前超时/取消按拒绝处理却无任何审计记录。
/// 已决审批正常收尾不重复审计（决定时已记 ai_approve/ai_reject）。
struct WaiterGuard {
    id: String,
    state: Option<AppState>,
}
impl Drop for WaiterGuard {
    fn drop(&mut self) {
        let expired_tool = {
            let Ok(mut guard) = approval_registry().lock() else { return };
            guard.waiters.remove(&self.id);
            match guard.records.get_mut(&self.id) {
                Some(record) if record.decided.is_none() && !record.expired => {
                    record.expired = true;
                    Some(record.name.clone())
                }
                _ => None,
            }
        };
        if let (Some(tool), Some(state)) = (expired_tool, &self.state) {
            audit_event(state, "ai", "ai_approval_expired",
                lm_core::AuditResult::Cancelled, &self.id,
                &format!("工具 {tool} 审批未决即结束（超时或取消生成），已按拒绝处理、未执行"));
        }
    }
}

impl Approver for TauriApprover {
    fn approve<'a>(
        &'a self,
        request: &'a ApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        let approval_id = request.approval_id.clone();
        let record = ApprovalRecord {
            name: request.name.clone(),
            arguments: request.arguments.clone(),
            created_at: now_secs_i64(),
            decided: None,
            decided_at: None,
            expired: false,
        };
        let approver_state = self.state.clone();
        Box::pin(async move {
            let receiver = {
                let mut guard = match approval_registry().lock() {
                    Ok(guard) => guard,
                    Err(_) => return false,
                };
                if guard.records.len() > 256 {
                    let cutoff = now_secs_i64() - 3600;
                    guard.records.retain(|_, r| r.created_at >= cutoff);
                }
                guard.records.insert(approval_id.clone(), record);
                if let Some(decision) = take_early_decision(
                    &mut guard, &approval_id, now_secs_i64()) {
                    record_approval_decision(&mut guard, &approval_id, decision);
                    // 早到决定此刻才真正生效：补终局审计（暂存时只记
                    // Unknown，不冒充 Completed；工具名取记录）。
                    let tool = guard.records.get(&approval_id)
                        .map(|r| r.name.clone()).unwrap_or_default();
                    drop(guard);
                    if let Some(state) = &approver_state {
                        audit_event(state, "ai",
                            if decision { "ai_approve" } else { "ai_reject" },
                            if decision { lm_core::AuditResult::Completed }
                            else { lm_core::AuditResult::Cancelled },
                            &approval_id,
                            &format!("用户{}工具调用 {tool}（早到决定生效）",
                                if decision { "批准" } else { "拒绝" }));
                    }
                    return decision;
                }
                let (sender, receiver) = tokio::sync::oneshot::channel();
                guard.waiters.insert(approval_id.clone(), sender);
                receiver
            };
            let _guard = WaiterGuard {
                id: approval_id, state: approver_state,
            };
            receiver.await.unwrap_or(false)
        })
    }
}

/// MCP ssh_exec 审批：emit 全局事件给前端弹窗，经 ai_tool_approve 回填，
/// 120 秒超时拒绝。复用 Agent 审批注册表。
pub(crate) async fn mcp_request_approval<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    title: &str,
    detail: &str,
) -> bool {
    use tauri::Emitter as _;
    let approval_id = format!("mcp-{}", mcp_random_hex(8));
    let _ = app.emit("mcp-approval-request", serde_json::json!({
        "approval_id": approval_id,
        "title": title,
        "detail": detail,
    }));
    let request = ApprovalRequest {
        approval_id,
        tool_call_id: String::new(),
        name: "ssh_exec".to_string(),
        arguments: serde_json::json!({"detail": detail}),
        reason: title.to_string(),
    };
    use tauri::Manager as _;
    let approver = TauriApprover {
        state: Some(app.state::<AppState>().inner().clone()),
    };
    tokio::time::timeout(std::time::Duration::from_secs(120), approver.approve(&request))
        .await
        .unwrap_or(false)
}

const AGENT_SYSTEM_PROMPT: &str = "\
你现在处于 Agent 模式，可以调用工具真正执行操作（查数据库、跑命令、读写文件、联网搜索等）。\
规则：\
1. 需要连接时先用 list_assets 确认连接 id，不要编造；写 SQL 前先用 list_db_objects / db_table_ddl 看真实结构。\
2. 只读操作会直接执行；写 SQL、终端命令、写删文件等危险操作会先请用户审批，被拒绝或超时后不要重试同一操作，换一种方式或向用户说明。\
3. 多步任务先用 todo_write 列计划，做完一步更新一步。\
4. 查到可对比的数据后用 render_chart 画图呈现，不要只贴一堆数字。\
5. 工具报错时先看错误信息修正参数再重试，不要原样重复失败的调用。\
6. 全部做完后用中文简要汇报做了什么、结果如何；不要声称做了没做的事。";

/// 非 Agent 场景（生成 SQL/命令/注释等纯文本产出）：默认不暴露
/// 任何工具，避免模型调危险工具后审批无人响应卡满超时。调用方
/// 显式传 enabled_tools 时以显式名单为准（前端须同时接审批事件）。
fn scene_narrows_tools(scene: &str) -> bool {
    matches!(scene.trim(),
        "sql_generate" | "terminal_command" | "comment_generate")
}

/// 发起 Agent 工具调用对话：事件经 `ai-agent-data` 推送，
/// 审批经 ai_tool_approve 回填，停止生成用 ai_chat_cancel。
/// max_steps 缺省 10（工具轮数上限），approval_timeout_secs 缺省 120，
/// enabled_tools 缺省全部 36 个。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ai_agent_stream(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    model_id: Option<String>,
    scene: String,
    preset_id: Option<String>,
    messages: Vec<ChatMessage>,
    context: Option<String>,
    max_steps: Option<usize>,
    approval_timeout_secs: Option<u64>,
    enabled_tools: Option<Vec<String>>,
    mentioned_asset_ids: Option<Vec<String>>,
    session_id: Option<String>,
    tool_evidence: Option<Vec<crate::commands::ai::AiToolEvidenceInput>>,
) -> Result<serde_json::Value, String> {
    let emit_event = |app: &tauri::AppHandle, event: &AgentEvent| {
        let mut payload = serde_json::to_value(event).unwrap_or_default();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "request_id".to_string(),
                serde_json::Value::String(request_id.clone()),
            );
        }
        let _ = app.emit("ai-agent-data", payload);
    };

    let loaded = with_store(&state, |s| {
        let row_limit_raw = s.setting_get(QUERY_ROW_LIMIT_KEY).ok().flatten();
        Ok::<_, String>((
            ai_models_load(s)?,
            ai_presets_load(s)?,
            s.list(None).map_err(friendly)?,
            lm_db::parse_query_row_limit(row_limit_raw.as_deref()),
        ))
    });
    let (models, presets, assets, row_limit) = match loaded {
        Ok(v) => v,
        Err(e) => {
            emit_event(
                &app,
                &AgentEvent::Error {
                    message: e.clone(),
                },
            );
            return Err(e);
        }
    };
    let config = match model_id.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(id) => models.iter().find(|m| m.id == id).cloned(),
        None => models.first().cloned(),
    };
    let Some(config) = config else {
        let msg = if models.is_empty() {
            "尚未配置 AI 模型，请先在 AI 设置里添加模型（接口地址、密钥、模型名）"
                .to_string()
        } else {
            "所选模型配置不存在，请重新选择".to_string()
        };
        emit_event(
            &app,
            &AgentEvent::Error {
                message: msg.clone(),
            },
        );
        return Err(msg);
    };
    let preset = preset_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .and_then(|id| presets.iter().find(|p| p.id == id));
    let (history, user_input, user_images) = match messages.last() {
        Some(last) if last.role == "user" => (
            messages[..messages.len() - 1].to_vec(),
            last.content.clone(),
            last.images.clone(),
        ),
        _ => (messages.clone(), String::new(), Vec::new()),
    };
    let mut full = lm_ai::build_messages_with_images(
        &scene,
        preset,
        &history,
        &user_input,
        &user_images,
        context.as_deref(),
    );
    // Agent 工具规则紧跟场景系统提示词之后
    full.insert(1.min(full.len()), ChatMessage::system(AGENT_SYSTEM_PROMPT));
    // A16：已完成工具证据以 system 备注带入下一轮，防重复执行。
    // 来源：前端直传 tool_evidence，或按 session_id 读已落库消息的
    // tool_calls 摘要（后端存储透传，历史恢复 UI 由前端做）。
    let evidence: Vec<lm_core::AiToolEvidence> = match tool_evidence {
        Some(items) if !items.is_empty() => items.into_iter()
            .map(lm_core::AiToolEvidence::from).collect(),
        _ => session_id.as_deref().filter(|v| !v.trim().is_empty())
            .and_then(|sid| with_store(&state, |s| {
                s.ai_messages_list(sid).map_err(friendly)
            }).ok())
            .map(|msgs| msgs.into_iter()
                .flat_map(|m| m.tool_calls).collect())
            .unwrap_or_default(),
    };
    if let Some(note) = lm_core::ai_policy::tool_evidence_system_note(&evidence) {
        full.insert(2.min(full.len()), ChatMessage::system(note));
    }

    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Ok(mut guard) = state.ai_cancels.lock() {
        guard.insert(request_id.clone(), cancel.clone());
    }
    // Agent 运行参数持久化（8）：前端未传时读加密库 ai_agent_settings
    let settings = with_store(&state, |s| s.guard_state_get("ai_agent_settings")
        .map_err(friendly)).ok().flatten()
        .map(|g| g.value).unwrap_or(serde_json::json!({}));
    let setting_usize = |key: &str| settings.get(key).and_then(|v| v.as_u64())
        .map(|v| v as usize);
    let setting_tools = settings.get("enabled_tools").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>())
        .or_else(|| settings.get("disabled_tools").and_then(|v| v.as_array()).map(|a| {
            let disabled: Vec<String> = a.iter()
                .filter_map(|v| v.as_str().map(String::from)).collect();
            lm_ai::tools::tool_definitions(None).into_iter()
                .map(|t| t.name).filter(|n| !disabled.contains(n)).collect()
        }));
    // 原文回填豁免（A11 按资产）：只豁免「用户豁免名单 ∩ 本轮 @ 引用」
    // 的资产；工具结果再按实际来源逐条判定，本机/其他资产结果一律脱敏。
    let exempt_assets: Vec<String> = with_store(&state, |s| {
        s.guard_state_get("ai_raw_exempt_assets").map_err(friendly)
    }).ok().flatten().and_then(|g| serde_json::from_value(g.value).ok())
        .unwrap_or_default();
    let mentioned = mentioned_asset_ids.unwrap_or_default();
    let mut raw_exempt_asset_ids: Vec<String> = Vec::new();
    for id in &mentioned {
        if let Some(exempt) = exempt_assets.iter().find(|e| {
            lm_core::safety::normalize_id(e) == lm_core::safety::normalize_id(id)
        }) {
            for spelling in [id.clone(), exempt.clone()] {
                if !raw_exempt_asset_ids.contains(&spelling) {
                    raw_exempt_asset_ids.push(spelling);
                }
            }
        }
    }
    if !raw_exempt_asset_ids.is_empty() {
        audit_event(state.inner(), "ai", "ai_raw_result_exempt",
            lm_core::AuditResult::Completed, &request_id,
            &format!("本轮原文豁免资产（逐结果按来源判定）{}",
                raw_exempt_asset_ids.join(",")));
    }
    let mut executor = AiToolExecutor::new(state.inner().clone(), assets, row_limit);
    executor.mentioned_asset_ids = mentioned;
    executor.raw_exempt_asset_ids = raw_exempt_asset_ids.clone();
    executor.local.bind_cancel(cancel.clone());
    executor.local.bind_session(&request_id);
    let options = AgentOptions {
        max_steps: max_steps.or_else(|| setting_usize("max_steps"))
            .unwrap_or(10).clamp(1, 50),
        approval_timeout_secs: approval_timeout_secs
            .or_else(|| setting_usize("approval_timeout_secs").map(|v| v as u64))
            .unwrap_or(120).clamp(5, 3600),
        tool_timeout_secs: 660,
        // 非 Agent 场景未显式给工具名单时收窄为空（不被设置里
        // 保存的 enabled_tools 重新放开），防审批无人响应卡死。
        enabled_tools: match enabled_tools {
            Some(list) => Some(list),
            None if scene_narrows_tools(&scene) => Some(Vec::new()),
            None => setting_tools,
        },
        raw_result_exempt: false,
        raw_exempt_asset_ids,
        ..Default::default()
    };
    let app_events = app.clone();
    let rid = request_id.clone();
    let approver = TauriApprover { state: Some(state.inner().clone()) };
    let result = lm_ai::run_agent(
        &lm_ai::AiClient::new(),
        &config,
        &full,
        &executor,
        &approver,
        &options,
        cancel,
        move |event| {
            let mut payload = serde_json::to_value(&event).unwrap_or_default();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "request_id".to_string(),
                    serde_json::Value::String(rid.clone()),
                );
            }
            let _ = app_events.emit("ai-agent-data", payload);
        },
    )
    .await;
    if let Ok(mut guard) = state.ai_cancels.lock() {
        guard.remove(&request_id);
    }
    // outcome 不丢弃：终局审计 + 回传前端（usage/stopped_reason
    // 与 done 事件同口径，事件丢失时前端仍能落终局）。
    match result {
        Ok(outcome) => {
            let result_kind = match outcome.stopped_reason.as_str() {
                "stop" => lm_core::AuditResult::Completed,
                "cancelled" => lm_core::AuditResult::Cancelled,
                _ => lm_core::AuditResult::Partial,
            };
            audit_event(state.inner(), "ai", "ai_agent_done", result_kind,
                &request_id,
                &format!("Agent 运行结束 scene={scene} stopped_reason={} steps={} tool_calls={} executed={}",
                    outcome.stopped_reason, outcome.steps,
                    outcome.tool_calls, outcome.executed_tool_calls));
            Ok(serde_json::json!({
                "stopped_reason": outcome.stopped_reason,
                "steps": outcome.steps,
                "tool_calls": outcome.tool_calls,
                "executed_tool_calls": outcome.executed_tool_calls,
                "usage": outcome.usage,
                "last_usage": outcome.last_usage,
            }))
        }
        Err(e) => {
            let cancelled = matches!(e, lm_ai::AiError::Cancelled);
            audit_event(state.inner(), "ai",
                if cancelled { "ai_agent_cancelled" } else { "ai_agent_failed" },
                if cancelled { lm_core::AuditResult::Cancelled }
                else { lm_core::AuditResult::Failed },
                &request_id,
                &format!("Agent 运行{} scene={scene}：{e}",
                    if cancelled { "已取消" } else { "失败" }));
            Err(e.to_string())
        }
    }
}

/// 文件变更撤销/重做/账本（1）：真账本，不再 mock 成功。
#[tauri::command]
pub(crate) fn ai_file_ledger_list() -> Result<Vec<lm_ai::file_ledger::LedgerEntry>, String> {
    Ok(lm_ai::file_ledger::list_entries())
}
/// 解析撤销目标（A10）：优先 ledger_id 精确指向账本条目，查不到
/// 直接报错，绝不回退按路径撤同路径的另一条记录；带 asset_id
/// （远端变更）且无 ledger_id 时明确拒绝，不拿路径撤本机记录。
/// 旧前端只传 id_or_path 时兼容（id 精确优先，路径为旧语义）。
fn resolve_ledger_target(
    ledger_id: Option<&str>,
    operation_id: Option<&str>,
    asset_id: Option<&str>,
    id_or_path: Option<&str>,
) -> Result<String, String> {
    let entries = lm_ai::file_ledger::list_entries();
    for candidate in [ledger_id, operation_id].into_iter().flatten() {
        let candidate = candidate.trim();
        if candidate.is_empty() {
            continue;
        }
        if entries.iter().any(|e| e.id == candidate) {
            return Ok(candidate.to_string());
        }
        return Err(format!(
            "账本记录不存在：{candidate}（已按 ledger_id 精确查找，不回退路径撤销）"
        ));
    }
    if asset_id.is_some_and(|v| !v.trim().is_empty()) {
        return Err(
            "远端文件变更无本机账本记录，不支持撤销（不会按路径撤销本机同路径记录）"
                .to_string(),
        );
    }
    match id_or_path.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Ok(v.to_string()),
        None => Err("缺少 ledger_id，无法确定要撤销的变更".to_string()),
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn ai_file_revert(state: State<'_, AppState>,
    ledger_id: Option<String>, id_or_path: Option<String>,
    operation_id: Option<String>, asset_id: Option<String>,
    force: Option<bool>) -> Result<lm_ai::file_ledger::LedgerEntry, String> {
    let target = resolve_ledger_target(
        ledger_id.as_deref(), operation_id.as_deref(),
        asset_id.as_deref(), id_or_path.as_deref())?;
    let entry = lm_ai::file_ledger::revert(&target, force.unwrap_or(false))?;
    audit_event(state.inner(), "ai", "ai_file_revert",
        lm_core::AuditResult::Completed, &entry.path,
        &format!("撤销 AI 文件变更 {}", entry.id));
    Ok(entry)
}
#[tauri::command]
pub(crate) fn ai_file_redo(state: State<'_, AppState>,
    ledger_id: Option<String>, id_or_path: Option<String>,
    operation_id: Option<String>, asset_id: Option<String>)
    -> Result<lm_ai::file_ledger::LedgerEntry, String> {
    let target = resolve_ledger_target(
        ledger_id.as_deref(), operation_id.as_deref(),
        asset_id.as_deref(), id_or_path.as_deref())?;
    let entry = lm_ai::file_ledger::redo(&target)?;
    audit_event(state.inner(), "ai", "ai_file_redo",
        lm_core::AuditResult::Completed, &entry.path,
        &format!("重做 AI 文件变更 {}", entry.id));
    Ok(entry)
}
/// always 规则新增（A12）：规则只能绑定到一次真实已批准审批的
/// 完整关键参数（工具+资产+双路径/容器/隧道/URL/命令等，见
/// lm_core::ai_policy::canonical_scope）；已拒绝/已超时审批不建
/// 规则；空 scope 拒绝保存；硬敏感操作不建长期规则；保存失败
/// 返回错误不吞。前端旧载荷（tool/asset_id/path_prefix/
/// command_prefix）按最近一次同工具已批准审批绑定完整参数。
#[tauri::command]
pub(crate) fn ai_always_rule_add(state: State<'_, AppState>,
    rule: serde_json::Value) -> Result<serde_json::Value, String> {
    let tool = rule.get("tool").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if tool.is_empty() { return Err("always 规则须指定工具".into()); }
    let now = now_secs_i64();
    // 1) 定位来源审批：approval_id 精确，或最近 10 分钟内同工具
    //    已批准且与前端声明的 asset/path/command 前缀一致的一次
    let record = {
        let guard = approval_registry().lock().map_err(friendly)?;
        if let Some(approval_id) = rule.get("approval_id")
            .and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty())
        {
            guard.records.get(approval_id).cloned()
                .ok_or_else(|| "审批记录不存在，拒绝保存 always 规则".to_string())?
        } else {
            let want_asset = rule.get("asset_id").and_then(|v| v.as_str())
                .map(str::trim).filter(|v| !v.is_empty());
            let want_path = rule.get("path_prefix").and_then(|v| v.as_str())
                .map(str::trim).filter(|v| !v.is_empty());
            let want_cmd = rule.get("command_prefix").and_then(|v| v.as_str())
                .map(str::trim).filter(|v| !v.is_empty());
            guard.records.values()
                .filter(|r| r.name == tool
                    && r.decided == Some(true) && !r.expired
                    && r.decided_at.is_some_and(|t| now - t <= 600))
                .filter(|r| {
                    let args = &r.arguments;
                    let arg_asset = args.get("asset_id")
                        .and_then(|v| v.as_str()).unwrap_or("").trim();
                    if let Some(want) = want_asset {
                        if !arg_asset.is_empty()
                            && lm_core::safety::normalize_id(want)
                                != lm_core::safety::normalize_id(arg_asset) {
                            return false;
                        }
                    }
                    if let Some(want) = want_path {
                        let paths = ["path", "file_path", "from", "to",
                            "local_path", "remote_path"].iter()
                            .filter_map(|k| args.get(k).and_then(|v| v.as_str()))
                            .collect::<Vec<_>>();
                        if !paths.iter().any(|p| p.trim() == want) {
                            return false;
                        }
                    }
                    if let Some(want) = want_cmd {
                        let cmd = ["command", "sql"].iter()
                            .filter_map(|k| args.get(k).and_then(|v| v.as_str()))
                            .find(|c| !c.trim().is_empty()).unwrap_or("");
                        if cmd.trim() != want {
                            return false;
                        }
                    }
                    true
                })
                .max_by_key(|r| r.decided_at.unwrap_or(0))
                .cloned()
                .ok_or_else(|| "找不到对应的已批准审批（可能已超时/被拒绝），拒绝保存 always 规则".to_string())?
        }
    };
    if record.name != tool {
        return Err("审批工具与规则工具不一致，拒绝保存 always 规则".into());
    }
    if record.expired {
        return Err("该审批已超时，拒绝保存 always 规则".into());
    }
    match record.decided {
        Some(true) => {}
        Some(false) => return Err("该审批已被拒绝，拒绝保存 always 规则".into()),
        None => return Err("该审批尚未决定，拒绝保存 always 规则".into()),
    }
    // 2) 完整参数 scope；handle 类工具补实际归属资产
    let mut scope_args = record.arguments.clone();
    let actual_asset = resolve_rule_asset(&state, &tool, &scope_args);
    if let Some(asset_id) = &actual_asset {
        if let Some(obj) = scope_args.as_object_mut() {
            obj.entry("asset_id".to_string())
                .or_insert_with(|| serde_json::json!(asset_id));
        }
    }
    let scope = lm_core::ai_policy::canonical_scope(&scope_args);
    if scope.as_object().is_none_or(|o| o.is_empty()) {
        return Err(format!(
            "{tool} 没有可绑定的目标参数，拒绝保存空范围 always 规则"));
    }
    // 3) 硬敏感不建长期规则
    let asset_id = scope.get("asset_id").and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    let category = crate::commands::ai_tools::tool_category(&tool, &scope_args, &asset_id);
    let dangerous = category.hard_sensitive
        || lm_ai::is_dangerous_command(
            scope_args.get("command").and_then(|v| v.as_str()).unwrap_or(""))
        || lm_ai::is_dangerous_sql(
            scope_args.get("sql").and_then(|v| v.as_str()).unwrap_or(""));
    if dangerous {
        return Err("硬敏感/危险操作不创建 always 长期规则，请每次手动确认".into());
    }
    // 4) 组装规则：scope 为准，path/command 前缀仅作展示兼容
    let expires_at = rule.get("expires_at").and_then(|v| v.as_i64())
        .filter(|exp| *exp > now)
        .map(|exp| exp.min(now + 30 * 86400))
        .unwrap_or(now + 30 * 86400);
    let mut rules: Vec<serde_json::Value> = with_store(&state, |s| {
        s.guard_state_get("ai_always_allow").map_err(friendly)
    })?.and_then(|g| serde_json::from_value(g.value).ok()).unwrap_or_default();
    // 同工具同 scope 去重（更新过期时间）
    rules.retain(|r| !(r.get("tool").and_then(|v| v.as_str()) == Some(tool.as_str())
        && r.get("scope") == Some(&scope)));
    let saved = serde_json::json!({
        "id": format!("rule-{}-{}", now,
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() % 100000).unwrap_or(0)),
        "tool": tool,
        "asset_id": if asset_id.is_empty() { serde_json::Value::Null }
            else { serde_json::json!(asset_id) },
        "scope": scope,
        "path_prefix": rule.get("path_prefix").cloned().unwrap_or(serde_json::Value::Null),
        "command_prefix": rule.get("command_prefix").cloned().unwrap_or(serde_json::Value::Null),
        "expires_at": expires_at,
        "created_at": now,
    });
    rules.push(saved.clone());
    with_store(&state, |s| s.guard_state_set("ai_always_allow",
        serde_json::json!(rules), None).map_err(friendly))?;
    audit_event(state.inner(), "ai", "ai_always_rule_add",
        lm_core::AuditResult::Completed, &tool,
        &format!("新增 always 规则 scope={}",
            lm_core::ai_policy::scope_audit_summary(
                saved.get("scope").unwrap_or(&serde_json::Value::Null))));
    Ok(saved)
}

/// 规则绑定时解析实际归属资产（handle 类工具，A12/A14）。
fn resolve_rule_asset(state: &State<'_, AppState>, tool: &str,
    args: &serde_json::Value) -> Option<String> {
    match tool {
        "bashOutput" | "killShell" => {
            let shell_id = args.get("shell_id").and_then(|v| v.as_str())?;
            crate::commands::ai_tools_remote::remote_shell_asset(shell_id.trim())
        }
        "ssh_tunnel_start" | "ssh_tunnel_stop" => {
            let tunnel_id = args.get("tunnel_id").and_then(|v| v.as_str())?
                .trim().to_string();
            with_store(state, |s| {
                Ok(s.tunnel_list().map_err(friendly)?.into_iter()
                    .find(|c| c.id == tunnel_id)
                    .and_then(|c| c.ssh_asset_id))
            }).ok().flatten()
        }
        _ => args.get("asset_id").and_then(|v| v.as_str())
            .map(str::trim).filter(|v| !v.is_empty()).map(str::to_string),
    }
}
#[tauri::command]
pub(crate) fn ai_always_rule_remove(state: State<'_, AppState>, id: String)
    -> Result<bool, String> {
    let mut rules: Vec<serde_json::Value> = with_store(&state, |s| {
        s.guard_state_get("ai_always_allow").map_err(friendly)
    })?.and_then(|g| serde_json::from_value(g.value).ok()).unwrap_or_default();
    let before = rules.len();
    if id == "*" { rules.clear(); }
    else { rules.retain(|r| r.get("id").and_then(|v| v.as_str()) != Some(id.as_str())); }
    let removed = rules.len() != before;
    if removed {
        with_store(&state, |s| s.guard_state_set("ai_always_allow",
            serde_json::json!(rules), None).map_err(friendly))?;
        audit_event(state.inner(), "ai", "ai_always_rule_remove",
            lm_core::AuditResult::Completed, &id, "撤销 always 规则");
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn approval_registry_early_and_waiting_decisions() {
        // 早到决定：先 approve 后注册
        { let mut g = approval_registry().lock().unwrap();
          stash_early_decision(&mut g, "approval-test-early".into(), true, now_secs_i64()); }
        let request = ApprovalRequest {
            approval_id: "approval-test-early".to_string(),
            tool_call_id: "c1".to_string(),
            name: "write".to_string(),
            arguments: serde_json::json!({}),
            reason: "测试".to_string(),
        };
        assert!(TauriApprover { state: None }.approve(&request).await);

        // 等待中决定：注册后 approve
        let request2 = ApprovalRequest {
            approval_id: "approval-test-wait".to_string(),
            ..request.clone()
        };
        let approver = TauriApprover { state: None };
        let waiting = tokio::spawn(async move { approver.approve(&request2).await });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        { let mut g = approval_registry().lock().unwrap(); if let Some(tx) = g.waiters.remove("approval-test-wait") { let _ = tx.send(false); } }
        assert!(!waiting.await.unwrap());
    }

    #[test]
    fn ledger_target_exact_and_remote_rejected() {
        // 远端变更（带 asset_id、无 ledger_id）明确拒绝，不按路径撤本机
        let err = resolve_ledger_target(None, None, Some("ssh1"),
            Some("/etc/app.conf")).unwrap_err();
        assert!(err.contains("远端"), "{err}");
        // ledger_id 查不到不回退路径
        let err = resolve_ledger_target(Some("ledger-ghost-xyz"), None, None,
            Some("/tmp/a")).unwrap_err();
        assert!(err.contains("不回退"), "{err}");
        // 什么都不传报错
        assert!(resolve_ledger_target(None, None, None, None).is_err());
        // 旧前端只传路径兼容
        assert_eq!(
            resolve_ledger_target(None, None, None, Some("/tmp/a")).unwrap(),
            "/tmp/a"
        );
    }

    fn registry_with_record(id: &str) -> ApprovalRegistry {
        let mut registry = ApprovalRegistry {
            waiters: HashMap::new(), early: HashMap::new(),
            records: HashMap::new(),
        };
        registry.records.insert(id.into(), ApprovalRecord {
            name: "write".into(), arguments: serde_json::json!({}),
            created_at: now_secs_i64(), decided: None,
            decided_at: None, expired: false,
        });
        registry
    }

    #[test]
    fn approval_decision_cannot_be_rewritten() {
        let mut registry = registry_with_record("a1");
        assert_eq!(record_approval_decision(&mut registry, "a1", true),
            DecisionRecord::Recorded);
        // 已决不可改写（批准后迟到的拒绝不翻案，always 绑定不被污染）
        assert_eq!(record_approval_decision(&mut registry, "a1", false),
            DecisionRecord::AlreadyDecided);
        assert_eq!(registry.records["a1"].decided, Some(true));
        // 未知 id 不冒充已记录
        assert_eq!(record_approval_decision(&mut registry, "ghost", true),
            DecisionRecord::Unknown);
        assert!(!registry.records.contains_key("ghost"));
        // 已过期不可改写
        let mut registry = registry_with_record("a2");
        registry.records.get_mut("a2").unwrap().expired = true;
        assert_eq!(record_approval_decision(&mut registry, "a2", true),
            DecisionRecord::Expired);
        assert_eq!(registry.records["a2"].decided, None);
    }

    #[test]
    fn early_decision_expires() {
        let mut registry = registry_with_record("a3");
        stash_early_decision(&mut registry, "a3".into(), true, 1_000);
        // 有效期内可取
        assert_eq!(take_early_decision(&mut registry, "a3",
            1_000 + EARLY_DECISION_TTL_SECS - 1), Some(true));
        // 过期后视为不存在，审批正常等待新决定
        stash_early_decision(&mut registry, "a3".into(), true, 1_000);
        assert_eq!(take_early_decision(&mut registry, "a3",
            1_000 + EARLY_DECISION_TTL_SECS + 1), None);
        // 暂存时顺带清过期项
        stash_early_decision(&mut registry, "old".into(), false, 0);
        stash_early_decision(&mut registry, "new".into(), true,
            EARLY_DECISION_TTL_SECS + 10);
        assert!(!registry.early.contains_key("old"));
        assert!(registry.early.contains_key("new"));
    }

    #[test]
    fn non_agent_scenes_narrow_tools() {
        for scene in ["sql_generate", "terminal_command", "comment_generate"] {
            assert!(scene_narrows_tools(scene), "{scene}");
        }
        for scene in ["general", "chat", ""] {
            assert!(!scene_narrows_tools(scene), "{scene}");
        }
    }

    #[test]
    fn tools_list_has_36() {
        assert_eq!(ai_tools_list().unwrap().len(), 36);
    }
}
