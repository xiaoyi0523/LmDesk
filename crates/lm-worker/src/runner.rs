//! 任务运行：读 published + grants 校验授权（未授权跳过记 results），
//! 按 interval_secs 到期执行 C 档动作，occurrence slot 防重，
//! 结果 recap 写 results.jsonl，失败/未授权通知写 outbox.jsonl。

use lm_core::worker_unattended::{
    authorize_task, definition_interval_secs, slot_start_ms, AuthDecision, Recap, RecapStatus,
};
use serde_json::{json, Value};

use crate::actions::execute_step;
use crate::store::{
    append_jsonl, load_grants, load_published, load_revoked, now_ms, read_jsonl,
    slot_already_recorded, Paths,
};

pub const DEFAULT_INTERVAL_SECS: u64 = 300;

#[derive(Debug, Default)]
pub struct RunSummary {
    pub ran: usize,
    pub unauthorized: usize,
    pub not_due: usize,
    pub recap: Recap,
    pub errors: Vec<String>,
}

/// 跑一轮到期任务。`force` 时忽略到期判定（手动 run --once --force），
/// 但 occurrence 防重仍生效——同一 slot 不重复执行。
pub fn run_due(paths: &Paths, force: bool) -> RunSummary {
    let mut summary = RunSummary::default();
    let (published, mut errs) = load_published(paths);
    let (grants, grant_errs) = load_grants(paths);
    errs.extend(grant_errs);
    summary.errors.append(&mut errs);
    let revoked = load_revoked(paths);
    let mut results = read_jsonl(&paths.results_file());
    let now = now_ms();

    for task in &published {
        let interval = definition_interval_secs(&task.definition).unwrap_or(DEFAULT_INTERVAL_SECS);
        let slot = slot_start_ms(now, interval);
        if slot_already_recorded(&results, &task.task_id, slot) {
            summary.not_due += 1;
            continue;
        }
        if !force && !is_due(&results, &task.task_id, now, interval) {
            summary.not_due += 1;
            continue;
        }
        let grant = grants.iter().find(|g| g.task_id == task.task_id);
        let decision = authorize_task(grant, task, &revoked, now);
        let record = match &decision {
            AuthDecision::Unauthorized(reason) => {
                summary.unauthorized += 1;
                let mut recap = Recap::default();
                recap.add_unauthorized();
                summary.recap.merge(&recap);
                let rec = json!({
                    "run_id": uuid::Uuid::new_v4().to_string(),
                    "task_id": task.task_id, "version": task.version,
                    "content_hash": task.content_hash, "slot_ms": slot,
                    "started_at_ms": now, "finished_at_ms": now_ms(),
                    "status": "unauthorized", "code": reason.code(),
                    "reason": reason.reason(), "authorized_via": Value::Null,
                    "recap": serde_json::to_value(recap).unwrap_or(Value::Null),
                    "steps": [],
                });
                notify_outbox(paths, task, "warning",
                    &format!("任务 {} 未授权未执行", task.task_id), &reason.reason());
                rec
            }
            AuthDecision::Granted | AuthDecision::Secretless => {
                summary.ran += 1;
                execute_task(paths, task, slot,
                    if decision == AuthDecision::Granted { "grant" } else { "secretless" },
                    &mut summary)
            }
        };
        if let Err(e) = append_jsonl(&paths.results_file(), &record) {
            summary.errors.push(format!("写 results.jsonl 失败：{e}"));
        }
        results.push(record);
    }
    summary
}

/// 到期判定：从未跑过，或距上次记录已满一个 interval。
fn is_due(results: &[Value], task_id: &str, now: i64, interval_secs: u64) -> bool {
    let last = results.iter()
        .filter(|r| r.get("task_id").and_then(Value::as_str) == Some(task_id))
        .filter_map(|r| r.get("slot_ms").and_then(Value::as_i64))
        .max();
    match last {
        None => true,
        Some(slot) => now >= slot + (interval_secs as i64) * 1000,
    }
}

fn execute_task(
    paths: &Paths,
    task: &lm_core::worker_unattended::PublishedVersion,
    slot: i64,
    via: &str,
    summary: &mut RunSummary,
) -> Value {
    let started = now_ms();
    let steps = extract_steps(&task.definition);
    let mut recap = Recap::default();
    let mut step_records = Vec::new();
    for (action, cfg) in &steps {
        let outcome = execute_step(paths, &task.task_id, action, cfg);
        recap.add(outcome.status);
        step_records.push(json!({
            "action": action, "status": outcome.status.as_str(),
            "message": outcome.message, "detail": outcome.detail,
        }));
    }
    if steps.is_empty() {
        recap.add(RecapStatus::Skipped);
        step_records.push(json!({"action": Value::Null, "status": "skipped",
            "message": "定义里没有可执行步骤", "detail": {}}));
    }
    summary.recap.merge(&recap);
    let status = if recap.failed > 0 {
        "failed"
    } else if recap.unknown > 0 {
        "unknown"
    } else if recap.changed > 0 {
        "changed"
    } else if recap.ok == 0 {
        "skipped"
    } else {
        "ok"
    };
    if status == "failed" || status == "unknown" {
        let first_bad = step_records.iter()
            .find(|s| matches!(s.get("status").and_then(Value::as_str), Some("failed" | "unknown")))
            .and_then(|s| s.get("message")).and_then(Value::as_str).unwrap_or("");
        notify_outbox(paths, task, if status == "failed" { "error" } else { "warning" },
            &format!("任务 {} 执行{status}", task.task_id),
            &format!("{}；{first_bad}", recap.summary_line()));
    }
    json!({
        "run_id": uuid::Uuid::new_v4().to_string(),
        "task_id": task.task_id, "version": task.version,
        "content_hash": task.content_hash, "slot_ms": slot,
        "started_at_ms": started, "finished_at_ms": now_ms(),
        "status": status, "authorized_via": via,
        "recap": serde_json::to_value(recap).unwrap_or(Value::Null),
        "steps": step_records,
    })
}

/// 定义步骤提取：`steps[]`（{action, config}）或顶层单动作。
fn extract_steps(definition: &Value) -> Vec<(String, Value)> {
    if let Some(steps) = definition.get("steps").and_then(Value::as_array) {
        return steps.iter().filter_map(|s| {
            let action = s.get("action").and_then(Value::as_str)?.to_string();
            let cfg = s.get("config").cloned().unwrap_or_else(|| s.clone());
            Some((action, cfg))
        }).collect();
    }
    if let Some(action) = definition.get("action").and_then(Value::as_str) {
        let cfg = definition.get("config").cloned().unwrap_or_else(|| definition.clone());
        return vec![(action.to_string(), cfg)];
    }
    Vec::new()
}

fn notify_outbox(
    paths: &Paths,
    task: &lm_core::worker_unattended::PublishedVersion,
    level: &str,
    title: &str,
    body: &str,
) {
    let _ = append_jsonl(&paths.outbox_file(), &json!({
        "id": uuid::Uuid::new_v4().to_string(), "created_at_ms": now_ms(),
        "kind": "task_result", "task_id": task.task_id, "version": task.version,
        "level": level, "title": title, "body": body, "delivered": false,
    }));
}
