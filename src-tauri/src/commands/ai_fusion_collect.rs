//! AI 全域融合证据采集：feed/audit/health/task/asset 真实聚合、
//! 规则诊断、事故去重聚合（命令层 ai_fusion.rs 调用）。
//!
//! 时间口径：audit/health/task 落库为秒，feed/窗口为毫秒，采集时
//! 统一换算到毫秒再比较与落证据（此前混用导致审计/任务证据恒空、
//! 健康时间 1970）。feed 由直采数据派生，同资产离线/同一任务失败
//! 去重只计一次。所有证据 title/detail/资产名/错误串先脱敏，
//! redaction_level 如实标注 redacted。

use crate::commands::ai_fusion::now_ms;
use crate::commands::feed::{feed_store, gather};
use crate::*;
use lm_ai::orchestrator::*;
use std::collections::HashSet;

// ------------------------------------------------------------ 证据采集

pub(crate) struct Collected {
    pub(crate) evidence: Vec<Evidence>,
    pub(crate) missing: Vec<String>,
    pub(crate) store_locked: bool,
    pub(crate) asset_count: usize,
    pub(crate) offline_count: usize,
    /// feed 与直采同源重复被去掉的条数（诊断事件里明示）。
    pub(crate) deduplicated: usize,
}

fn asset_filter(ctx: &ContextEnvelope, asset_id: &str) -> bool {
    ctx.asset_ids.is_empty() || ctx.asset_ids.iter().any(|id| id == asset_id)
}

/// 证据收尾：title/detail 脱敏、redaction_level 如实标 redacted、
/// 刷新哈希。所有采集证据统一走这里，不留未脱敏的标题/资产名/错误串。
fn finish_evidence(mut ev: Evidence) -> Evidence {
    ev.title = redact_outbound(&ev.title).0;
    ev.detail = redact_outbound(&ev.detail).0;
    ev.redaction_level = "redacted".to_string();
    ev.refresh_hash();
    ev
}

