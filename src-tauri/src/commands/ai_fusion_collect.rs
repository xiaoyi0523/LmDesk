//! AI 全域融合证据采集：feed/audit/health/task/asset 真实聚合、
//! 规则诊断、事故去重聚合（命令层 ai_fusion.rs 调用）。
//!
//! 时间口径（A01）：audit/health/task 落库为秒，feed/窗口为毫秒。
//! 每条证据带 event_at_ms（事发）/sampled_at_ms（采样）/
//! collected_at_ms（本次采集）三时间与 time_kind
//! （historical|current_snapshot|unknown）：历史分值只由事件时间
//! 落在窗口内的历史事件贡献；当前健康/动态刷新是当前快照，单独
//! 分区展示不混算；时间未知如实标注不放行进历史窗。
//! 查询口径（A02）：审计/任务按资产+时间在存储层下推过滤，
//! 多资产有界归并，每来源返回 total/returned/truncated/error，
//! 截断/出错时不下「无失败」结论；缺失按所选资产逐个计算。
//! feed 只读构造（A05），诊断不更新学习基线。所有证据
//! title/detail/资产名/错误串先脱敏，redaction_level 如实标注。
use crate::commands::ai_fusion::now_ms;
use crate::commands::feed::{feed_store, gather_scoped};
use crate::*;
use lm_ai::orchestrator::*;
use std::collections::HashSet;
/// 每来源证据上限（有界归并）；total 超过即 truncated 如实标注。
const PER_SOURCE_LIMIT: usize = 20;
/// 证据总上限；截断时 coverage 标注，不静默丢弃。
const TOTAL_LIMIT: usize = 60;
pub(crate) struct Collected {
    pub(crate) evidence: Vec<Evidence>,
    pub(crate) missing: Vec<String>,
    pub(crate) store_locked: bool,
    pub(crate) asset_count: usize,
    pub(crate) offline_count: usize,
    /// feed 与直采同源重复被去掉的条数（诊断事件里明示）。
    pub(crate) deduplicated: usize,
    /// 每来源覆盖（A02）：total/returned/truncated/error。
    pub(crate) coverage: Vec<SourceCoverage>,
    /// 实际使用的历史窗（毫秒，to=0 表示至当前）。
    pub(crate) window_from_ms: i64,
    pub(crate) window_to_ms: i64,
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
fn coverage(source: &str, total: usize, returned: usize, error: String) -> SourceCoverage {
    SourceCoverage {
        source: source.to_string(),
        total,
        returned,
        truncated: total > returned,
        error,
    }
}

/// 真实证据组装：asset 清单（当前快照）/health（当前快照，采样
/// 时间为 checked_at）/audit 失败（历史事件）/task 失败（历史
/// 事件，事件时间=结束时刻）/feed 告警（按原始事件时间分类，
/// 无原始事件时间为当前快照）。连接库未解锁或某类数据为空/
/// 出错/截断时如实标注，区分未采样、错误、超限、确认无事件。
pub(crate) fn collect_evidence(state: &AppState, ctx: &ContextEnvelope) -> Collected {
    let now = now_ms();
    let window_from = if ctx.time_range.from_ms > 0 {
        ctx.time_range.from_ms
    } else {
        now - 24 * 3600 * 1000
    };
    let window_to = ctx.time_range.to_ms;
    let from_secs = window_from.div_euclid(1000);
    let to_secs = if window_to > 0 {
        window_to.div_euclid(1000)
    } else {
        0
    };
    let mut evidence: Vec<Evidence> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut coverage_list: Vec<SourceCoverage> = Vec::new();
    let mut asset_count = 0usize;
    let mut offline_count = 0usize;
    if ctx.asset_ids.is_empty() {
        missing.push("未指定资产：本次为全局范围诊断（所有连接），非单资产结论".to_string());
    }

    // 存储层下推查询（A02）：审计按资产/时间/结果逐资产查后有界
    // 归并；任务按资产集合+状态+事件时间窗一次查询。任一来源
    // 出错单独记录 coverage.error，不把所有错误解释成未解锁。
    struct StoreData {
        assets: Vec<lm_core::Asset>,
        health: Vec<lm_core::AssetHealth>,
        audits: Vec<lm_core::AuditEntry>,
        audit_total: usize,
        audit_error: String,
        tasks: Vec<lm_core::TaskRecord>,
        task_total: usize,
        unknown_tasks: Vec<lm_core::TaskRecord>,
        unknown_task_total: usize,
        task_error: String,
        ref_missing: Vec<String>,
    }
    let store_result = with_store_state(state, |store| {
        let assets = store.list(None).map_err(friendly)?;
        let health = store.health_list().map_err(friendly)?;
        // 审计：所选资产逐个下推（无资产=全局一次），每资产取
        // 上限+1 判截断，total 用 audit_count 同条件计数。
        let scopes: Vec<String> = if ctx.asset_ids.is_empty() {
            vec![String::new()]
        } else {
            ctx.asset_ids.clone()
        };
        let mut audits = Vec::new();
        let mut audit_total = 0usize;
        let mut audit_error = String::new();
        for asset_id in &scopes {
            let filter = lm_core::AuditFilter {
                from: Some(from_secs),
                to: if to_secs > 0 { Some(to_secs) } else { None },
                result: "failed".to_string(),
                asset_id: asset_id.clone(),
                limit: PER_SOURCE_LIMIT + 1,
                ..Default::default()
            };
            match store.audit_count(&filter) {
                Ok(n) => audit_total += n,
                Err(e) => audit_error = friendly(e),
            }
            match store.audit_list(&filter) {
                Ok(rows) => audits.extend(rows),
                Err(e) => audit_error = friendly(e),
            }
        }
        audits.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        // 任务：资产集合+失败状态+事件时间窗存储层过滤
        let (tasks, task_total, unknown_tasks, unknown_task_total, task_error) =
            match store.task_query_window(
                &ctx.asset_ids,
                &["failed", "partial", "unknown"],
                from_secs,
                to_secs,
                PER_SOURCE_LIMIT + 1,
            ) {
                Ok((rows, total, unknown, unknown_total)) => {
                    (rows, total, unknown, unknown_total, String::new())
                }
                Err(e) => (Vec::new(), 0, Vec::new(), 0, friendly(e)),
            };
        // A03 解析可信引用：ev-audit-<id>/ev-task-<id> 按行 ID
        // 取回原行并入证据（去重后不重复），查不到如实标注过期。
        let mut ref_missing = Vec::new();
        let mut audits = audits;
        let mut tasks = tasks;
        for reference in &ctx.evidence_refs {
            if let Some(id) = reference.strip_prefix("ev-audit-") {
                let filter = lm_core::AuditFilter {
                    id: id.to_string(),
                    limit: 1,
                    ..Default::default()
                };
                match store.audit_list(&filter) {
                    Ok(rows) if !rows.is_empty() => {
                        if !audits.iter().any(|a| a.id == id) {
                            // 引用行优先入列，不被上限截掉
                            for row in rows.into_iter().rev() {
                                audits.insert(0, row);
                            }
                        }
                    }
                    _ => ref_missing.push(format!(
                        "引用审计 {id} 已不存在（可能已被清理）"
                    )),
                }
            } else if let Some(id) = reference.strip_prefix("ev-task-") {
                match store.task_get(id) {
                    Ok(Some(task)) => {
                        if !tasks.iter().any(|t| t.id == id) {
                            tasks.insert(0, task);
                        }
                    }
                    _ => ref_missing.push(format!(
                        "引用任务 {id} 已不存在（可能已被清理）"
                    )),
                }
            }
        }
        Ok(StoreData {
            assets,
            health,
            audits,
            audit_total,
            audit_error,
            tasks,
            task_total,
            unknown_tasks,
            unknown_task_total,
            task_error,
            ref_missing,
        })
    });

    let store_locked = store_result.is_err();
    match store_result {
        Ok(data) => {
            missing.extend(data.ref_missing.iter().cloned());
            let live: Vec<_> = data
                .assets
                .iter()
                .filter(|a| a.deleted_at.is_none() && asset_filter(ctx, &a.id))
                .collect();
            asset_count = live.len();
            // 已选资产不存在/已删：逐个如实标注（A03）
            for id in &ctx.asset_ids {
                match data.assets.iter().find(|a| &a.id == id) {
                    None => missing.push(format!("所选资产 {id} 不存在（可能已删除）")),
                    Some(a) if a.deleted_at.is_some() => {
                        missing.push(format!("所选资产 {}（{id}）已删除", a.name))
                    }
                    _ => {}
                }
            }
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
                let ev = Evidence::new(
                    "ev-assets", "asset", "inventory",
                    format!("范围内资产 {} 个", live.len()),
                    names.join("、"), now,
                )
                .with_times(0, now, now, "current_snapshot");
                evidence.push(finish_evidence(ev));
            }

            // 健康：当前快照（采样时间=checked_at），不代表历史窗
            // 内状态；历史「当时状态」无留存样本时如实缺失。
            let mut offline = 0usize;
            let mut health_returned = 0usize;
            for h in data.health.iter().filter(|h| asset_filter(ctx, &h.asset_id)) {
                if h.status == "offline" {
                    offline += 1;
                    health_returned += 1;
                    let sampled = secs_to_ms(h.checked_at);
                    let ev = Evidence::new(
                        format!("ev-health-{}", h.asset_id), "health", "offline",
                        "资产离线（当前快照）",
                        format!(
                            "status=offline error={}（当前健康采样，非历史窗内状态）",
                            h.error.clone().unwrap_or_default()
                        ),
                        now,
                    )
                    .with_times(0, sampled, now, "current_snapshot")
                    .with_source_ref("health", &h.asset_id, &h.asset_id, sampled);
                    let mut ev = ev;
                    ev.asset_id = h.asset_id.clone();
                    evidence.push(finish_evidence(ev));
                }
            }
            offline_count = offline;
            coverage_list.push(coverage("health", offline, health_returned, String::new()));
            // 缺失按所选资产逐个算（A02）：某资产无健康记录只报它，
            // 不被其他资产的记录掩盖。
            let health_assets: HashSet<&str> =
                data.health.iter().map(|h| h.asset_id.as_str()).collect();
            if ctx.asset_ids.is_empty() {
                if data.health.is_empty() {
                    missing.push("没有健康检测记录（未做过资产健康检查，未采样）".to_string());
                }
            } else {
                for a in &live {
                    if !health_assets.contains(a.id.as_str()) {
                        missing.push(format!(
                            "资产 {}（{}）没有健康检测记录（未采样）",
                            a.name, a.id
                        ));
                    }
                }
            }
            if window_to > 0 && window_to < now - 60_000 {
                missing.push(
                    "历史窗健康状态无留存采样样本，只能提供当前快照，不以今天状态代替当时状态"
                        .to_string(),
                );
            }

            // 审计失败：历史事件，事件时间=created_at
            let audit_returned = data.audits.len().min(PER_SOURCE_LIMIT);
            coverage_list.push(coverage(
                "audit",
                data.audit_total,
                audit_returned,
                data.audit_error.clone(),
            ));
            if !data.audit_error.is_empty() {
                missing.push(format!(
                    "审计查询出错（非未解锁）：{}",
                    redact_outbound(&data.audit_error).0
                ));
                let mut ev = empty_evidence(
                    "ev-unavailable-audit", "audit", "unavailable",
                    "审计证据不可用", &data.audit_error, now,
                );
                ev.status = "unavailable".to_string();
                evidence.push(ev);
            } else if data.audit_total == 0 {
                evidence.push(empty_evidence(
                    "ev-empty-audit", "audit", "no_failure",
                    "时间窗内无失败审计",
                    "按所选资产与时间窗在存储层查询，确认无失败记录", now,
                ));
            } else if data.audit_total > audit_returned {
                missing.push(format!(
                    "审计失败共 {} 条，仅返回最近 {} 条（超限截断，结论不覆盖全部）",
                    data.audit_total, audit_returned
                ));
            }
            for (i, a) in data.audits.iter().take(PER_SOURCE_LIMIT).enumerate() {
                let event = secs_to_ms(a.created_at);
                let ev = Evidence::new(
                    format!("ev-audit-{}", if a.id.is_empty() { i.to_string() } else { a.id.clone() }),
                    "audit", "failure",
                    format!("{} {} 失败", a.entrypoint, a.action),
                    a.detail.clone(),
                    now,
                )
                .with_times(event, 0, now, "historical")
                .with_source_ref("audit", &a.id, &a.asset_id, event);
                let mut ev = ev;
                ev.asset_id = a.asset_id.clone();
                evidence.push(finish_evidence(ev));
            }

            // 任务失败：事件时间=finished_at（失败发生），同时展示
            // 跨窗开始/结束与判定依据（A01）。
            let task_returned = data.tasks.len().min(PER_SOURCE_LIMIT);
            coverage_list.push(coverage(
                "task",
                data.task_total,
                task_returned,
                data.task_error.clone(),
            ));
            if !data.task_error.is_empty() {
                missing.push(format!(
                    "任务查询出错（非未解锁）：{}",
                    redact_outbound(&data.task_error).0
                ));
                let mut ev = empty_evidence(
                    "ev-unavailable-task", "task", "unavailable",
                    "任务证据不可用", &data.task_error, now,
                );
                ev.status = "unavailable".to_string();
                evidence.push(ev);
            } else if data.task_total == 0 && data.unknown_task_total == 0 {
                evidence.push(empty_evidence(
                    "ev-empty-task", "task", "no_failure",
                    "时间窗内无失败任务",
                    "按所选资产与事件时间窗在存储层查询，确认无失败/部分/未知任务", now,
                ));
            } else if data.task_total > task_returned {
                missing.push(format!(
                    "窗内失败任务共 {} 个，仅返回最近 {} 个（超限截断）",
                    data.task_total, task_returned
                ));
            }
            for t in data.tasks.iter().take(PER_SOURCE_LIMIT) {
                let event_secs = if t.finished_at > 0 { t.finished_at } else { t.started_at };
                let event = secs_to_ms(event_secs);
                let span = format!(
                    "开始 {} / 结束 {}（按结束时刻判定失败落入时间窗）",
                    if t.started_at > 0 { secs_to_ms(t.started_at).to_string() } else { "未知".into() },
                    if t.finished_at > 0 { secs_to_ms(t.finished_at).to_string() } else { "未知".into() },
                );
                let ev = Evidence::new(
                    format!("ev-task-{}", t.id), "task", t.status.as_str(),
                    format!("任务{}：{}", t.status.label(), t.title),
                    format!("{}；{}", t.error, span),
                    now,
                )
                .with_times(event, 0, now, "historical")
                .with_source_ref("task", &t.id, &t.asset_id, event);
                let mut ev = ev;
                ev.asset_id = t.asset_id.clone();
                evidence.push(finish_evidence(ev));
            }
            // 时间未知任务：单独分区，不计入历史窗（A01）
            if data.unknown_task_total > 0 {
                missing.push(format!(
                    "有 {} 个失败任务时间未知（无开始/结束时间），不计入历史窗分值",
                    data.unknown_task_total
                ));
            }
            for t in data.unknown_tasks.iter().take(PER_SOURCE_LIMIT) {
                let ev = Evidence::new(
                    format!("ev-task-{}", t.id), "task", t.status.as_str(),
                    format!("任务{}（时间未知）：{}", t.status.label(), t.title),
                    t.error.clone(),
                    now,
                )
                .with_times(0, 0, now, "unknown")
                .with_source_ref("task", &t.id, &t.asset_id, 0);
                let mut ev = ev;
                ev.asset_id = t.asset_id.clone();
                evidence.push(finish_evidence(ev));
            }
        }
        Err(e) => {
            missing.push(format!("连接库不可用：{}", redact_outbound(&e).0));
            for source in ["asset", "health", "audit", "task"] {
                coverage_list.push(coverage(source, 0, 0, e.clone()));
            }
            let mut ev = empty_evidence(
                "ev-unavailable-store", "asset", "store_locked",
                "连接库未解锁", &e, now,
            );
            ev.status = "unavailable".to_string();
            evidence.push(ev);
        }
    }

