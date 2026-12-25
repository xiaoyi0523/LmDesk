//! 任务运行：读 published + grants 校验授权（未授权跳过记 results），
//! 按定义 schedule 语义到期执行（daily/weekly 墙钟对齐、once 只跑
//! 一次、enabled=false 不跑），执行前先落 claim 记录防崩溃重跑，
//! 结果 recap 写 results.jsonl，失败/未授权/需凭证跳过通知写
//! outbox.jsonl。需凭证（B 档）动作暂不执行，混合任务如实记
//! partial/skipped + reason，不被成功步掩盖。
//!
//! 审计修复：W02 条件语义（success/failure/always 与桌面同口径，
//! 不支持特性发布前拒绝、运行时再拒）；W03 持久化 next_due/
//! last_seen、高频 cron 反向求时隙、有界 missed 补偿（只跑最近
//! 一次并记录错过数）；W04 GUI 已认领 slot 不双跑、claim 快照
//! 供 GUI 按 slot 让位；W05 撤销记录损坏/历史坏行进受限状态；
//! W06 outbox 写失败显式报错、退出码反映部分故障；W07 force
//! 手动运行不消耗未来时隙、未授权阻断时隙须人工 --rerun 补跑；
//! W08 state.json 高水位 + results 增量读，不全量解析历史。

use lm_core::worker_due::{credential_actions, definition_enabled,
    next_occurrence_ms, occurrence_slot_ms};
use lm_core::worker_unattended::{
    authorize_task_with_revoked_state, definition_interval_secs,
    slot_start_ms, step_condition_allows, unsupported_worker_features,
    AuthDecision, Recap, RecapStatus,
};
use serde_json::{json, Value};

use crate::actions::execute_step_ctx;
use crate::store::{
    append_jsonl, append_jsonl_dedup, load_grants, load_gui_claims,
    load_published, load_revoked_state, load_state, now_ms,
    read_results_incremental, save_state, update_claim, Paths, TaskState,
    WorkerState,
};

pub const DEFAULT_INTERVAL_SECS: u64 = 300;

#[derive(Debug, Default)]
pub struct RunSummary {
    pub ran: usize,
    pub unauthorized: usize,
    pub restricted: usize,
    pub blocked: usize,
    pub baselined: usize,
    pub not_due: usize,
    pub disabled: usize,
    pub recap: Recap,
    pub errors: Vec<String>,
}

