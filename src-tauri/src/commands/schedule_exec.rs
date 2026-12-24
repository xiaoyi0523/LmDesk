//! 定时任务大模块执行引擎：流水线（串/并行组/条件/变量提取/回滚/审批）、
//! 全动作集真执行（复用 ssh/docker/db/sftp/ftp/redis/磁盘/备份等内部能力）、
//! 多目标批量独立结果、并发/防重入/资源锁/限流分批/配额/维护/安静时段、
//! 超时强杀、重试退避、依赖触发、触发器（文件/连接/指标/动态/webhook/心跳）、
//! 通知渠道、审计与脱敏。做不到真验的动作在对应分支注释如实标注，不假成功。
use crate::*; use lm_core::schedule_logic as sl; use serde_json::{json, Map, Value};
use std::collections::HashMap as StdHashMap; use std::sync::atomic::AtomicBool;
use std::sync::{Mutex as StdMutex, OnceLock};

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) .map(|d| d.as_secs() as i64).unwrap_or(0) }
pub(crate) fn s(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string() }
pub(crate) fn u(v: &Value, k: &str, d: u64) -> u64 { v.get(k).and_then(|x| x.as_u64()).unwrap_or(d) }
pub(crate) fn b(v: &Value, k: &str) -> bool { v.get(k).and_then(|x| x.as_bool()).unwrap_or(false) }
pub(crate) fn trunc(text: &str, max: usize) -> String {
    let clean = lm_core::guard::redact_str(text);
    if clean.len() <= max { return clean; }
    let mut end = max;
    while end > 0 && !clean.is_char_boundary(end) { end -= 1; }
    format!("{}…[截断，共 {} 字节]", &clean[..end], clean.len()) }
pub(crate) fn is_pipeline(schedule: &lm_core::Schedule) -> bool { schedule.spec().is_some() }
pub(crate) fn spec_of(schedule: &lm_core::Schedule) -> Value { schedule.spec().cloned().unwrap_or_else(|| json!({})) }
/// 全局变量原始值（含密钥，仅引擎内部用，命令层返回时掩码）。
/// R03：标密变量 KV 只留 SecretRef，此处显式取回；旧形态
/// 明文（加密 KV 内）兼容读，下次保存自动迁入 secret 表。
pub(crate) fn global_vars(state: &AppState) -> Map<String, Value> {
    let raw = kv_read(state, "schedule_global_vars");
    let mut out = Map::new();
    if let Some(obj) = raw.get("variables").and_then(|v| v.as_object()) .or_else(|| raw.as_object()) {
        for (k, v) in obj {
            if let Some(ref_id) = v.get("secret_ref").and_then(|r| r.as_str()) {
                if let Ok(Some(value)) = with_store_state(state, |st| st
                    .secret_get_by_ref(ref_id).map_err(friendly)) {
                    out.insert(k.clone(), value);
                    continue;
                }
            }
            out.insert(k.clone(), v.get("value").cloned().unwrap_or_else(|| v.clone())); } }
    out }
/// 标密变量名集合（spec 变量 + 全局变量），展示/日志脱敏用。
pub(crate) fn secret_var_keys(state: &AppState, spec: &Value)
    -> std::collections::HashSet<String> {
    let mut keys: std::collections::HashSet<String> = spec.get("variables")
        .map(|v| sl::secret_variable_keys(v).into_iter().collect())
        .unwrap_or_default();
    let raw = kv_read(state, "schedule_global_vars");
    if let Some(obj) = raw.get("variables").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if v.get("secret").and_then(|x| x.as_bool()) == Some(true) {
                keys.insert(k.clone());
            }
        }
    }
    keys }
fn find_asset_id(state: &AppState, id: &str) -> Result<Asset, String> {
    if id.trim().is_empty() { return Err("目标未选择连接（asset_id 为空）".into()); }
    with_store_state(state, |st| st.list(None).map_err(friendly))? .into_iter() .find(|a| lm_core::safety::normalize_id(&a.id)
            == lm_core::safety::normalize_id(id)) .ok_or_else(|| format!("目标缺失：连接 {id} 已被删除，任务应暂停调度")) }
pub(crate) fn local_minutes(schedule: &lm_core::Schedule) -> i64 {
    let local = now_secs() + i64::from(schedule.tz_offset_minutes) * 60; local.rem_euclid(86400) / 60 }
fn builtin_vars(schedule: &lm_core::Schedule, run_id: &str, trigger: &str)
    -> Map<String, Value> {
    let now = now_secs();
    let local = now + i64::from(schedule.tz_offset_minutes) * 60;
    let dt = chrono::DateTime::from_timestamp(local, 0) .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap());
    let mut env = Map::new();
    for k in ["HOME", "USER", "PATH", "LANG", "TMPDIR"] {
        if let Ok(v) = std::env::var(k) { env.insert(k.into(), json!(v)); } }
    let mut m = Map::new(); m.insert("now".into(), json!(dt.format("%Y-%m-%d %H:%M:%S").to_string()));
    m.insert("date".into(), json!(dt.format("%Y-%m-%d").to_string())); m.insert("timestamp".into(), json!(now));
    m.insert("task".into(), json!({ "name": schedule.name, "id": schedule.id }));
    m.insert("run".into(), json!({ "id": run_id })); m.insert("trigger".into(), json!({ "reason": trigger }));
    m.insert("env".into(), Value::Object(env)); m }

// ---------- 流水线引擎 ----------
pub(crate) struct Resume {
    pub start_index: usize, pub vars: Map<String, Value>,
    pub results: Vec<Value>, pub prev_ok: bool, pub any_failed: bool, pub approved_step: Option<usize>, }
fn global_semaphore() -> &'static tokio::sync::Semaphore { static SEM: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(8)) }
fn resource_locks() -> &'static StdMutex<StdHashMap<String, String>> {
    static L: OnceLock<StdMutex<StdHashMap<String, String>>> = OnceLock::new();
    L.get_or_init(|| StdMutex::new(StdHashMap::new())) }
