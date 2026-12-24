//! AUTO-02/R11 启动门禁共享件：活跃计数（DB COUNT 无上限）、
//! 排队项原子领取（SQLite 事务 + 租约 + ack）、启动领取租约心跳、
//! guard_state KV 读写。从 schedule_exec 拆出（单文件 ≤1000 行）。
//!
//! 旧实现内存队列 + KV 双写、take 先清持久化再启动（崩溃丢任务）、
//! active_count 取最近 500 条过滤（漏算）、kv/save 失败被吞。
//! 现在队列与领取都在 lm-core 的事务里（schedule_queue 模块），
//! 这里只做 AppState 适配；持久化失败一律把 Err 抛给调用方，
//! 调用方必须拒绝启动/如实审计，不许假装已排队/已占位。
use crate::*;
use lm_core::schedule_logic as sl;
use serde_json::{json, Value};
use std::sync::{Mutex as StdMutex, OnceLock};

/// 排队领取租约秒：领取后启动流程（查任务/门禁/落占位）远小于
/// 此值；进程强杀后最迟这么久排队项被重领，不丢也不重复。
pub(crate) const QUEUE_LEASE_SECS: i64 = 120;
/// 运行租约秒 + 心跳间隔：心跳每 30s 续到 120s，进程死后最迟
/// 120s 防重入自动解开（死运行落 unknown/cancelled 供对账）。
pub(crate) const RUN_LEASE_SECS: i64 = 120;
pub(crate) const RUN_HEARTBEAT_SECS: u64 = 30;
/// 本进程租约持有者标识（多实例各一份，防误删别人租约）。
pub(crate) fn process_owner() -> &'static str {
    static OWNER: OnceLock<String> = OnceLock::new();
    OWNER.get_or_init(|| format!("proc-{}-{}", std::process::id(),
        uuid::Uuid::new_v4()))
}

// ---------- guard_state KV（加密存）共享 ----------
pub(crate) fn kv_read(state: &AppState, key: &str) -> Value {
    with_store_state(state, |st| st.guard_state_get(key).map_err(friendly))
        .ok().flatten().map(|g| g.value).unwrap_or_else(|| json!({})) }
pub(crate) fn kv_write(state: &AppState, key: &str, value: Value) {
    let _ = with_store_state(state, |st| { st.guard_state_set(key, value, None).map_err(friendly).map(|_| ()) }); }

/// AUTO-02/R11：防重入活跃数 = queued+running+paused 的 DB COUNT，
/// 无条数上限（旧实现每状态取最近 500 条过滤会漏掉旧活跃记录）。
/// 读失败返回 Err，调用方不得把「查不到」当「没在跑」放行。
pub(crate) fn active_count(state: &AppState, schedule_id: &str)
    -> Result<usize, String> {
    with_store_state(state, |st| st.task_active_count(schedule_id).map_err(friendly)) }

