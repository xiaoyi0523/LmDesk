//! 命令层分组：ai（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

// ---------------------------------------------------------------------------
// AI 功能：模型配置（密钥加密存 secret setting）、提示词预设、流式对话、
// 会话历史、最小 MCP 服务。提示词为自写（lm-ai::prompts），不抄参考实现；
// AI 生成的 SQL/命令只填入前端编辑器/输入框，后端不自动执行。
// ---------------------------------------------------------------------------

/// 前端提交的模型配置（api_key 为空/None 表示保留已存密钥）。
#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfigInput {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default = "default_true")]
    pub stream: bool,
    #[serde(default)]
    pub context_window: Option<u32>,
    #[serde(default)]
    pub custom_headers: Vec<CustomHeaderInput>,
    /// 代理 URL；None = 编辑时保留已存代理，proxy_clear=true 时清空。
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub proxy_clear: bool,
}

/// 自定义请求头输入：value 为 None/空 = 编辑时保留已存同名头的值
/// （前端不回显秘密）。
#[derive(Debug, Clone, Deserialize)]
pub struct CustomHeaderInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
}

impl ModelConfigInput {
    /// 合并秘密字段：请求头值/代理留空保留旧值（old 为已存配置）。
    pub(crate) fn merged_headers(&self, old: Option<&ModelConfig>) -> Vec<lm_ai::CustomHeader> {
        self.custom_headers
            .iter()
            .filter(|h| !h.name.trim().is_empty())
            .map(|h| {
                let value = match h.value.as_deref().map(str::trim) {
                    Some(v) if !v.is_empty() => v.to_string(),
                    _ => old
                        .and_then(|o| {
                            o.custom_headers
                                .iter()
                                .find(|x| x.name.eq_ignore_ascii_case(h.name.trim()))
                        })
                        .map(|x| x.value.clone())
                        .unwrap_or_default(),
                };
                lm_ai::CustomHeader { name: h.name.trim().to_string(), value }
            })
            .collect()
    }

    pub(crate) fn merged_proxy(&self, old: Option<&ModelConfig>) -> String {
        if self.proxy_clear {
            return String::new();
        }
        match self.proxy.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => v.to_string(),
            _ => old.map(|o| o.proxy.clone()).unwrap_or_default(),
        }
    }
}

pub(crate) fn default_true() -> bool {
    true
}

/// 生成本地唯一 id（时间纳秒 + 进程内计数）。
pub(crate) fn new_local_id(prefix: &str) -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos:x}-{n}")
}

/// 读全部模型配置（含密钥，仅后端用）。配置 JSON 经
/// secret_setting 加密落盘，明文不进 settings 表、不进日志。
pub(crate) fn ai_models_load(store: &AssetStore) -> Result<Vec<ModelConfig>, String> {
    match store.secret_setting_get("ai_models").map_err(friendly)? {
        Some(json) if !json.trim().is_empty() => {
            serde_json::from_str(&json).map_err(|e| format!("AI 模型配置损坏：{e}"))
        }
        _ => Ok(Vec::new()),
    }
}

pub(crate) fn ai_models_save(store: &AssetStore, models: &[ModelConfig]) -> Result<(), String> {
    let json = serde_json::to_string(models).map_err(friendly)?;
    store.secret_setting_set("ai_models", &json).map_err(friendly)
}

/// 读全部提示词预设；从未保存过时返回内置预设。
pub(crate) fn ai_presets_load(store: &AssetStore) -> Result<Vec<PromptPreset>, String> {
    match store.setting_get("ai_presets").map_err(friendly)? {
        Some(json) if !json.trim().is_empty() => {
            serde_json::from_str(&json).map_err(|e| format!("AI 提示词预设损坏：{e}"))
        }
        _ => Ok(lm_ai::builtin_presets()),
    }
}

pub(crate) fn ai_presets_save(store: &AssetStore, presets: &[PromptPreset]) -> Result<(), String> {
    let json = serde_json::to_string(presets).map_err(friendly)?;
    store.setting_set("ai_presets", &json).map_err(friendly)
}