pub(crate) struct Ctx<R: tauri::Runtime> { pub(crate) app: tauri::AppHandle<R>, pub(crate) state: AppState, pub(crate) schedule: lm_core::Schedule, pub(crate) spec: Value, pub(crate) run_id: String, pub(crate) depth: u32 }
impl<R: tauri::Runtime> Clone for Ctx<R> {
    fn clone(&self) -> Self { Self { app: self.app.clone(), state: self.state.clone(),
        schedule: self.schedule.clone(), spec: self.spec.clone(),
        run_id: self.run_id.clone(), depth: self.depth } } }
/// S05/S14 运行期上下文登记表（按 run_id）：祖先已持资源锁 +
/// 已批准审批步 id。Ctx 形状被 schedule.rs 构造处共用不便加字段，
/// 故登记在此，运行结束由 execute_pipeline 清理。
fn run_contexts() -> &'static StdMutex<StdHashMap<String, (Vec<String>, Option<String>)>> {
    static M: OnceLock<StdMutex<StdHashMap<String, (Vec<String>, Option<String>)>>> =
        OnceLock::new();
    M.get_or_init(|| StdMutex::new(StdHashMap::new()))
}
fn set_run_held_locks(run_id: &str, locks: Vec<String>) {
    if let Ok(mut m) = run_contexts().lock() {
        m.entry(run_id.to_string()).or_default().0 = locks;
    }
}
fn run_held_locks(run_id: &str) -> Vec<String> {
    run_contexts().lock().ok()
        .and_then(|m| m.get(run_id).map(|v| v.0.clone())).unwrap_or_default()
}
fn set_run_approved_step(run_id: &str, step_id: Option<String>) {
    if let Ok(mut m) = run_contexts().lock() {
        m.entry(run_id.to_string()).or_default().1 = step_id;
    }
}
fn run_approved_step(run_id: &str) -> Option<String> {
    run_contexts().lock().ok()
        .and_then(|m| m.get(run_id).and_then(|v| v.1.clone()))
}
fn clear_run_context(run_id: &str) {
    if let Ok(mut m) = run_contexts().lock() { m.remove(run_id); }
}
impl<R: tauri::Runtime> Ctx<R> {
    /// S06 取消检查回调（查库中状态，读失败保守按已取消）
    fn cancel_check(&self) -> CancelCheck {
        let (state, run_id) = (self.state.clone(), self.run_id.clone());
        Arc::new(move || run_cancelled(&state, &run_id))
    }
    fn cancelled(&self) -> bool { run_cancelled(&self.state, &self.run_id) }
    fn held_locks(&self) -> Vec<String> { run_held_locks(&self.run_id) }
    fn approved_step_id(&self) -> Option<String> { run_approved_step(&self.run_id) }
}
/// S05 spec 快照指纹：审批暂停时绑定，恢复时校验，步骤被编辑
/// 过（hash 不符）拒绝按旧下标继续。只存 hash 不存明文 spec。
pub(crate) fn spec_fingerprint(spec: &Value) -> String {
    use std::hash::{Hash, Hasher};
    let canonical = json!({
        "steps": spec.get("steps").cloned().unwrap_or(Value::Null),
        "edges": spec.get("edges").cloned().unwrap_or(Value::Null),
        "targets": spec.get("targets").cloned().unwrap_or(Value::Null),
        "policies": spec.get("policies").cloned().unwrap_or(Value::Null),
    }).to_string();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    canonical.hash(&mut h);
    format!("{:016x}", h.finish())
}
/// S05 恢复校验：resume 必须带 spec_hash/step_id 且与当前一致、
/// 未过期（7 天）；旧版无快照的等待审批一律拒绝，需重新运行。
pub(crate) fn validate_approval_resume(
    resume_json: &Value, spec: &Value, step_index: usize) -> Result<(), String> {
    let expected = resume_json.get("spec_hash").and_then(|v| v.as_str())
        .ok_or("等待审批记录无 spec 快照（旧版），拒绝恢复，请重新运行任务")?;
    if expected != spec_fingerprint(spec) {
        return Err("任务步骤已在等待审批期间被编辑，批准的不是当前版本，拒绝恢复，请重新运行".into());
    }
    let step_id = resume_json.get("step_id").and_then(|v| v.as_str())
        .ok_or("等待审批记录无 step_id，拒绝恢复，请重新运行任务")?;
    let current_id = spec.pointer(&format!("/steps/{step_index}/id"))
        .and_then(|v| v.as_str()).unwrap_or("");
    if current_id != step_id {
        return Err("审批步已变化，拒绝按旧下标恢复，请重新运行任务".into());
    }
    let issued = resume_json.get("issued_at").and_then(|v| v.as_i64()).unwrap_or(0);
    if issued <= 0 || now_secs() - issued > 7 * 86400 {
        return Err("审批已过期（超过 7 天），拒绝恢复，请重新运行任务".into());
    }
    Ok(())
}
#[path = "schedule_dag.rs"]
mod schedule_dag;
pub(crate) use schedule_dag::{
    dag_ready, is_external_draft, step_needs_approval,
    strip_authorization_fields, validate_dag_spec, DagIr, NodeState,
};