/// 入队（同任务已有排队项则合并）。Ok(true)=新入队，
/// Ok(false)=已有排队项合并，Err=持久化失败（不得假装已排队）。
pub(crate) fn queue_pending_run(state: &AppState, id: &str, trigger: &str,
    extra: Value) -> Result<bool, String> {
    with_store_state(state, |st| {
        st.schedule_queue_migrate_legacy().map_err(friendly)?;
        st.schedule_queue_enqueue(id, trigger, &extra).map_err(friendly)
    })
}
/// 原子领取全部待跑排队项（至多 64 项/轮）。领取只是打租约，
/// 行还在库里：启动成功或明确丢弃后必须 ack；中途崩溃租约过期
/// 自动重领。旧 KV 队列先一次性迁移（失败只记日志不挡新队列）。
pub(crate) fn claim_pending_queue(state: &AppState)
    -> Result<Vec<lm_core::QueuedScheduleRun>, String> {
    with_store_state(state, |st| {
        if let Err(e) = st.schedule_queue_migrate_legacy() {
            eprintln!("[LmDesk] 旧排队项迁移失败（新队列不受影响）: {e}");
        }
        st.schedule_queue_claim(64, QUEUE_LEASE_SECS, now_secs()).map_err(friendly)
    })
}
pub(crate) fn ack_pending_run(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    let _ = with_store_state(state, |st| {
        st.schedule_queue_ack(&item.schedule_id, &item.claim_token).map_err(friendly)
    });
}
/// 领取后发现还不能跑：释放回队列等下一轮，不等租约过期。
pub(crate) fn release_pending_run(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    let _ = with_store_state(state, |st| {
        st.schedule_queue_release(&item.schedule_id, &item.claim_token).map_err(friendly)
    });
}
/// 禁用/删除任务时清掉其排队项，返回清掉的项数（AUTO-02）。
pub(crate) fn purge_pending_queue(state: &AppState, id: &str) -> usize {
    with_store_state(state, |st| {
        let _ = st.schedule_queue_migrate_legacy();
        st.schedule_queue_purge(id).map_err(friendly)
    }).unwrap_or(0)
}
/// 原子启动领取：事务内 COUNT 活跃 + 落 queued 占位 + 租约。
/// Err = 持久化失败，调用方必须拒绝启动（无占位裸跑会破防重入）。
pub(crate) fn try_claim_run(state: &AppState, task: &lm_core::TaskRecord,
    allow_parallel: bool) -> Result<lm_core::ScheduleClaim, String> {
    with_store_state(state, |st| st.schedule_try_claim_run(
        task, allow_parallel, process_owner(), RUN_LEASE_SECS, now_secs())
        .map_err(friendly))
}
/// 心跳续租（执行期间周期调用；审批恢复/重试补登记也走它）。
pub(crate) fn heartbeat_run(state: &AppState, run_id: &str, schedule_id: &str) {
    let _ = with_store_state(state, |st| st.schedule_run_heartbeat(
        run_id, schedule_id, process_owner(), RUN_LEASE_SECS, now_secs())
        .map_err(friendly));
}
pub(crate) fn release_run_lease(state: &AppState, run_id: &str) {
    let _ = with_store_state(state, |st| st.schedule_run_release_lease(
        run_id, process_owner()).map_err(friendly));
}
/// 启动决策进程内串行锁：与 DB 事务领取双保险（同进程内减少
/// 无谓的领取竞争与重复审计；跨进程靠 DB 事务）。
pub(crate) fn start_gate() -> &'static StdMutex<()> {
    static G: OnceLock<StdMutex<()>> = OnceLock::new();
    G.get_or_init(|| StdMutex::new(())) }

// ---------- 启动门禁：维护/安静/配额/防重入/排队/jitter ----------
fn today_count(state: &AppState, schedule: &lm_core::Schedule) -> usize {
    let off = i64::from(schedule.tz_offset_minutes) * 60;
    let day_start = (now_secs() + off).div_euclid(86400) * 86400 - off;
    with_store_state(state, |st| st.task_count_since(&schedule.id, day_start)
        .map_err(friendly)).unwrap_or(0) }
pub(crate) fn make_task(schedule: &lm_core::Schedule, trigger: &str) -> lm_core::TaskRecord {
    let mut task = lm_core::TaskRecord::new("pipeline", &schedule.name); task.source = "schedule".into();
    task.schedule_id = schedule.id.clone();
    // 落库 payload 剥离密钥（执行用内存里的原 spec）
    let (clean, _) = sl::strip_secrets(&schedule.payload); task.payload = clean;
    if let Some(obj) = task.payload.as_object_mut() { obj.insert("run_detail".into(), json!({
            "trigger": trigger, "steps": [], "variables": {}, "waiting_approval": null })); }
    // S07：递归副作用分类（url method/loop 内层/subtask/report/notify）
    task.supports_retry = true; task.is_write = spec_of(schedule).get("steps").and_then(|v| v.as_array())
        .map(|ss| ss.iter().any(step_is_write)) .unwrap_or(true); task }
