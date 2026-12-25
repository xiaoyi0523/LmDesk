//! 诊断闭环纯逻辑：时间戳秒/毫秒统一、feed 与直采同源去重、
//! 模型输出清洗、data_scope 证据裁剪、recommendations 生成计划、
//! 执行后复采验证判定。全部确定性，不调用模型、不碰存储。

use super::tools_catalog::find_tool;
use super::types::{
    ContextEnvelope, Diagnosis, Evidence, PlanStep, Proposal, RiskLevel, RunStatus,
    Verification, VerificationResult,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

// ---------------------------------------------------------------- 时间

/// 已知为秒级的时间戳转毫秒（audit/health/task 落库口径为秒）。
pub fn secs_to_ms(secs: i64) -> i64 {
    if secs <= 0 {
        0
    } else {
        secs.saturating_mul(1000)
    }
}

/// 口径不明的时间戳归一到毫秒：< 1e11 视为秒（秒级到 5138 年才
/// 达到 1e11，毫秒级 1e11 是 1973 年），其余视为已是毫秒。
/// 此前 window_from 用毫秒、记录用秒直接比较，导致审计/任务证据
/// 恒空、健康时间显示 1970。
pub fn normalize_epoch_ms(value: i64) -> i64 {
    if value <= 0 {
        0
    } else if value < 100_000_000_000 {
        value.saturating_mul(1000)
    } else {
        value
    }
}

/// 记录时间（秒或毫秒都认）是否落在毫秒时间窗内；to_ms=0 不设上限。
/// 记录时间为 0（未知）时返回 false，调用方按需单独放行。
pub fn epoch_in_window_ms(raw: i64, from_ms: i64, to_ms: i64) -> bool {
    let ts = normalize_epoch_ms(raw);
    ts > 0 && ts >= from_ms && (to_ms <= 0 || ts <= to_ms)
}

/// 毫秒时间戳是否落在毫秒窗内（边界含起止，to_ms=0 无上限）。
pub fn ms_in_window(ts_ms: i64, from_ms: i64, to_ms: i64) -> bool {
    ts_ms > 0 && ts_ms >= from_ms && (to_ms <= 0 || ts_ms <= to_ms)
}

/// A01 时间类别判定：有真实事件时间且在窗内 -> historical；
/// 当前状态采样（健康/动态刷新）-> current_snapshot，不冒充历史；
/// 事件时间未知 -> unknown。事件在窗外同样归 current_snapshot
/// 分区展示时由调用方标注窗外，绝不计入历史分值。
pub fn classify_time_kind(event_at_ms: i64, is_current_snapshot: bool) -> &'static str {
    if is_current_snapshot {
        "current_snapshot"
    } else if event_at_ms > 0 {
        "historical"
    } else {
        "unknown"
    }
}

// ---------------------------------------------------------------- 去重

/// 同一问题的规范键：feed 是由 health/task/audit 直采数据派生的，
/// 同资产离线、同一任务失败在两边各出现一次时只计一次。
/// - 离线：health 直采与 feed kind=offline 同键 `offline:{asset}`
/// - 任务失败：task 直采与 feed task-failed:/task-unknown: 同键
/// - 审计聚合：feed kind=audit 是按资产聚合的派生条目，键
///   `audit-fail:{asset}`；直采审计不给键（多条失败各自保留），
///   由 dedup_evidence 在已有直采审计时丢弃 feed 聚合条目。
/// ref_id 为原始记录 id（任务 id 等），evidence_id 为证据 id。
pub fn canonical_problem_key(
    source: &str,
    kind: &str,
    asset_id: &str,
    ref_id: &str,
    evidence_id: &str,
) -> Option<String> {
    if kind == "offline" && !asset_id.is_empty() {
        return Some(format!("offline:{asset_id}"));
    }
    if source == "task" && matches!(kind, "failed" | "partial" | "unknown") && !ref_id.is_empty() {
        return Some(format!("task:{ref_id}"));
    }
    if source == "feed" {
        for marker in ["task-failed:", "task-unknown:"] {
            if let Some(pos) = evidence_id.find(marker) {
                let task_id = &evidence_id[pos + marker.len()..];
                if !task_id.is_empty() {
                    return Some(format!("task:{task_id}"));
                }
            }
            if let Some(task_id) = ref_id.strip_prefix(marker) {
                if !task_id.is_empty() {
                    return Some(format!("task:{task_id}"));
                }
            }
        }
        if kind == "audit" && !asset_id.is_empty() {
            return Some(format!("audit-fail:{asset_id}"));
        }
    }
    None
}