fn step_targets(spec: &Value, step: &Value) -> Vec<Value> {
    if let Some(ts) = step.pointer("/config/targets").and_then(|v| v.as_array()) {
        if !ts.is_empty() { return ts.clone(); } }
    // R01 节点实际目标：target_asset_id 是该节点自己的目标，
    // 不被 spec.targets 首个资产覆盖；target_type=local 显式本机。
    let node_asset = s(step, "target_asset_id");
    if !node_asset.is_empty() {
        let ty = s(step, "target_type");
        return vec![json!({ "type": if ty.is_empty() { "db".into() } else { ty },
            "asset_id": node_asset,
            "label": s(step, "target_label"), "host": "", "port": 0,
            "container": s(step, "target_container") })];
    }
    if s(step, "target_type") == "local" {
        return vec![json!({ "type": "local", "label": "本机" })];
    }
    let action = s(step, "action");
    let single = matches!(action.as_str(), "notify" | "report" | "approval"
        | "condition" | "loop" | "subtask" | "remind" | "js_script" | "python")
        && !b(step.get("config").unwrap_or(&Value::Null), "per_target");
    if single { return vec![json!({ "type": "local", "label": "本机" })]; }
    match spec.get("targets").and_then(|v| v.as_array()) {
        Some(ts) if !ts.is_empty() => ts.clone(), _ => vec![json!({ "type": "local", "label": "本机" })], } }
async fn run_step<R: tauri::Runtime>(ctx: &Ctx<R>, step: &Value, vars: &Map<String, Value>)
    -> (bool, Value, Map<String, Value>) {
    let retries = u(step, "retry_count", 0).min(10) as u32;
    let timeout_secs = u(step, "timeout_secs", 600).clamp(1, 86400);
    let base = step.pointer("/config/retry_backoff_secs")
        .and_then(|v| v.as_u64()).unwrap_or(5);
    let policies = ctx.spec.get("policies").cloned().unwrap_or_else(|| json!({}));
    let targets = step_targets(&ctx.spec, step);
    let fail_all = s(step.get("config").unwrap_or(&Value::Null), "fail_policy") == "all";
    // AUTO-01：超时后结果未知。只读动作或显式声明 idempotent 的写
    // 动作可自动重试；其余写动作超时不自动重试，防重复生效。
    let cfg = step.get("config").unwrap_or(&Value::Null);
    // S07 递归分类：url 写方法/loop 内层写/subtask/report/notify
    // 都算写，未知结果不自动重试（显式 idempotent 除外）
    let retry_unknown = !step_is_write(step)
        || b(cfg, "idempotent") || b(step, "idempotent");
    let t0 = now_secs();
    let (ctx2, step2, vars2) = (ctx.clone(), step.clone(), vars.clone());
    let exec = move |target: Value| {
        let (ctx, step, vars) = (ctx2.clone(), step2.clone(), vars2.clone());
        async move { run_action(ctx, step, target, vars).await }
    };
    let (ok, mut detail, extracted) = run_step_retry_cancellable(
        targets, &policies, retries,
        std::time::Duration::from_secs(timeout_secs), base,
        retry_unknown, fail_all, Some(ctx.cancel_check()), exec).await;
    detail["step_id"] = json!(s(step, "id"));
    detail["name"] = json!(s(step, "name"));
    detail["action"] = json!(s(step, "action"));
    detail["started_at"] = json!(t0);
    detail["finished_at"] = json!(now_secs());
    detail["duration_ms"] = json!((now_secs() - t0) * 1000);
    detail["extracted"] = Value::Object(extracted.iter().map(|(k, v)| {
        (k.clone(), json!(trunc(&v.to_string(), 512)))
    }).collect());
    (ok, detail, extracted)
}
fn persist_run(state: &AppState, task: &mut lm_core::TaskRecord, results: &[Value], vars: &Map<String, Value>, waiting: Value) -> bool {
    // R03 来源追踪脱敏：spec/全局标密变量 + resume 变量名，
    // 普通名密钥也不进运行记录展示值。
    let spec = task.payload.pointer("/spec").cloned()
        .unwrap_or_else(|| json!({}));
    let mut secret_keys = secret_var_keys(state, &spec);
    if let Some(keys) = task.payload.pointer("/run_detail/resume/secret_keys")
        .and_then(|v| v.as_array()) {
        for k in keys.iter().filter_map(|x| x.as_str()) {
            secret_keys.insert(k.to_string());
        }
    }
    if let Some(obj) = task.payload.as_object_mut() {
        let detail = obj.entry("run_detail").or_insert_with(|| json!({})); detail["steps"] = json!(results);
        detail["variables"] = Value::Object(vars.iter() .filter(|(k, _)| !matches!(k.as_str(),
                "now" | "date" | "timestamp" | "env" | "task" | "run" | "trigger"))
            .map(|(k, v)| (k.clone(), if secret_keys.contains(k) {
                json!("***")
            } else {
                json!(trunc(&v.to_string(), 512))
            })) .collect()); detail["waiting_approval"] = waiting; }
    // R10：save_task guarded CAS，取消/未知不被旧状态覆盖
    save_task(state, task).is_ok() && !run_cancelled(state, &task.id) }
/// 库中任务是否已被取消/落未知（等待期间用户取消）：是则不得再
/// 用内存状态覆盖它，更不得继续派发后续步骤。
pub(crate) fn run_cancelled(state: &AppState, run_id: &str) -> bool {
    // S06：读失败/记录不存在一律按已取消保守处理，绝不裸派发
    match with_store_state(state, |st| st.task_get(run_id).map_err(friendly)) {
        Ok(Some(t)) => matches!(t.status,
            lm_core::TaskStatus::Cancelled | lm_core::TaskStatus::Unknown),
        Ok(None) => true,
        Err(_) => true,
    } }