/// R10 persist 防覆盖真 CAS：guarded upsert 在 BEGIN IMMEDIATE
/// 内读状态/owner 再写，跨进程原子；被挡下返回 Err，调用方
/// 不得继续派发（persist_run 据此判取消）。
pub(crate) fn save_task(state: &AppState, task: &lm_core::TaskRecord) -> Result<(), String> {
    match with_store_state(state, |st| st.task_upsert_guarded(
        task.clone(), Some(process_owner())).map_err(friendly))? {
        Some(_) => Ok(()),
        None => Err("任务状态已被其他进程更新（取消/未知/终态或 owner 不符），拒绝覆盖".into()),
    } }
/// S04 一次性 occurrence 消费标记键（写在 schedule.payload 顶层，
/// 不进 spec）：advance 消费时记下消费它的 run_id，recheck 据此
/// 区分「已被本 run 正常消费」与「用户停用」。
pub(crate) const CONSUMED_RUN_KEY: &str = "_occurrence_consumed_run";
/// S04 recheck 判定：enabled 直接放行；disabled 但消费标记 ==
/// 本 run_id 放行（一次性任务已被本 run 消费）；其余拒绝。
pub(crate) fn recheck_decision(fresh: Option<&lm_core::Schedule>, run_id: &str)
    -> Result<(), String> {
    match fresh {
        None => Err("任务已在等待期间被删除，取消本次运行".into()),
        Some(f) if f.enabled => Ok(()),
        Some(f) if f.payload.get(CONSUMED_RUN_KEY)
            .and_then(|v| v.as_str()) == Some(run_id) => Ok(()),
        Some(_) => Err("任务已在等待期间被禁用，取消本次运行".into()),
    }
}
fn advance_schedule(state: &AppState, schedule: &lm_core::Schedule, ran: bool,
    run_id: &str) {
    // AUTO-02：以库中最新版本为基底推进，绝不用触发时的旧快照覆盖
    // 期间的禁用/删除/编辑（旧快照 upsert 会把已禁用任务复活）。
    // 引用形态即可（upsert 保留 SecretRef），不取回密钥。
    let fresh = with_store_state(state, |st| st.schedule_get_masked(&schedule.id)
        .map_err(friendly)).ok().flatten();
    let Some(mut updated) = fresh else { return; };
    if ran { updated.last_run_at = now_secs(); }
    if updated.kind == "once" && ran {
        // S04：仅当推进前仍 enabled 才算本 run 正常消费并打标记；
        // 推进前已 disabled = 用户已停用，不打标记，recheck 将拦截。
        if updated.enabled {
            if let Some(obj) = updated.payload.as_object_mut() {
                obj.insert(CONSUMED_RUN_KEY.into(), json!(run_id));
            }
        }
        updated.enabled = false;
    }
    updated.next_run_at = updated.next_run(now_secs()).unwrap_or(0);
    let _ = with_store_state(state, |st| st.schedule_upsert(updated).map_err(friendly)); }