/// 真实证据组装：asset/health/audit 失败/task 失败/feed 告警。
/// 连接库未解锁或某类数据为空时生成 empty/unavailable 证据如实标注。
pub(crate) fn collect_evidence(state: &AppState, ctx: &ContextEnvelope) -> Collected {
    let now = now_ms();
    let window_from = if ctx.time_range.from_ms > 0 {
        ctx.time_range.from_ms
    } else {
        now - 24 * 3600 * 1000
    };
    let window_to = ctx.time_range.to_ms;
    let mut evidence: Vec<Evidence> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut asset_count = 0usize;
    let mut offline_count = 0usize;

    let store_result = with_store_state(state, |store| {
        let assets = store.list(None).map_err(friendly)?;
        let health = store.health_list().map_err(friendly)?;
        let filter = lm_core::AuditFilter {
            limit: 500,
            ..Default::default()
        };
        let audits = store.audit_list(&filter).map_err(friendly)?;
        let tasks = store.task_list(None, None, 200).map_err(friendly)?;
        Ok((assets, health, audits, tasks))
    });

    let store_locked = store_result.is_err();
    match store_result {
        Ok((assets, health, audits, tasks)) => {
            let live: Vec<_> = assets
                .iter()
                .filter(|a| a.deleted_at.is_none() && asset_filter(ctx, &a.id))
                .collect();
            asset_count = live.len();
            if live.is_empty() {
                missing.push("范围内没有连接资产".to_string());
                evidence.push(empty_evidence(
                    "ev-empty-assets", "asset", "inventory", "无资产",
                    "当前范围内没有连接资产，无法做资产级诊断", now,
                ));
            } else {
                let names: Vec<String> = live
                    .iter()
                    .take(20)
                    .map(|a| format!("{}({:?})", a.name, a.kind))
                    .collect();
                evidence.push(finish_evidence(Evidence::new(
                    "ev-assets", "asset", "inventory",
                    format!("范围内资产 {} 个", live.len()),
                    names.join("、"), now,
                )));
            }

            let mut offline = 0usize;
            for h in health.iter().filter(|h| asset_filter(ctx, &h.asset_id)) {
                if h.status == "offline" {
                    offline += 1;
                    let mut ev = Evidence::new(
                        format!("ev-health-{}", h.asset_id), "health", "offline",
                        "资产离线",
                        format!(
                            "status=offline error={}",
                            h.error.clone().unwrap_or_default()
                        ),
                        // checked_at 为秒，换算毫秒（此前直接当毫秒显示 1970）
                        if h.checked_at > 0 { secs_to_ms(h.checked_at) } else { now },
                    );
                    ev.asset_id = h.asset_id.clone();
                    ev.jump_ref = h.asset_id.clone();
                    evidence.push(finish_evidence(ev));
                }
            }
            offline_count = offline;
            if health.is_empty() {
                missing.push("没有健康检测记录（未做过资产健康检查）".to_string());
            }

            let failed_audits: Vec<_> = audits
                .iter()
                .filter(|a| {
                    matches!(a.result, lm_core::AuditResult::Failed)
                        && epoch_in_window_ms(a.created_at, window_from, window_to)
                        && asset_filter(ctx, &a.asset_id)
                })
                .take(20)
                .collect();
            if failed_audits.is_empty() {
                evidence.push(empty_evidence(
                    "ev-empty-audit", "audit", "no_failure",
                    "时间窗内无失败审计", "审计日志中未发现失败记录", now,
                ));
            }
            for (i, a) in failed_audits.iter().enumerate() {
                let mut ev = Evidence::new(
                    format!("ev-audit-{}", if a.id.is_empty() { i.to_string() } else { a.id.clone() }),
                    "audit", "failure",
                    format!("{} {} 失败", a.entrypoint, a.action),
                    a.detail.clone(),
                    secs_to_ms(a.created_at),
                );
                ev.asset_id = a.asset_id.clone();
                ev.jump_ref = a.id.clone();
                evidence.push(finish_evidence(ev));
            }

            let failed_tasks: Vec<_> = tasks
                .iter()
                .filter(|t| {
                    matches!(t.status.as_str(), "failed" | "partial" | "unknown")
                        && (t.started_at == 0
                            || epoch_in_window_ms(t.started_at, window_from, window_to))
                        && asset_filter(ctx, &t.asset_id)
                })
                .take(20)
                .collect();
            for t in failed_tasks {
                let ts = if t.finished_at > 0 { t.finished_at } else { t.started_at };
                let mut ev = Evidence::new(
                    format!("ev-task-{}", t.id), "task", t.status.as_str(),
                    format!("任务{}：{}", t.status.label(), t.title),
                    t.error.clone(),
                    if ts > 0 { secs_to_ms(ts) } else { now },
                );
                ev.asset_id = t.asset_id.clone();
                ev.jump_ref = t.id.clone();
                evidence.push(finish_evidence(ev));
            }
        }
        Err(e) => {
            missing.push(format!("连接库不可用：{}", redact_outbound(&e).0));
            let mut ev = empty_evidence(
                "ev-unavailable-store", "asset", "store_locked",
                "连接库未解锁", &e, now,
            );
            ev.status = "unavailable".to_string();
            evidence.push(ev);
        }
    }

    // feed 告警（真实聚合；失败如实标注，不编造）。
    // feed 由 health/task/audit 派生，与直采同源的条目在下面去重。
    match feed_store() {
        Ok(store) => {
            let result = store.generate(&gather(state));
            let alerts: Vec<_> = result
                .items
                .iter()
                .filter(|i| matches!(i.level.as_str(), "critical" | "warning"))
                .filter(|i| asset_filter(ctx, &i.asset_id))
                .take(20)
                .collect();
            if alerts.is_empty() {
                evidence.push(empty_evidence(
                    "ev-empty-feed", "feed", "no_alert",
                    "动态流无告警", "feed 当前没有 warning/critical 条目", now,
                ));
            }
            for item in alerts {
                let mut ev = Evidence::new(
                    format!("ev-feed-{}", item.id), "feed", &item.kind,
                    item.title.clone(),
                    format!("{} {}", item.body, item.evidence),
                    if item.created_at_ms > 0 {
                        normalize_epoch_ms(item.created_at_ms)
                    } else {
                        now
                    },
                );
                ev.asset_id = item.asset_id.clone();
                ev.jump_ref = item.asset_id.clone();
                evidence.push(finish_evidence(ev));
            }
        }
        Err(e) => {
            missing.push(format!("feed 不可用：{}", redact_outbound(&e).0));
            let mut ev = empty_evidence(
                "ev-unavailable-feed", "feed", "unavailable",
                "动态流不可用", &e, now,
            );
            ev.status = "unavailable".to_string();
            evidence.push(ev);
        }
    }

    let (mut evidence, deduplicated) = dedup_evidence(evidence);
    evidence.truncate(60);
    Collected {
        evidence,
        missing,
        store_locked,
        asset_count,
        offline_count,
        deduplicated,
    }
}

