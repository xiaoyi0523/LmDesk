//! 自动化运行中心模型：队列汇总、最近/下一计划、错过判定、每目标
//! 进度聚合、暂停审批、取消核对、失败目标安全重试计划。纯逻辑：
//! 输入是上层查好的记录快照，本模块只做判定与聚合，不查库不执行。
use crate::schedule_logic::{cron_next_runs_naive, is_write_step};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

// ---------- 队列汇总 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub schedule_id: String,
    pub occurrence_id: String,
    /// queued / claimed / running / paused 等上层状态原文
    pub status: String,
    pub queued_at: i64,
    pub attempts: i64,
    /// 领取租约到期时刻（0=未领取）
    pub lease_expires_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueSummary {
    pub total: usize,
    pub by_status: BTreeMap<String, usize>,
    /// 等待最久的排队项等待秒数
    pub oldest_wait_secs: i64,
    /// 租约已过期却仍 claimed/running 的项（疑似崩溃，可重领）
    pub stuck: Vec<String>,
    /// attempts>1 的项（领取后没 ack 就中断过）
    pub retried_claims: usize,
}

pub fn summarize_queue(entries: &[QueueEntry], now: i64) -> QueueSummary {
    let mut s = QueueSummary { total: entries.len(), ..Default::default() };
    for e in entries {
        *s.by_status.entry(e.status.clone()).or_default() += 1;
        if e.status == "queued" {
            s.oldest_wait_secs = s.oldest_wait_secs.max(now - e.queued_at);
        }
        if matches!(e.status.as_str(), "claimed" | "running")
            && e.lease_expires_at > 0
            && e.lease_expires_at < now
        {
            s.stuck.push(e.occurrence_id.clone());
        }
        if e.attempts > 1 {
            s.retried_claims += 1;
        }
    }
    s
}

// ---------- 最近 / 下一计划 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanInfo {
    pub schedule_id: String,
    pub name: String,
    pub enabled: bool,
    pub last_run_at: i64,
    pub last_status: String,
    pub next_run_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanBoard {
    /// 最近运行（last_run_at 倒序，最多 limit 条）
    pub recent: Vec<PlanInfo>,
    /// 下一计划（enabled 且 next_run_at>now，升序）
    pub upcoming: Vec<PlanInfo>,
    /// 已启用但 next_run_at 已过期未跑的（疑似错过/调度停摆）
    pub overdue: Vec<PlanInfo>,
}

pub fn plan_board(plans: &[PlanInfo], now: i64, limit: usize) -> PlanBoard {
    let mut recent: Vec<PlanInfo> =
        plans.iter().filter(|p| p.last_run_at > 0).cloned().collect();
    recent.sort_by(|a, b| b.last_run_at.cmp(&a.last_run_at));
    recent.truncate(limit);
    let mut upcoming: Vec<PlanInfo> = plans
        .iter()
        .filter(|p| p.enabled && p.next_run_at > now)
        .cloned()
        .collect();
    upcoming.sort_by(|a, b| a.next_run_at.cmp(&b.next_run_at));
    upcoming.truncate(limit);
    let overdue = plans
        .iter()
        .filter(|p| p.enabled && p.next_run_at > 0 && p.next_run_at <= now)
        .cloned()
        .collect();
    PlanBoard { recent, upcoming, overdue }
}

// ---------- 错过（missed）判定 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissedRecord {
    pub schedule_id: String,
    /// 应跑时刻
    pub expected_at: i64,
    /// 距今迟到秒数
    pub late_secs: i64,
}

