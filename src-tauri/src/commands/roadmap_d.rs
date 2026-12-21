//! 命令层分组：roadmap_d（路线图任务D：DIAG/ALERT/SPACE/CHECK/AI）。
//!
//! 业务逻辑在 lm-monitor::{diag,alert,space,check} 与 lm-ai::insight；
//! 本文件只做参数转换与真采集：诊断 SQL 经既有驱动 execute 执行
//! （只读，逐条捕获错误，权限不足与不支持各自标注不拖垮整批），
//! 终止会话先复核身份再执行。空间/巡检/告警/AI 为纯逻辑命令，
//! 前端状态经 JSON 传入传出（落盘由前端设置层负责）。

use crate::*;

use lm_monitor::alert::{
    classify_observations, disk_forecast, evaluate_rule, merge_incidents, notification_payload,
    AlertRule, Incident, MetricSample, NotifyChannel, Observation,
};
use lm_monitor::check::{
    abnormal_summary, diff_reports, evaluate, export_markdown, CheckItem, CheckObservation,
    CheckReport,
};
use lm_monitor::diag::{diag_queries, kill_plan, DiagEngine, KillMode};
use lm_monitor::space::{AssetSummary, SpaceStore};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DiagCollectResult {
    pub engine: String,
    pub section: String,
    pub sampled_at_ms: i64,
    pub queries: Vec<DiagQueryResult>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DiagQueryResult {
    pub name: String,
    pub note: String,
    pub required_privilege: String,
    /// ok | permission_denied | unsupported | error
    pub status: String,
    pub result: Option<Vec<QueryResult>>,
    pub error: Option<String>,
}

fn classify_error(msg: &str) -> &'static str {
    let lower = msg.to_lowercase();
    if lower.contains("permission")
        || lower.contains("access denied")
        || lower.contains("denied")
        || lower.contains("权限")
        || lower.contains("command denied")
    {
        "permission_denied"
    } else if lower.contains("does not exist")
        || lower.contains("unknown table")
        || lower.contains("no such")
        || lower.contains("undefined")
        || lower.contains("not installed")
    {
        "unsupported"
    } else {
        "error"
    }
}

/// DIAG01-05 真采集：section=slow|sessions|metrics|space|replication|config|all。
/// 仅 MySQL/PostgreSQL；其他连接种类明确报错不支持，不编数据。
#[tauri::command]
pub(crate) async fn roadmap_diag_collect(
    state: State<'_, AppState>,
    asset: Asset,
    section: String,
) -> Result<DiagCollectResult, String> {
    let engine = DiagEngine::from_kind(asset.kind.as_str()).ok_or_else(|| {
        format!(
            "性能诊断第一版仅支持 MySQL/PostgreSQL 连接，当前连接种类 {} 不支持",
            asset.kind.as_str()
        )
    })?;
    let queries = diag_queries(engine, &section);
    if queries.is_empty() {
        return Err(format!("未知诊断分区：{section}（可选 slow/sessions/metrics/space/replication/config/all）"));
    }
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let mut out = Vec::new();
    for query in queries {
        match driver.execute(&params, &query.sql).await {
            Ok(result) => out.push(DiagQueryResult {
                name: query.name,
                note: query.note,
                required_privilege: query.required_privilege,
                status: "ok".into(),
                result: Some(result),
                error: None,
            }),
            Err(e) => {
                let msg = friendly(e);
                out.push(DiagQueryResult {
                    name: query.name,
                    note: query.note,
                    required_privilege: query.required_privilege,
                    status: classify_error(&msg).into(),
                    result: None,
                    error: Some(msg),
                });
            }
        }
    }
    Ok(DiagCollectResult {
        engine: asset.kind.as_str().into(),
        section,
        sampled_at_ms: now_ms(),
        queries: out,
    })
}