pub(crate) async fn execute_pipeline<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    task: lm_core::TaskRecord, schedule: lm_core::Schedule, trigger: String,
    extra: Value, resume: Option<Resume>, depth: u32, recheck_enabled: bool) {
    // 心跳守卫：执行全程续租（含信号量/资源锁等待），返回即停；
    // 等审批暂停后靠 paused 状态防重入，恢复时重新登记。
    heartbeat_run(&state, &task.id, &schedule.id);
    let (hb_state, hb_run, hb_sched) =
        (state.clone(), task.id.clone(), schedule.id.clone());
    let heartbeat = tauri::async_runtime::spawn(async move {
        loop { tokio::time::sleep(std::time::Duration::from_secs(
            RUN_HEARTBEAT_SECS)).await;
            heartbeat_run(&hb_state, &hb_run, &hb_sched); } });
    execute_pipeline_inner(app, state.clone(), task.clone(), schedule,
        trigger, extra, resume, depth, recheck_enabled, Vec::new()).await;
    clear_run_context(&task.id);
    heartbeat.abort();
    release_run_lease(&state, &task.id);
}
/// S14 子任务入口：带祖先持锁信息，同步等待期间不重复申请
/// 全局 permit（父已持有），同资源锁重入直接借用不自阻塞。
pub(crate) async fn execute_pipeline_child<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: AppState,
    task: lm_core::TaskRecord, schedule: lm_core::Schedule, trigger: String,
    extra: Value, depth: u32, parent_held_locks: Vec<String>) {
    heartbeat_run(&state, &task.id, &schedule.id);
    let (hb_state, hb_run, hb_sched) =
        (state.clone(), task.id.clone(), schedule.id.clone());
    let heartbeat = tauri::async_runtime::spawn(async move {
        loop { tokio::time::sleep(std::time::Duration::from_secs(
            RUN_HEARTBEAT_SECS)).await;
            heartbeat_run(&hb_state, &hb_run, &hb_sched); } });
    execute_pipeline_inner(app, state.clone(), task.clone(), schedule,
        trigger, extra, None, depth, false, parent_held_locks).await;
    clear_run_context(&task.id);
    heartbeat.abort();
    release_run_lease(&state, &task.id);
}
async fn execute_pipeline_inner<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    mut task: lm_core::TaskRecord, mut schedule: lm_core::Schedule, trigger: String,
    extra: Value, resume: Option<Resume>, depth: u32, recheck_enabled: bool,
    parent_held_locks: Vec<String>) {
    let mut spec = spec_of(&schedule);
    // R02 后端权威剥除：未确认的外部草稿在派发前递归清除全部
    // 授权字段（spec 与 payload 两处都剥，危险门禁读哪处都干净），
    // 即使绕过前端直接落库也继承不了隐藏预授权。
    if is_external_draft(&spec) {
        strip_authorization_fields(&mut spec);
        strip_authorization_fields(&mut schedule.payload);
    }
    let policies = spec.get("policies").cloned().unwrap_or_else(|| json!({}));
    // S14：子任务（depth>0）由父同步等待，父已持 permit，
    // 子任务不再申请，避免 8 个父任务等待子任务耗尽全局并发。
    let _permit = if depth == 0 {
        global_semaphore().acquire().await.ok()
    } else { None };
    // 资源锁：lock_key 显式或自动（目标+动作类别），等待超时则失败不假跑
    let lock_key = {
        let k = s(&policies, "lock_key");
        if !k.is_empty() { k } else {
            let first_target = spec.pointer("/targets/0/asset_id") .and_then(|v| v.as_str()).unwrap_or("local");
            format!("auto:{first_target}") } };
    let lock_wait = u(&policies, "lock_wait_secs", 30);
    let lock_deadline = now_secs() + lock_wait as i64;
    // S14 同锁重入：祖先已持同一把锁时借用（owns_lock=false，
    // 结束时不释放祖先的锁），不再等到超时自阻塞。
    let reentrant = parent_held_locks.contains(&lock_key);
    let mut locked = reentrant;
    let mut owns_lock = false;
    while !locked {
        if run_cancelled(&state, &task.id) { break; }
        if let Ok(mut locks) = resource_locks().lock() {
            if !locks.contains_key(&lock_key) { locks.insert(lock_key.clone(), task.id.clone()); locked = true; owns_lock = true; break; } }
        if now_secs() >= lock_deadline { break; }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await; }
    // R11：jitter/信号量/资源锁等待结束后复查取消与启用状态，
    // 等待期间被禁用/删除/取消的运行绝不派发第一步。
    let abort_reason = if run_cancelled(&state, &task.id) {
        Some("运行已在等待期间被取消，未执行".to_string())
    } else if recheck_enabled {
        // S04：一次性任务 advance 后 enabled=false 是正常消费，
        // 凭消费标记（==本 run_id）与用户停用区分，不误判禁用。
        match with_store_state(&state, |st| st.schedule_list().map_err(friendly))
            .map(|list| list.into_iter().find(|x| x.id == schedule.id)) {
            Ok(fresh) => recheck_decision(fresh.as_ref(), &task.id).err(),
            Err(e) => Some(format!("复查任务状态失败，取消本次运行：{e}")),
        }
    } else { None };
    if let Some(reason) = abort_reason {
        if owns_lock { if let Ok(mut locks) = resource_locks().lock() {
            if locks.get(&lock_key) == Some(&task.id) { locks.remove(&lock_key); } } }
        if !run_cancelled(&state, &task.id) {
            task.status = lm_core::TaskStatus::Cancelled;
            task.finished_at = now_secs(); task.error = reason.clone();
            let _ = save_task(&state, &task); }
        let _ = with_store_state(&state, |st| st.occurrence_finish(
            &task.id, "cancelled").map_err(friendly));
        audit_event(&state, "schedule", "schedule_skip",
            lm_core::AuditResult::Cancelled, &schedule.id,
            &format!("定时任务「{}」{reason}", schedule.name));
        let _ = app.emit("schedule-run-finished", json!({ "run_id": task.id,
            "schedule_id": schedule.id, "status": "cancelled", "error": reason }));
        return; }
    task.status = lm_core::TaskStatus::Running;
    if task.started_at == 0 { task.started_at = now_secs(); }
    let _ = save_task(&state, &task);
    let _ = app.emit("schedule-run-started", json!({ "run_id": task.id, "schedule_id": schedule.id, "trigger": trigger }));
    if !locked { task.status = lm_core::TaskStatus::Failed; task.finished_at = now_secs();
        task.error = format!("资源锁 {lock_key} 被占用，等待 {lock_wait} 秒后放弃"); let _ = save_task(&state, &task);
        finish_run(&app, &state, &task, &schedule, &spec).await;
        return; }
    // R10 派发意图落盘（带 owner 条件）：之后崩溃按 unknown
    // 分类不自动重跑；此前崩溃是未派发，可安全重派。
    let _ = with_store_state(&state, |st| st.occurrence_mark_dispatched(
        &task.id, process_owner()).map_err(friendly));
    let mut held_locks = parent_held_locks.clone();
    if locked && !held_locks.contains(&lock_key) { held_locks.push(lock_key.clone()); }
    set_run_held_locks(&task.id, held_locks);
    let ctx = Ctx { app: app.clone(), state: state.clone(), schedule: schedule.clone(), spec: spec.clone(),
        run_id: task.id.clone(), depth };
    let steps = spec.get("steps").and_then(|v| v.as_array()) .cloned().unwrap_or_default();
    let (mut vars, mut results, mut prev_ok, mut any_failed, start_index, approved) = match resume {
            Some(r) => (r.vars, r.results, r.prev_ok, r.any_failed, r.start_index, r.approved_step), None => {
                let mut vars = global_vars(&state);
                if let Some(v) = spec.get("variables") {
                    for (k, val) in sl::parse_variables(v) { vars.insert(k, val); } }
                if let Some(v) = extra.as_object() {
                    for (k, val) in v { vars.insert(k.clone(), val.clone()); } }
                for (k, val) in builtin_vars(&schedule, &task.id, &trigger) { vars.insert(k, val); }
                (vars, Vec::new(), true, false, 0, None) } };
    // S05 恢复校验：审批票据绑定 spec 快照/step_id/有效期，
    // 等待期间步骤被编辑则拒绝按旧下标继续（schedule_approve
    // 只传下标，快照从 task payload 的 resume 里取）。
    if let Some(approved_idx) = approved {
        let resume_json = task.payload.pointer("/run_detail/resume")
            .cloned().unwrap_or_else(|| json!({}));
        if let Err(reason) = validate_approval_resume(&resume_json, &spec, approved_idx) {
            if owns_lock { if let Ok(mut locks) = resource_locks().lock() {
                if locks.get(&lock_key) == Some(&task.id) { locks.remove(&lock_key); } } }
            task.status = lm_core::TaskStatus::Failed;
            task.finished_at = now_secs(); task.error = reason;
            persist_run(&state, &mut task, &results, &vars, Value::Null);
            finish_run(&app, &state, &task, &schedule, &spec).await;
            return;
        }
        set_run_approved_step(&task.id, Some(s(&steps[approved_idx], "id")));
    }
    let mut completed: Vec<usize> = Vec::new();
    let mut waiting = false;
    let mut aborted = false;
    // R01 DAG IR 校验：不通过明确失败、一步不派发（不降级线性）。
    // retry: 触发是内部派生 spec，允许剪除指向已裁剪步骤的边。
    let dag_ir = match validate_dag_spec(&spec, trigger.starts_with("retry:")) {
        Ok(ir) => ir,
        Err(reason) => {
            if owns_lock { if let Ok(mut locks) = resource_locks().lock() {
                if locks.get(&lock_key) == Some(&task.id) { locks.remove(&lock_key); } } }
            task.status = lm_core::TaskStatus::Failed;
            task.finished_at = now_secs(); task.error = reason;
            persist_run(&state, &mut task, &results, &vars, Value::Null);
            finish_run(&app, &state, &task, &schedule, &spec).await;
            return;
        }
    };
    if let Some(ir) = &dag_ir {
        // DAG 调度：就绪节点并发、边谓词决定分支、汇合策略决定
        // 是否跳过；approval 节点/approval=true 作安全屏障，暂停
        // 前不派发本轮任何就绪节点，恢复凭 dag_outcomes 续跑。
        let mut states = vec![NodeState::Pending; steps.len()];
        if approved.is_some() {
            let outcomes = task.payload.pointer("/run_detail/resume/dag_outcomes")
                .and_then(|v| v.as_object()).cloned().unwrap_or_default();
            for (idx, step) in steps.iter().enumerate() {
                states[idx] = match outcomes.get(&s(step, "id"))
                    .and_then(|v| v.as_str()) {
                    Some("success") => NodeState::Success,
                    Some("failure") => NodeState::Failure,
                    Some("skipped") => NodeState::Skipped,
                    _ => NodeState::Pending,
                };
                if states[idx] == NodeState::Success { completed.push(idx); }
            }
        }
        let mut approved_id: Option<String> =
            approved.map(|idx| s(&steps[idx], "id"));
        loop {
            if run_cancelled(&state, &task.id) { aborted = true; break; }
            if states.iter().all(|st| st.terminal()) { break; }
            let (ready, skip) = dag_ready(ir, &states);
            for idx in &skip {
                states[*idx] = NodeState::Skipped;
                results.push(json!({ "step_id": s(&steps[*idx], "id"),
                    "name": s(&steps[*idx], "name"),
                    "action": s(&steps[*idx], "action"), "status": "skipped",
                    "attempts": 0, "targets": [],
                    "started_at": now_secs(), "finished_at": now_secs() }));
            }
            if ready.is_empty() {
                if skip.is_empty() {
                    // 已验环不应发生；保守失败，不假装完成
                    any_failed = true;
                    results.push(json!({ "step_id": "", "name": "DAG 调度",
                        "action": "", "status": "unknown", "attempts": 0,
                        "has_unknown": true,
                        "targets": [{ "target": "?", "status": "failed",
                            "effect_class": "unknown_effect",
                            "error": "DAG 无就绪节点且未终结，调度异常，未继续派发" }],
                        "started_at": now_secs(), "finished_at": now_secs() }));
                    break;
                }
                persist_run(&state, &mut task, &results, &vars, Value::Null);
                continue;
            }
            // 审批屏障：本轮任一就绪节点需审批且未批准，先暂停
            if let Some(&idx) = ready.iter().find(|&&idx|
                step_needs_approval(&steps[idx])
                    && approved_id.as_deref() != Some(s(&steps[idx], "id").as_str())) {
                task.status = lm_core::TaskStatus::Paused;
                task.detail = format!("等待审批：{}", s(&steps[idx], "name"));
                let dag_outcomes: Map<String, Value> = steps.iter()
                    .enumerate().filter(|(i, _)| states[*i].terminal())
                    .map(|(i, step)| (s(step, "id"), json!(states[i].as_str())))
                    .collect();
                let resume_json = json!({ "step_index": idx,
                    "step_id": s(&steps[idx], "id"),
                    "spec_hash": spec_fingerprint(&spec),
                    "issued_at": now_secs(), "prev_ok": !any_failed,
                    "any_failed": any_failed, "results": results,
                    "dag_outcomes": Value::Object(dag_outcomes),
                    "vars": Value::Object(vars.iter()
                        .map(|(k, v)| (k.clone(), v.clone())).collect()) });
                if let Some(obj) = task.payload.as_object_mut() {
                    obj["run_detail"]["resume"] = resume_json; }
                persist_run(&state, &mut task, &results, &vars,
                    json!({ "step_index": idx, "step_id": s(&steps[idx], "id"),
                        "spec_hash": spec_fingerprint(&spec),
                        "name": s(&steps[idx], "name"), "since": now_secs() }));
                let _ = app.emit("schedule-approval", json!({
                    "run_id": task.id, "schedule_id": schedule.id,
                    "name": schedule.name, "step": s(&steps[idx], "name") }));
                audit_event(&state, "schedule", "schedule_wait_approval",
                    lm_core::AuditResult::Unknown, &task.id,
                    &format!("任务「{}」等待审批", schedule.name));
                waiting = true;
                break;
            }
            let mut set = tokio::task::JoinSet::new();
            for &idx in &ready {
                states[idx] = NodeState::Running;
                let step = steps[idx].clone();
                let (ctx2, vars2) = (ctx.clone(), vars.clone());
                set.spawn(Box::pin(async move {
                    (idx, run_step(&ctx2, &step, &vars2).await) }));
            }
            let mut batch: Vec<(usize, bool, Value, Map<String, Value>)> =
                Vec::new();
            let mut join_failed = false;
            while let Some(joined) = set.join_next().await {
                match joined {
                    Ok((idx, (ok, detail, extracted))) => {
                        states[idx] = if ok { NodeState::Success }
                            else { NodeState::Failure };
                        if ok { completed.push(idx); }
                        else { any_failed = true; }
                        batch.push((idx, ok, detail, extracted));
                    }
                    Err(e) => {
                        join_failed = true;
                        any_failed = true;
                        results.push(json!({ "step_id": "", "name": "DAG 节点",
                            "action": "", "status": "unknown", "attempts": 0,
                            "has_unknown": true,
                            "targets": [{ "target": "?", "status": "failed",
                                "effect_class": "unknown_effect",
                                "error": format!("节点执行任务异常，结果未知：{e}") }],
                            "started_at": now_secs(),
                            "finished_at": now_secs() }));
                    }
                }
            }
            if join_failed {
                // 异常任务对应节点未知：仍 Running 的一律记失败终结，
                // 不让调度死等，也不重跑结果未知的节点。
                for st in states.iter_mut() {
                    if *st == NodeState::Running { *st = NodeState::Failure; }
                }
            }
            // 提取变量按节点下标序合并，同名变量结果确定
            batch.sort_by_key(|(idx, _, _, _)| *idx);
            for (idx, _, detail, extracted) in batch {
                let step_name = {
                    let n = s(&steps[idx], "name");
                    if n.is_empty() { s(&steps[idx], "id") } else { n } };
                let mut steps_obj = vars.get("steps")
                    .and_then(|v| v.as_object()).cloned().unwrap_or_default();
                steps_obj.insert(step_name, Value::Object(extracted.clone()));
                vars.insert("steps".into(), Value::Object(steps_obj));
                for (k, v) in extracted { vars.insert(k, v); }
                results.push(detail);
            }
            approved_id = None;
            prev_ok = !any_failed;
            persist_run(&state, &mut task, &results, &vars, Value::Null);
            let _ = app.emit("schedule-step-progress", json!({
                "run_id": task.id, "schedule_id": schedule.id,
                "done_steps": results.len(), "total_steps": steps.len() }));
        }
    } else {
    let mut i = start_index;
    while i < steps.len() {
        if run_cancelled(&state, &task.id) { aborted = true; break; }
        // 并行组：连续同 parallel_group 的步骤并发
        let group = s(&steps[i], "parallel_group");
        let mut group_idx = vec![i];
        if !group.is_empty() {
            let mut j = i + 1;
            while j < steps.len() && s(&steps[j], "parallel_group") == group { group_idx.push(j); j += 1; } }
        // 审批屏障（单步组）：显式审批步或 approval=true 的普通步
        // 都落库等待，schedule_approve 恢复后才派发该步（R01）
        if group_idx.len() == 1 && step_needs_approval(&steps[i])
            && approved != Some(i) {
            let cond = s(&steps[i], "condition");
            let cond_ok = cond == "always" || (cond == "failure") != prev_ok;
            if cond_ok { task.status = lm_core::TaskStatus::Paused; task.detail = format!("等待审批：{}", s(&steps[i], "name"));
                // S05 票据绑定：spec 指纹 + step_id + 签发时间
                let resume_json = json!({ "step_index": i, "step_id": s(&steps[i], "id"),
                    "spec_hash": spec_fingerprint(&spec), "issued_at": now_secs(),
                    "prev_ok": prev_ok, "any_failed": any_failed, "results": results,
                    "vars": Value::Object(vars.iter() .map(|(k, v)| (k.clone(), v.clone())).collect()) });
                if let Some(obj) = task.payload.as_object_mut() { obj["run_detail"]["resume"] = resume_json; }
                persist_run(&state, &mut task, &results, &vars, json!({ "step_index": i, "step_id": s(&steps[i], "id"),
                    "spec_hash": spec_fingerprint(&spec),
                    "name": s(&steps[i], "name"), "since": now_secs() }));
                let _ = app.emit("schedule-approval", json!({ "run_id": task.id, "schedule_id": schedule.id,
                    "name": schedule.name, "step": s(&steps[i], "name") }));
                audit_event(&state, "schedule", "schedule_wait_approval",
                    lm_core::AuditResult::Unknown, &task.id, &format!("任务「{}」等待审批", schedule.name)); waiting = true; break; } }
        // S05：审批步在并行组明确拒绝（不许直接放行成「已通过」），
        // 整组不派发，记失败进回滚/后续 failure 步。
        if group_idx.len() > 1 && group_idx.iter()
            .any(|idx| step_needs_approval(&steps[*idx])) {
            for idx in &group_idx {
                results.push(json!({ "step_id": s(&steps[*idx], "id"),
                    "name": s(&steps[*idx], "name"), "action": s(&steps[*idx], "action"),
                    "status": "failed", "attempts": 0, "has_unknown": false,
                    "targets": [{ "target": "本机", "status": "failed",
                        "effect_class": "pre_dispatch_failure",
                        "error": "审批步不允许放在并行组，未执行；请把审批步单独成组" }],
                    "started_at": now_secs(), "finished_at": now_secs() }));
            }
            prev_ok = false; any_failed = true;
            persist_run(&state, &mut task, &results, &vars, Value::Null);
            i += group_idx.len();
            let has_handler = steps[i..].iter().any(|st| { matches!(s(st, "condition").as_str(), "failure" | "always") });
            if !has_handler { break; }
            continue;
        }
        let mut set = tokio::task::JoinSet::new();
        for idx in &group_idx {
            let step = steps[*idx].clone();
            let cond = {
                let c = s(&step, "condition");
                if c.is_empty() { "success".into() } else { c } };
            let cond_ok = cond == "always" || (cond == "failure") != prev_ok;
            if !cond_ok { results.push(json!({ "step_id": s(&step, "id"),
                    "name": s(&step, "name"), "action": s(&step, "action"), "status": "skipped", "attempts": 0, "targets": [],
                    "started_at": now_secs(), "finished_at": now_secs() })); continue; }
            let (ctx2, vars2) = (ctx.clone(), vars.clone());
            let idx = *idx; set.spawn(Box::pin(async move { (idx, run_step(&ctx2, &step, &vars2).await) })); }
        let mut group_ok = true;
        let mut group_ran = false;
        while let Some(joined) = set.join_next().await {
            // S15：JoinSet Err 不忽略，记 unknown 失败，整组不标 ok
            if let Err(e) = &joined {
                group_ran = true; group_ok = false;
                results.push(json!({ "step_id": "", "name": "并行组",
                    "action": "", "status": "unknown", "attempts": 0,
                    "has_unknown": true,
                    "targets": [{ "target": "?", "status": "failed",
                        "effect_class": "unknown_effect",
                        "error": format!("步骤执行任务异常，结果未知：{e}") }],
                    "started_at": now_secs(), "finished_at": now_secs() }));
            }
            if let Ok((idx, (ok, detail, extracted))) = joined { group_ran = true;
                if ok { completed.push(idx); } else { group_ok = false; }
                // 提取变量合并 + steps.<名> 上下文（后写覆盖）
                let step_name = {
                    let n = s(&steps[idx], "name");
                    if n.is_empty() { s(&steps[idx], "id") } else { n } };
                let mut steps_obj = vars.get("steps").and_then(|v| v.as_object()) .cloned().unwrap_or_default();
                steps_obj.insert(step_name, Value::Object(extracted.clone()));
                vars.insert("steps".into(), Value::Object(steps_obj));
                for (k, v) in extracted { vars.insert(k, v); }
                results.push(detail); } }
        results.sort_by_key(|r| r["started_at"].as_i64().unwrap_or(0));
        if group_ran { prev_ok = group_ok;
            if !group_ok { any_failed = true; } }
        persist_run(&state, &mut task, &results, &vars, Value::Null);
        let _ = app.emit("schedule-step-progress", json!({ "run_id": task.id, "schedule_id": schedule.id,
            "done_steps": results.len(), "total_steps": steps.len() })); i += group_idx.len();
        // 失败且后面没有 failure/always 步可接：提前结束进回滚
        if !prev_ok && group_ran {
            let has_handler = steps[i..].iter().any(|st| { matches!(s(st, "condition").as_str(), "failure" | "always") });
            let cont = group_idx.iter().any(|idx| b( steps[*idx].get("config").unwrap_or(&Value::Null), "continue_on_failure"));
            if !has_handler && !cont { break; } } }
    }
    // S14：等待审批才释放锁（长暂停不占锁）；正常/失败路径
    // 补偿在锁内串行执行完才释放，不与别的任务并发补偿。
    let release_lock = |owns: bool| {
        if owns { if let Ok(mut locks) = resource_locks().lock() {
            if locks.get(&lock_key) == Some(&task.id) { locks.remove(&lock_key); } } }
    };
    if waiting { release_lock(owns_lock); return; }
    // 等待/执行期间被取消：保留库中 cancelled/unknown 记录，
    // 不回滚、不覆盖终态、不触发依赖与结果通知。
    if aborted || run_cancelled(&state, &task.id) {
        release_lock(owns_lock);
        audit_event(&state, "schedule", "schedule_cancelled",
            lm_core::AuditResult::Cancelled, &task.id,
            &format!("定时任务「{}」已取消，后续步骤未执行", schedule.name));
        let _ = app.emit("schedule-run-finished", json!({ "run_id": task.id,
            "schedule_id": schedule.id, "status": "cancelled", "error": "已取消" }));
        return; }
    // 回滚：流水线失败时，已完成步的 rollback 逆序执行（补偿动作）
    if any_failed {
        for idx in completed.iter().rev() {
            let Some(rb) = steps[*idx].get("rollback").cloned() else { continue; };
            let rb_step = if let Some(id) = rb.as_str() { steps.iter().find(|st| s(st, "id") == id).cloned()
            } else if rb.is_object() { Some(rb) } else { None };
            if run_cancelled(&state, &task.id) { break; }
            if let Some(rb_step) = rb_step {
                let (ok, mut detail, _) = run_step(&ctx, &rb_step, &vars).await;
                detail["rollback_for"] = json!(s(&steps[*idx], "id")); detail["status"] = json!(if ok { "rollback_success" }
                    else { "rollback_failed" }); results.push(detail); } } }
    release_lock(owns_lock);
    task.finished_at = now_secs();
    let partial = results.iter().any(|r| r["status"] == "partial");
    // S15：任一步骤结果未知，任务级保留 Unknown 供核对，
    // 不落 failed/partial 掩盖（partial+unknown 也优先 Unknown）
    let has_unknown = results.iter().any(|r|
        r["status"] == "unknown" || r["has_unknown"] == json!(true));
    task.status = if !any_failed { lm_core::TaskStatus::Completed }
        else if has_unknown { lm_core::TaskStatus::Unknown }
        else if partial || completed.len() > 0 { lm_core::TaskStatus::Partial }
        else { lm_core::TaskStatus::Failed }; task.progress = 1.0;
    if any_failed { task.error = results.iter().rev() .find(|r| matches!(r["status"].as_str(),
                Some("failed" | "partial" | "timeout" | "unknown" | "cancelled"))) .and_then(|r| r["targets"].as_array())
            .and_then(|ts| ts.iter().find(|t| matches!(t["status"].as_str(), Some("failed" | "cancelled"))))
            .map(|t| t["error"].as_str().unwrap_or("步骤失败").to_string()) .unwrap_or_else(|| "流水线执行失败".into()); }
    task.log = results.iter().map(|r| format!("[{}] {} {}",
        r["status"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""),
        r["targets"].as_array().map(|ts| ts.iter() .map(|t| t["output"].as_str().unwrap_or("").to_string())
            .collect::<Vec<_>>().join(" | ")).unwrap_or_default())) .collect::<Vec<_>>().join("\n");
    persist_run(&state, &mut task, &results, &vars, Value::Null); finish_run(&app, &state, &task, &schedule, &spec).await; }
