//! CLI diagnose：复用既有 IPC 与本地数据（连接清单/认领/自动化运行/
//! 审计）组装结构化诊断计划 JSON。只读：不执行任何动作，计划步骤
//! 标注 mode（read_only/prefill/manual）与是否需审批；拿不到的数据
//! 进 unknowns 如实说明，不编造事故结论。
//!
//! C01：指定目标后 incidents/approvals/计划步骤按资产关系限定，
//! 跨资产运行保留 matched_targets，无归属运行单列 unattributed，
//! 全局摘要显式标 scope=global，目标摘要单列 target_summary。

use super::*;

/// 运行记录关联的资产 id 集合：顶层 asset_id + payload 内递归
/// asset_id/assetId（spec.targets、steps 目标等），去重保序。
pub(crate) fn run_asset_ids(r: &lm_core::TaskRecord) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |id: &str, out: &mut Vec<String>| {
        if !id.is_empty() && id != "local"
            && !out.iter().any(|x| x == id)
        {
            out.push(id.to_string());
        }
    };
    push(&r.asset_id.clone(), &mut out);
    fn walk(v: &serde_json::Value, out: &mut Vec<String>, depth: usize) {
        if depth > 8 {
            return;
        }
        match v {
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    if matches!(k.as_str(), "asset_id" | "assetId") {
                        if let Some(id) = x.as_str() {
                            if !id.is_empty() && id != "local"
                                && !out.iter().any(|y| y == id)
                            {
                                out.push(id.to_string());
                            }
                        }
                    }
                    walk(x, out, depth + 1);
                }
            }
            serde_json::Value::Array(a) => {
                for x in a {
                    walk(x, out, depth + 1);
                }
            }
            _ => {}
        }
    }
    walk(&r.payload, &mut out, 0);
    out
}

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
    let is_awaiting = |r: &lm_core::TaskRecord| {
        r.status == lm_core::TaskStatus::Paused
            && !r.payload.pointer("/run_detail/waiting_approval")
                .map(|v| v.is_null()).unwrap_or(true)
    };
    let is_failed_recent = |r: &lm_core::TaskRecord| {
        matches!(r.status,
            lm_core::TaskStatus::Failed | lm_core::TaskStatus::Unknown)
            && r.finished_at >= now - 86400
    };
    // 全局集合（摘要 scope=global）
    let awaiting_all: Vec<&lm_core::TaskRecord> =
        runs.iter().filter(|r| is_awaiting(r)).collect();
    let failed_all: Vec<&lm_core::TaskRecord> =
        runs.iter().filter(|r| is_failed_recent(r)).collect();
    // 目标限定集合 + 无归属单列（C01）
    let (awaiting, failed_recent, unattributed_awaiting,
        unattributed_failed) = match &target {
        Some(asset) => {
            fn pick<'a>(all: &[&'a lm_core::TaskRecord], asset_id: &str)
                -> (Vec<&'a lm_core::TaskRecord>,
                    Vec<&'a lm_core::TaskRecord>)
            {
                let mut matched = Vec::new();
                let mut unattributed = Vec::new();
                for r in all {
                    let ids = run_asset_ids(r);
                    if ids.iter().any(|id| id == asset_id) {
                        matched.push(*r);
                    } else if ids.is_empty() {
                        unattributed.push(*r);
                    }
                }
                (matched, unattributed)
            }
            let (a, ua) = pick(&awaiting_all, &asset.id);
            let (f, uf) = pick(&failed_all, &asset.id);
            (a, f, ua, uf)
        }
        None => (awaiting_all.clone(), failed_all.clone(),
            Vec::new(), Vec::new()),
    };
    let audit_count = |asset: Option<&str>| -> usize {
        with_store_state(state, |s| {
            let filter = lm_core::AuditFilter {
                limit: 50,
                asset_id: asset.unwrap_or("").to_string(),
                ..Default::default()
            };
            Ok(s.audit_list(&filter).map_err(friendly)?
                .into_iter()
                .filter(|e| matches!(e.result,
                    lm_core::AuditResult::Failed
                    | lm_core::AuditResult::Unknown))
                .count())
        }).unwrap_or(0)
    };
    let audit_bad_global = audit_count(None);
    let claims = list_claims();
    let mut unknowns: Vec<String> = Vec::new();
    if target.is_none() {
        unknowns.push("未指定目标连接：计划为全域摘要，指定连接名或 --id 可收窄".into());
    } else if !unattributed_awaiting.is_empty()
        || !unattributed_failed.is_empty()
    {
        unknowns.push(format!(
            "另有 {} 个待审批、{} 个近24小时失败运行无资产归属，\
             未计入目标范围（见 unattributed）",
            unattributed_awaiting.len(), unattributed_failed.len()));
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
            "title": format!("处理 {} 个等待审批的自动化运行{}", awaiting.len(),
                if target.is_some() { "（目标连接范围）" } else { "" }),
            "mode": "manual", "requires_approval": true,
            "command_hint": "在应用自动化运行中心批准/拒绝",
            "evidence_refs": awaiting.iter().take(10)
                .map(|r| format!("run:{}", r.id)).collect::<Vec<_>>(),
        }));
    }
    if !failed_recent.is_empty() {
        steps.push(serde_json::json!({
            "id": "review-failures",
            "title": format!("复核近 24 小时 {} 个失败/未知自动化运行{}",
                failed_recent.len(),
                if target.is_some() { "（目标连接范围）" } else { "" }),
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
    let run_json = |r: &lm_core::TaskRecord| {
        let ids = run_asset_ids(r);
        serde_json::json!({
            "run_id": r.id, "schedule_id": r.schedule_id,
            "title": r.title, "status": r.status.as_str(),
            "started_at": r.started_at, "finished_at": r.finished_at,
            "error": r.error.chars().take(300).collect::<String>(),
            // 资产归属逐项标注：跨资产保留全部 matched_targets
            "asset_ids": ids.clone(),
            "matched_targets": ids,
        })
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
        "scope": if target.is_some() { "target" } else { "global" },
        "summary": {
            "scope": "global",
            "assets_total": assets.len(),
            "assets_by_kind": by_kind,
            "claims_active": claims.len(),
            "approvals_waiting": awaiting_all.len(),
            "runs_failed_24h": failed_all.len(),
            "audit_failed_recent": audit_bad_global,
        },
        "target_summary": target.as_ref().map(|a| serde_json::json!({
            "scope": "target",
            "asset_id": a.id,
            "approvals_waiting": awaiting.len(),
            "runs_failed_24h": failed_recent.len(),
            "audit_failed_recent": audit_count(Some(&a.id)),
            "claimed": current_lease(&a.id).is_some(),
        })),
        "incidents": failed_recent.iter().take(10)
            .map(|r| run_json(r)).collect::<Vec<_>>(),
        "approvals": awaiting.iter().take(10)
            .map(|r| run_json(r)).collect::<Vec<_>>(),
        "unattributed": {
            "approvals": unattributed_awaiting.iter().take(10)
                .map(|r| run_json(r)).collect::<Vec<_>>(),
            "incidents": unattributed_failed.iter().take(10)
                .map(|r| run_json(r)).collect::<Vec<_>>(),
            "approvals_waiting": unattributed_awaiting.len(),
            "runs_failed_24h": unattributed_failed.len(),
        },
        "plan": steps,
        "unknowns": unknowns,
        "message": "诊断计划已生成（只读，未执行任何动作）",
    }))
}