/// DIAG02 终止查询/断开连接：先复核会话身份（user/host 与预期一致、
/// 会话仍存在），不一致直接拒绝，不误杀复用 id 的新会话。
#[tauri::command]
pub(crate) async fn roadmap_diag_kill(
    state: State<'_, AppState>,
    asset: Asset,
    session_id: String,
    mode: String,
    expected_user: Option<String>,
    expected_host: Option<String>,
) -> Result<String, String> {
    let engine = DiagEngine::from_kind(asset.kind.as_str())
        .ok_or_else(|| "终止会话仅支持 MySQL/PostgreSQL 连接".to_string())?;
    let kill_mode = match mode.as_str() {
        "query" => KillMode::Query,
        "connection" => KillMode::Connection,
        other => return Err(format!("未知终止方式：{other}（query=终止查询，connection=断开连接）")),
    };
    let plan = kill_plan(engine, &session_id, kill_mode)?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let recheck = driver
        .execute(&params, &plan.recheck_sql)
        .await
        .map_err(friendly)?;
    let row = recheck
        .first()
        .and_then(|r| r.rows.first())
        .ok_or_else(|| format!("会话 {session_id} 已不存在，未执行终止"))?;
    let cell = |idx: usize| {
        row.get(idx)
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default()
    };
    // recheck 列序：session_id, user_name, host, ...
    if let Some(expected) = expected_user.as_deref().filter(|s| !s.is_empty()) {
        if cell(1) != expected {
            return Err(format!(
                "会话身份已变化（预期用户 {expected}，实际 {}），拒绝终止",
                cell(1)
            ));
        }
    }
    if let Some(expected) = expected_host.as_deref().filter(|s| !s.is_empty()) {
        // MySQL HOST 形如 user@host 或 host:port，做包含匹配
        if !cell(2).contains(expected) {
            return Err(format!(
                "会话身份已变化（预期主机 {expected}，实际 {}），拒绝终止",
                cell(2)
            ));
        }
    }
    driver.execute(&params, &plan.kill_sql).await.map_err(friendly)?;
    Ok(format!(
        "已{}会话 {}（{}）",
        if kill_mode == KillMode::Query { "终止查询" } else { "断开连接" },
        plan.session_id,
        plan.warning
    ))
}

/// ALERT01+02：规则评估 + 故障分类 + 合并，一次返回事件与事件单。
#[tauri::command]
pub(crate) fn roadmap_alert_evaluate(
    rules: Vec<AlertRule>,
    samples: Vec<MetricSample>,
    observations: Vec<Observation>,
    merge_window_ms: Option<i64>,
) -> serde_json::Value {
    let events: Vec<_> = rules.iter().flat_map(|r| evaluate_rule(r, &samples)).collect();
    let incidents = merge_incidents(
        classify_observations(&observations),
        merge_window_ms.unwrap_or(300_000),
    );
    serde_json::json!({ "events": events, "incidents": incidents })
}

/// ALERT03+04：通知脱敏预览（各渠道最终载荷）与磁盘耗尽预测。
#[tauri::command]
pub(crate) fn roadmap_alert_preview(
    channel: String,
    incident: Incident,
) -> Result<serde_json::Value, String> {
    let channel = match channel.as_str() {
        "desktop" => NotifyChannel::Desktop,
        "webhook" => NotifyChannel::Webhook,
        "feishu" => NotifyChannel::Feishu,
        "dingtalk" => NotifyChannel::Dingtalk,
        "wecom" => NotifyChannel::Wecom,
        other => return Err(format!("未知通知渠道：{other}")),
    };
    Ok(notification_payload(channel, &incident))
}

#[tauri::command]
pub(crate) fn roadmap_disk_forecast(
    points: Vec<(i64, u64)>,
    total_bytes: u64,
) -> serde_json::Value {
    serde_json::to_value(disk_forecast(&points, total_bytes)).unwrap_or_default()
}