impl RunSummary {
    /// 退出码约定（W06，机器可读）：0 正常/未到期；1 有任务
    /// 失败；3 部分故障（配置坏、未授权、受限、结果未知、
    /// outbox 写失败等系统错误）；2 用法错误（main 层）。
    pub fn exit_code(&self) -> i32 {
        if self.recap.failed > 0 {
            1
        } else if !self.errors.is_empty() || self.unauthorized > 0
            || self.restricted > 0 || self.recap.unknown > 0
        {
            3
        } else {
            0
        }
    }
    pub fn outcome(&self) -> &'static str {
        match self.exit_code() {
            0 => "ok",
            1 => "failed",
            _ => "partial_fault",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct RunOptions {
    /// 手动立即运行：到期时隙照常消耗；未到期时以当前时刻手动
    /// 运行且不消耗未来时隙（W07）；已执行的 once 不重跑。
    pub force: bool,
    /// 人工补跑指定任务：消耗其当前/被阻断时隙，未授权后重新
    /// 授权、once 已执行后都只能经此入口补跑。
    pub rerun: Option<String>,
}

pub fn run_due(paths: &Paths, force: bool) -> RunSummary {
    run_due_opts(paths, &RunOptions { force, rerun: None })
}

pub fn run_due_opts(paths: &Paths, opts: &RunOptions) -> RunSummary {
    let mut summary = RunSummary::default();
    let (published, mut errs) = load_published(paths);
    let (grants, grant_errs) = load_grants(paths);
    errs.extend(grant_errs);
    summary.errors.append(&mut errs);
    let revoked = load_revoked_state(paths);
    if let Some(reason) = revoked.restricted_reason() {
        summary.errors.push(reason);
    }
    // 持久化状态 + 增量历史（W03/W08）；state 损坏则全量重扫
    // results 重建高水位并报警，不静默丢防重。
    let mut state = match load_state(paths) {
        Ok(s) => s,
        Err(e) => {
            summary.errors.push(format!(
                "{e}，已从 results.jsonl 全量重建高水位"));
            WorkerState { version: 1, ..Default::default() }
        }
    };
    match read_results_incremental(paths, &mut state) {
        Ok(rows) => {
            for row in &rows {
                apply_result_row(&mut state, row);
            }
        }
        Err(e) => {
            // 历史坏行/不可读：认领防重不可信，受限不执行（W05）
            summary.errors.push(e);
            summary.restricted = published.len();
            return summary;
        }
    }
    let gui_claims = load_gui_claims(paths);
    let now = now_ms();

    for task in &published {
        let ts = state.tasks.entry(task.task_id.clone()).or_default();
        let first_seen = ts.last_seen_ms == 0 && ts.last_slot_ms.is_none()
            && ts.blocked_slot_ms.is_none();
        let version_changed = ts.version != task.version
            || ts.content_hash != task.content_hash;
        ts.version = task.version;
        ts.content_hash = task.content_hash.clone();
        ts.published_at_ms = task.published_at_ms;
        ts.last_seen_ms = now;
        if version_changed {
            ts.next_due_ms = None;
        }
        if !definition_enabled(&task.definition) {
            summary.disabled += 1;
            continue;
        }
        let kind = task.definition.get("kind")
            .and_then(Value::as_str).unwrap_or("interval").to_string();
        let rerun_this = opts.rerun.as_deref() == Some(task.task_id.as_str());
        // W03 正常 tick 只看持久化 next_due：未到直接跳过，
        // 不重算历史时隙（force/rerun/改版除外）。
        if !opts.force && !rerun_this && !version_changed {
            if let Some(next_due) = ts.next_due_ms {
                if next_due > now {
                    summary.not_due += 1;
                    continue;
                }
            }
        }
        let due_slot = occurrence_slot_ms(&task.definition, now);
        // 决定本轮 slot 与语义（W07）
        let (slot, trigger, consumes) = if rerun_this {
            (due_slot.unwrap_or_else(|| force_slot(task, now)),
                "manual_rerun", true)
        } else if opts.force {
            match due_slot {
                Some(s) if ts.last_slot_ms.map(|l| s > l).unwrap_or(true)
                    && ts.blocked_slot_ms != Some(s) =>
                {
                    (s, "force_due", true)
                }
                _ if kind == "once"
                    && ts.last_slot_ms.is_some() =>
                {
                    summary.not_due += 1;
                    summary.errors.push(format!(
                        "任务 {} 的 once 时隙已执行，--force 不重跑；\
                         人工补跑请用 run --once --rerun {}",
                        task.task_id, task.task_id));
                    continue;
                }
                _ => (now, "manual_force", false),
            }
        } else {
            let Some(s) = due_slot else {
                summary.not_due += 1;
                ts.next_due_ms = next_occurrence_ms(&task.definition, now);
                continue;
            };
            if ts.last_slot_ms.map(|l| s <= l).unwrap_or(false) {
                summary.not_due += 1;
                ts.next_due_ms = next_occurrence_ms(&task.definition, now);
                continue;
            }
            // W04：GUI 已认领该 slot（或更新 slot），Worker 不双跑
            if gui_claims.get(&task.task_id)
                .map(|g| s <= *g).unwrap_or(false)
            {
                summary.not_due += 1;
                ts.last_slot_ms = Some(s);
                ts.next_due_ms = next_occurrence_ms(&task.definition, now);
                continue;
            }
            // W07：未授权阻断的时隙不自动补执行，等人工 --rerun；
            // 后续新时隙（s 更大）照常运行。
            if ts.blocked_slot_ms == Some(s) {
                summary.blocked += 1;
                summary.not_due += 1;
                continue;
            }
            // W03 发布生效点：daily/weekly/cron 首次见到时，
            // 发布时刻之前的时隙只作基线，不补跑发布前时隙。
            if first_seen
                && matches!(kind.as_str(), "daily" | "weekly" | "cron")
                && s < task.published_at_ms
            {
                summary.baselined += 1;
                summary.not_due += 1;
                ts.last_slot_ms = Some(s);
                ts.next_due_ms = next_occurrence_ms(&task.definition, now);
                continue;
            }
            (s, "schedule", true)
        };
        let prev_last_slot = ts.last_slot_ms;
        // 未授权/受限不消费时隙也不推进 next_due（blocked 判定
        // 负责拦截自动补跑，人工 rerun 绕过）
        let mut slot_consumed = false;
        let grant = grants.iter().find(|g| g.task_id == task.task_id);
        let decision = authorize_task_with_revoked_state(
            grant, task, &revoked, now);
        let unsupported = unsupported_worker_features(&task.definition);
        let record = match &decision {
            AuthDecision::Unauthorized(reason) => {
                let restricted = revoked.restricted_reason().is_some();
                if restricted {
                    summary.restricted += 1;
                } else {
                    summary.unauthorized += 1;
                }
                let mut recap = Recap::default();
                recap.add_unauthorized();
                summary.recap.merge(&recap);
                if consumes {
                    // 阻断该时隙：重新授权后不自动补跑（W07）
                    ts.blocked_slot_ms = Some(slot);
                }
                let rec = json!({
                    "run_id": uuid::Uuid::new_v4().to_string(),
                    "task_id": task.task_id, "name": task_name(task),
                    "version": task.version,
                    "content_hash": task.content_hash, "slot_ms": slot,
                    "trigger": trigger, "consumes_slot": false,
                    "started_at_ms": now, "finished_at_ms": now_ms(),
                    "status": if restricted { "restricted" }
                        else { "unauthorized" },
                    "code": reason.code(),
                    "reason": reason.reason(), "authorized_via": Value::Null,
                    "recap": serde_json::to_value(recap).unwrap_or(Value::Null),
                    "steps": [],
                });
                if let Err(e) = notify_outbox(paths, task, slot,
                    "warning",
                    &format!("任务 {} 未授权未执行", task.task_id),
                    &reason.reason())
                {
                    summary.errors.push(e);
                }
                rec
            }
            AuthDecision::Granted | AuthDecision::Secretless
                if !unsupported.is_empty() =>
            {
                // W02 运行时再拒：含不支持特性的已发布任务不降级乱跑
                let reason = format!(
                    "含 Worker 不支持特性（{}），未执行；请在桌面端执行\
                     或改任务后重新发布", unsupported.join("、"));
                let mut recap = Recap::default();
                recap.add(RecapStatus::Failed);
                summary.recap.merge(&recap);
                summary.errors.push(format!("任务 {}：{reason}",
                    task.task_id));
                if consumes {
                    ts.last_slot_ms = Some(slot);
                    ts.blocked_slot_ms = None;
                    slot_consumed = true;
                }
                json!({
                    "run_id": uuid::Uuid::new_v4().to_string(),
                    "task_id": task.task_id, "name": task_name(task),
                    "version": task.version,
                    "content_hash": task.content_hash, "slot_ms": slot,
                    "trigger": trigger, "consumes_slot": consumes,
                    "started_at_ms": now, "finished_at_ms": now_ms(),
                    "status": "failed", "code": "unsupported_features",
                    "reason": reason, "authorized_via": Value::Null,
                    "unsupported_features": unsupported,
                    "recap": serde_json::to_value(recap).unwrap_or(Value::Null),
                    "steps": [],
                })
            }
            AuthDecision::Granted | AuthDecision::Secretless => {
                // 执行前落 claim：写不进去就不执行（fail-closed），
                // 崩溃后同 slot 靠 claim 防重跑。
                let run_id = uuid::Uuid::new_v4().to_string();
                let via = if decision == AuthDecision::Granted {
                    "grant"
                } else {
                    "secretless"
                };
                let claim = json!({
                    "run_id": run_id, "task_id": task.task_id,
                    "name": task_name(task), "version": task.version,
                    "content_hash": task.content_hash, "slot_ms": slot,
                    "trigger": trigger, "consumes_slot": consumes,
                    "started_at_ms": now_ms(), "status": "claimed",
                    "authorized_via": via,
                });
                if let Err(e) = append_jsonl(&paths.results_file(), &claim) {
                    summary.errors.push(format!(
                        "任务 {} claim 落盘失败，未执行：{e}", task.task_id));
                    continue;
                }
                state.results_offset = results_len(paths);
                ts.last_claimed_slot_ms = Some(slot);
                if consumes {
                    // claim 即占 slot：崩溃不重跑（结果待对账）
                    ts.last_slot_ms = Some(slot);
                    ts.blocked_slot_ms = None;
                    slot_consumed = true;
                }
                update_claim(paths, &task.task_id, slot, &run_id, "claimed");
                summary.ran += 1;
                let missed = missed_slots(task, prev_last_slot, slot);
                let mut rec = execute_task(paths, task, slot, &run_id, via,
                    &mut summary);
                rec["trigger"] = json!(trigger);
                rec["consumes_slot"] = json!(consumes);
                rec["missed_slots"] = json!(missed.0);
                rec["missed_truncated"] = json!(missed.1);
                update_claim(paths, &task.task_id, slot, &run_id,
                    rec.get("status").and_then(Value::as_str)
                        .unwrap_or("unknown"));
                ts.last_status = rec.get("status")
                    .and_then(Value::as_str).unwrap_or("").to_string();
                rec
            }
        };
        if let Err(e) = append_jsonl(&paths.results_file(), &record) {
            summary.errors.push(format!("写 results.jsonl 失败：{e}"));
        } else {
            state.results_offset = results_len(paths);
        }
        if slot_consumed {
            ts.next_due_ms = next_occurrence_ms(
                &task.definition, now.max(slot));
        }
    }
    if let Err(e) = save_state(paths, &state) {
        summary.errors.push(format!("写 worker/state.json 失败：{e}"));
    }
    summary
}

fn results_len(paths: &Paths) -> u64 {
    std::fs::metadata(paths.results_file()).map(|m| m.len()).unwrap_or(0)
}

/// 把一条历史记录并入高水位（增量读与全量重建共用）。
fn apply_result_row(state: &mut WorkerState, row: &Value) {
    let Some(task_id) = row.get("task_id").and_then(Value::as_str) else {
        return;
    };
    let Some(slot) = row.get("slot_ms").and_then(Value::as_i64) else {
        return;
    };
    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
    let consumes = row.get("consumes_slot").and_then(Value::as_bool)
        .unwrap_or(true);
    let ts = state.tasks.entry(task_id.to_string()).or_default();
    match status {
        "claimed" => {
            ts.last_claimed_slot_ms = Some(
                ts.last_claimed_slot_ms.map(|l| l.max(slot)).unwrap_or(slot));
            if consumes {
                ts.last_slot_ms = Some(
                    ts.last_slot_ms.map(|l| l.max(slot)).unwrap_or(slot));
            }
        }
        "unauthorized" | "restricted" => {
            // 未授权不消费时隙，但阻断自动补跑（W07）
            if ts.last_slot_ms.map(|l| slot > l).unwrap_or(true) {
                ts.blocked_slot_ms = Some(slot);
            }
        }
        _ => {
            if consumes {
                ts.last_slot_ms = Some(
                    ts.last_slot_ms.map(|l| l.max(slot)).unwrap_or(slot));
                if ts.blocked_slot_ms.map(|b| b <= slot).unwrap_or(false) {
                    ts.blocked_slot_ms = None;
                }
            }
            ts.last_status = status.to_string();
        }
    }
}

/// 有界 missed 补偿计数：(prev_last, slot) 之间错过的时隙数，
/// 上限 100，超限标 truncated；只跑最近一次，不逐个补跑。
fn missed_slots(task: &lm_core::worker_unattended::PublishedVersion,
    prev_last: Option<i64>, slot: i64) -> (usize, bool)
{
    let Some(prev) = prev_last else { return (0, false) };
    if slot <= prev {
        return (0, false);
    }
    let mut count = 0usize;
    let mut cursor = prev;
    loop {
        match next_occurrence_ms(&task.definition, cursor) {
            Some(t) if t < slot => {
                count += 1;
                if count >= 100 {
                    return (count, true);
                }
                cursor = t;
            }
            _ => return (count, false),
        }
    }
}

fn task_name(task: &lm_core::worker_unattended::PublishedVersion) -> String {
    task.definition.get("name").and_then(Value::as_str)
        .unwrap_or(&task.task_id).to_string()
}

/// force/rerun 且当前无 occurrence（如 once 未到点）时的 slot：
/// once 用 run_at 本身，其余按 interval 网格。仅 rerun 消耗它；
/// force 手动运行走当前时刻不消耗（W07）。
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

struct StepDef {
    action: String,
    cfg: Value,
    condition: String,
    continue_on_failure: bool,
    name: String,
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
    // W02 条件解释器（与桌面同口径）：prev_ok 为前一实际运行步
    // 结果；条件不满足记 skipped 且不改变 prev_ok；失败且后续
    // 无 failure/always 处理步、未声明 continue_on_failure 时
    // 终止，剩余步记 skipped。
    let mut prev_ok: Option<bool> = None;
    let mut any_failed = false;
    let mut non_condition_skipped = 0usize;
    let mut i = 0usize;
    while i < steps.len() {
        let step = &steps[i];
        if !step_condition_allows(&step.condition, prev_ok) {
            recap.add(RecapStatus::Skipped);
            step_records.push(json!({
                "action": step.action, "name": step.name,
                "status": "skipped", "condition": step.condition,
                "message": format!("条件 {} 不满足，未执行",
                    if step.condition.is_empty() { "success" }
                    else { &step.condition }),
                "detail": {},
            }));
            i += 1;
            continue;
        }
        let outcome = execute_step_ctx(paths, &task.task_id,
            &step.action, &step.cfg, run_id);
        recap.add(outcome.status);
        let status = outcome.status;
        step_records.push(json!({
            "action": step.action, "name": step.name,
            "status": status.as_str(), "condition": step.condition,
            "message": outcome.message, "detail": outcome.detail,
        }));
        match status {
            RecapStatus::Ok | RecapStatus::Changed => prev_ok = Some(true),
            RecapStatus::Failed | RecapStatus::Unknown => {
                prev_ok = Some(false);
                any_failed = true;
            }
            RecapStatus::Skipped => {
                prev_ok = Some(false);
                non_condition_skipped += 1;
            }
        }
        i += 1;
        if matches!(status, RecapStatus::Failed | RecapStatus::Unknown)
            && !step.continue_on_failure
        {
            let has_handler = steps[i..].iter().any(|s| matches!(
                s.condition.trim(), "failure" | "always"));
            if !has_handler {
                for rest in &steps[i..] {
                    recap.add(RecapStatus::Skipped);
                    step_records.push(json!({
                        "action": rest.action, "name": rest.name,
                        "status": "skipped",
                        "condition": rest.condition,
                        "message": "前步失败且无 failure/always 处理步，未执行",
                        "detail": {},
                    }));
                }
                break;
            }
        }
    }
    if steps.is_empty() {
        recap.add(RecapStatus::Skipped);
        non_condition_skipped += 1;
        step_records.push(json!({"action": Value::Null, "status": "skipped",
            "message": "定义里没有可执行步骤", "detail": {}}));
    }
    summary.recap.merge(&recap);
    let cred_actions = credential_actions(&task.definition);
    // 顶层状态不掩盖跳过：条件跳过不算 partial（分支正常未走），
    // 需凭证等非条件跳过与成功并存记 partial。
    let status = if any_failed || recap.failed > 0 {
        "failed"
    } else if recap.unknown > 0 {
        "unknown"
    } else if non_condition_skipped > 0
        && (recap.ok > 0 || recap.changed > 0)
    {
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
        .filter(|m| !m.starts_with("条件 "))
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
            .and_then(|s| s.get("message")).and_then(Value::as_str)
            .unwrap_or("");
        if let Err(e) = notify_outbox(paths, task, slot,
            if status == "failed" { "error" } else { "warning" },
            &format!("任务 {} 执行{status}", task.task_id),
            &format!("{}；{first_bad}", recap.summary_line()))
        {
            summary.errors.push(e);
        }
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

/// 定义步骤提取：`steps[]`（{action, config, condition, ...}）
/// 非空时用它；steps 缺失/为空/全无 action 时回退顶层单动作。
fn extract_steps(definition: &Value) -> Vec<StepDef> {
    if let Some(steps) = definition.get("steps").and_then(Value::as_array) {
        let parsed: Vec<StepDef> = steps.iter().filter_map(|s| {
            let action = s.get("action").and_then(Value::as_str)?
                .to_string();
            let cfg = s.get("config").cloned().unwrap_or_else(|| s.clone());
            Some(StepDef {
                action,
                cfg,
                condition: s.get("condition").and_then(Value::as_str)
                    .unwrap_or("").to_string(),
                continue_on_failure: s.get("continue_on_failure")
                    .and_then(Value::as_bool).unwrap_or(false)
                    || s.pointer("/config/continue_on_failure")
                        .and_then(Value::as_bool).unwrap_or(false),
                name: s.get("name").and_then(Value::as_str)
                    .unwrap_or("").to_string(),
            })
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
        return vec![StepDef {
            action: action.to_string(), cfg,
            condition: String::new(), continue_on_failure: false,
            name: String::new(),
        }];
    }
    Vec::new()
}

/// 任务结果通知落 outbox（W06）：同任务同时隙去重，写失败
/// 返回 Err 由调用方计入 summary.errors（退出码反映）。
fn notify_outbox(
    paths: &Paths,
    task: &lm_core::worker_unattended::PublishedVersion,
    slot: i64,
    level: &str,
    title: &str,
    body: &str,
) -> Result<(), String> {
    let dedup_key = lm_core::automation_backup::sha256_hex(format!(
        "task_result|{}|{slot}|{level}|{title}", task.task_id).as_bytes());
    append_jsonl_dedup(&paths.outbox_file(), &json!({
        "id": uuid::Uuid::new_v4().to_string(), "dedup_key": dedup_key,
        "created_at_ms": now_ms(),
        "kind": "task_result", "task_id": task.task_id,
        "version": task.version, "slot_ms": slot,
        "level": level, "title": title, "body": body,
        "delivered": false, "delivery": "queued",
    }), &dedup_key)
    .map(|_| ())
    .map_err(|e| format!("写 outbox 失败（通知未排队）：{e}"))
}

// TaskState 引用保留（state 结构文档锚点）
#[allow(dead_code)]
fn _task_state_anchor(_: &TaskState) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::read_jsonl;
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
        let steps = extract_steps(&def);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].action, "notify");
        assert_eq!(steps[0].cfg, json!({"title": "hi"}));
        let def2 = json!({"steps": [{"action": "dns", "config": {},
            "condition": "failure"}],
            "action": "notify"});
        assert_eq!(extract_steps(&def2).len(), 1);
        assert_eq!(extract_steps(&def2)[0].action, "dns");
        assert_eq!(extract_steps(&def2)[0].condition, "failure");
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

    #[test]
    fn condition_failure_skips_success_branch() {
        // W02 复现：condition=false 后 success 分支不得运行，
        // failure 分支应运行
        let paths = temp_paths("cond");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 60,
            "steps": [
                {"action": "condition", "config": {"expr": "false"}},
                {"action": "notify", "condition": "success",
                 "config": {"title": "不应发送"}},
                {"action": "notify", "condition": "failure",
                 "config": {"title": "失败通知"}}]}));
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 1);
        let finals = final_records(&paths);
        assert_eq!(finals[0]["status"], "failed");
        assert_eq!(finals[0]["steps"][1]["status"], "skipped");
        assert_eq!(finals[0]["steps"][2]["status"], "changed");
        let outbox = crate::store::read_jsonl(&paths.outbox_file());
        assert!(!outbox.iter().any(|o| o["title"] == "不应发送"),
            "success 分支通知不得落 outbox");
        assert!(outbox.iter().any(|o| o["title"] == "失败通知"));
        assert_eq!(s.exit_code(), 1);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn unsupported_features_refused_at_runtime() {
        let paths = temp_paths("unsupported");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 60,
            "steps": [
                {"action": "notify", "parallel_group": "g",
                 "config": {"title": "x"}}]}));
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0);
        let finals = final_records(&paths);
        assert_eq!(finals[0]["status"], "failed");
        assert_eq!(finals[0]["code"], "unsupported_features");
        assert!(crate::store::read_jsonl(&paths.outbox_file())
            .iter().all(|o| o["title"] != "x"));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn revoked_corrupt_restricts_execution() {
        // W05 复现：撤销名单损坏不得当空集合放行
        let paths = temp_paths("revoked-corrupt");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 60,
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        std::fs::write(paths.revoked_file(), "{corrupt").unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0);
        assert_eq!(s.restricted, 1);
        assert_eq!(s.exit_code(), 3);
        assert!(!s.errors.is_empty());
        let finals = final_records(&paths);
        assert_eq!(finals[0]["status"], "restricted");
        // 修复撤销名单后：被阻断时隙不自动补跑，人工 rerun 才跑
        std::fs::write(paths.revoked_file(), "[]").unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0, "受限阻断时隙不自动补执行");
        assert_eq!(s.blocked, 1);
        let s = run_due_opts(&paths, &RunOptions {
            force: false, rerun: Some("t1".into()) });
        assert_eq!(s.ran, 1, "人工补跑入口应执行");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn force_once_early_does_not_consume_slot() {
        // W07：force 提前运行不消耗未来 once 时隙，到点照常跑
        let paths = temp_paths("force-once");
        let run_at = now_ms() / 1000 + 3600;
        publish(&paths, "t1", json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        let s = run_due(&paths, true);
        assert_eq!(s.ran, 1);
        let finals = final_records(&paths);
        assert_eq!(finals[0]["trigger"], "manual_force");
        assert_eq!(finals[0]["consumes_slot"], false);
        assert_ne!(finals[0]["slot_ms"], run_at * 1000);
        // 普通运行仍未到期（未来时隙未被消耗）
        let s = run_due(&paths, false);
        assert_eq!((s.ran, s.not_due), (0, 1));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn unauthorized_once_reauthorized_needs_rerun() {
        // W07：once 被撤销阻断，恢复授权后不自动补跑，rerun 补跑
        let paths = temp_paths("reauth");
        let run_at = now_ms() / 1000 - 60;
        publish(&paths, "t1", json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        std::fs::write(paths.revoked_file(), r#"["t1"]"#).unwrap();
        let s = run_due(&paths, false);
        assert_eq!((s.ran, s.unauthorized), (0, 1));
        assert_eq!(s.exit_code(), 3);
        std::fs::write(paths.revoked_file(), "[]").unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0, "重新授权不自动补执行");
        assert_eq!(s.blocked, 1);
        let s = run_due_opts(&paths, &RunOptions {
            force: false, rerun: Some("t1".into()) });
        assert_eq!(s.ran, 1);
        // 补跑后 force 也不再重跑
        let s = run_due(&paths, true);
        assert_eq!(s.ran, 0);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn bad_results_line_restricts() {
        let paths = temp_paths("bad-history");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 60,
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        std::fs::write(paths.results_file(), "{bad line\n").unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0);
        assert_eq!(s.restricted, 1);
        assert_eq!(s.exit_code(), 3);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn state_persists_next_due_and_high_water() {
        // W03/W08：state.json 落 next_due/高水位，第二轮增量
        let paths = temp_paths("state");
        publish(&paths, "t1", json!({"kind": "interval",
            "enabled": true, "interval_secs": 3600,
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 1);
        let state = crate::store::load_state(&paths).unwrap();
        let ts = &state.tasks["t1"];
        assert!(ts.last_slot_ms.is_some());
        assert!(ts.next_due_ms.map(|n| n > now_ms()).unwrap_or(false),
            "next_due 应在未来：{:?}", ts.next_due_ms);
        assert!(state.results_offset > 0);
        let s = run_due(&paths, false);
        assert_eq!((s.ran, s.not_due), (0, 1));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn bad_published_config_exit_code_partial_fault() {
        // W06：任务文件无法解析 errors 非空，退出码须反映部分故障
        let paths = temp_paths("bad-config");
        std::fs::write(paths.published_dir().join("bad.json"),
            "{not json").unwrap();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0);
        assert!(!s.errors.is_empty());
        assert_eq!(s.exit_code(), 3);
        assert_eq!(s.outcome(), "partial_fault");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn large_history_incremental_no_rerun() {
        // W08：十万行历史只增量读尾部高水位，不全量重解析重跑
        let paths = temp_paths("large-history");
        let run_at = now_ms() / 1000 - 60;
        publish(&paths, "t1", json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {"title": "x"}}]}));
        let mut body = String::new();
        for i in 0..100_000 {
            body.push_str(&format!(
                "{{\"task_id\":\"other\",\"slot_ms\":{i},\"status\":\"ok\"}}\n"));
        }
        body.push_str(&format!(
            "{{\"task_id\":\"t1\",\"slot_ms\":{},\"status\":\"ok\"}}\n",
            run_at * 1000));
        std::fs::write(paths.results_file(), body).unwrap();
        let started = std::time::Instant::now();
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0, "已执行 once 不因大历史重跑");
        assert!(started.elapsed().as_secs() < 10,
            "增量/高水位读取不应超时：{:?}", started.elapsed());
        // 第二轮走 state 偏移增量，几乎不读历史
        let s = run_due(&paths, false);
        assert_eq!(s.ran, 0);
        let state = crate::store::load_state(&paths).unwrap();
        assert_eq!(state.tasks["t1"].last_slot_ms, Some(run_at * 1000));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