/// 启动一次流水线运行（含门禁）。manual=true 时绕过安静/维护/配额
/// 与禁用检查（用户显式点运行）；防重入对 manual 同样生效。
/// R11：先以库中最新快照为准（排队期间禁用/删除/编辑立即生效，
/// 不用传入的旧快照）；占位走 DB 事务原子领取，持久化失败拒绝
/// 启动；overlap=queue 入队失败如实报错不假装已排队。
pub(crate) fn start_pipeline_run<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, extra: Value, manual: bool)
    -> lm_core::TaskRecord {
    start_pipeline_run_inner(app, state, schedule, trigger, extra, manual,
        None, None)
}
/// spec_override：只重试失败目标时传入裁剪后的 spec（步骤/目标子集），
/// 此时不以库中全量 spec 覆盖（任务本体仍须存在），运行记录仍挂原任务。
pub(crate) fn start_pipeline_run_with_spec<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, extra: Value,
    spec_override: Value) -> lm_core::TaskRecord {
    start_pipeline_run_inner(app, state, schedule, trigger, extra, true,
        Some(spec_override), None)
}
/// R10 定时 slot 启动：occurrence 唯一键与 run stub/queue 行
/// 同事务登记，崩溃不漏跑不重跑。
pub(crate) fn start_pipeline_run_occurrence<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, extra: Value,
    scheduled_at: i64) -> lm_core::TaskRecord {
    start_pipeline_run_inner(app, state, schedule, trigger, extra, false,
        None, Some((scheduled_at, None)))
}
/// R10 崩溃恢复重派：未派发 stub 同 id 重新 claim 后派发。
pub(crate) fn start_pipeline_run_recovery<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, extra: Value,
    scheduled_at: i64, stub: lm_core::TaskRecord) -> lm_core::TaskRecord {
    start_pipeline_run_inner(app, state, schedule, trigger, extra, false,
        None, Some((scheduled_at, Some(stub))))
}
fn start_pipeline_run_inner<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, extra: Value, manual: bool,
    spec_override: Option<Value>,
    occurrence: Option<(i64, Option<lm_core::TaskRecord>)>)
    -> lm_core::TaskRecord {
    let _gate = start_gate().lock().unwrap_or_else(|e| e.into_inner());
    // 最新快照（已解析密钥）：查得到就用库里的；查不到且非
    // manual = 已删除，取消；密钥引用缺失明确取消不拿空值跑；
    // manual 且任务不在库才退回传入快照。
    let fresh = with_store_state(&state, |st| st.schedule_get_resolved(
        &schedule.id).map_err(friendly));
    let (mut schedule_owned, mut skip_reason): (lm_core::Schedule, Option<String>) =
        match fresh {
            Ok(Some(f)) => (f, None),
            Ok(None) if manual => (schedule.clone(), None),
            Ok(None) => (schedule.clone(),
                Some("任务已被删除，取消本次运行".into())),
            Err(e) => (schedule.clone(),
                Some(format!("读取任务状态/密钥失败，取消本次运行：{e}"))),
        };
    // 裁剪 spec 写回本次运行的 schedule 快照（不落库），执行线程同源
    if let Some(over) = &spec_override {
        if !schedule_owned.payload.is_object() {
            schedule_owned.payload = json!({ "action": "pipeline" });
        }
        schedule_owned.payload["spec"] = over.clone();
    }
    let schedule = &schedule_owned;
    let spec = spec_of(schedule);
    let policies = spec.get("policies").cloned().unwrap_or_else(|| json!({}));
    if skip_reason.is_none() && !manual && !schedule.enabled {
        skip_reason = Some("任务已禁用，取消本次运行".into());
    }
    if skip_reason.is_none() && !manual {
        let mins = local_minutes(schedule);
        if sl::in_maintenance(policies.get("maintenance").unwrap_or(&Value::Null), now_secs(), mins) {
            skip_reason = Some("维护窗口内，跳过本次".into()); } else {
            let quiet_from = s(&policies, "quiet_from");
            let quiet_to = s(&policies, "quiet_to");
            let exempt = b(&spec, "important")
                || spec.pointer("/schedule/quiet_exempt") .and_then(|v| v.as_bool()).unwrap_or(false);
            if !quiet_from.is_empty() && !exempt
                && sl::in_hm_window(mins, &quiet_from, &quiet_to) { skip_reason = Some("安静时段且非要紧任务，跳过本次".into()); } }
        let quota = u(&policies, "quota_daily", 0);
        if skip_reason.is_none() && quota > 0
            && today_count(&state, schedule) >= quota as usize { skip_reason = Some(format!("已达每日配额 {quota} 次，跳过")); } }
    let overlap = { let o = s(&policies, "overlap");
        if o.is_empty() { "skip".into() } else { o } };
    let mut task = occurrence.as_ref()
        .and_then(|(_, stub)| stub.clone())
        .unwrap_or_else(|| make_task(schedule, trigger));
    // 恢复重派 stub 保持原 id/payload，状态回 queued
    if occurrence.as_ref().map(|(_, s)| s.is_some()).unwrap_or(false) {
        task.status = lm_core::TaskStatus::Queued;
        task.error = String::new();
        task.finished_at = 0;
    }
    let mut queue_decision = false;
    if skip_reason.is_none() && overlap != "parallel" {
        // 快路径查重（决定 skip/queue 文案）；权威判定在下面事务领取，
        // 跨进程竞态下领取失败再按 overlap 策略落位。恢复重派的
        // stub 本身是 queued，active_count 会算到自己，跳过快路径
        // 由 occurrence_register 事务内判定（排除自身）。
        let is_recovery = occurrence.as_ref()
            .map(|(_, s)| s.is_some()).unwrap_or(false);
        if !is_recovery {
            match active_count(&state, &schedule.id) {
                Ok(0) => {}
                Ok(_) if overlap == "queue" => {
                    queue_decision = true;
                    skip_reason = Some("上次未结束，已排队等待".into());
                    if occurrence.is_none() {
                        // 无 occurrence 的排队走旧队列入队
                        if let Err(e) = queue_pending_run(
                            &state, &schedule.id, trigger, extra.clone()) {
                            queue_decision = false;
                            skip_reason = Some(format!(
                                "上次未结束且排队持久化失败，未排队：{e}"));
                        }
                    }
                }
                Ok(_) => skip_reason = Some("上次未结束，按防重入策略跳过".into()),
                Err(e) => skip_reason = Some(format!(
                    "防重入状态读取失败，取消本次运行：{e}")),
            }
        }
    }
    if let Some((scheduled_at, _)) = &occurrence {
        // R10：slot + stub/queue 原子登记。Run 领取撞活跃时
        // 按 overlap 改登记 queued/cancelled（slot 尚未登记，
        // 第二次登记仍原子）；AlreadyExists 不重复派发。
        let scheduled_at = *scheduled_at;
        let register = |status: &str, task: &lm_core::TaskRecord,
            queue: Option<(&str, &Value)>|
            -> Result<lm_core::OccurrenceRegister, String> {
            with_store_state(&state, |st| st.occurrence_register(
                &schedule.id, scheduled_at, status, Some(task), queue,
                process_owner(), RUN_LEASE_SECS, overlap == "parallel",
                now_secs()).map_err(friendly))
        };
        if skip_reason.is_none() {
            task.status = lm_core::TaskStatus::Queued;
            match register("claimed", &task, None) {
                Ok(lm_core::OccurrenceRegister::Claimed) => {}
                Ok(lm_core::OccurrenceRegister::AlreadyExists {
                    status, run_id }) => {
                    audit_event(&state, "schedule",
                        "schedule_occurrence_duplicate",
                        lm_core::AuditResult::Cancelled, &schedule.id,
                        &format!("slot {scheduled_at} 已登记（{status}），不重复派发"));
                    if let Ok(Some(existing)) = with_store_state(&state,
                        |st| st.task_get(&run_id).map_err(friendly)) {
                        return existing;
                    }
                    task.status = lm_core::TaskStatus::Cancelled;
                    task.error = format!(
                        "同一计划时刻已登记（{status}），不重复执行");
                    task.started_at = now_secs();
                    task.finished_at = now_secs();
                    return task;
                }
                Ok(lm_core::OccurrenceRegister::ActiveExists(_)) => {
                    if overlap == "queue" {
                        queue_decision = true;
                        skip_reason = Some("上次未结束，已排队等待".into());
                    } else {
                        skip_reason = Some(
                            "上次未结束，按防重入策略跳过".into());
                    }
                }
                Err(e) => skip_reason = Some(format!(
                    "occurrence 登记失败，拒绝启动：{e}")),
            }
        }
        if let Some(reason) = skip_reason.clone() {
            task.status = lm_core::TaskStatus::Cancelled;
            task.started_at = now_secs();
            task.finished_at = now_secs();
            task.error = reason.clone();
            let status = if queue_decision { "queued" } else { "cancelled" };
            let queue = if queue_decision {
                Some((trigger, &extra))
            } else { None };
            match register(status, &task, queue) {
                Ok(lm_core::OccurrenceRegister::Claimed) => {}
                Ok(lm_core::OccurrenceRegister::AlreadyExists {
                    status: old, run_id }) => {
                    audit_event(&state, "schedule",
                        "schedule_occurrence_duplicate",
                        lm_core::AuditResult::Cancelled, &schedule.id,
                        &format!("slot {scheduled_at} 已登记（{old}），不重复派发"));
                    if let Ok(Some(existing)) = with_store_state(&state,
                        |st| st.task_get(&run_id).map_err(friendly)) {
                        return existing;
                    }
                    return task;
                }
                Ok(lm_core::OccurrenceRegister::ActiveExists(_)) => {
                    // cancelled/queued 登记不查活跃，理论不达
                    let _ = save_task(&state, &task);
                }
                Err(e) => {
                    audit_event(&state, "schedule",
                        "schedule_occurrence_failed",
                        lm_core::AuditResult::Failed, &schedule.id,
                        &format!("slot {scheduled_at} 登记失败：{e}"));
                    task.error = format!("{reason}（occurrence 登记失败：{e}）");
                }
            }
            advance_schedule(&state, schedule, false, &task.id);
            audit_event(&state, "schedule", "schedule_skip",
                lm_core::AuditResult::Cancelled, &schedule.id,
                &format!("定时任务「{}」{reason}（触发：{trigger}）", schedule.name));
            return task;
        }
    } else {
        if skip_reason.is_none() {
            task.status = lm_core::TaskStatus::Queued;
            match try_claim_run(&state, &task, overlap == "parallel") {
                Ok(lm_core::ScheduleClaim::Claimed) => {}
                Ok(lm_core::ScheduleClaim::ActiveExists(_)) => {
                    // 另一实例刚领走：按 overlap 策略排队或跳过
                    skip_reason = Some(if overlap == "queue" {
                        match queue_pending_run(&state, &schedule.id, trigger, extra.clone()) {
                            Ok(_) => "上次未结束，已排队等待".into(),
                            Err(e) => format!("上次未结束且排队持久化失败，未排队：{e}"),
                        }
                    } else { "上次未结束，按防重入策略跳过".into() });
                }
                Err(e) => skip_reason = Some(format!(
                    "启动占位持久化失败，拒绝启动：{e}")),
            }
        }
        if let Some(reason) = skip_reason { task.status = lm_core::TaskStatus::Cancelled; task.started_at = now_secs();
            task.finished_at = now_secs(); task.error = reason.clone();
            let _ = save_task(&state, &task);
            advance_schedule(&state, schedule, false, &task.id);
            audit_event(&state, "schedule", "schedule_skip", lm_core::AuditResult::Cancelled, &schedule.id,
                &format!("定时任务「{}」{reason}（触发：{trigger}）", schedule.name));
            return task; }
    }
    advance_schedule(&state, schedule, true, &task.id);
    let jitter = if trigger == "time" || trigger == "miss" {
        let j = spec.pointer("/schedule/jitter_sec").and_then(|v| v.as_u64()) .unwrap_or(0).min(3600);
        sl::jitter_offset(&schedule.id, schedule.next_run_at.max(now_secs()), j) } else { 0 };
    let schedule = schedule.clone();
    let trigger = trigger.to_string();
    let task2 = task.clone();
    let recheck_enabled = !manual;
    tauri::async_runtime::spawn(async move {
        // jitter/排队等待期间也要心跳续租，否则租约过期被误判进程已死
        let (hb_state, hb_run, hb_sched) =
            (state.clone(), task2.id.clone(), schedule.id.clone());
        let heartbeat = tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(
                    RUN_HEARTBEAT_SECS)).await;
                heartbeat_run(&hb_state, &hb_run, &hb_sched);
            }
        });
        if jitter > 0 { tokio::time::sleep(std::time::Duration::from_secs(jitter)).await; }
        execute_pipeline(app, state.clone(), task2.clone(), schedule, trigger,
            extra, None, 0, recheck_enabled).await;
        heartbeat.abort();
        // 等审批暂停时不释放租约语义由 paused 状态兜底；终态释放
        release_run_lease(&state, &task2.id);
    }); task }