/// 按 cron 在 (since, now-grace] 内应跑的时刻，与实际运行时刻比对：
/// 容差 tolerance_secs 内有实际运行即算跑过，其余记 missed。
/// cron 无效直接报错，不编造错过记录。
pub fn missed_records(
    schedule_id: &str,
    cron: &str,
    since: i64,
    now: i64,
    grace_secs: i64,
    tolerance_secs: i64,
    actual_runs: &[i64],
) -> Result<Vec<MissedRecord>, String> {
    if now - grace_secs <= since {
        return Ok(Vec::new());
    }
    let expected = cron_next_runs_naive(cron, since, 500)?;
    let mut out = Vec::new();
    for t in expected {
        if t > now - grace_secs {
            break;
        }
        let ran = actual_runs.iter().any(|a| (a - t).abs() <= tolerance_secs);
        if !ran {
            out.push(MissedRecord {
                schedule_id: schedule_id.to_string(),
                expected_at: t,
                late_secs: now - t,
            });
        }
    }
    Ok(out)
}

// ---------- 每目标进度聚合 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetProgress {
    pub target: String,
    /// pending/running/ok/failed/skipped/awaiting_approval/unknown
    pub status: String,
    pub done_steps: usize,
    pub total_steps: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProgressSummary {
    pub targets: usize,
    pub by_status: BTreeMap<String, usize>,
    pub done_steps: usize,
    pub total_steps: usize,
    /// 完成百分比；total=0 时 None（不假装 0% 或 100%）
    pub percent: Option<f64>,
    pub failed_targets: Vec<String>,
    pub unknown_targets: Vec<String>,
}

pub fn aggregate_progress(items: &[TargetProgress]) -> ProgressSummary {
    let mut s = ProgressSummary { targets: items.len(), ..Default::default() };
    for it in items {
        *s.by_status.entry(it.status.clone()).or_default() += 1;
        s.done_steps += it.done_steps.min(it.total_steps);
        s.total_steps += it.total_steps;
        match it.status.as_str() {
            "failed" => s.failed_targets.push(it.target.clone()),
            "unknown" => s.unknown_targets.push(it.target.clone()),
            _ => {}
        }
    }
    s.percent = if s.total_steps > 0 {
        Some((s.done_steps as f64 * 1000.0 / s.total_steps as f64).round() / 10.0)
    } else {
        None
    };
    s
}

// ---------- 暂停审批 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalPause {
    pub run_id: String,
    pub schedule_id: String,
    pub step_id: String,
    pub paused_at: i64,
    /// 审批超时秒（0=不限）
    pub timeout_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalStatus {
    pub run_id: String,
    pub waiting_secs: i64,
    pub overdue: bool,
}

pub fn approval_statuses(pauses: &[ApprovalPause], now: i64) -> Vec<ApprovalStatus> {
    pauses
        .iter()
        .map(|p| {
            let waiting = (now - p.paused_at).max(0);
            ApprovalStatus {
                run_id: p.run_id.clone(),
                waiting_secs: waiting,
                overdue: p.timeout_secs > 0 && waiting > p.timeout_secs,
            }
        })
        .collect()
}