#[tauri::command]
pub(crate) fn ai_models_list(state: State<'_, AppState>) -> Result<Vec<PublicModelConfig>, String> {
    with_store(&state, |s| {
        Ok(ai_models_load(s)?
            .iter()
            .map(PublicModelConfig::from)
            .collect())
    })
}

/// 保存模型配置：id 为空新建；api_key 为空/None 时保留旧密钥
/// （前端不回显密钥，编辑时不填即不改）。
#[tauri::command]
pub(crate) fn ai_model_save(
    state: State<'_, AppState>,
    config: ModelConfigInput,
) -> Result<PublicModelConfig, String> {
    with_store(&state, |s| {
        let mut models = ai_models_load(s)?;
        let existing = if config.id.trim().is_empty() {
            None
        } else {
            models.iter().position(|m| m.id == config.id)
        };
        let old = existing.map(|i| models[i].clone());
        let old_key = old.as_ref().map(|o| o.api_key.clone()).unwrap_or_default();
        let api_key = match config.api_key.as_deref().map(str::trim) {
            Some(k) if !k.is_empty() => k.to_string(),
            _ => old_key,
        };
        let saved = ModelConfig {
            id: if config.id.trim().is_empty() {
                new_local_id("model")
            } else {
                config.id.trim().to_string()
            },
            name: if config.name.trim().is_empty() {
                config.model.trim().to_string()
            } else {
                config.name.trim().to_string()
            },
            base_url: config.base_url.trim().to_string(),
            api_key,
            model: config.model.trim().to_string(),
            temperature: config.temperature,
            max_tokens: config.max_tokens,
            stream: config.stream,
            context_window: config.context_window,
            custom_headers: config.merged_headers(old.as_ref()),
            proxy: config.merged_proxy(old.as_ref()),
        };
        match existing {
            Some(i) => models[i] = saved.clone(),
            None => models.push(saved.clone()),
        }
        ai_models_save(s, &models)?;
        Ok(PublicModelConfig::from(&saved))
    })
}

#[tauri::command]
pub(crate) fn ai_model_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| {
        let mut models = ai_models_load(s)?;
        let before = models.len();
        models.retain(|m| m.id != id);
        if models.len() == before {
            return Ok(false);
        }
        ai_models_save(s, &models)?;
        Ok(true)
    })
}

/// 解析待测/待拉列表的模型配置：传 config 用表单值（api_key 为空时
/// 按 id/config.id 回填已存密钥与请求头/代理），只传 id 用已存配置。
/// 测试连接与获取模型列表共用这一条通道，密钥不经前端直连服务商。
pub(crate) fn resolve_model_config(
    state: &State<'_, AppState>,
    id: Option<String>,
    config: Option<ModelConfigInput>,
) -> Result<ModelConfig, String> {
    Ok(match config {
        Some(input) => {
            let mut key = input
                .api_key
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            if key.is_empty() {
                let lookup = id
                    .clone()
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| input.id.clone());
                if !lookup.trim().is_empty() {
                    if let Ok(models) = with_store(state, |s| ai_models_load(s)) {
                        if let Some(found) = models.iter().find(|m| m.id == lookup) {
                            key = found.api_key.clone();
                        }
                    }
                }
            }
            let old = if !input.id.trim().is_empty() {
                with_store(state, |s| ai_models_load(s))
                    .ok()
                    .and_then(|models| models.into_iter().find(|m| m.id == input.id))
            } else {
                None
            };
            ModelConfig {
                id: input.id.clone(),
                name: input.name.clone(),
                base_url: input.base_url.clone(),
                api_key: key,
                model: input.model.clone(),
                temperature: input.temperature,
                max_tokens: input.max_tokens,
                stream: input.stream,
                context_window: input.context_window,
                custom_headers: input.merged_headers(old.as_ref()),
                proxy: input.merged_proxy(old.as_ref()),
            }
        }
        None => {
            let lookup = id
                .filter(|v| !v.trim().is_empty())
                .ok_or("请先选择或填写模型配置再测试")?;
            let models = with_store(state, |s| ai_models_load(s))?;
            models
                .into_iter()
                .find(|m| m.id == lookup)
                .ok_or("模型配置不存在，请刷新后重试")?
        }
    })
}