fn evidence_problem_key(ev: &Evidence) -> Option<String> {
    canonical_problem_key(&ev.source, &ev.kind, &ev.asset_id, &ev.jump_ref, &ev.id)
}

/// 证据去重：同规范键只保留先出现的一条（采集顺序直采在前、
/// feed 在后，故保留直采）；feed 审计聚合在已有同资产直采审计
/// 失败时丢弃；证据 id 重复也丢弃。返回 (去重后, 丢弃条数)。
pub fn dedup_evidence(evidence: Vec<Evidence>) -> (Vec<Evidence>, usize) {
    let direct_audit_assets: HashSet<String> = evidence
        .iter()
        .filter(|e| e.source == "audit" && e.kind == "failure" && !e.asset_id.is_empty())
        .map(|e| e.asset_id.clone())
        .collect();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut kept = Vec::with_capacity(evidence.len());
    let mut dropped = 0usize;
    for ev in evidence {
        if !seen_ids.insert(ev.id.clone()) {
            dropped += 1;
            continue;
        }
        if ev.source == "feed"
            && ev.kind == "audit"
            && direct_audit_assets.contains(ev.asset_id.as_str())
        {
            dropped += 1;
            continue;
        }
        if let Some(key) = evidence_problem_key(&ev) {
            if !seen_keys.insert(key) {
                dropped += 1;
                continue;
            }
        }
        kept.push(ev);
    }
    (kept, dropped)
}

// ---------------------------------------------------------------- scope