fn empty_evidence(
    id: &str,
    source: &str,
    kind: &str,
    title: &str,
    detail: &str,
    now: i64,
) -> Evidence {
    let mut ev = Evidence::new(id, source, kind, title, detail, now);
    ev.status = "empty".to_string();
    finish_evidence(ev)
}

// ------------------------------------------------------------ 规则诊断

pub(crate) fn rule_diagnosis(
    ctx: &ContextEnvelope,
    collected: &Collected,
    reason: &str,
) -> Diagnosis {
    let usable: Vec<&Evidence> = collected.evidence.iter().filter(|e| e.is_usable()).collect();
    let mut facts: Vec<Fact> = Vec::new();
    let mut severity = RiskLevel::Low;

    let by = |source: &str, kind: Option<&str>| -> Vec<&Evidence> {
        usable
            .iter()
            .filter(|e| e.source == source && kind.map_or(true, |k| e.kind == k))
            .copied()
            .collect()
    };
    let offline = by("health", Some("offline"));
    if !offline.is_empty() {
        severity = severity.max(RiskLevel::High);
        facts.push(Fact {
            text: format!("{} 个资产健康状态为离线", offline.len()),
            evidence_ids: offline.iter().map(|e| e.id.clone()).collect(),
        });
    }
    let audit_failures = by("audit", Some("failure"));
    if !audit_failures.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!("时间窗内有 {} 条失败审计记录", audit_failures.len()),
            evidence_ids: audit_failures.iter().map(|e| e.id.clone()).collect(),
        });
    }
    let task_failures = by("task", None);
    if !task_failures.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!("有 {} 个任务处于失败/部分完成/未知状态", task_failures.len()),
            evidence_ids: task_failures.iter().map(|e| e.id.clone()).collect(),
        });
    }
    let feed_alerts = by("feed", None)
        .into_iter()
        .filter(|e| e.kind != "no_alert")
        .collect::<Vec<_>>();
    if !feed_alerts.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!("动态流有 {} 条 warning/critical 告警", feed_alerts.len()),
            evidence_ids: feed_alerts.iter().map(|e| e.id.clone()).collect(),
        });
    }

    let problem_count = offline.len() + audit_failures.len() + task_failures.len() + feed_alerts.len();
    let summary = if collected.store_locked {
        "连接库未解锁，仅能基于动态流做有限诊断；解锁后可补资产/审计/任务证据".to_string()
    } else if problem_count == 0 {
        "当前证据范围内未发现离线资产、失败审计、失败任务或动态告警；无数据项已如实标注，不代表已做深度巡检".to_string()
    } else {
        format!(
            "发现 {problem_count} 条异常证据（离线 {}、审计失败 {}、任务异常 {}、动态告警 {}），以下事实均可回溯证据",
            offline.len(),
            audit_failures.len(),
            task_failures.len(),
            feed_alerts.len()
        )
    };

    let mut hypotheses = Vec::new();
    if problem_count > 0 {
        hypotheses.push(Hypothesis {
            text: "异常可能与最近变更、连接状态或目标服务状态有关，相关不等于因果".to_string(),
            evidence_ids: usable.iter().take(5).map(|e| e.id.clone()).collect(),
            verification: "按证据时间线核对变更审计与健康检测记录，再做只读探测".to_string(),
        });
    }

    let mut recommendations = Vec::new();
    if !offline.is_empty() {
        recommendations.push(Recommendation {
            id: "rec-health".into(),
            title: "先做连接失败分层诊断（DNS/端口/隧道/TLS/鉴权）".into(),
            rationale: "离线资产需区分网络层与鉴权层，禁止盲目重试".into(),
            evidence_ids: offline.iter().map(|e| e.id.clone()).collect(),
            risk: RiskLevel::Low,
            action_kind: "inspect".into(),
        });
    }
    if !task_failures.is_empty() {
        recommendations.push(Recommendation {
            id: "rec-task".into(),
            title: "核查失败/未知任务的实际效果后再决定重试".into(),
            rationale: "未知效果的写任务不能直接重试".into(),
            evidence_ids: task_failures.iter().map(|e| e.id.clone()).collect(),
            risk: RiskLevel::Medium,
            action_kind: "inspect".into(),
        });
    }
    if problem_count == 0 && !collected.store_locked {
        recommendations.push(Recommendation {
            id: "rec-patrol".into(),
            title: "可生成巡检清单补齐采样覆盖".into(),
            rationale: "当前无异常证据，但缺失项说明覆盖不完整".into(),
            evidence_ids: vec![],
            risk: RiskLevel::Low,
            action_kind: "draft".into(),
        });
    }

    Diagnosis {
        id: new_local_id("diag"),
        context_id: ctx.context_id.clone(),
        summary,
        facts,
        hypotheses,
        recommendations,
        missing_evidence: {
            let mut m = collected.missing.clone();
            if !reason.is_empty() {
                m.push(reason.to_string());
            }
            m
        },
        severity,
        generated_by: "rule".to_string(),
        model_id: String::new(),
        created_at_ms: now_ms(),
    }
}