/// 测试模型连接：成功返回含模型数与延迟的说明。
#[tauri::command]
pub(crate) async fn ai_model_test(
    state: State<'_, AppState>,
    id: Option<String>,
    config: Option<ModelConfigInput>,
) -> Result<String, String> {
    let resolved = resolve_model_config(&state, id, config)?;
    let outcome = lm_ai::AiClient::new()
        .test_connection(&resolved)
        .await
        .map_err(|e| e.to_string())?;
    let mut msg = format!(
        "连接成功：接口可用，共 {} 个模型，延迟 {} ms",
        outcome.model_count, outcome.latency_ms
    );
    let model = resolved.model.trim();
    if !model.is_empty()
        && !outcome.models.is_empty()
        && !outcome.models.iter().any(|m| m == model)
    {
        msg.push_str(&format!(
            "（注意：模型列表里没有「{model}」，请确认模型名是否正确）"
        ));
    }
    Ok(msg)
}

/// 获取服务商模型列表：与测试连接同一通道（后端带密钥 GET /models），
/// 返回模型 id 列表供前端下拉选择；拉不到时前端回退模板预置常用模型。
#[tauri::command]
pub(crate) async fn ai_model_fetch_models(
    state: State<'_, AppState>,
    id: Option<String>,
    config: Option<ModelConfigInput>,
) -> Result<Vec<String>, String> {
    let resolved = resolve_model_config(&state, id, config)?;
    let outcome = lm_ai::AiClient::new()
        .test_connection(&resolved)
        .await
        .map_err(|e| e.to_string())?;
    let mut seen = std::collections::HashSet::new();
    Ok(outcome
        .models
        .into_iter()
        .filter(|m| !m.trim().is_empty() && seen.insert(m.clone()))
        .collect())
}

#[tauri::command]
pub(crate) fn ai_presets_list(state: State<'_, AppState>) -> Result<Vec<PromptPreset>, String> {
    with_store(&state, |s| ai_presets_load(s))
}

/// 保存提示词预设：id 为空新建；内置预设可编辑（builtin 标志保留），
/// 用 ai_presets_reset 恢复默认。
#[tauri::command]
pub(crate) fn ai_preset_save(
    state: State<'_, AppState>,
    preset: PromptPreset,
) -> Result<PromptPreset, String> {
    with_store(&state, |s| {
        let mut presets = ai_presets_load(s)?;
        let mut saved = preset;
        if saved.id.trim().is_empty() {
            saved.id = new_local_id("preset");
            saved.builtin = false;
            presets.push(saved.clone());
        } else if let Some(existing) = presets.iter_mut().find(|p| p.id == saved.id) {
            saved.builtin = existing.builtin;
            *existing = saved.clone();
        } else {
            saved.builtin = false;
            presets.push(saved.clone());
        }
        ai_presets_save(s, &presets)?;
        Ok(saved)
    })
}

/// 删除提示词预设；内置预设不可删（可编辑或重置）。
#[tauri::command]
pub(crate) fn ai_preset_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| {
        let mut presets = ai_presets_load(s)?;
        let Some(pos) = presets.iter().position(|p| p.id == id) else {
            return Ok(false);
        };
        if presets[pos].builtin {
            return Err("内置预设不能删除，可编辑内容或重置恢复默认".to_string());
        }
        presets.remove(pos);
        ai_presets_save(s, &presets)?;
        Ok(true)
    })
}

/// 重置提示词预设：内置预设恢复默认内容，自定义预设原样保留
/// （与前端确认框文案一致，绝不整表删除）。
#[tauri::command]
pub(crate) fn ai_presets_reset(state: State<'_, AppState>) -> Result<Vec<PromptPreset>, String> {
    with_store(&state, |s| {
        let custom: Vec<PromptPreset> = ai_presets_load(s)?
            .into_iter()
            .filter(|p| !p.builtin)
            .collect();
        let mut merged = lm_ai::builtin_presets();
        merged.extend(custom);
        ai_presets_save(s, &merged)?;
        Ok(merged)
    })
}

