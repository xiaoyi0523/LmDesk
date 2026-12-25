//! CLI diagnose：复用既有 IPC 与本地数据（连接清单/认领/自动化运行/
//! 审计）组装结构化诊断计划 JSON。只读：不执行任何动作，计划步骤
//! 标注 mode（read_only/prefill/manual）与是否需审批；拿不到的数据
//! 进 unknowns 如实说明，不编造事故结论。

use super::*;

/// 组装 diagnose 响应 data。target 可为 asset_id 或连接名（精确匹配，
/// 同名报错列候选，与 open 同口径）；无 target 时给全域摘要。
pub(crate) fn diagnose_data(
    state: &AppState,
    asset_id: Option<&str>,
    name: Option<&str>,
) -> Result<serde_json::Value, String> {
    let assets = with_store_state(state, |s| s.list(None).map_err(friendly))?;
    let target = if asset_id.map(str::trim).filter(|s| !s.is_empty()).is_some()
        || name.map(str::trim).filter(|s| !s.is_empty()).is_some() {
        Some(resolve_asset(&assets, asset_id, name)?.clone())
    } else {
        None
    };
    let runs = all_schedule_runs(state);
    let now = now_secs();
    let awaiting: Vec<&lm_core::TaskRecord> = runs.iter()
        .filter(|r| r.status == lm_core::TaskStatus::Paused
            && !r.payload.pointer("/run_detail/waiting_approval")
                .map(|v| v.is_null()).unwrap_or(true))
        .collect();
    let failed_recent: Vec<&lm_core::TaskRecord> = runs.iter()
        .filter(|r| matches!(r.status,
            lm_core::TaskStatus::Failed | lm_core::TaskStatus::Unknown)
            && r.finished_at >= now - 86400)
        .collect();
    let audit_bad = with_store_state(state, |s| {
        let filter = lm_core::AuditFilter { limit: 50, ..Default::default() };
        Ok(s.audit_list(&filter).map_err(friendly)?
            .into_iter()
            .filter(|e| matches!(e.result,
                lm_core::AuditResult::Failed | lm_core::AuditResult::Unknown))
            .count())
    }).unwrap_or(0);
    let claims = list_claims();
    let mut unknowns: Vec<String> = Vec::new();
    if target.is_none() {
        unknowns.push("未指定目标连接：计划为全域摘要，指定连接名或 --id 可收窄".into());
    }
    let mut steps = vec![
        serde_json::json!({
            "id": "check-status", "title": "确认应用与连接库状态",
            "mode": "read_only", "requires_approval": false,
            "command_hint": "lmdesk status --json",
            "evidence_refs": ["cli:status"],
        }),
        serde_json::json!({
            "id": "list-assets", "title": "核对连接清单与认领状态",
            "mode": "read_only", "requires_approval": false,
            "command_hint": "lmdesk list --json",
            "evidence_refs": ["cli:list"],
        }),
    ];
    if let Some(asset) = &target {
        steps.push(serde_json::json!({
            "id": "open-target", "title": format!("在应用中打开连接「{}」核对", asset.name),
            "mode": "manual", "requires_approval": false,
            "command_hint": format!("lmdesk open --id {}", asset.id),
            "evidence_refs": [format!("asset:{}", asset.id)],
        }));
        if current_lease(&asset.id).is_some() {
            steps.push(serde_json::json!({
                "id": "release-claim", "title": "目标连接已被 CLI 认领，界面为只读镜像",
                "mode": "manual", "requires_approval": true,
                "command_hint": format!("lmdesk release --id {}", asset.id),
                "evidence_refs": [format!("claim:{}", asset.id)],
            }));
        }
    }
    if !awaiting.is_empty() {
        steps.push(serde_json::json!({
            "id": "review-approvals",
            "title": format!("处理 {} 个等待审批的自动化运行", awaiting.len()),
            "mode": "manual", "requires_approval": true,
            "command_hint": "在应用自动化运行中心批准/拒绝",
            "evidence_refs": awaiting.iter().take(10)
                .map(|r| format!("run:{}", r.id)).collect::<Vec<_>>(),
        }));
    }
    if !failed_recent.is_empty() {
        steps.push(serde_json::json!({
            "id": "review-failures",
            "title": format!("复核近 24 小时 {} 个失败/未知自动化运行", failed_recent.len()),
            "mode": "read_only", "requires_approval": false,
            "command_hint": "在应用自动化运行中心查看日志；结果未知先核查再重试",
            "evidence_refs": failed_recent.iter().take(10)
                .map(|r| format!("run:{}", r.id)).collect::<Vec<_>>(),
        }));
    }
    let by_kind = {
        let mut map = std::collections::BTreeMap::new();
        for a in &assets {
            *map.entry(a.kind.as_str().to_string()).or_insert(0usize) += 1;
        }
        map
    };
    Ok(serde_json::json!({
        "version": 1,
        "kind": "lmdesk.diagnose.plan",
        "generated_at": now,
        "app": {
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_VERSION,
            "locked": settings_backend::app_locked(),
            "frontend_ready": frontend_ready(),
        },
        "target": target.as_ref().map(|a| serde_json::json!({
            "asset_id": a.id, "name": a.name, "kind": a.kind.as_str(),
            "host": a.host.clone().unwrap_or_default(),
            "claimed": current_lease(&a.id).is_some(),
        })),
        "summary": {
            "assets_total": assets.len(),
            "assets_by_kind": by_kind,
            "claims_active": claims.len(),
            "approvals_waiting": awaiting.len(),
            "runs_failed_24h": failed_recent.len(),
            "audit_failed_recent": audit_bad,
        },
        "incidents": failed_recent.iter().take(10).map(|r| serde_json::json!({
            "run_id": r.id, "schedule_id": r.schedule_id,
            "title": r.title, "status": r.status.as_str(),
            "finished_at": r.finished_at,
            "error": r.error.chars().take(300).collect::<String>(),
        })).collect::<Vec<_>>(),
        "approvals": awaiting.iter().take(10).map(|r| serde_json::json!({
            "run_id": r.id, "schedule_id": r.schedule_id,
            "title": r.title, "started_at": r.started_at,
        })).collect::<Vec<_>>(),
        "plan": steps,
        "unknowns": unknowns,
        "message": "诊断计划已生成（只读，未执行任何动作）",
    }))
}