    // 选区摘录（A03）：经同意范围构造的摘录作为证据入列，
    // data_scope=summary 时不发摘录正文，只标存在。
    if let Some(excerpt) = ctx
        .selection
        .excerpt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let kind = ctx.selection.excerpt_kind.as_deref().unwrap_or("text");
        let detail = if ctx.consent.data_scope == "summary" {
            format!("原位选区摘录（{kind}，summary 范围不发送正文）")
        } else {
            excerpt.chars().take(2000).collect::<String>()
        };
        let ev = Evidence::new(
            "ev-selection", "manual", "selection",
            format!("原位选区摘录（{kind}）"),
            detail,
            now,
        )
        .with_times(0, now, now, "current_snapshot");
        evidence.push(finish_evidence(ev));
    }

    // feed 告警：只读构造（A05 不更新基线），按原始事件时间分类；
    // 无原始事件时间的条目是当前快照，刷新时刻不当事发时刻。
    match feed_store() {
        Ok(store) => {
            let input = gather_scoped(state, &ctx.asset_ids, window_from, window_to);
            let result = store.generate_readonly(&input);
            let alerts: Vec<_> = result
                .items
                .iter()
                .filter(|i| matches!(i.level.as_str(), "critical" | "warning"))
                .filter(|i| asset_filter(ctx, &i.asset_id))
                .collect();
            let feed_total = alerts.len();
            let feed_returned = feed_total.min(PER_SOURCE_LIMIT);
            coverage_list.push(coverage("feed", feed_total, feed_returned, String::new()));
            if alerts.is_empty() {
                evidence.push(empty_evidence(
                    "ev-empty-feed", "feed", "no_alert",
                    "动态流无告警", "feed 当前没有 warning/critical 条目", now,
                ));
            } else if feed_total > feed_returned {
                missing.push(format!(
                    "动态告警共 {feed_total} 条，仅返回 {feed_returned} 条（超限截断）"
                ));
            }
            for item in alerts.iter().take(PER_SOURCE_LIMIT) {
                let event = normalize_epoch_ms(item.event_at_ms);
                // 有原始事件时间且在窗内=历史事件；窗外/无事件时间
                // =当前快照分区，不混算历史分值。
                let kind = if event > 0 && ms_in_window(event, window_from, window_to) {
                    "historical"
                } else {
                    "current_snapshot"
                };
                let source_id = if item.source_id.is_empty() {
                    item.id.clone()
                } else {
                    item.source_id.clone()
                };
                let ev = Evidence::new(
                    format!("ev-feed-{}", item.id), "feed", &item.kind,
                    item.title.clone(),
                    format!("{} {}", item.body, item.evidence),
                    now,
                )
                .with_times(event, normalize_epoch_ms(item.created_at_ms), now, kind)
                .with_source_ref("feed", &source_id, &item.asset_id, event);
                let mut ev = ev;
                ev.asset_id = item.asset_id.clone();
                evidence.push(finish_evidence(ev));
            }
        }
        Err(e) => {
            missing.push(format!("feed 不可用：{}", redact_outbound(&e).0));
            coverage_list.push(coverage("feed", 0, 0, e.clone()));
            let mut ev = empty_evidence(
                "ev-unavailable-feed", "feed", "unavailable",
                "动态流不可用", &e, now,
            );
            ev.status = "unavailable".to_string();
            evidence.push(ev);
        }
    }

    let (mut evidence, deduplicated) = dedup_evidence(evidence);
    if evidence.len() > TOTAL_LIMIT {
        missing.push(format!(
            "证据共 {} 条，超过上限 {TOTAL_LIMIT} 已截断（覆盖不完整）",
            evidence.len()
        ));
        coverage_list.push(coverage("total", evidence.len(), TOTAL_LIMIT, String::new()));
        evidence.truncate(TOTAL_LIMIT);
    }
    Collected {
        evidence,
        missing,
        store_locked,
        asset_count,
        offline_count,
        deduplicated,
        coverage: coverage_list,
        window_from_ms: window_from,
        window_to_ms: window_to,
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
    let mut ev = Evidence::new(id, source, kind, title, detail, now)
        .with_times(0, 0, now, "unknown");
    ev.status = "empty".to_string();
    finish_evidence(ev)
}

