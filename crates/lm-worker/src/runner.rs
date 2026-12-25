//! 任务运行：读 published + grants 校验授权（未授权跳过记 results），
//! 按定义 schedule 语义到期执行（daily/weekly 墙钟对齐、once 只跑
//! 一次、enabled=false 不跑），执行前先落 claim 记录防崩溃重跑，
//! 结果 recap 写 results.jsonl，失败/未授权/需凭证跳过通知写
//! outbox.jsonl。需凭证（B 档）动作暂不执行，混合任务如实记
//! partial/skipped + reason，不被成功步掩盖。

use lm_core::worker_due::{credential_actions, definition_enabled,
    occurrence_slot_ms};
use lm_core::worker_unattended::{
    authorize_task, definition_interval_secs, slot_start_ms, AuthDecision, Recap, RecapStatus,
};
use serde_json::{json, Value};

use crate::actions::execute_step;
use crate::store::{
    append_jsonl, load_grants, load_published, load_revoked, now_ms, read_jsonl, Paths,
};

pub const DEFAULT_INTERVAL_SECS: u64 = 300;

#[derive(Debug, Default)]
pub struct RunSummary {
    pub ran: usize,
    pub unauthorized: usize,
    pub not_due: usize,
    pub disabled: usize,
    pub recap: Recap,
    pub errors: Vec<String>,
}

