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

/// 审批注册表：等待中的审批 + 早到的决定（前端在审批器注册前
/// 就点了确认时先存决定，审批器注册时直接取走，防竞态丢决定）。
struct ApprovalRegistry {
    waiters: HashMap<String, tokio::sync::oneshot::Sender<bool>>,
    early: HashMap<String, bool>,
}

fn approval_registry() -> &'static Mutex<ApprovalRegistry> {
    static REGISTRY: OnceLock<Mutex<ApprovalRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(ApprovalRegistry {
            waiters: HashMap::new(),
            early: HashMap::new(),
        })
    })
}

/// 前端确认/拒绝一个审批。返回是否命中等待中的审批
/// （未命中时决定会被暂存，审批器注册后立即生效）。
#[tauri::command]
pub(crate) fn ai_tool_approve(approval_id: String, approved: bool) -> Result<bool, String> {
    let mut guard = approval_registry().lock().map_err(friendly)?;
    if let Some(sender) = guard.waiters.remove(&approval_id) {
        let _ = sender.send(approved);
        return Ok(true);
    }
    if guard.early.len() > 64 {
        guard.early.clear();
    }
    guard.early.insert(approval_id, approved);
    Ok(false)
}

/// 全部 33 个工具定义（前端工具卡/设置页展示用）。
#[tauri::command]
pub(crate) fn ai_tools_list() -> Result<Vec<lm_ai::ToolDef>, String> {
    Ok(lm_ai::tool_definitions(None))
}

struct TauriApprover;

/// 审批等待清理守卫：超时/取消丢弃 future 时也把 waiter 摘掉防泄漏。
struct WaiterGuard(String);
impl Drop for WaiterGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = approval_registry().lock() {
            guard.waiters.remove(&self.0);
        }
    }
}

impl Approver for TauriApprover {
    fn approve<'a>(
        &'a self,
        request: &'a ApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        let approval_id = request.approval_id.clone();
        Box::pin(async move {
            let receiver = {
                let mut guard = match approval_registry().lock() {
                    Ok(guard) => guard,
                    Err(_) => return false,
                };
                if let Some(decision) = guard.early.remove(&approval_id) {
                    return decision;
                }
                let (sender, receiver) = tokio::sync::oneshot::channel();
                guard.waiters.insert(approval_id.clone(), sender);
                receiver
            };
            let _guard = WaiterGuard(approval_id);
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
    tokio::time::timeout(std::time::Duration::from_secs(120), TauriApprover.approve(&request))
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

/// 发起 Agent 工具调用对话：事件经 `ai-agent-data` 推送，
/// 审批经 ai_tool_approve 回填，停止生成用 ai_chat_cancel。
/// max_steps 缺省 10（工具轮数上限），approval_timeout_secs 缺省 120，
/// enabled_tools 缺省全部 33 个。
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
) -> Result<(), String> {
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

    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Ok(mut guard) = state.ai_cancels.lock() {
        guard.insert(request_id.clone(), cancel.clone());
    }
    let executor = AiToolExecutor::new(state.inner().clone(), assets, row_limit);
    executor.local.bind_cancel(cancel.clone());
    let options = AgentOptions {
        max_steps: max_steps.unwrap_or(10).clamp(1, 50),
        approval_timeout_secs: approval_timeout_secs.unwrap_or(120).clamp(5, 3600),
        // bash/SCP 最长 600 秒，工具超时兜底放宽到 660
        tool_timeout_secs: 660,
        enabled_tools,
        ..Default::default()
    };
    let app_events = app.clone();
    let rid = request_id.clone();
    let result = lm_ai::run_agent(
        &lm_ai::AiClient::new(),
        &config,
        &full,
        &executor,
        &TauriApprover,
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
    match result {
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn approval_registry_early_and_waiting_decisions() {
        // 早到决定：先 approve 后注册
        ai_tool_approve("approval-test-early".to_string(), true).unwrap();
        let request = ApprovalRequest {
            approval_id: "approval-test-early".to_string(),
            tool_call_id: "c1".to_string(),
            name: "write".to_string(),
            arguments: serde_json::json!({}),
            reason: "测试".to_string(),
        };
        assert!(TauriApprover.approve(&request).await);

        // 等待中决定：注册后 approve
        let request2 = ApprovalRequest {
            approval_id: "approval-test-wait".to_string(),
            ..request.clone()
        };
        let approver = TauriApprover;
        let waiting = tokio::spawn(async move { approver.approve(&request2).await });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(ai_tool_approve("approval-test-wait".to_string(), false).unwrap());
        assert!(!waiting.await.unwrap());
    }

    #[test]
    fn tools_list_has_33() {
        assert_eq!(ai_tools_list().unwrap().len(), 33);
    }
}