// ------------------------------------------------------------ 规则诊断

/// 规则诊断（A01）：历史分值/严重度只由窗内历史事件贡献；
/// 当前快照（离线/动态）单独成事实标注「当前」，不抬高历史
/// 严重度；时间未知单独说明。截断/出错来源不下无失败结论。
pub(crate) fn rule_diagnosis(
    ctx: &ContextEnvelope,
    collected: &Collected,
    reason: &str,
) -> Diagnosis {
    let usable: Vec<&Evidence> = collected.evidence.iter().filter(|e| e.is_usable()).collect();
    let (from, to) = (collected.window_from_ms, collected.window_to_ms);
    let history: Vec<&Evidence> = usable
        .iter()
        .filter(|e| e.counts_in_history(from, to))
        .copied()
        .collect();
    let snapshot: Vec<&Evidence> = usable
        .iter()
        .filter(|e| e.time_kind == "current_snapshot")
        .copied()
        .collect();
    let unknown_time: Vec<&Evidence> = usable
        .iter()
        .filter(|e| e.time_kind == "unknown")
        .copied()
        .collect();
    let mut facts: Vec<Fact> = Vec::new();
    let mut severity = RiskLevel::Low;

    let by = |list: &[&Evidence], source: &str, kind: Option<&str>| -> Vec<Evidence> {
        list.iter()
            .filter(|e| e.source == source && kind.map_or(true, |k| e.kind == k))
            .map(|e| (*e).clone())
            .collect()
    };
    let ids = |list: &[Evidence]| list.iter().map(|e| e.id.clone()).collect::<Vec<_>>();

    // 历史窗事实（计分）
    let audit_failures = by(&history, "audit", Some("failure"));
    if !audit_failures.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!("历史窗内有 {} 条失败审计记录", audit_failures.len()),
            evidence_ids: ids(&audit_failures),
        });
    }
    let task_failures: Vec<Evidence> = by(&history, "task", None)
        .into_iter()
        .filter(|e| matches!(e.kind.as_str(), "failed" | "partial" | "unknown"))
        .collect();
    if !task_failures.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!(
                "历史窗内有 {} 个任务失败/部分完成/结果未知（按结束时刻入窗）",
                task_failures.len()
            ),
            evidence_ids: ids(&task_failures),
        });
    }
    let feed_history: Vec<Evidence> = by(&history, "feed", None)
        .into_iter()
        .filter(|e| e.kind != "no_alert")
        .collect();
    if !feed_history.is_empty() {
        severity = severity.max(RiskLevel::Medium);
        facts.push(Fact {
            text: format!("历史窗内动态告警 {} 条（按原始事件时间）", feed_history.len()),
            evidence_ids: ids(&feed_history),
        });
    }
    let history_count = audit_failures.len() + task_failures.len() + feed_history.len();

    // 当前快照事实（不计历史分值，单独标注）
    let offline = by(&snapshot, "health", Some("offline"));
    if !offline.is_empty() {
        facts.push(Fact {
            text: format!(
                "当前快照：{} 个资产健康状态为离线（非历史窗内状态，不计入历史分值）",
                offline.len()
            ),
            evidence_ids: ids(&offline),
        });
    }
    let feed_snapshot: Vec<Evidence> = by(&snapshot, "feed", None)
        .into_iter()
        .filter(|e| e.kind != "no_alert")
        .collect();
    if !feed_snapshot.is_empty() {
        facts.push(Fact {
            text: format!(
                "当前快照：动态流 {} 条 warning/critical 告警（刷新时刻非事发时刻）",
                feed_snapshot.len()
            ),
            evidence_ids: ids(&feed_snapshot),
        });
    }
    if !unknown_time.is_empty() {
        facts.push(Fact {
            text: format!(
                "{} 条证据时间未知，未计入历史窗",
                unknown_time.len()
            ),
            evidence_ids: unknown_time.iter().map(|e| e.id.clone()).collect(),
        });
    }

    let incomplete = collected
        .coverage
        .iter()
        .any(|c| c.truncated || !c.error.is_empty());
    let summary = if collected.store_locked {
        "连接库未解锁，仅能基于动态流当前快照做有限诊断；解锁后可补资产/审计/任务历史证据"
            .to_string()
    } else if history_count == 0 && incomplete {
        "历史窗内未返回失败证据，但采集存在截断或来源错误，覆盖不完整，不能断定无失败"
            .to_string()
    } else if history_count == 0 {
        format!(
            "历史窗内未发现失败审计、失败任务或动态告警{}；无数据项已如实标注，不代表已做深度巡检",
            if offline.is_empty() && feed_snapshot.is_empty() {
                String::new()
            } else {
                format!(
                    "（当前快照另有离线 {}、动态告警 {}，未混入历史结论）",
                    offline.len(),
                    feed_snapshot.len()
                )
            }
        )
    } else {
        format!(
            "历史窗内发现 {history_count} 条异常事件（审计失败 {}、任务异常 {}、动态告警 {}）；\
             当前快照离线 {}、动态告警 {} 单独列示未混算，以下事实均可回溯证据",
            audit_failures.len(),
            task_failures.len(),
            feed_history.len(),
            offline.len(),
            feed_snapshot.len()
        )
    };

    let mut hypotheses = Vec::new();
    if history_count > 0 {
        hypotheses.push(Hypothesis {
            text: "异常可能与最近变更、连接状态或目标服务状态有关，相关不等于因果".to_string(),
            evidence_ids: history.iter().take(5).map(|e| e.id.clone()).collect(),
            verification: "按证据事件时间线核对变更审计与健康检测记录，再做只读探测".to_string(),
        });
    }

    let mut recommendations = Vec::new();
    if !offline.is_empty() {
        recommendations.push(Recommendation {
            id: "rec-health".into(),
            title: "先做连接失败分层诊断（DNS/端口/隧道/TLS/鉴权）".into(),
            rationale: "当前离线资产需区分网络层与鉴权层，禁止盲目重试".into(),
            evidence_ids: ids(&offline),
            risk: RiskLevel::Low,
            action_kind: "inspect".into(),
        });
    }
    if !task_failures.is_empty() {
        recommendations.push(Recommendation {
            id: "rec-task".into(),
            title: "核查失败/未知任务的实际效果后再决定重试".into(),
            rationale: "未知效果的写任务不能直接重试".into(),
            evidence_ids: ids(&task_failures),
            risk: RiskLevel::Medium,
            action_kind: "inspect".into(),
        });
    }
    if history_count == 0 && !collected.store_locked {
        recommendations.push(Recommendation {
            id: "rec-patrol".into(),
            title: "可生成巡检清单补齐采样覆盖".into(),
            rationale: "当前无历史异常证据，但缺失项说明覆盖不完整".into(),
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
        // A02：按时间/结果/状态在存储层下推，不全局截取后过滤
        let filter = lm_core::AuditFilter {
            from: Some(from.div_euclid(1000)),
            result: "failed".to_string(),
            limit: 1000,
            ..Default::default()
        };
        let audits = store.audit_list(&filter).map_err(friendly)?;
        let health = store.health_list().map_err(friendly)?;
        let (tasks, _, unknown_tasks, _) = store
            .task_query_window(&[], &["failed", "unknown"], from.div_euclid(1000), 0, 1000)
            .map_err(friendly)?;
        let mut tasks = tasks;
        tasks.extend(unknown_tasks);
        Ok((audits, health, tasks))
    }) {
        Ok((audits, health, tasks)) => {
            for a in audits.iter() {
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
                    "资产离线（当前快照）",
                    &redact_outbound(&format!(
                        "{}（当前健康采样）",
                        h.error.as_deref().unwrap_or("")
                    ))
                    .0,
                    "health",
                    &format!("ev-health-{}", h.asset_id),
                    if h.checked_at > 0 { secs_to_ms(h.checked_at) } else { now },
                );
            }
            for t in tasks.iter() {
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
                    // 事件时间=结束时刻；时间未知用采集时刻占位并在标题标注
                    if t.finished_at > 0 {
                        secs_to_ms(t.finished_at)
                    } else if t.started_at > 0 {
                        secs_to_ms(t.started_at)
                    } else {
                        now
                    },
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
            let result = store.generate_readonly(&gather_scoped(state, &[], from, 0));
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
                    // 原始事件时间优先，刷新时刻不当事发时刻（A01）
                    if item.event_at_ms > 0 {
                        normalize_epoch_ms(item.event_at_ms)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn collected(evidence: Vec<Evidence>, coverage: Vec<SourceCoverage>) -> Collected {
        Collected {
            evidence,
            missing: vec![],
            store_locked: false,
            asset_count: 1,
            offline_count: 0,
            deduplicated: 0,
            coverage,
            window_from_ms: 1_000_000,
            window_to_ms: 2_000_000,
        }
    }

    #[test]
    fn current_snapshot_does_not_raise_history_severity() {
        // A01：只有当前离线快照时历史严重度保持 low，事实单独标注
        let offline = Evidence::new("ev-health-a1", "health", "offline", "离线", "x", 9_000_000)
            .with_times(0, 9_000_000, 9_000_000, "current_snapshot");
        let diag = rule_diagnosis(
            &ContextEnvelope::default(),
            &collected(vec![offline], vec![]),
            "",
        );
        assert_eq!(diag.severity, RiskLevel::Low);
        assert!(diag.summary.contains("历史窗内未发现"), "{}", diag.summary);
        assert!(diag.facts.iter().any(|f| f.text.contains("当前快照")));
    }

    #[test]
    fn truncated_coverage_blocks_no_failure_conclusion() {
        // A02：截断时不下「无失败」结论
        let diag = rule_diagnosis(
            &ContextEnvelope::default(),
            &collected(
                vec![],
                vec![SourceCoverage {
                    source: "audit".into(),
                    total: 501,
                    returned: 20,
                    truncated: true,
                    error: String::new(),
                }],
            ),
            "",
        );
        assert!(diag.summary.contains("不能断定无失败"), "{}", diag.summary);
    }

    #[test]
    fn history_event_counts_and_unknown_does_not() {
        let hist = Evidence::new("ev-audit-1", "audit", "failure", "失败", "x", 9_000_000)
            .with_times(1_500_000, 0, 9_000_000, "historical");
        let unknown = Evidence::new("ev-task-1", "task", "failed", "失败", "x", 9_000_000)
            .with_times(0, 0, 9_000_000, "unknown");
        let diag = rule_diagnosis(
            &ContextEnvelope::default(),
            &collected(vec![hist, unknown], vec![]),
            "",
        );
        assert_eq!(diag.severity, RiskLevel::Medium);
        assert!(diag.summary.contains("历史窗内发现 1 条"), "{}", diag.summary);
        assert!(diag.facts.iter().any(|f| f.text.contains("时间未知")));
    }
}