/// 跑一轮到期任务。`force` 时忽略到期判定（手动 run --once --force），
/// 但 occurrence 防重仍生效——同一 slot 已 claim/已记录不重复执行，
/// enabled=false 的任务 force 也不跑。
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
        if !definition_enabled(&task.definition) {
            summary.disabled += 1;
            continue;
        }
        let mut slot = match occurrence_slot_ms(&task.definition, now) {
            Some(slot) => slot,
            None if force => force_slot(task, now),
            None => {
                summary.not_due += 1;
                continue;
            }
        };
        // 到期 = 本 slot 比已记录的最大 slot 更新。claim 记录同样
        // 占 slot：上次崩溃在执行中途，本 slot 不重跑（结果记
        // unknown 待人工对账，见 GUI 结果展示）。
        let last_slot = results.iter()
            .filter(|r| r.get("task_id").and_then(Value::as_str)
                == Some(task.task_id.as_str()))
            .filter_map(|r| r.get("slot_ms").and_then(Value::as_i64))
            .max();
        if last_slot.map(|l| slot <= l).unwrap_or(false) {
            // 手动 force 可重跑（用当前时刻作新 slot，claim 仍防
            // 崩溃重跑）；once 例外，执行过永不重跑。
            let kind = task.definition.get("kind")
                .and_then(Value::as_str).unwrap_or("");
            if force && kind != "once" {
                slot = now;
            } else {
                summary.not_due += 1;
                continue;
            }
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
                    "task_id": task.task_id, "name": task_name(task),
                    "version": task.version,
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
                // 执行前落 claim：写不进去就不执行（fail-closed），
                // 崩溃后同 slot 靠 claim 防重跑。
                let run_id = uuid::Uuid::new_v4().to_string();
                let claim = json!({
                    "run_id": run_id, "task_id": task.task_id,
                    "name": task_name(task), "version": task.version,
                    "content_hash": task.content_hash, "slot_ms": slot,
                    "started_at_ms": now_ms(), "status": "claimed",
                    "authorized_via":
                        if decision == AuthDecision::Granted { "grant" }
                        else { "secretless" },
                });
                if let Err(e) = append_jsonl(&paths.results_file(), &claim) {
                    summary.errors.push(format!(
                        "任务 {} claim 落盘失败，未执行：{e}", task.task_id));
                    continue;
                }
                results.push(claim);
                summary.ran += 1;
                execute_task(paths, task, slot, &run_id,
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

fn task_name(task: &lm_core::worker_unattended::PublishedVersion) -> String {
    task.definition.get("name").and_then(Value::as_str)
        .unwrap_or(&task.task_id).to_string()
}

/// force 且当前无 occurrence（如 once 未到点）时的 slot：
/// once 用 run_at 本身（提前跑也只占这一次），其余按 interval 网格。
fn force_slot(task: &lm_core::worker_unattended::PublishedVersion,
    now: i64) -> i64 {
    let run_at = task.definition.pointer("/schedule/run_at")
        .and_then(Value::as_i64).unwrap_or(0);
    if run_at > 0 {
        return run_at * 1000;
    }
    let interval = definition_interval_secs(&task.definition)
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    slot_start_ms(now, interval)
}

fn execute_task(
    paths: &Paths,
    task: &lm_core::worker_unattended::PublishedVersion,
    slot: i64,
    run_id: &str,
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
    let cred_actions = credential_actions(&task.definition);
    // 顶层状态不掩盖跳过：有成功步也有跳过步记 partial，
    // 全跳过记 skipped，reason 列明跳过原因（需凭证暂不执行等）。
    let status = if recap.failed > 0 {
        "failed"
    } else if recap.unknown > 0 {
        "unknown"
    } else if recap.skipped > 0 && (recap.ok > 0 || recap.changed > 0) {
        "partial"
    } else if recap.changed > 0 {
        "changed"
    } else if recap.ok == 0 {
        "skipped"
    } else {
        "ok"
    };
    let skipped_reasons: Vec<String> = step_records.iter()
        .filter(|s| s.get("status").and_then(Value::as_str) == Some("skipped"))
        .filter_map(|s| s.get("message").and_then(Value::as_str))
        .map(str::to_string).collect();
    let reason = if skipped_reasons.is_empty() {
        Value::Null
    } else {
        json!(skipped_reasons.join("；"))
    };
    if matches!(status, "failed" | "unknown" | "partial" | "skipped") {
        let first_bad = step_records.iter()
            .find(|s| matches!(s.get("status").and_then(Value::as_str),
                Some("failed" | "unknown" | "skipped")))
            .and_then(|s| s.get("message")).and_then(Value::as_str).unwrap_or("");
        notify_outbox(paths, task,
            if status == "failed" { "error" } else { "warning" },
            &format!("任务 {} 执行{status}", task.task_id),
            &format!("{}；{first_bad}", recap.summary_line()));
    }
    json!({
        "run_id": run_id,
        "task_id": task.task_id, "name": task_name(task),
        "version": task.version,
        "content_hash": task.content_hash, "slot_ms": slot,
        "started_at_ms": started, "finished_at_ms": now_ms(),
        "status": status, "authorized_via": via,
        "reason": reason,
        "credential_actions": cred_actions,
        "recap": serde_json::to_value(recap).unwrap_or(Value::Null),
        "steps": step_records,
    })
}

/// 定义步骤提取：`steps[]`（{action, config}）非空时用它；
/// steps 缺失、为空数组或全无 action 时回退顶层单动作
/// （单动作任务发布形状 steps:[] + action/config）。
fn extract_steps(definition: &Value) -> Vec<(String, Value)> {
    if let Some(steps) = definition.get("steps").and_then(Value::as_array) {
        let parsed: Vec<(String, Value)> = steps.iter().filter_map(|s| {
            let action = s.get("action").and_then(Value::as_str)?.to_string();
            let cfg = s.get("config").cloned().unwrap_or_else(|| s.clone());
            Some((action, cfg))
        }).collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    if let Some(action) = definition.get("action").and_then(Value::as_str)
        .filter(|a| !a.is_empty())
    {
        let cfg = definition.get("config").cloned()
            .unwrap_or_else(|| definition.clone());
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

#[cfg(test)]
mod tests {
    use super::*;
    use lm_core::worker_unattended::publish_version;
    use serde_json::json;

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "lm-worker-test-{tag}-{}", uuid::Uuid::new_v4()));
        let paths = Paths::new(dir);
        paths.ensure_dirs().unwrap();
        paths
    }
    fn publish(paths: &Paths, task_id: &str, definition: Value) {
        let record = publish_version(task_id, definition, None, now_ms());
        std::fs::write(
            paths.published_dir().join(format!("{task_id}.json")),
            serde_json::to_string(&record).unwrap()).unwrap();
    }
    fn results(paths: &Paths) -> Vec<Value> {
        read_jsonl(&paths.results_file())
    }
    fn final_records(paths: &Paths) -> Vec<Value> {
        results(paths).into_iter()
            .filter(|r| r.get("status").and_then(Value::as_str)
                != Some("claimed"))
            .collect()
    }

    #[test]
    fn extract_steps_empty_array_falls_back_to_top_action() {
        let def = json!({"steps": [], "action": "notify",
            "config": {"title": "hi"}});
        assert_eq!(extract_steps(&def),
            vec![("notify".to_string(), json!({"title": "hi"}))]);
        let def2 = json!({"steps": [{"action": "dns", "config": {}}],
            "action": "notify"});
        assert_eq!(extract_steps(&def2).len(), 1);
        assert_eq!(extract_steps(&def2)[0].0, "dns");
        assert!(extract_steps(&json!({"steps": []})).is_empty());
    }

    #[test]
    fn disabled_task_never_runs() {
        let paths = temp_paths("disabled");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": false, "interval_secs": 60,
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        let s = run_due(&paths, true);
        assert_eq!((s.ran, s.disabled), (0, 1));
        assert!(results(&paths).is_empty());
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn once_runs_once_then_never_again() {
        let paths = temp_paths("once");
        let run_at = now_ms() / 1000 - 60;
        publish(&paths, "t1", json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        let s1 = run_due(&paths, false);
        assert_eq!(s1.ran, 1);
        // claim + final 两条，同一 run_id
        let rows = results(&paths);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["status"], "claimed");
        assert_eq!(rows[0]["run_id"], rows[1]["run_id"]);
        assert_eq!(rows[1]["slot_ms"], run_at * 1000);
        let s2 = run_due(&paths, false);
        assert_eq!((s2.ran, s2.not_due), (0, 1));
        let s3 = run_due(&paths, true);
        assert_eq!(s3.ran, 0, "force 也不重跑已执行的 once");
        assert_eq!(final_records(&paths).len(), 1);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn claim_without_final_blocks_rerun() {
        // 模拟崩溃：只有 claim 没有 final，同 slot 不重跑
        let paths = temp_paths("claim");
        let run_at = now_ms() / 1000 - 60;
        publish(&paths, "t1", json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        append_jsonl(&paths.results_file(), &json!({
            "run_id": "r1", "task_id": "t1", "slot_ms": run_at * 1000,
            "status": "claimed", "started_at_ms": now_ms(),
        })).unwrap();
        let s = run_due(&paths, false);
        assert_eq!((s.ran, s.not_due), (0, 1));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn mixed_credential_task_is_partial_not_ok() {
        let paths = temp_paths("mixed");
        // url 步用本机不可达端口会 failed，改用 notify（outbox）成功步
        // + sql 需凭证步；任务含 sql 需授权包才跑，这里直接给 grant。
        let def = json!({"kind": "interval", "enabled": true,
            "interval_secs": 60, "name": "混合任务",
            "steps": [
                {"action": "notify", "config": {"title": "hi"}},
                {"action": "sql", "config": {"sql": "select 1"}}]});
        publish(&paths, "t1", def.clone());
        let published = publish_version("t1", def, None, now_ms());
        let grant = json!({"task_id": "t1", "version": 1,
            "content_hash": published.content_hash,
            "asset_ids": [], "actions": ["notify", "sql"],
            "expires_at_ms": 0, "dangerous_confirmed": true,
            "revoked": false, "payload_encrypted_b64": null});
        std::fs::write(paths.grants_dir().join("t1.json"),
            grant.to_string()).unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 1);
        let finals = final_records(&paths);
        assert_eq!(finals.len(), 1);
        assert_eq!(finals[0]["status"], "partial");
        assert!(finals[0]["reason"].as_str().unwrap()
            .contains("需凭证"), "{}", finals[0]["reason"]);
        assert_eq!(finals[0]["credential_actions"], json!(["sql"]));
        assert_eq!(finals[0]["steps"][1]["status"], "skipped");
        // outbox 有 partial 通知
        let outbox = read_jsonl(&paths.outbox_file());
        assert!(outbox.iter().any(|o| o["title"].as_str()
            .map(|t| t.contains("partial")).unwrap_or(false)));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn single_action_empty_steps_executes() {
        let paths = temp_paths("single");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 60, "steps": [],
            "action": "notify", "config": {"title": "单动作"}}));
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 1);
        let finals = final_records(&paths);
        assert_eq!(finals[0]["steps"][0]["action"], "notify");
        assert_ne!(finals[0]["status"], "skipped");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