/// 流式对话事件（event 名 `ai-chat-data`）。
#[derive(Serialize, Clone)]
pub struct AiChatEvent {
    pub request_id: String,
    pub delta: String,
    /// 推理增量（reasoning_content），与正文 delta 分开。
    pub reasoning_delta: String,
    pub done: bool,
    pub error: Option<String>,
    pub usage: Option<lm_ai::Usage>,
}

/// 发起 AI 对话：增量经 `ai-chat-data` 事件推送，结束发 done 事件
/// （含 usage 或 error）。messages 末条为 user 时视为本轮输入、
/// 其余为历史；scene 决定系统提示词，preset_id 指定预设时以预设为准；
/// context 为表结构/终端信息等上下文。无模型配置时发 error 事件并报错。
#[tauri::command]
pub(crate) async fn ai_chat_stream(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    model_id: Option<String>,
    scene: String,
    preset_id: Option<String>,
    messages: Vec<ChatMessage>,
    context: Option<String>,
) -> Result<(), String> {
    let emit_done = |app: &tauri::AppHandle,
                     error: Option<String>,
                     usage: Option<lm_ai::Usage>| {
        let _ = app.emit(
            "ai-chat-data",
            AiChatEvent {
                request_id: request_id.clone(),
                delta: String::new(),
                reasoning_delta: String::new(),
                done: true,
                error,
                usage,
            },
        );
    };

    let (models, presets) = match with_store(&state, |s| {
        Ok::<_, String>((ai_models_load(s)?, ai_presets_load(s)?))
    }) {
        Ok(v) => v,
        Err(e) => {
            emit_done(&app, Some(e.clone()), None);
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
        emit_done(&app, Some(msg.clone()), None);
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
    let full = lm_ai::build_messages_with_images(
        &scene,
        preset,
        &history,
        &user_input,
        &user_images,
        context.as_deref(),
    );

    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Ok(mut guard) = state.ai_cancels.lock() {
        guard.insert(request_id.clone(), cancel.clone());
    }
    let app_delta = app.clone();
    let rid = request_id.clone();
    let result = lm_ai::AiClient::new()
        .chat_stream_events(&config, &full, cancel, move |delta| {
            let (text, reasoning) = match delta {
                lm_ai::ChatDelta::Content(t) => (t, String::new()),
                lm_ai::ChatDelta::Reasoning(t) => (String::new(), t),
                // 普通对话不带工具，工具分片忽略（Agent 模式走 ai_agent_stream）
                lm_ai::ChatDelta::ToolCallArgs { .. } => (String::new(), String::new()),
            };
            let _ = app_delta.emit(
                "ai-chat-data",
                AiChatEvent {
                    request_id: rid.clone(),
                    delta: text,
                    reasoning_delta: reasoning,
                    done: false,
                    error: None,
                    usage: None,
                },
            );
        })
        .await;
    if let Ok(mut guard) = state.ai_cancels.lock() {
        guard.remove(&request_id);
    }
    match result {
        Ok(outcome) => {
            emit_done(&app, None, outcome.usage);
            Ok(())
        }
        Err(e) => {
            let msg = e.to_string();
            emit_done(&app, Some(msg.clone()), None);
            Err(msg)
        }
    }
}

/// 取消进行中的 AI 对话（A13 精确取消）：只取消 request_id 对应的
/// run，并只终止该 run 的本机前台 Shell（LocalTools.bind_session
/// 以 request_id 为 session_key 登记）。未知 request_id 不触发任何
/// 终止，不影响其他并行会话的前台命令。
#[tauri::command]
pub(crate) fn ai_chat_cancel(state: State<'_, AppState>, request_id: String) -> Result<(), String> {
    let known = match state.ai_cancels.lock() {
        Ok(guard) => match guard.get(&request_id) {
            Some(flag) => {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                true
            }
            None => false,
        },
        Err(_) => false,
    };
    if known {
        let _ = crate::commands::ai_tools::ai_local_shells()
            .kill_foreground(&request_id);
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn ai_sessions_list(state: State<'_, AppState>) -> Result<Vec<lm_core::AiSession>, String> {
    with_store(&state, |s| s.ai_sessions_list().map_err(friendly))
}

#[tauri::command]
pub(crate) fn ai_session_create(
    state: State<'_, AppState>,
    title: String,
    model_id: Option<String>,
) -> Result<lm_core::AiSession, String> {
    with_store(&state, |s| {
        s.ai_session_create(&title, model_id.as_deref())
            .map_err(friendly)
    })
}

/// 更新会话标题/所用模型（前端切换模型、首条消息定标题后同步，
/// 重启恢复靠它）。title/model_id 为 None 表示不改。
#[tauri::command]
pub(crate) fn ai_session_update(
    state: State<'_, AppState>,
    id: String,
    title: Option<String>,
    model_id: Option<String>,
) -> Result<bool, String> {
    with_store(&state, |s| {
        s.ai_session_update(&id, title.as_deref(), model_id.as_deref())
            .map_err(friendly)
    })
}

#[tauri::command]
pub(crate) fn ai_session_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| s.ai_session_delete(&id).map_err(friendly))
}

#[tauri::command]
pub(crate) fn ai_messages_list(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<lm_core::AiMessage>, String> {
    with_store(&state, |s| s.ai_messages_list(&session_id).map_err(friendly))
}

/// 前端回传的 usage（落库用，字段与 lm_ai::Usage 对齐）。
#[derive(Debug, Clone, Deserialize)]
pub struct AiUsageInput {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
}

/// 前端回传的工具证据（A16，字段与 lm_core::AiToolEvidence 对齐；
/// 落库前 store 侧脱敏限长）。
#[derive(Debug, Clone, Deserialize)]
pub struct AiToolEvidenceInput {
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub ledger_id: Option<String>,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub error_kind: Option<String>,
    #[serde(default)]
    pub summary: String,
}

impl From<AiToolEvidenceInput> for lm_core::AiToolEvidence {
    fn from(v: AiToolEvidenceInput) -> Self {
        lm_core::AiToolEvidence {
            tool: v.tool,
            status: v.status,
            ledger_id: v.ledger_id,
            asset_id: v.asset_id,
            error_kind: v.error_kind,
            summary: v.summary,
        }
    }
}

/// 追加消息并落库元数据：assistant 的 usage/reasoning/工具证据（A16）、
/// user 的图片 data URL（校验格式与大小后才存）。
/// 保存失败返回错误并记日志+审计，不吞（A16）。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn ai_message_append(
    state: State<'_, AppState>,
    session_id: String,
    role: String,
    content: String,
    reasoning_content: Option<String>,
    images: Option<Vec<String>>,
    usage: Option<AiUsageInput>,
    tool_calls: Option<Vec<AiToolEvidenceInput>>,
) -> Result<lm_core::AiMessage, String> {
    let images = images.unwrap_or_default();
    if images.len() > lm_ai::MAX_IMAGES_PER_MESSAGE {
        return Err(format!(
            "单条消息最多带 {} 张图片",
            lm_ai::MAX_IMAGES_PER_MESSAGE
        ));
    }
    for url in &images {
        lm_ai::validate_image_data_url(url).map_err(|e| e.to_string())?;
    }
    let meta = lm_core::AiMessageMeta {
        reasoning_content: reasoning_content.unwrap_or_default(),
        images,
        usage: usage.map(|u| {
            (
                u.prompt_tokens as i64,
                u.completion_tokens as i64,
                u.total_tokens as i64,
            )
        }),
        tool_calls: tool_calls
            .unwrap_or_default()
            .into_iter()
            .map(lm_core::AiToolEvidence::from)
            .collect(),
    };
    let result = with_store(&state, |s| {
        s.ai_message_append_full(&session_id, &role, &content, &meta)
            .map_err(friendly)
    });
    if let Err(e) = &result {
        // A16：助手消息保存失败不再吞——记日志与审计，错误照常返回前端
        eprintln!("[ai] 消息保存失败 session={session_id} role={role}: {e}");
        audit_event(state.inner(), "ai", "ai_message_append_failed",
            lm_core::AuditResult::Failed, &session_id,
            &format!("{role} 消息保存失败：{e}"));
    }
    result
}

// ---------------------------------------------------------------------------