// ------------------------------------------------------------ 事故聚合

/// 事故聚合：直采（audit/health/task）先入注册表，feed 派生条目
/// 与直采同源（同资产离线/同一任务失败/同资产审计聚合）只计
/// raw 不重复建事故。evidence_refs 与 collect_evidence 的
/// Evidence.id 同命名空间（ev-health-/ev-audit-/ev-task-/ev-feed-），
/// 前端可直接 join 证据。时间统一毫秒。
pub(crate) fn aggregate_incidents(
    state: &AppState,
    window_hours: i64,
) -> (Vec<Incident>, usize, usize, Vec<String>) {
    let now = now_ms();
    let from = now - window_hours.clamp(1, 24 * 30) * 3600 * 1000;
    let mut registry = IncidentRegistry::new(6 * 3600 * 1000);
    let mut raw = 0usize;
    let mut notes: Vec<String> = Vec::new();
    // 已由直采覆盖的规范键与直采审计资产，feed 同源条目据此去重
    let mut direct_keys: HashSet<String> = HashSet::new();
    let mut direct_audit_assets: HashSet<String> = HashSet::new();

    match with_store_state(state, |store| {
        let filter = lm_core::AuditFilter { limit: 1000, ..Default::default() };
        let audits = store.audit_list(&filter).map_err(friendly)?;
        let health = store.health_list().map_err(friendly)?;
        let tasks = store.task_list(None, None, 200).map_err(friendly)?;
        Ok((audits, health, tasks))
    }) {
        Ok((audits, health, tasks)) => {
            for a in audits.iter().filter(|a| {
                matches!(a.result, lm_core::AuditResult::Failed)
                    && epoch_in_window_ms(a.created_at, from, 0)
            }) {
                raw += 1;
                if !a.asset_id.is_empty() {
                    direct_audit_assets.insert(a.asset_id.clone());
                }
                registry.ingest(
                    "incident",
                    &format!("audit:{}", a.entrypoint),
                    &a.asset_id,
                    &redact_outbound(&a.asset_name).0,
                    RiskLevel::Medium,
                    &redact_outbound(&format!("{} {} 失败", a.entrypoint, a.action)).0,
                    &redact_outbound(&a.detail).0,
                    "audit",
                    &format!("ev-audit-{}", a.id),
                    secs_to_ms(a.created_at),
                );
            }
            for h in health.iter().filter(|h| h.status == "offline") {
                raw += 1;
                if let Some(key) =
                    canonical_problem_key("health", "offline", &h.asset_id, &h.asset_id, "")
                {
                    direct_keys.insert(key);
                }
                registry.ingest(
                    "incident",
                    "health:offline",
                    &h.asset_id,
                    "",
                    RiskLevel::High,
                    "资产离线",
                    &redact_outbound(h.error.as_deref().unwrap_or("")).0,
                    "health",
                    &format!("ev-health-{}", h.asset_id),
                    if h.checked_at > 0 { secs_to_ms(h.checked_at) } else { now },
                );
            }
            for t in tasks.iter().filter(|t| {
                matches!(t.status.as_str(), "failed" | "unknown")
                    && (t.started_at == 0 || epoch_in_window_ms(t.started_at, from, 0))
            }) {
                raw += 1;
                if let Some(key) =
                    canonical_problem_key("task", t.status.as_str(), &t.asset_id, &t.id, "")
                {
                    direct_keys.insert(key);
                }
                registry.ingest(
                    "incident",
                    &format!("task:{}", t.kind),
                    &t.asset_id,
                    "",
                    RiskLevel::Medium,
                    &redact_outbound(&format!("任务{}：{}", t.status.label(), t.title)).0,
                    &redact_outbound(&t.error).0,
                    "task",
                    &format!("ev-task-{}", t.id),
                    if t.finished_at > 0 { secs_to_ms(t.finished_at) } else { now },
                );
            }
        }
        Err(e) => notes.push(format!(
            "连接库不可用，audit/health/task 未聚合：{}",
            redact_outbound(&e).0
        )),
    }

    match feed_store() {
        Ok(store) => {
            let result = store.generate(&gather(state));
            for item in result
                .items
                .iter()
                .filter(|i| matches!(i.level.as_str(), "critical" | "warning"))
            {
                raw += 1;
                let evidence_id = format!("ev-feed-{}", item.id);
                // 与直采同源只计 raw，不重复建事故
                if let Some(key) = canonical_problem_key(
                    "feed",
                    &item.kind,
                    &item.asset_id,
                    &item.id,
                    &evidence_id,
                ) {
                    if direct_keys.contains(&key) {
                        continue;
                    }
                    if item.kind == "audit" && direct_audit_assets.contains(&item.asset_id) {
                        continue;
                    }
                }
                registry.ingest(
                    "incident",
                    &item.kind,
                    &item.asset_id,
                    &redact_outbound(&item.asset_name).0,
                    if item.level == "critical" {
                        RiskLevel::Critical
                    } else {
                        RiskLevel::Medium
                    },
                    &redact_outbound(&item.title).0,
                    &redact_outbound(&item.body).0,
                    "feed",
                    &evidence_id,
                    if item.created_at_ms > 0 {
                        normalize_epoch_ms(item.created_at_ms)
                    } else {
                        now
                    },
                );
            }
        }
        Err(e) => notes.push(format!("feed 不可用：{}", redact_outbound(&e).0)),
    }

    let incidents = registry.open_sorted();
    let deduplicated = raw.saturating_sub(incidents.len());
    (incidents, raw, deduplicated, notes)
}