/// 按 data_scope 裁剪出站证据文本，真生效而非只打标签：
/// - summary：标题级（id/source/kind/status/title），不发 detail
/// - evidence：标题 + asset + detail
/// - full：全部字段（含 jump_ref/采集时间/哈希/脱敏级别）
/// 未知 scope 按最严的 summary。文本仍须经 redact_outbound 脱敏；
/// full 是字段全量，不是秘密全量。
pub fn evidence_outbound_text(evidence: &[Evidence], data_scope: &str) -> String {
    evidence
        .iter()
        .map(|e| match data_scope {
            "evidence" => format!(
                "[{}] source={} kind={} status={} time_kind={} event_at_ms={}                  sampled_at_ms={} asset={} title={} detail={}",
                e.id, e.source, e.kind, e.status, e.time_kind, e.event_at_ms,
                e.sampled_at_ms, e.asset_id, e.title, e.detail
            ),
            "full" => format!(
                "[{}] source={} kind={} status={} time_kind={} asset={} title={} detail={} \
                 event_at_ms={} sampled_at_ms={} collected_at_ms={} \
                 source_ref={}:{}@{} jump_ref={} hash={} redaction_level={} ttl_ms={}",
                e.id,
                e.source,
                e.kind,
                e.status,
                e.time_kind,
                e.asset_id,
                e.title,
                e.detail,
                e.event_at_ms,
                e.sampled_at_ms,
                e.collected_at_ms,
                e.source_ref.source,
                e.source_ref.id,
                e.source_ref.at_ms,
                e.jump_ref,
                e.hash,
                e.redaction_level,
                e.ttl_ms
            ),
            _ => format!(
                "[{}] source={} kind={} status={} time_kind={} title={}",
                e.id, e.source, e.kind, e.status, e.time_kind, e.title
            ),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------- 清洗

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CleanReport {
    pub dropped_facts: usize,
    pub dropped_recommendations: usize,
    pub stripped_hypothesis_refs: usize,
    pub dropped_hypotheses: usize,
}

/// 模型诊断清洗：编造的引用一律剥离/丢弃，缺失证据与采集层
/// missing 合并防模型隐瞒；清洗后零事实（纯 summary 畸形输出）
/// 直接判不可用，调用方降级规则诊断，不把空话当结论。
pub fn clean_model_diagnosis(
    mut diag: Diagnosis,
    evidence: &[Evidence],
    collected_missing: &[String],
) -> Result<(Diagnosis, CleanReport), String> {
    if diag.summary.trim().is_empty() {
        return Err("模型诊断缺少 summary".to_string());
    }
    let usable: HashSet<&str> = evidence
        .iter()
        .filter(|e| e.is_usable())
        .map(|e| e.id.as_str())
        .collect();
    let mut report = CleanReport::default();

    let facts_before = diag.facts.len();
    diag.facts.retain(|f| {
        !f.text.trim().is_empty()
            && !f.evidence_ids.is_empty()
            && f.evidence_ids.iter().all(|id| usable.contains(id.as_str()))
    });
    report.dropped_facts = facts_before - diag.facts.len();

    for hyp in &mut diag.hypotheses {
        let before = hyp.evidence_ids.len();
        hyp.evidence_ids.retain(|id| usable.contains(id.as_str()));
        report.stripped_hypothesis_refs += before - hyp.evidence_ids.len();
    }
    let hyp_before = diag.hypotheses.len();
    diag.hypotheses
        .retain(|h| !h.text.trim().is_empty() && !h.verification.trim().is_empty());
    report.dropped_hypotheses = hyp_before - diag.hypotheses.len();

    for rec in &mut diag.recommendations {
        rec.evidence_ids.retain(|id| usable.contains(id.as_str()));
    }
    let rec_before = diag.recommendations.len();
    diag.recommendations
        .retain(|r| !r.title.trim().is_empty() && !r.evidence_ids.is_empty());
    report.dropped_recommendations = rec_before - diag.recommendations.len();

    // missing 合并：采集层缺失不可被模型隐瞒，清洗丢弃也要明示
    let mut missing: Vec<String> = Vec::new();
    for item in collected_missing
        .iter()
        .chain(diag.missing_evidence.iter())
    {
        let item = item.trim();
        if !item.is_empty() && !missing.iter().any(|m| m == item) {
            missing.push(item.to_string());
        }
    }
    if report.dropped_facts > 0 {
        missing.push(format!(
            "模型 {} 条无有效证据引用的结论已被丢弃",
            report.dropped_facts
        ));
    }
    if report.dropped_recommendations > 0 {
        missing.push(format!(
            "模型 {} 条无有效证据引用的建议已被丢弃",
            report.dropped_recommendations
        ));
    }
    if report.stripped_hypothesis_refs > 0 {
        missing.push(format!(
            "模型假设中 {} 个编造的 evidence_id 已被剥离",
            report.stripped_hypothesis_refs
        ));
    }
    diag.missing_evidence = missing;

    if diag.facts.is_empty() {
        return Err("模型诊断清洗后零事实（纯 summary），降级规则诊断".to_string());
    }
    diag.validate_against(evidence)?;
    Ok((diag, report))
}

// ---------------------------------------------------------------- 计划

/// 由诊断 recommendations 生成可执行计划提案并冻结绑定：
/// inspect -> incident_evidence 只读复采步骤；draft -> 无工具草稿
/// 步骤（人工完成）；execute_approved -> 写步骤（必须审批、无
/// 回滚方案时执行层拒绝）；manual -> 人工步骤。无建议返回 None。
pub fn proposal_from_diagnosis(
    diag: &Diagnosis,
    ctx: &ContextEnvelope,
    evidence: &[Evidence],
    proposal_id: &str,
    now_ms: i64,
) -> Option<Proposal> {
    if diag.recommendations.is_empty() {
        return None;
    }
    let asset_of = |evidence_ids: &[String]| -> String {
        evidence_ids
            .iter()
            .find_map(|id| evidence.iter().find(|e| &e.id == id))
            .map(|e| e.asset_id.clone())
            .unwrap_or_default()
    };
    let mut steps: Vec<PlanStep> = Vec::new();
    for (i, rec) in diag.recommendations.iter().enumerate() {
        let asset_id = asset_of(&rec.evidence_ids);
        let mut params = json!({
            "recommendation_id": rec.id,
            "evidence_ids": rec.evidence_ids,
            "window_hours": 24,
        });
        if !asset_id.is_empty() {
            params["asset_id"] = json!(asset_id);
        }
        let (tool, side_effect, risk, verification, rollback) = match rec.action_kind.as_str() {
            "draft" => (
                String::new(),
                "none".to_string(),
                rec.risk,
                Verification {
                    kind: "manual".to_string(),
                    description: "草稿需人工在设计器中确认后完成，未自动执行".to_string(),
                    ..Default::default()
                },
                String::new(),
            ),
            "execute_approved" => (
                String::new(),
                "write".to_string(),
                rec.risk.max(RiskLevel::High),
                Verification {
                    kind: "check_tool".to_string(),
                    tool: "verification_check".to_string(),
                    description: "执行后复采证据，确认相关异常是否仍存在".to_string(),
                    expected: "复采未再发现同类异常证据".to_string(),
                    timeout_ms: 30_000,
                    params: json!({"evidence_ids": rec.evidence_ids}),
                },
                // 模型/规则未给出具体回滚方案就不编造；执行层见空回滚拒绝写步骤
                String::new(),
            ),
            "manual" => (
                String::new(),
                "none".to_string(),
                rec.risk,
                Verification {
                    kind: "manual".to_string(),
                    description: "人工处理后确认结果".to_string(),
                    ..Default::default()
                },
                String::new(),
            ),
            _ => (
                "incident_evidence".to_string(),
                "read".to_string(),
                rec.risk,
                Verification {
                    kind: "check_tool".to_string(),
                    tool: "verification_check".to_string(),
                    description: "执行后复采证据，确认相关异常是否仍存在".to_string(),
                    expected: "复采未再发现同类异常证据".to_string(),
                    timeout_ms: 30_000,
                    params: json!({"evidence_ids": rec.evidence_ids}),
                },
                String::new(),
            ),
        };
        steps.push(PlanStep {
            id: format!("step-{}", i + 1),
            order: (i + 1) as u32,
            title: rec.title.clone(),
            tool,
            asset_id,
            resource_id: String::new(),
            params,
            params_hash: String::new(),
            expected_effect: rec.rationale.clone(),
            risk,
            side_effect,
            preconditions: vec!["执行前复采确认相关证据仍有效".to_string()],
            verification,
            rollback,
            approval_id: None,
        });
    }
    let has_unready_write = steps
        .iter()
        .any(|s| s.is_write() && s.rollback.trim().is_empty());
    let mut proposal = Proposal {
        id: proposal_id.to_string(),
        diagnosis_id: diag.id.clone(),
        context_id: ctx.context_id.clone(),
        title: format!("{} 处置计划", ctx.scene),
        steps,
        status: if has_unready_write {
            "draft".to_string()
        } else {
            "validated".to_string()
        },
        snapshot_revision: ctx.snapshot_revision.clone(),
        created_at_ms: now_ms,
        expires_at_ms: now_ms + 24 * 3600 * 1000,
    };
    proposal.bind_all();
    Some(proposal)
}

/// 步骤是否必须经用户确认：写操作、高风险、或工具目录声明需审批。
pub fn step_requires_approval(step: &PlanStep) -> bool {
    step.is_write()
        || step.risk.requires_approval()
        || find_tool(&step.tool).is_some_and(|t| t.requires_approval)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepGate {
    /// 只读步骤，可直接真执行。
    ReadOnly,
    /// 需审批且已确认（写步骤仍须过回滚/执行器检查）。
    Approved,
    /// 需审批但未确认，本次跳过等确认。
    AwaitingApproval,
    /// 草稿/人工步骤，无自动执行器。
    Manual,
}

pub fn classify_step(step: &PlanStep, confirmed_step_ids: &HashSet<String>) -> StepGate {
    if step_requires_approval(step) {
        if confirmed_step_ids.contains(&step.id) {
            StepGate::Approved
        } else {
            StepGate::AwaitingApproval
        }
    } else if step.tool.trim().is_empty() {
        StepGate::Manual
    } else {
        StepGate::ReadOnly
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StepOutcome {
    pub step_id: String,
    /// executed|failed|skipped
    pub status: String,
    /// requires_approval|manual|no_executor|error|空
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
}

// ---------------------------------------------------------------- 验证

fn is_problem(ev: &Evidence) -> bool {
    ev.is_usable() && !matches!(ev.kind.as_str(), "inventory" | "no_failure" | "no_alert")
}

/// 执行后复采验证：按步骤引用的证据签名（source/kind/asset 或
/// 规范键）在复采证据中查找同类异常；仍在 -> failed，不在了 ->
/// passed，复采该来源不可用 -> unknown（不假装已修复）。
/// manual 验证如实 unknown 等人工确认。
pub fn verify_against(
    before: &[Evidence],
    after: &[Evidence],
    proposal: &Proposal,
    now_ms: i64,
) -> Vec<VerificationResult> {
    proposal
        .steps
        .iter()
        .map(|step| {
            let base = VerificationResult {
                step_id: step.id.clone(),
                status: "unknown".to_string(),
                detail: String::new(),
                evidence_ids: Vec::new(),
                checked_at_ms: now_ms,
            };
            if step.verification.kind == "manual" {
                return VerificationResult {
                    detail: "人工验证步骤，需人工确认结果".to_string(),
                    ..base
                };
            }
            let ref_ids: Vec<String> = step
                .params
                .get("evidence_ids")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let referenced: Vec<&Evidence> = before
                .iter()
                .filter(|e| ref_ids.contains(&e.id) && is_problem(e))
                .collect();
            if referenced.is_empty() {
                let remaining = after.iter().filter(|e| is_problem(e)).count();
                return if remaining == 0 {
                    VerificationResult {
                        status: "passed".to_string(),
                        detail: "复采未再发现异常证据".to_string(),
                        ..base
                    }
                } else {
                    VerificationResult {
                        detail: format!(
                            "步骤未引用具体证据，复采仍有 {remaining} 条异常证据，无法判定本步骤效果"
                        ),
                        ..base
                    }
                };
            }
            let mut still: Vec<String> = Vec::new();
            let mut unavailable_sources: Vec<String> = Vec::new();
            for ev in &referenced {
                let key = evidence_problem_key(ev);
                let found = after.iter().find(|a| {
                    is_problem(a)
                        && ((key.is_some() && evidence_problem_key(a) == key)
                            || (a.source == ev.source
                                && a.kind == ev.kind
                                && a.asset_id == ev.asset_id))
                });
                if let Some(found) = found {
                    still.push(found.id.clone());
                } else if after
                    .iter()
                    .any(|a| a.source == ev.source && a.status == "unavailable")
                {
                    unavailable_sources.push(ev.source.clone());
                }
            }
            if !still.is_empty() {
                VerificationResult {
                    status: "failed".to_string(),
                    detail: format!("复采仍存在同类异常证据：{}", still.join("、")),
                    evidence_ids: still,
                    ..base
                }
            } else if !unavailable_sources.is_empty() {
                VerificationResult {
                    detail: format!(
                        "复采时 {} 来源不可用，无法确认异常是否消失",
                        unavailable_sources.join("、")
                    ),
                    ..base
                }
            } else {
                VerificationResult {
                    status: "passed".to_string(),
                    detail: "复采未再发现步骤引用的同类异常证据".to_string(),
                    ..base
                }
            }
        })
        .collect()
}

/// 执行闭环最终状态：全执行且验证未失败 -> Completed；有写步骤
/// 未确认且无失败 -> 回 WaitingApproval 等确认；部分成功 ->
/// Partial；一步没执行成且有失败 -> Failed。不假成功。
pub fn final_run_status(
    outcomes: &[StepOutcome],
    verifications: &[VerificationResult],
) -> RunStatus {
    if outcomes.is_empty() {
        return RunStatus::Completed;
    }
    let executed = outcomes.iter().filter(|o| o.status == "executed").count();
    let failed = outcomes.iter().filter(|o| o.status == "failed").count();
    let awaiting = outcomes
        .iter()
        .filter(|o| o.status == "skipped" && o.reason == "requires_approval")
        .count();
    let verify_failed = verifications.iter().any(|v| v.status == "failed");
    if awaiting > 0 && failed == 0 {
        return RunStatus::WaitingApproval;
    }
    if executed == outcomes.len() && !verify_failed {
        return RunStatus::Completed;
    }
    if executed == 0 && failed > 0 {
        return RunStatus::Failed;
    }
    RunStatus::Partial
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::types::{Fact, Hypothesis, Recommendation};
    use serde_json::json;

    fn ev(id: &str, source: &str, kind: &str, asset: &str) -> Evidence {
        let mut e = Evidence::new(id, source, kind, "标题", "detail-secret", 1_700_000_000_000);
        e.asset_id = asset.to_string();
        e
    }

    #[test]
    fn epoch_normalization() {
        // 秒级记录 vs 毫秒窗口
        assert_eq!(secs_to_ms(1_700_000_000), 1_700_000_000_000);
        assert_eq!(normalize_epoch_ms(1_700_000_000), 1_700_000_000_000);
        assert_eq!(normalize_epoch_ms(1_700_000_000_000), 1_700_000_000_000);
        assert_eq!(normalize_epoch_ms(0), 0);
        let window_from = 1_700_000_000_000 - 24 * 3600 * 1000;
        assert!(epoch_in_window_ms(1_700_000_000, window_from, 0));
        assert!(!epoch_in_window_ms(1_600_000_000, window_from, 0));
    }

    #[test]
    fn history_window_boundaries_and_snapshot_exclusion() {
        // 窗口 [-7200,-3600]s 相对参考时刻：边界含起止
        let (from, to) = (1_000_000, 2_000_000);
        let mk = |event: i64, kind: &str| {
            Evidence::new("e", "audit", "failure", "t", "d", 9_999_999)
                .with_times(event, 0, 9_999_999, kind)
        };
        assert!(mk(from, "historical").counts_in_history(from, to));
        assert!(mk(to, "historical").counts_in_history(from, to));
        assert!(!mk(from - 1, "historical").counts_in_history(from, to));
        assert!(!mk(to + 1, "historical").counts_in_history(from, to));
        // 当前快照/时间未知永不计入历史分值，哪怕采集时刻在窗内
        assert!(!mk(1_500_000, "current_snapshot").counts_in_history(from, to));
        assert!(!mk(0, "unknown").counts_in_history(from, to));
        assert_eq!(classify_time_kind(123, false), "historical");
        assert_eq!(classify_time_kind(123, true), "current_snapshot");
        assert_eq!(classify_time_kind(0, false), "unknown");
        assert!(ms_in_window(from, from, to) && ms_in_window(to, from, to));
        assert!(!ms_in_window(0, from, to));
    }

    #[test]
    fn evidence_new_is_usable() {
        let e = ev("e1", "health", "offline", "a1");
        assert!(e.is_usable());
        assert_eq!(e.redaction_level, "none");
    }

    #[test]
    fn dedup_feed_vs_direct() {
        let mut health = ev("ev-health-a1", "health", "offline", "a1");
        health.jump_ref = "a1".into();
        let feed_offline = ev("ev-feed-offline:a1", "feed", "offline", "a1");
        let mut task = ev("ev-task-t1", "task", "failed", "a1");
        task.jump_ref = "t1".into();
        let feed_task = ev("ev-feed-task-failed:t1", "feed", "task", "a1");
        let audit = ev("ev-audit-x1", "audit", "failure", "a1");
        let audit2 = ev("ev-audit-x2", "audit", "failure", "a1");
        let feed_audit = ev("ev-feed-audit-fail:a1", "feed", "audit", "a1");
        let other_offline = ev("ev-health-a2", "health", "offline", "a2");
        let (kept, dropped) = dedup_evidence(vec![
            health,
            feed_offline,
            task,
            feed_task,
            audit,
            audit2,
            feed_audit,
            other_offline,
        ]);
        assert_eq!(dropped, 3, "{kept:?}");
        let ids: Vec<&str> = kept.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["ev-health-a1", "ev-task-t1", "ev-audit-x1", "ev-audit-x2", "ev-health-a2"]
        );
    }

    #[test]
    fn scope_text_levels() {
        let evidence = vec![ev("e1", "health", "offline", "a1")];
        let summary = evidence_outbound_text(&evidence, "summary");
        assert!(summary.contains("标题") && !summary.contains("detail-secret"), "{summary}");
        let scoped = evidence_outbound_text(&evidence, "evidence");
        assert!(scoped.contains("detail-secret"), "{scoped}");
        assert!(!scoped.contains("jump_ref"), "{scoped}");
        let full = evidence_outbound_text(&evidence, "full");
        assert!(full.contains("jump_ref") && full.contains("collected_at_ms"), "{full}");
        // 未知 scope 按 summary
        assert_eq!(evidence_outbound_text(&evidence, "bogus"), summary);
    }

    #[test]
    fn clean_model_output() {
        let mut empty = ev("ev-empty-audit", "audit", "no_failure", "");
        empty.status = "empty".into();
        let evidence = vec![ev("e1", "health", "offline", "a1"), empty];
        let diag = Diagnosis {
            summary: "有离线".into(),
            facts: vec![
                Fact { text: "a1 离线".into(), evidence_ids: vec!["e1".into()] },
                Fact { text: "引用空证据".into(), evidence_ids: vec!["ev-empty-audit".into()] },
                Fact { text: "编造".into(), evidence_ids: vec!["nope".into()] },
            ],
            hypotheses: vec![Hypothesis {
                text: "网络问题".into(),
                evidence_ids: vec!["e1".into(), "fabricated".into()],
                verification: "只读探测".into(),
            }],
            recommendations: vec![
                Recommendation {
                    id: "r1".into(),
                    title: "查连接".into(),
                    evidence_ids: vec!["e1".into()],
                    ..Default::default()
                },
                Recommendation {
                    id: "r2".into(),
                    title: "无引用建议".into(),
                    evidence_ids: vec!["ghost".into()],
                    ..Default::default()
                },
                Recommendation {
                    id: "r3".into(),
                    title: "引用空证据建议".into(),
                    evidence_ids: vec!["ev-empty-audit".into()],
                    ..Default::default()
                },
            ],
            missing_evidence: vec!["模型自报缺失".into()],
            ..Default::default()
        };
        let (cleaned, report) =
            clean_model_diagnosis(diag, &evidence, &["采集层缺失：无健康记录".into()]).unwrap();
        assert_eq!(cleaned.facts.len(), 1);
        assert_eq!(report.dropped_facts, 2);
        assert_eq!(report.stripped_hypothesis_refs, 1);
        assert_eq!(cleaned.hypotheses[0].evidence_ids, vec!["e1"]);
        assert_eq!(cleaned.recommendations.len(), 1);
        assert_eq!(report.dropped_recommendations, 2);
        // 采集层 missing 不被模型隐瞒
        assert!(cleaned
            .missing_evidence
            .iter()
            .any(|m| m.contains("采集层缺失")));
        assert!(cleaned.missing_evidence.iter().any(|m| m.contains("模型自报")));
    }

    #[test]
    fn clean_degenerate_summary_only() {
        let evidence = vec![ev("e1", "health", "offline", "a1")];
        let diag = Diagnosis {
            summary: "一切正常".into(),
            ..Default::default()
        };
        assert!(clean_model_diagnosis(diag, &evidence, &[]).is_err());
    }

    #[test]
    fn proposal_from_recommendations() {
        let evidence = vec![ev("e1", "health", "offline", "a1")];
        let diag = Diagnosis {
            id: "d1".into(),
            summary: "s".into(),
            recommendations: vec![
                Recommendation {
                    id: "r1".into(),
                    title: "只读排查".into(),
                    rationale: "分层诊断".into(),
                    evidence_ids: vec!["e1".into()],
                    action_kind: "inspect".into(),
                    ..Default::default()
                },
                Recommendation {
                    id: "r2".into(),
                    title: "重启服务".into(),
                    evidence_ids: vec!["e1".into()],
                    action_kind: "execute_approved".into(),
                    ..Default::default()
                },
                Recommendation {
                    id: "r3".into(),
                    title: "生成巡检草稿".into(),
                    action_kind: "draft".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let ctx = ContextEnvelope::default();
        let proposal = proposal_from_diagnosis(&diag, &ctx, &evidence, "p1", 1_000).unwrap();
        assert_eq!(proposal.steps.len(), 3);
        assert_eq!(proposal.diagnosis_id, "d1");
        assert!(proposal.steps.iter().all(|s| s.is_binding_valid()));
        assert_eq!(proposal.steps[0].tool, "incident_evidence");
        assert_eq!(proposal.steps[0].asset_id, "a1");
        assert!(proposal.steps[1].is_write());
        assert!(step_requires_approval(&proposal.steps[1]));
        assert_eq!(proposal.status, "draft"); // 写步骤无回滚方案
        let confirmed: HashSet<String> = ["step-2".to_string()].into_iter().collect();
        assert_eq!(classify_step(&proposal.steps[0], &confirmed), StepGate::ReadOnly);
        assert_eq!(classify_step(&proposal.steps[1], &confirmed), StepGate::Approved);
        assert_eq!(
            classify_step(&proposal.steps[1], &HashSet::new()),
            StepGate::AwaitingApproval
        );
        assert_eq!(classify_step(&proposal.steps[2], &confirmed), StepGate::Manual);
        // 无建议无计划
        assert!(proposal_from_diagnosis(&Diagnosis::default(), &ctx, &evidence, "p2", 0).is_none());
    }

    #[test]
    fn verify_and_final_status() {
        let before = vec![ev("ev-health-a1", "health", "offline", "a1")];
        let proposal = Proposal {
            steps: vec![PlanStep {
                id: "step-1".into(),
                tool: "incident_evidence".into(),
                asset_id: "a1".into(),
                params: json!({"evidence_ids": ["ev-health-a1"]}),
                verification: Verification {
                    kind: "check_tool".into(),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        // 复采仍离线 -> failed
        let after = vec![ev("ev-health-a1", "health", "offline", "a1")];
        let results = verify_against(&before, &after, &proposal, 5);
        assert_eq!(results[0].status, "failed");
        // 复采恢复 -> passed
        let results = verify_against(&before, &[], &proposal, 5);
        assert_eq!(results[0].status, "passed");
        // 复采来源不可用 -> unknown
        let mut unavailable = ev("ev-unavailable-store", "health", "store_locked", "");
        unavailable.status = "unavailable".into();
        let results = verify_against(&before, &[unavailable], &proposal, 5);
        assert_eq!(results[0].status, "unknown");

        let executed = StepOutcome {
            step_id: "step-1".into(),
            status: "executed".into(),
            ..Default::default()
        };
        assert_eq!(final_run_status(&[executed.clone()], &[]), RunStatus::Completed);
        let awaiting = StepOutcome {
            step_id: "step-2".into(),
            status: "skipped".into(),
            reason: "requires_approval".into(),
            ..Default::default()
        };
        assert_eq!(
            final_run_status(&[executed.clone(), awaiting], &[]),
            RunStatus::WaitingApproval
        );
        let failed = StepOutcome {
            step_id: "step-2".into(),
            status: "failed".into(),
            reason: "error".into(),
            ..Default::default()
        };
        assert_eq!(final_run_status(&[executed, failed.clone()], &[]), RunStatus::Partial);
        assert_eq!(final_run_status(&[failed], &[]), RunStatus::Failed);
    }
}