// ---------- 取消核对 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchState {
    /// 取消时尚未派发：确定未生效
    NotDispatched,
    /// 已派发、结果已确认成功
    FinishedOk,
    /// 已派发、结果已确认失败
    FinishedFailed,
    /// 已派发、结果未知（断连/超时/崩溃）
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DispatchRecord {
    pub target: String,
    pub step: Value,
    pub state: DispatchState,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CancelReconcile {
    pub not_dispatched: Vec<String>,
    pub finished_ok: Vec<String>,
    pub finished_failed: Vec<String>,
    /// 结果未知且是写动作：必须人工核对，禁止自动重试
    pub unknown_write: Vec<String>,
    /// 结果未知但只读：可安全重跑
    pub unknown_read_only: Vec<String>,
    /// 给用户的结论句
    pub conclusion: String,
}

pub fn cancel_reconcile(records: &[DispatchRecord]) -> CancelReconcile {
    let mut r = CancelReconcile::default();
    for rec in records {
        match rec.state {
            DispatchState::NotDispatched => r.not_dispatched.push(rec.target.clone()),
            DispatchState::FinishedOk => r.finished_ok.push(rec.target.clone()),
            DispatchState::FinishedFailed => r.finished_failed.push(rec.target.clone()),
            DispatchState::Unknown => {
                if is_write_step(&rec.step) {
                    r.unknown_write.push(rec.target.clone());
                } else {
                    r.unknown_read_only.push(rec.target.clone());
                }
            }
        }
    }
    r.conclusion = if !r.unknown_write.is_empty() {
        format!(
            "取消已生效：{} 个目标未派发、{} 个已完成；但 {} 个写目标结果未知（{}），请先核对目标数据再决定是否重跑",
            r.not_dispatched.len(),
            r.finished_ok.len() + r.finished_failed.len(),
            r.unknown_write.len(),
            r.unknown_write.join("、")
        )
    } else {
        format!(
            "取消已生效：{} 个目标未派发、{} 个已完成、{} 个只读目标结果未知可安全重跑，无写目标悬空",
            r.not_dispatched.len(),
            r.finished_ok.len() + r.finished_failed.len(),
            r.unknown_read_only.len()
        )
    };
    r
}

// ---------- 失败目标安全重试计划 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureOutcome {
    /// 明确失败且确认未生效（派发前失败/服务端明确拒绝）
    KnownFailedNoEffect,
    /// 已部分生效（如同步部分成功）
    PartiallyApplied,
    /// 结果未知
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailedTarget {
    pub target: String,
    pub step: Value,
    pub outcome: FailureOutcome,
    pub attempts: u32,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RetryPlan {
    /// 可安全重试的目标
    pub retry: Vec<String>,
    /// 不可重试的目标及原因
    pub blocked: Vec<(String, String)>,
}

/// 只重试失败且可安全重试的目标：
/// - 明确未生效：可重试（受 max_attempts 上限）；
/// - 部分生效：整步重试会重复写成功部分，禁止；
/// - 结果未知：写动作禁止（先核对），只读可重试。
pub fn safe_retry_plan(failed: &[FailedTarget], max_attempts: u32) -> RetryPlan {
    let mut plan = RetryPlan::default();
    for f in failed {
        if f.attempts >= max_attempts {
            plan.blocked.push((
                f.target.clone(),
                format!("已尝试 {} 次，达到上限 {max_attempts}", f.attempts),
            ));
            continue;
        }
        match f.outcome {
            FailureOutcome::KnownFailedNoEffect => plan.retry.push(f.target.clone()),
            FailureOutcome::PartiallyApplied => plan.blocked.push((
                f.target.clone(),
                "已部分生效，整步重试会重复写入成功部分，须人工核对后定向处理".into(),
            )),
            FailureOutcome::Unknown => {
                if is_write_step(&f.step) {
                    plan.blocked.push((
                        f.target.clone(),
                        "写动作结果未知，禁止自动重试，请先核对目标数据".into(),
                    ));
                } else {
                    plan.retry.push(f.target.clone());
                }
            }
        }
    }
    plan
}

// ---------- R11 每运行每目标进度（run_id + target_id） ----------
/// 一次运行中一个目标在一步上的真实进度行。身份用稳定 target_id
/// （asset_id 或类型+主机+端口+容器），label 只作展示，同名不同
/// 资产不合并。sampled=false 表示该运行没有目标级采样（旧记录/
/// 未执行），状态 unknown，绝不显示成功。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunTargetRow {
    pub run_id: String,
    pub schedule_id: String,
    pub target_id: String,
    pub target_label: String,
    pub step_id: String,
    pub action: String,
    /// success/failed/cancelled/running/unknown/unsampled 等原文归一
    pub status: String,
    pub sampled: bool,
    pub attempt: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub effect_class: String,
    pub started_at: i64,
    pub finished_at: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// 从目标对象提取稳定身份（不用 label）：asset_id > target_id > id >
/// type:host:port:container > local。都缺失返回空串由调用方标 unknown。
pub fn stable_target_id(target: &Value) -> String {
    let get = |k: &str| target.get(k).and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    for key in ["asset_id", "target_id", "id"] {
        let v = get(key);
        if !v.is_empty() { return v; }
    }
    let ty = get("type");
    if ty == "local" { return "local".into(); }
    let host = get("host");
    let container = get("container");
    if !host.is_empty() || !container.is_empty() {
        let port = target.get("port").and_then(|v| v.as_i64()).unwrap_or(0);
        return format!("{ty}:{host}:{port}:{container}");
    }
    String::new()
}

fn normalize_target_status(raw: &str) -> String {
    match raw {
        "success" | "completed" | "ok" => "success".into(),
        "failed" | "timeout" | "error" => "failed".into(),
        "cancelled" | "canceled" => "cancelled".into(),
        "running" | "queued" | "paused" | "awaiting_approval" => raw.into(),
        "partial" => "partial".into(),
        _ => "unknown".into(),
    }
}

/// 把运行记录展开为每目标进度行。无 steps/targets 采样的运行产出
/// 一行 unsampled（sampled=false），不冒充成功也不消失。
pub fn run_target_rows(runs: &[crate::task_center::TaskRecord]) -> Vec<RunTargetRow> {
    let mut rows = Vec::new();
    for run in runs {
        let steps = run.payload.pointer("/run_detail/steps")
            .and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let mut sampled_any = false;
        for step in &steps {
            let targets = step.get("targets").and_then(|v| v.as_array())
                .cloned().unwrap_or_default();
            for (idx, t) in targets.iter().enumerate() {
                sampled_any = true;
                // 执行器新记录带 target_id；旧记录只有 label+index，
                // 身份退化为 run 内位置并标 sampled 但 id 带 legacy 前缀，
                // 不与其它运行的同名目标合并。
                let recorded = t.get("target_id").and_then(|v| v.as_str())
                    .unwrap_or("").trim().to_string();
                let target_id = if !recorded.is_empty() { recorded }
                    else { format!("legacy:{}:{}:{}", run.id,
                        step.get("step_id").and_then(|v| v.as_str()).unwrap_or(""),
                        t.get("target_index").and_then(|v| v.as_i64())
                            .unwrap_or(idx as i64)) };
                rows.push(RunTargetRow {
                    run_id: run.id.clone(),
                    schedule_id: run.schedule_id.clone(),
                    target_id,
                    target_label: t.get("target").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    step_id: step.get("step_id").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    action: step.get("action").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    status: normalize_target_status(
                        t.get("status").and_then(|v| v.as_str()).unwrap_or("")),
                    sampled: true,
                    attempt: run.attempt.max(1),
                    effect_class: t.get("effect_class").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    started_at: t.get("started_at").and_then(|v| v.as_i64())
                        .unwrap_or(run.started_at),
                    finished_at: t.get("finished_at").and_then(|v| v.as_i64())
                        .unwrap_or(0),
                    error: t.get("error").and_then(|v| v.as_str())
                        .unwrap_or("").chars().take(300).collect(),
                });
            }
        }
        if !sampled_any {
            rows.push(RunTargetRow {
                run_id: run.id.clone(), schedule_id: run.schedule_id.clone(),
                target_id: String::new(), target_label: String::new(),
                step_id: String::new(), action: String::new(),
                status: "unsampled".into(), sampled: false,
                attempt: run.attempt.max(1), effect_class: String::new(),
                started_at: run.started_at, finished_at: run.finished_at,
                error: String::new(),
            });
        }
    }
    rows
}

/// 每目标汇总：按 target_id（非 label）聚合已采样行；未采样单列，
/// 成功率只在有采样时给出（None=无样本，不显示 100%）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TargetRunSummary {
    pub target_id: String,
    pub target_label: String,
    pub sampled: usize,
    pub success: usize,
    pub failed: usize,
    pub running: usize,
    pub unknown: usize,
    pub success_rate: Option<f64>,
}

pub fn summarize_run_targets(rows: &[RunTargetRow]) -> Vec<TargetRunSummary> {
    let mut map: BTreeMap<String, TargetRunSummary> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.sampled && !r.target_id.is_empty()) {
        let entry = map.entry(row.target_id.clone()).or_insert_with(|| {
            TargetRunSummary { target_id: row.target_id.clone(),
                target_label: row.target_label.clone(), ..Default::default() }
        });
        if entry.target_label.is_empty() {
            entry.target_label = row.target_label.clone();
        }
        entry.sampled += 1;
        match row.status.as_str() {
            "success" => entry.success += 1,
            "failed" | "partial" => entry.failed += 1,
            "running" | "queued" | "paused" | "awaiting_approval" => entry.running += 1,
            _ => entry.unknown += 1,
        }
    }
    for entry in map.values_mut() {
        entry.success_rate = if entry.sampled > 0 {
            Some(entry.success as f64 / entry.sampled as f64)
        } else { None };
    }
    map.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn queue_and_board() {
        let entries = vec![
            QueueEntry { schedule_id: "a".into(), occurrence_id: "o1".into(),
                status: "queued".into(), queued_at: 900, attempts: 1, lease_expires_at: 0 },
            QueueEntry { schedule_id: "b".into(), occurrence_id: "o2".into(),
                status: "running".into(), queued_at: 800, attempts: 2, lease_expires_at: 950 },
        ];
        let s = summarize_queue(&entries, 1000);
        assert_eq!(s.total, 2);
        assert_eq!(s.oldest_wait_secs, 100);
        assert_eq!(s.stuck, vec!["o2"]);
        assert_eq!(s.retried_claims, 1);

        let plans = vec![
            PlanInfo { schedule_id: "a".into(), name: "A".into(), enabled: true,
                last_run_at: 900, last_status: "completed".into(), next_run_at: 1100 },
            PlanInfo { schedule_id: "b".into(), name: "B".into(), enabled: true,
                last_run_at: 950, last_status: "failed".into(), next_run_at: 990 },
            PlanInfo { schedule_id: "c".into(), name: "C".into(), enabled: false,
                last_run_at: 0, last_status: String::new(), next_run_at: 1200 },
        ];
        let board = plan_board(&plans, 1000, 10);
        assert_eq!(board.recent[0].schedule_id, "b");
        assert_eq!(board.upcoming.len(), 1);
        assert_eq!(board.overdue[0].schedule_id, "b");
    }

    #[test]
    fn missed_detection() {
        // 每天 03:00；since=2026-01-01 00:00 naive，now=01-03 12:00
        let since = 1_767_225_600; // 2026-01-01 00:00 UTC naive
        let now = since + 2 * 86400 + 12 * 3600;
        let day1_3am = since + 3 * 3600;
        let missed = missed_records("s1", "0 3 * * *", since, now, 3600, 600, &[day1_3am + 120])
            .unwrap();
        // 1/2、1/3 两天 03:00 都没跑（now 为 1/3 12:00，宽限 1 小时）
        assert_eq!(missed.len(), 2, "{missed:?}");
        assert_eq!(missed[0].expected_at, since + 86400 + 3 * 3600);
        assert_eq!(missed[1].expected_at, since + 2 * 86400 + 3 * 3600);
        assert!(missed_records("s1", "不是 cron", since, now, 0, 0, &[]).is_err());
    }

    #[test]
    fn progress_cancel_retry() {
        let items = vec![
            TargetProgress { target: "t1".into(), status: "ok".into(), done_steps: 3, total_steps: 3 },
            TargetProgress { target: "t2".into(), status: "failed".into(), done_steps: 1, total_steps: 3 },
            TargetProgress { target: "t3".into(), status: "unknown".into(), done_steps: 0, total_steps: 0 },
        ];
        let s = aggregate_progress(&items);
        assert_eq!(s.percent, Some(66.7));
        assert_eq!(s.failed_targets, vec!["t2"]);
        assert_eq!(aggregate_progress(&[]).percent, None);

        let write_step = json!({"action":"cleanup_data","config":{"table":"t","where":"id<1"}});
        let read_step = json!({"action":"health","config":{}});
        let rec = cancel_reconcile(&[
            DispatchRecord { target: "a".into(), step: write_step.clone(), state: DispatchState::NotDispatched },
            DispatchRecord { target: "b".into(), step: write_step.clone(), state: DispatchState::Unknown },
            DispatchRecord { target: "c".into(), step: read_step.clone(), state: DispatchState::Unknown },
        ]);
        assert_eq!(rec.unknown_write, vec!["b"]);
        assert_eq!(rec.unknown_read_only, vec!["c"]);
        assert!(rec.conclusion.contains("结果未知"));

        let plan = safe_retry_plan(&[
            FailedTarget { target: "a".into(), step: write_step.clone(),
                outcome: FailureOutcome::KnownFailedNoEffect, attempts: 1, error: "连接被拒绝".into() },
            FailedTarget { target: "b".into(), step: write_step,
                outcome: FailureOutcome::Unknown, attempts: 1, error: "超时".into() },
            FailedTarget { target: "c".into(), step: read_step,
                outcome: FailureOutcome::Unknown, attempts: 1, error: "超时".into() },
            FailedTarget { target: "d".into(), step: json!({"action":"sync","config":{"items":[]}}),
                outcome: FailureOutcome::PartiallyApplied, attempts: 1, error: "部分失败".into() },
            FailedTarget { target: "e".into(), step: json!({"action":"health","config":{}}),
                outcome: FailureOutcome::KnownFailedNoEffect, attempts: 3, error: "离线".into() },
        ], 3);
        assert_eq!(plan.retry, vec!["a", "c"]);
        assert_eq!(plan.blocked.len(), 3);
    }

    #[test]
    fn run_target_rows_r11() {
        let mk = |id: &str, payload: Value| {
            let mut r = crate::task_center::TaskRecord::new("schedule", "t");
            r.id = id.into(); r.schedule_id = "s1".into();
            r.source = "schedule".into(); r.payload = payload;
            r.started_at = 100; r
        };
        // 同名 label、不同 asset_id：不合并
        let runs = vec![
            mk("run1", json!({"run_detail": {"steps": [
                {"step_id": "n1", "action": "health", "targets": [
                    {"target": "生产库", "target_id": "asset-a", "status": "success"},
                    {"target": "生产库", "target_id": "asset-b", "status": "failed",
                     "error": "连接失败"}]}]}})),
            // 无采样运行：unsampled，不显示成功
            mk("run2", json!({"run_detail": {"steps": []}})),
            // 旧记录只有 label：legacy 身份不跨运行合并
            mk("run3", json!({"run_detail": {"steps": [
                {"step_id": "n1", "action": "health", "targets": [
                    {"target": "生产库", "target_index": 0, "status": "success"}]}]}})),
        ];
        let rows = run_target_rows(&runs);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].target_id, "asset-a");
        assert_eq!(rows[1].status, "failed");
        assert_eq!(rows[2].status, "unsampled");
        assert!(!rows[2].sampled);
        assert!(rows[3].target_id.starts_with("legacy:run3:"));
        let summary = summarize_run_targets(&rows);
        assert_eq!(summary.len(), 3, "同名不同资产不合并: {summary:?}");
        assert_eq!(summary.iter().find(|t| t.target_id == "asset-a")
            .unwrap().success_rate, Some(1.0));
        assert_eq!(summary.iter().find(|t| t.target_id == "asset-b")
            .unwrap().success_rate, Some(0.0));
        // 空输入成功率不编造
        assert!(summarize_run_targets(&[]).is_empty());
        assert_eq!(stable_target_id(&json!({"label": "x"})), "");
        assert_eq!(stable_target_id(&json!({"type": "ssh", "host": "h", "port": 22})),
            "ssh:h:22:");
        assert_eq!(stable_target_id(&json!({"type": "local", "label": "本机"})), "local");
    }

    #[test]
    fn approval_overdue() {
        let pauses = vec![ApprovalPause {
            run_id: "r1".into(), schedule_id: "s".into(), step_id: "gate".into(),
            paused_at: 100, timeout_secs: 600,
        }];
        assert!(!approval_statuses(&pauses, 500)[0].overdue);
        assert!(approval_statuses(&pauses, 800)[0].overdue);
    }
}