/// SPACE01-04：对前端持有的 SpaceStore JSON 执行一次操作并返回新状态
/// 与解析结果。op: add_project|link|unlink|delete_project|save_session|
/// restore|add_relation|jump|toggle_favorite|search|resolve。
#[tauri::command]
pub(crate) fn roadmap_space_apply(
    mut store: SpaceStore,
    op: String,
    payload: serde_json::Value,
    assets: Vec<AssetSummary>,
) -> Result<serde_json::Value, String> {
    let mut extra = serde_json::Value::Null;
    match op.as_str() {
        "add_project" => {
            let project = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            store.add_project(project)?;
        }
        "link" => {
            let r = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            store.link_asset(r)?;
        }
        "unlink" => store.unlink_asset(
            payload["project_id"].as_str().unwrap_or(""),
            payload["asset_id"].as_str().unwrap_or(""),
            payload["env"].as_str().unwrap_or(""),
        ),
        "delete_project" => store.delete_project(payload["project_id"].as_str().unwrap_or("")),
        "save_session" => {
            let session = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            store.save_session(session);
        }
        "restore" => {
            extra = serde_json::to_value(
                store.restore_plan(payload["project_id"].as_str().unwrap_or(""), &assets),
            )
            .map_err(|e| e.to_string())?;
        }
        "add_relation" => {
            let rel = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            store.add_relation(rel);
        }
        "jump" => {
            extra = serde_json::to_value(store.jump_from_slow_query(
                payload["database_asset_id"].as_str().unwrap_or(""),
                payload["at_ms"].as_i64().unwrap_or(0),
                payload["window_ms"].as_i64().unwrap_or(300_000),
            ))
            .map_err(|e| e.to_string())?;
        }
        "toggle_favorite" => {
            extra = serde_json::json!(store.toggle_favorite(payload["item_id"].as_str().unwrap_or("")));
        }
        "search" => {
            let items: Vec<lm_monitor::space::SearchItem> =
                serde_json::from_value(payload["items"].clone()).map_err(|e| e.to_string())?;
            extra = serde_json::to_value(store.search(
                &items,
                payload["query"].as_str().unwrap_or(""),
                payload["project_id"].as_str(),
            ))
            .map_err(|e| e.to_string())?;
        }
        "resolve" => {
            extra = serde_json::to_value(
                store.resolve_refs(payload["project_id"].as_str().unwrap_or(""), &assets),
            )
            .map_err(|e| e.to_string())?;
        }
        other => return Err(format!("未知项目空间操作：{other}")),
    }
    Ok(serde_json::json!({ "store": store, "result": extra }))
}

/// CHECK01-04：手动/计划共用 evaluate；返回报告、与上次对比、
/// 脱敏 Markdown 与异常摘要。
#[tauri::command]
pub(crate) fn roadmap_check_evaluate(
    items: Vec<CheckItem>,
    observations: Vec<CheckObservation>,
    prev_report: Option<CheckReport>,
    trigger: String,
) -> serde_json::Value {
    let now = now_ms();
    let report = evaluate(
        &items,
        &observations,
        &format!("check-{now}"),
        if trigger == "scheduled" { "scheduled" } else { "manual" },
        now,
        now,
    );
    let diff = diff_reports(prev_report.as_ref(), &report);
    serde_json::json!({
        "report": report,
        "diff": diff,
        "markdown": export_markdown(&report, &diff),
        "summary": abnormal_summary(&report),
    })
}

/// AI01：组装 SQL 诊断提示词与事实/推断/数据范围（不直接调模型，
/// 前端确认范围后经既有 ai_chat_stream 发送）。
#[tauri::command]
pub(crate) fn roadmap_ai_sql_insight(
    input: lm_ai::insight::SqlInsightInput,
) -> serde_json::Value {
    serde_json::to_value(lm_ai::insight::build_sql_insight(&input)).unwrap_or_default()
}

/// AI02+05：时间关联与健康摘要（模型文本可空，空时本地兜底保留原始结果）。
#[tauri::command]
pub(crate) fn roadmap_ai_health(
    input: lm_ai::insight::HealthSummaryInput,
    events: Vec<lm_ai::insight::Evidence>,
    window_ms: Option<i64>,
    model_text: Option<String>,
) -> serde_json::Value {
    serde_json::json!({
        "summary": lm_ai::insight::summarize_health(&input, model_text.as_deref()),
        "correlations": lm_ai::insight::correlate_timeline(&events, window_ms.unwrap_or(300_000)),
    })
}

/// AI03+04：审批计划指纹/失效判定/取消剩余，知识库文档生成。
#[tauri::command]
pub(crate) fn roadmap_ai_plan(
    steps: Vec<lm_ai::insight::PlanStep>,
    approved_fingerprint: Option<String>,
    completed_ids: Vec<String>,
) -> serde_json::Value {
    let plan = lm_ai::insight::build_approval_plan(steps);
    let valid = match &approved_fingerprint {
        Some(fp) => {
            *fp == plan.fingerprint
                && plan.steps.iter().all(|s| s.approval == "approved")
        }
        None => false,
    };
    serde_json::json!({
        "plan": plan,
        "approval_valid": valid,
        "remaining": lm_ai::insight::remaining_after_cancel(&plan, &completed_ids),
    })
}

#[tauri::command]
pub(crate) fn roadmap_ai_doc(
    kb: lm_ai::insight::KnowledgeBase,
    title: String,
) -> serde_json::Value {
    serde_json::json!({ "markdown": kb.generate_doc(&title), "sources": kb.sources() })
}