async fn finish_run<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState,
    task: &lm_core::TaskRecord, schedule: &lm_core::Schedule, spec: &Value) {
    let _ = with_store_state(state, |st| st.occurrence_finish(
        &task.id, task.status.as_str()).map_err(friendly));
    // emit 只发引用/脱敏形态，resume 密钥不进前端事件
    let mut emit_task = task.clone();
    emit_task.payload = sl::strip_secrets(&emit_task.payload).0;
    let _ = app.emit("task-updated", &emit_task);
    let _ = app.emit("schedule-run-finished", json!({
        "run_id": task.id, "schedule_id": schedule.id, "status": task.status.as_str(), "error": task.error }));
    audit_event(state, "schedule", "schedule_execute", match task.status {
            lm_core::TaskStatus::Completed => lm_core::AuditResult::Completed,
            lm_core::TaskStatus::Partial => lm_core::AuditResult::Partial,
            lm_core::TaskStatus::Unknown => lm_core::AuditResult::Unknown,
            _ => lm_core::AuditResult::Failed,
        }, &task.id, &format!("定时任务「{}」{}：{}", schedule.name, task.status.label(), trunc(&task.error, 300)));
    notify_result(app, state, schedule, spec, task).await;
    // 依赖触发：依赖本任务且 on 匹配的任务随即启动
    // S15：Partial/Unknown 不算成功，依赖 success 不触发
    let ok = task.status == lm_core::TaskStatus::Completed;
    if let Ok(schedules) = with_store_state(state, |st| st.schedule_list().map_err(friendly)) {
        for dep in schedules.iter().filter(|d| d.enabled && d.id != schedule.id) {
            let Some(dspec) = dep.spec() else { continue; };
            let hit = dspec.get("dependencies").and_then(|v| v.as_array()) .map(|ds| ds.iter().any(|d| {
                    s(d, "task_id") == schedule.id && match s(d, "on").as_str() {
                        "failure" => !ok, "always" => true, _ => ok, } })).unwrap_or(false);
            if hit { start_pipeline_run(app.clone(), state.clone(), dep, &format!("dependency:{}", schedule.id),
                    json!({ "upstream_status": task.status.as_str() }), false); } } } }

trait DefaultTask { fn unwrap_or_default_task(self) -> lm_core::TaskRecord; }
impl DefaultTask for Option<lm_core::TaskRecord> {
    fn unwrap_or_default_task(self) -> lm_core::TaskRecord {
        self.unwrap_or_else(|| lm_core::TaskRecord::new("pipeline", "")) } }

#[cfg(test)]
#[path = "schedule_exec_tests.rs"]
mod auto_audit_tests;

// —— 以下为拆分出的子模块（保持原有外部路径不变）——
mod actions;
pub(crate) use actions::*;
#[allow(unused_imports)] use actions::*;
