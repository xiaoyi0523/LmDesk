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

// ---------- 动作执行（全集） ----------
fn shell_quote(v: &str) -> String { format!("'{}'", v.replace('\'', "'\\''")) }
async fn local_cmd(cmdline: &str, cfg: &Value, extra_env: &[(&str, String)])
    -> Result<String, ActionFailure> {
    if cmdline.trim().is_empty() {
        return Err(ActionFailure::pre_dispatch("命令为空")); }
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd"); c.args(["/C", cmdline]); c } else {
        let shell = { let sh = s(cfg, "shell");
            if sh.is_empty() { "sh".into() } else { sh } };
        let mut c = tokio::process::Command::new(shell); c.args(["-c", cmdline]); c }; cmd.env_clear().kill_on_drop(true);
    for k in ["PATH", "HOME", "USER", "LANG", "TERM", "SHELL", "TMPDIR", "TZ", "SystemRoot", "windir", "ComSpec", "PATHEXT"] {
        if let Ok(v) = std::env::var(k) { cmd.env(k, v); } }
    if let Some(env) = cfg.get("env").and_then(|v| v.as_object()) {
        for (k, v) in env { cmd.env(k, v.as_str().unwrap_or("")); } }
    for (k, v) in extra_env { cmd.env(k, v); }
    let cwd = s(cfg, "cwd");
    if !cwd.is_empty() { cmd.current_dir(crate::settings_backend::expand_home(&cwd)); }
    // spawn 失败 = 没派发；退出码非零 = 可能已部分生效
    let out = cmd.output().await
        .map_err(|e| ActionFailure::pre_dispatch(format!("启动命令失败：{e}")))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    if !err.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&err); }
    if out.status.success() { Ok(if text.trim().is_empty() { "执行成功（无输出）".into() } else { text }) } else {
        Err(ActionFailure::unknown(format!("退出码 {:?}\n{}", out.status.code(), text))) } }
async fn ssh_cmd(state: &AppState, asset: &Asset, cmdline: &str)
    -> Result<String, ActionFailure> {
    // 建连失败 = 没送达；exec 断开/退出码非零 = 可能已生效
    let conn = ssh_conn_state(state, asset).await
        .map_err(ActionFailure::pre_dispatch)?;
    let out = conn.exec_command(cmdline).await
        .map_err(|e| ActionFailure::unknown(friendly(e)))?;
    let mut text = out.stdout.clone();
    if !out.stderr.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&out.stderr); }
    match out.exit_code { Some(0) | None => Ok(if text.trim().is_empty() {
            "执行成功（无输出）".into() } else { text }),
            Some(code) => Err(ActionFailure::unknown(format!("远端退出码 {code}\n{text}"))), } }
fn danger_gate<R: tauri::Runtime>(ctx: &Ctx<R>, step: &Value, cfg: &Value, asset: Option<&Asset>)
    -> Result<(), String> {
    let action = s(step, "action");
    if action == "disk_cleanup_safe" { return Ok(()); } // 自带预授权门禁
    // S07 递归分类：url 写方法/loop 内层/subtask/report/notify 按写
    if !step_is_write(step) { return Ok(()); }
    let preauthorized = b(cfg, "preauthorized") || b(&ctx.spec, "preauthorized")
        || ctx.schedule.payload.get("preauthorized") .and_then(|v| v.as_bool()).unwrap_or(false);
    let level = {
        let d = s(&ctx.spec, "danger_level");
        match d.as_str() { "high" | "critical" => 3, "medium" => 2, "low" => 1,
            // 递归判写但动作名危险级为 0 的（url POST/loop 等）至少按普通写
            _ => sl::danger_of(&action).max(1) } };
    if let Some(asset) = asset {
        let env = lm_core::safety::env_of_extra(&asset.extra);
        if env.needs_protection() && level >= 2 && !preauthorized {
            return Err(format!("目标「{}」为{}环境，{}为敏感动作，\
                需在任务中预授权（preauthorized）或加审批步，未执行", asset.name, env.label(), action)); }
        if matches!(action.as_str(), "sql" | "sync" | "cleanup_data") { ensure_asset_writable(asset, "定时任务写入")?; } }
    Ok(()) }
fn done(text: String) -> ActionOut { Ok((text, Map::new())) }
pub(crate) fn extract_from(step: &Value, output: &str, parsed: &Value, headers: &StdHashMap<String, String>) -> Map<String, Value> {
    match step.get("extract") {
        Some(spec) if !spec.is_null() => sl::extract_vars(spec, output, parsed, headers), _ => Map::new(), } }
fn run_action<R: tauri::Runtime>(ctx_o: Ctx<R>, step_o: Value, target_o: Value, vars_o: Map<String, Value>)
    -> std::pin::Pin<Box<dyn std::future::Future<Output = ActionOut> + Send>> {
    Box::pin(async move {
    let (ctx, step, target, vars) = (&ctx_o, &step_o, &target_o, &vars_o);
    // S06：每目标派发前查取消（含 loop/subtask 内层），已取消不派发
    if ctx.cancelled() {
        return Err(ActionFailure::cancelled("运行已取消，未派发"));
    }
    let action = s(step, "action");
    let raw_cfg = step.get("config").cloned().unwrap_or_else(|| json!({}));
    // 目标变量注入后渲染 config（密钥渲染后只进执行、不进日志：输出统一脱敏）
    let mut v = vars.clone(); v.insert("target".into(), json!({ "name": s(target, "label"), "type": s(target, "type"),
        "host": s(target, "host"), "port": target.get("port").cloned() .unwrap_or(Value::Null),
        "asset_id": s(target, "asset_id"), "container": s(target, "container"),
        "idempotency_key": s(target, "_idempotency_key") }));
    // 派发前失败（渲染/找连接/危险门禁）明确分类，可安全重试
    let cfg = sl::render_value(&raw_cfg, &v)
        .map_err(|e| ActionFailure::pre_dispatch(format!("变量渲染失败：{e}")))?;
    let asset_id = {
        let a = s(target, "asset_id");
        if a.is_empty() { s(&cfg, "asset_id") } else { a } };
    let asset = if asset_id.is_empty() { None }
        else { Some(find_asset_id(&ctx.state, &asset_id)
            .map_err(ActionFailure::pre_dispatch)?) };
    danger_gate(ctx, step, &cfg, asset.as_ref())
        .map_err(ActionFailure::no_effect)?;
    let need_asset = |what: &str| asset.clone() .ok_or_else(|| format!("{what} 须选择目标连接"));
    let body = { let b1 = s(&cfg, "command"); let b2 = s(&cfg, "body");
        let b3 = s(&cfg, "script"); let b4 = s(&cfg, "sql");
        [b1, b2, b3, b4].into_iter().find(|x| !x.is_empty()).unwrap_or_default() };
    match action.as_str() { "local_command" | "script" => {
            let out = local_cmd(&body, &cfg,
                &[("LM_IDEMPOTENCY_KEY", s(target, "_idempotency_key"))]).await?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "ssh_command" => {
            let a = need_asset("SSH 命令")?;
            let cmd = if b(&cfg, "sudo") { format!("sudo -n {body}") } else { body };
            let out = ssh_cmd(&ctx.state, &a, &cmd).await?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "docker_command" => {
            let a = need_asset("Docker 命令")?;
            let container = { let c = s(target, "container");
                if c.is_empty() { s(&cfg, "container") } else { c } };
            if container.is_empty() { return Err("Docker 命令须填容器名/ID".into()); }
            let client = docker_client_cached(&ctx.state, &a).await?;
            let out = client.exec(&container, vec!["sh".into(), "-c".into(), body]).await.map_err(friendly)?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "terminal_script" => {
            // 逐行发送并等每行完成（非交互 PTY 提示符等待，交互式程序请用命令类）
            let mut lines_out = Vec::new();
            for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(
                        "终端脚本已取消：后续行未执行（已执行行见运行记录）"));
                }
                let r = match &asset { Some(a) if a.kind == AssetKind::Ssh => ssh_cmd(&ctx.state, a, line).await,
                    _ => local_cmd(line, &cfg, &[]).await, };
                match r { Ok(o) => lines_out.push(format!("$ {line}\n{o}")), Err(e) => {
                        lines_out.push(format!("$ {line}\n{e}"));
                        if cfg.get("stop_on_error").and_then(|x| x.as_bool())
                            != Some(false) {
                            return fail(lines_out.join("\n")); } } } }
            done(lines_out.join("\n")) }
        "sql" => {
            let a = need_asset("执行 SQL")?;
            if lm_ai::tools::sql_is_write(&body) {
                let env = lm_core::safety::env_of_extra(&a.extra);
                if env.needs_protection() && !b(&cfg, "preauthorized")
                    && !b(&ctx.spec, "preauthorized") {
                    return fail(format!("目标「{}」为{}环境，写 SQL 需预授权，未执行", a.name, env.label())); }
                ensure_asset_writable(&a, "定时 SQL 写入")?; }
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let results = driver.execute(&params, &body).await.map_err(friendly)?;
            let first = results.first().and_then(|r| r.rows.first()).cloned() .unwrap_or_default();
            let parsed = json!({ "rows": results.iter().map(|r| json!({ "columns": r.columns, "rows": r.rows.iter().take(100)
                    .cloned().collect::<Vec<_>>(), "affected": r.affected })) .collect::<Vec<_>>(), "first_row": first });
            let summary = results.iter().map(|r| format!( "返回 {} 行，影响 {} 行{}", r.rows.len(), r.affected,
                if r.truncated { "（已截断）" } else { "" })) .collect::<Vec<_>>().join("；");
            let out = format!("{summary}\n{}", trunc(&parsed.to_string(), 4096));
            Ok((out, extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "backup_db" => {
            let a = need_asset("备份库")?;
            let dir = { let d = s(&cfg, "dir");
                if d.is_empty() { "~/lmdesk-backups".into() } else { d } };
            let dir_path = crate::settings_backend::expand_home(&dir);
            let scope = lm_db::workbench::BackupScope { tables: cfg.get("tables").and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(|t| t.as_str() .map(str::to_string)).collect()).unwrap_or_default(),
                include_structure: cfg.get("include_structure") .and_then(|x| x.as_bool()).unwrap_or(true),
                include_data: cfg.get("include_data") .and_then(|x| x.as_bool()).unwrap_or(true), };
            let schema = { let sc = s(&cfg, "schema");
                if sc.is_empty() { a.database.clone() } else { Some(sc) } };
            let manifest = create_backup(&ctx.state, &a, schema.as_deref(), &scope, &dir_path.to_string_lossy()).await?;
            let keep = u(&cfg, "keep", 0) as usize;
            let mut rotated = 0usize;
            if keep > 0 {
                let mut all = list_manifests(&dir_path.to_string_lossy()); all.retain(|m| m.asset_name == a.name);
                all.sort_by(|x, y| y.created_at.cmp(&x.created_at));
                for old in all.iter().skip(keep) {
                    let _ = std::fs::remove_file(dir_path.join(&old.file));
                    let _ = std::fs::remove_file( dir_path.join(format!("{}.manifest.json", old.id))); rotated += 1; } }
            done(format!("备份完成：{}（{} 字节，{} 张表），轮换清理 {rotated} 份",
                dir_path.join(&manifest.file).display(), manifest.bytes, manifest.table_rows.len())) }
        "backup" => {
            if asset.is_some() {
                let mut st = step.clone(); st["action"] = json!("backup_db");
                return run_action(ctx.clone(), st, target.clone(), vars.clone()).await; }
            let dir = { let d = s(&cfg, "dir");
                if d.is_empty() { "~/lmdesk-backups".into() } else { d } };
            done(format!("连接库已备份到 {}", backup_to_dir(&ctx.state, &dir)?)) }
        "sync" => {
            let a = need_asset("数据同步")?;
            let items_raw = cfg.get("items").cloned() .ok_or("同步步骤未配置 items（同步项）")?;
            let items: Vec<lm_db::sync::SyncItem> = serde_json::from_value(items_raw) .map_err(|e| format!("同步项格式无效：{e}"))?;
            if items.is_empty() { return Err("同步项为空，未执行".into()); }
            let report = db_sync_execute(ctx.app.clone(), ctx.app.state::<AppState>(), a, items).await?;
            if report.failed.is_empty() { done(format!("同步完成 {}/{} 项", report.success, report.total)) } else {
                let msg = format!("同步部分失败 {}/{}：{}", report.success, report.total,
                    report.failed.iter().map(|f| f.error.clone()) .collect::<Vec<_>>().join("；"));
                // 已有项成功 = 已部分生效，重试整步会重复写成功项
                Err(if report.success > 0 { ActionFailure::applied(msg) }
                    else { ActionFailure::unknown(msg) }) } }
        "cleanup_data" => {
            let a = need_asset("清理旧数据")?; ensure_asset_writable(&a, "清理旧数据")?;
            let table = s(&cfg, "table");
            let where_clause = s(&cfg, "where");
            if table.is_empty() { return Err("清理须填表名".into()); }
            if where_clause.is_empty() && !b(&cfg, "allow_all") {
                return Err("清理须填 where 条件（全表清理须显式 allow_all）".into()); }
            if !table.chars().all(|c| c.is_alphanumeric() || "._".contains(c)) {
                return Err("表名含非法字符".into()); }
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let cond = if where_clause.is_empty() { "1=1".into() } else { where_clause };
            // S10：不能可靠限行的数据库直接拒绝，不走整条 DELETE
            if !matches!(a.kind, AssetKind::Mysql | AssetKind::Doris
                | AssetKind::Starrocks | AssetKind::Postgres | AssetKind::Sqlite) {
                return Err(ActionFailure::pre_dispatch(format!(
                    "{} 不支持限行删除，拒绝执行清理（未删除任何行）", a.kind.as_str())));
            }
            let count_sql = format!("SELECT COUNT(*) FROM {table} WHERE {cond}");
            // S10：COUNT 失败/结果无法解析一律拒绝，不默认 0 放行
            let preview = driver.execute(&params, &count_sql).await
                .map_err(|e| ActionFailure::pre_dispatch(format!(
                    "清理前 COUNT 失败，拒绝执行：{}", friendly(e))))?
                .first().and_then(|r| r.rows.first()).and_then(|r| r.first())
                .and_then(|x| x.as_u64()
                    .or_else(|| x.as_i64().filter(|i| *i >= 0).map(|i| i as u64))
                    .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok())))
                .ok_or_else(|| ActionFailure::pre_dispatch(
                    "清理前 COUNT 结果无法解析，拒绝执行（未删除任何行）"))?;
            let max_rows = u(&cfg, "max_rows", 100_000);
            if preview > max_rows {
                return fail(format!("预览影响 {preview} 行，超过上限 {max_rows}，未执行")); }
            let batch = u(&cfg, "batch_size", 1000).clamp(1, 100_000);
            let mut deleted = 0u64;
            loop {
                // S10 硬上限：逐批按剩余额度限行，deleted 不得超 max_rows
                let limit = cleanup_batch_limit(deleted, max_rows, batch);
                if limit == 0 { break; }
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(format!(
                        "清理已取消：已删除 {deleted} 行（上限 {max_rows}），后续批次未执行")));
                }
                let sql = match a.kind { AssetKind::Mysql | AssetKind::Doris | AssetKind::Starrocks =>
                        format!("DELETE FROM {table} WHERE {cond} LIMIT {limit}"),
                    AssetKind::Postgres => format!( "DELETE FROM {table} WHERE ctid IN \
                         (SELECT ctid FROM {table} WHERE {cond} LIMIT {limit})"), AssetKind::Sqlite => format!(
                        "DELETE FROM {table} WHERE rowid IN \
                         (SELECT rowid FROM {table} WHERE {cond} LIMIT {limit})"),
                    _ => unreachable!("已在上方拒绝不支持限行的数据库"), };
                let affected = driver.execute(&params, &sql).await
                    .map_err(|e| ActionFailure::unknown(format!(
                        "清理批次失败（已删除 {deleted} 行，本批是否生效未知）：{}",
                        friendly(e))))?
                    .iter().map(|r| r.affected).sum::<u64>();
                if affected > limit {
                    return Err(ActionFailure::applied(format!(
                        "清理实际删除 {affected} 行超过本批额度 {limit}（累计 {} 行），已停止后续批次，请核对",
                        deleted + affected)));
                }
                deleted += affected;
                if affected < limit { break; } }
            done(format!("清理完成：预览 {preview} 行，实际删除 {deleted} 行（上限 {max_rows}）")) }
        "slow_query" => {
            let a = need_asset("慢查询采集")?;
            let limit = u(&cfg, "limit", 20).clamp(1, 200);
            let sql = match a.kind { AssetKind::Mysql => format!( "SELECT DIGEST_TEXT AS sql_text, COUNT_STAR AS calls, \
                     ROUND(AVG_TIMER_WAIT/1e9,2) AS avg_ms, \
                     ROUND(MAX_TIMER_WAIT/1e9,2) AS max_ms \
                     FROM performance_schema.events_statements_summary_by_digest \
                     WHERE DIGEST_TEXT IS NOT NULL ORDER BY AVG_TIMER_WAIT DESC \
                     LIMIT {limit}"), AssetKind::Postgres => format!( "SELECT query AS sql_text, calls, \
                     ROUND(mean_exec_time::numeric,2) AS avg_ms, \
                     ROUND(max_exec_time::numeric,2) AS max_ms \
                     FROM pg_stat_statements ORDER BY mean_exec_time DESC LIMIT {limit}"),
                kind => return fail(format!( "{} 暂不支持慢查询采集（仅 MySQL/PostgreSQL），未假装成功", kind.as_str())), };
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let results = driver.execute(&params, &sql).await.map_err(friendly)?;
            let rows = results.first().map(|r| r.rows.clone()).unwrap_or_default();
            let parsed = json!({ "slow_queries": rows });
            Ok((format!("采集慢查询 {} 条\n{}", rows.len(), trunc(&parsed.to_string(), 4096)),
                extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "transfer" => {
            let local = s(&cfg, "local_path");
            let remote = s(&cfg, "remote_path");
            if local.is_empty() || remote.is_empty() {
                return Err("传输须填 local_path 与 remote_path".into()); }
            let direction = { let d = s(&cfg, "direction");
                if d.is_empty() { "upload".into() } else { d } };
            let tid = Some(ctx.run_id.clone());
            let n = match (&asset, direction.as_str()) { (Some(a), "upload") if a.kind == AssetKind::Ssh => sftp_upload(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), local, remote, tid).await?,
                (Some(a), _) if a.kind == AssetKind::Ssh => sftp_download(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), remote, local, tid).await?,
                (Some(a), "upload") if a.kind == AssetKind::Ftp => ftp_upload(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), local, remote, tid).await?,
                (Some(a), _) if a.kind == AssetKind::Ftp => ftp_download(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), remote, local, tid).await?, (None, _) => {
                    let from = crate::settings_backend::expand_home(&local);
                    let to = crate::settings_backend::expand_home(&remote);
                    lm_transfer::copy_local(&from, &to).map_err(friendly)?;
                    std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0) }
                (Some(a), _) => return fail(format!( "{} 连接不支持文件传输", a.kind.as_str())), }; done(format!("传输完成 {n} 字节")) }
        "compress" | "decompress" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { s(&cfg, "local_path") } else { p } };
            if path.is_empty() { return Err("压缩/解压须填 path".into()); }
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let dest = s(&cfg, "dest");
                    let cmd = if action == "compress" {
                        let out = if dest.is_empty() { format!("{path}.tar.gz") }
                            else { dest }; format!("tar -czf {} -C {} {} && echo {}", shell_quote(&out),
                            shell_quote(&format!("{}/..", path.trim_end_matches('/'))),
                            shell_quote(path.trim_end_matches('/') .rsplit('/').next().unwrap_or(&path)),
                            shell_quote(&out)) } else {
                        let out = if dest.is_empty() { ".".into() } else { dest };
                        format!("mkdir -p {} && tar -xzf {} -C {} && echo ok",
                            shell_quote(&out), shell_quote(&path), shell_quote(&out)) };
                    done(ssh_cmd(&ctx.state, a, &cmd).await?) }
                Some(a) => fail(format!("{} 目标不支持压缩/解压（本机/SSH）", a.kind.as_str())), None => {
                    let expanded = crate::settings_backend::expand_home(&path);
                    if action == "compress" {
                        let format = { let f = s(&cfg, "format");
                            if f.is_empty() { None } else { Some(f) } };
                        done(format!("已压缩到 {}", local_compress( expanded.to_string_lossy().into_owned(), format,
                            cfg.get("level").and_then(|x| x.as_u64()) .map(|n| n as u32))?)) } else {
                        let dest = { let d = s(&cfg, "dest");
                            if d.is_empty() { None } else { Some( crate::settings_backend::expand_home(&d)
                                    .to_string_lossy().into_owned()) } }; done(format!("已解压到 {}", local_decompress(
                            expanded.to_string_lossy().into_owned(), dest)?)) } } } }
        "cleanup_files" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { s(&cfg, "dir") } else { p } };
            if path.is_empty() { return Err("清理文件须填 path".into()); }
            let keep_days = u(&cfg, "keep_days", 14);
            let max_delete = u(&cfg, "max_delete", 500) as usize;
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let cmd = format!( "find {p} -type f -mtime +{keep_days} | head -n {cap} | wc -l; \
                         find {p} -type f -mtime +{keep_days} -print0 | head -z -n {max_delete} \
                         | xargs -0 -r rm -f; echo cleaned", p = shell_quote(&path), cap = max_delete + 1);
                    done(ssh_cmd(&ctx.state, a, &cmd).await?) }
                Some(a) => fail(format!("{} 目标不支持清理文件（本机/SSH）", a.kind.as_str())), None => {
                    let root = crate::settings_backend::expand_home(&path);
                    let canon = root.canonicalize() .map_err(|e| format!("路径不存在：{e}"))?;
                    let forbidden = ["/", "/etc", "/usr", "/bin", "/sbin", "/System", "/Library", "/Windows"];
                    if forbidden.iter().any(|f| canon == std::path::Path::new(f))
                        || canon.parent().is_none() {
                        return fail(format!("禁删清单拦截：{} 不允许批量清理", canon.display())); }
                    let cutoff = std::time::SystemTime::now()
                        - std::time::Duration::from_secs(keep_days * 86400);
                    let pattern = s(&cfg, "pattern");
                    let mut stack = vec![canon.clone()];
                    let (mut deleted, mut bytes) = (0usize, 0u64);
                    while let Some(dir) = stack.pop() {
                        let Ok(entries) = std::fs::read_dir(&dir) else { continue; };
                        for entry in entries.flatten() {
                            let p = entry.path();
                            let Ok(meta) = entry.metadata() else { continue; };
                            if meta.is_dir() { stack.push(p); continue; }
                            let old = meta.modified().map(|m| m < cutoff) .unwrap_or(false);
                            let name_ok = pattern.is_empty()
                                || p.file_name().map(|n| n.to_string_lossy() .contains(&pattern)).unwrap_or(false);
                            if old && name_ok && deleted < max_delete { bytes += meta.len();
                                if std::fs::remove_file(&p).is_ok() { deleted += 1; } } } }
                    done(format!("清理完成：删除 {deleted} 个文件，共 {bytes} 字节\
                        （保留 {keep_days} 天，上限 {max_delete} 个）")) } } }
        "disk_analysis" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { "~".into() } else { p } };
            let threshold = cfg.get("threshold_percent") .and_then(|x| x.as_f64()).unwrap_or(0.0);
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let out = ssh_cmd(&ctx.state, a, &format!( "df -P {} | tail -1; du -sb {} 2>/dev/null | cut -f1",
                        shell_quote(&path), shell_quote(&path))).await?;
                    let percent = out.split_whitespace() .find(|w| w.ends_with('%'))
                        .and_then(|w| w.trim_end_matches('%').parse::<f64>().ok()) .unwrap_or(0.0);
                    if threshold > 0.0 && percent > threshold {
                        return fail(format!("磁盘使用率 {percent}% 超阈值 {threshold}%\n{out}")); }
                    done(format!("远端磁盘分析 {path}：使用率 {percent}%\n{out}")) }
                Some(a) => fail(format!("{} 目标不支持磁盘分析（本机/SSH）", a.kind.as_str())), None => {
                    let expanded = crate::settings_backend::expand_home(&path) .to_string_lossy().into_owned();
                    let cancel = Arc::new(AtomicBool::new(false));
                    let scan = tokio::task::spawn_blocking(move || {
                        lm_monitor::disk::scan_local(&expanded, &cancel, &|_, _| {}) }).await.map_err(friendly)??;
                    let top = scan.largest.iter().take(10).map(|e| format!( "{} {} 字节", e.path, e.allocated))
                        .collect::<Vec<_>>().join("\n"); done(format!("磁盘分析 {}：共 {} 字节，扫描 {} 项，耗时 {}ms\n最大项：\n{top}",
                        scan.root, scan.total_allocated, scan.scanned, scan.elapsed_ms)) } } }
        "health" | "check" => {
            let mut lines = Vec::new();
            if let Some(a) = &asset {
                let health = health_check_one_state(&ctx.state, a).await?;
                let online = health.status == "online";
                lines.push(format!("连接「{}」{}（{}ms）{}", a.name, if online { "在线" } else { "离线" },
                    health.latency_ms.unwrap_or(0), health.error.clone().unwrap_or_default()));
                if !online { return fail(lines.join("\n")); } }
            let thresholds = cfg.get("thresholds").cloned().unwrap_or_else(|| json!({}));
            if thresholds.as_object().map(|o| !o.is_empty()).unwrap_or(false)
                || asset.is_none() {
                let monitor = ctx.state.monitor.clone();
                let sample = tokio::task::spawn_blocking(move || { monitor.sample_local(lm_monitor::SampleOptions {
                        include_processes: false, ..Default::default() }) }).await.map_err(friendly)??;
                let mut breaches = Vec::new();
                for (name, value) in [("cpu", sample.cpu_usage_percent), ("memory", sample.memory.used_percent),
                    ("disk", sample.disks.iter().map(|d| d.used_percent) .fold(0.0f64, f64::max))] {
                    if let Some(limit) = thresholds.get(name).and_then(|x| x.as_f64()) {
                        lines.push(format!("{name} {value:.1}%（阈值 {limit}%）"));
                        if value > limit { breaches.push(format!("{name} {value:.1}% 超阈值 {limit}%")); } } }
                if !breaches.is_empty() {
                    return fail(format!("{}\n{}", lines.join("\n"), breaches.join("；"))); } }
            if lines.is_empty() { lines.push("本机状态正常".into()); }
            done(lines.join("\n")) }
        "restart_service" => {
            let service = { let sv = s(&cfg, "service");
                if sv.is_empty() { s(target, "container") } else { sv } };
            if service.is_empty() { return Err("重启须填 service/容器名".into()); }
            if !service.chars().all(|c| c.is_alphanumeric() || "-_@.".contains(c)) {
                return Err("服务名含非法字符".into()); }
            match &asset { Some(a) if a.kind == AssetKind::Docker => {
                    let client = docker_client_cached(&ctx.state, a).await?;
                    client.restart_container(&service, 10).await.map_err(friendly)?; done(format!("容器 {service} 已重启")) }
                Some(a) if a.kind == AssetKind::Ssh => {
                    let cmd = if b(&cfg, "sudo") { format!("sudo -n systemctl restart {service}")
                    } else { format!("systemctl restart {service}") };
                    done(format!("服务 {service} 已重启：{}", ssh_cmd(&ctx.state, a, &cmd).await?)) }
                Some(a) => fail(format!("{} 目标不支持服务重启（SSH/Docker/本机）", a.kind.as_str())), None => {
                    let cmd = { let c = s(&cfg, "command");
                        if c.is_empty() { format!("systemctl restart {service}") } else { c } };
                    done(local_cmd(&cmd, &cfg, &[]).await?) } } }
        "cert_check" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            let host = host.trim_start_matches("https://") .trim_start_matches("http://").split('/').next()
                .unwrap_or("").split(':').next().unwrap_or("").to_string();
            if host.is_empty() {
                // 退回连接配置里已登记的到期时间（没有则如实报错）
                if let Some(a) = &asset {
                    for key in ["cert_expires_at", "certExpiresAt", "expires_at"] {
                        if let Some(ts) = a.extra.get(key).and_then(|x| x.as_i64())
                            .or_else(|| a.extra.pointer(&format!("/config/{key}")) .and_then(|x| x.as_i64())) {
                            let days = (ts - now_secs()) / 86400;
                            let warn = u(&cfg, "warn_days", 14) as i64;
                            if days < warn {
                                return fail(format!("证书剩余 {days} 天，低于预警 {warn} 天")); }
                            return done(format!("证书剩余 {days} 天（连接登记值）")); } } }
                return Err("证书检查须填 host 或在连接中登记到期时间".into()); }
            let port = cfg.get("port").and_then(|x| x.as_u64())
                .or_else(|| target.get("port").and_then(|x| x.as_u64())) .unwrap_or(443);
            // 真 TLS 握手取证书：依赖系统 openssl（缺失如实报错，不编造到期日）
            let script = format!( "echo | openssl s_client -servername {h} -connect {h}:{port} \
                 2>/dev/null | openssl x509 -noout -enddate -subject", h = shell_quote(&host));
            let out = local_cmd(&script, &cfg, &[]).await .map_err(|e| format!("证书获取失败（需系统 openssl 且可达 {host}:{port}）：{e}"))?;
            let not_after = out.lines().find_map(|l| l.strip_prefix("notAfter=")) .ok_or_else(|| format!("未解析到证书到期时间：{out}"))?;
            let parsed = chrono::NaiveDateTime::parse_from_str( not_after.trim(), "%b %e %H:%M:%S %Y %Z")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str( not_after.trim(), "%b %d %H:%M:%S %Y %Z"))
                .map_err(|e| format!("证书日期解析失败 {not_after}：{e}"))?;
            let days = (parsed.and_utc().timestamp() - now_secs()) / 86400;
            let warn = u(&cfg, "warn_days", 14) as i64;
            if days < warn {
                return fail(format!("{host} 证书剩余 {days} 天（到期 {not_after}），\
                    低于预警 {warn} 天")); }
            done(format!("{host}:{port} 证书剩余 {days} 天（到期 {not_after}）\n{out}")) }
        "patrol" => {
            // 一键巡检：全部（或指定）连接探活 + 本机指标汇总落运行记录
            let assets = match &asset { Some(a) => vec![a.clone()], None => with_store_state(&ctx.state,
                    |st| st.list(None).map_err(friendly))?, };
            let mut lines = Vec::new();
            let mut offline = 0usize;
            for a in &assets {
                if ctx.cancelled() {
                    return Err(ActionFailure::cancelled("巡检已取消，未继续派发"));
                }
                match health_check_one_state(&ctx.state, a).await { Ok(h) => {
                        if h.status != "online" { offline += 1; }
                        lines.push(format!("{} {} {}ms", a.name, h.status, h.latency_ms.unwrap_or(0))); }
                    Err(e) => { offline += 1; lines.push(format!("{} 探活失败 {e}", a.name)); } } }
            let monitor = ctx.state.monitor.clone();
            if let Ok(Ok(sample)) = tokio::task::spawn_blocking(move || { monitor.sample_local(lm_monitor::SampleOptions {
                    include_processes: false, ..Default::default() }) }).await {
                lines.push(format!("本机 CPU {:.1}% 内存 {:.1}% 磁盘最高 {:.1}%", sample.cpu_usage_percent, sample.memory.used_percent,
                    sample.disks.iter().map(|d| d.used_percent) .fold(0.0f64, f64::max))); }
            let report = format!("巡检 {} 个连接，离线 {offline} 个\n{}", assets.len(), lines.join("\n"));
            if offline > 0 && !b(&cfg, "allow_offline") { return fail(report); }
            done(report) }
        "redis_bigkeys" => {
            let a = need_asset("Redis 大 key 分析")?;
            let pattern = { let p = s(&cfg, "pattern");
                if p.is_empty() { "*".into() } else { p } };
            let threshold = u(&cfg, "threshold_bytes", 1_048_576);
            let max_chunks = u(&cfg, "max_chunks", 50).clamp(1, 1000);
            let mut cursor = 0u64;
            let mut big: Vec<Value> = Vec::new();
            let mut scanned = 0u64;
            for _ in 0..max_chunks {
                if ctx.cancelled() {
                    return Err(ActionFailure::cancelled("大 key 分析已取消，未继续派发"));
                }
                let chunk = redis_big_keys_chunk(ctx.app.state::<AppState>(), a.clone(), pattern.clone(), cursor, 500).await?;
                cursor = chunk.get("cursor").and_then(|x| x.as_u64())
                    .or_else(|| chunk.get("next_cursor").and_then(|x| x.as_u64())) .unwrap_or(0);
                let items = chunk.get("keys").and_then(|x| x.as_array())
                    .or_else(|| chunk.get("items").and_then(|x| x.as_array())) .cloned().unwrap_or_default();
                scanned += items.len() as u64;
                for item in items {
                    let bytes = item.get("bytes").and_then(|x| x.as_u64())
                        .or_else(|| item.get("size").and_then(|x| x.as_u64()))
                        .or_else(|| item.get("memory").and_then(|x| x.as_u64())) .unwrap_or(0);
                    if bytes >= threshold { big.push(item); } }
                if cursor == 0 { break; } }
            big.sort_by(|x, y| y.get("bytes").and_then(|v| v.as_u64()) .cmp(&x.get("bytes").and_then(|v| v.as_u64())));
            let parsed = json!({ "scanned": scanned, "big_keys": big });
            let out = format!("扫描 {scanned} 个 key，大 key（≥{threshold} 字节）{} 个\n{}", big.len(), trunc(&parsed.to_string(), 4096));
            if b(&cfg, "fail_if_big") && !big.is_empty() { return fail(out); }
            Ok((out, extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "port_probe" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            let host = if host.is_empty() { asset.as_ref().and_then(|a| a.host.clone()).unwrap_or_default() } else { host };
            let port = cfg.get("port").and_then(|x| x.as_u64()) .or_else(|| target.get("port").and_then(|x| x.as_u64()))
                .or_else(|| asset.as_ref().and_then(|a| a.port).map(u64::from)) .unwrap_or(0);
            if host.is_empty() || port == 0 {
                return Err("端口探活须填 host 与 port".into()); }
            let timeout = std::time::Duration::from_secs(u(&cfg, "timeout_secs", 5).clamp(1, 60));
            let proto = s(&cfg, "protocol").to_lowercase();
            let t0 = std::time::Instant::now();
            if proto == "udp" {
                // UDP 无连接：发出探测包，有回应或 ICMP 不可达才可判定；
                // 超时无回应如实报「未知」并按失败处理（不假装在线）
                let sock = tokio::net::UdpSocket::bind("0.0.0.0:0").await .map_err(friendly)?;
                sock.connect((host.as_str(), port as u16)).await.map_err(friendly)?;
                sock.send(b"lmdesk-probe").await.map_err(friendly)?;
                let mut buf = [0u8; 64];
                match tokio::time::timeout(timeout, sock.recv(&mut buf)).await {
                    Ok(Ok(n)) => done(format!( "UDP {host}:{port} 有回应（{n} 字节，{}ms）", t0.elapsed().as_millis())),
                    Ok(Err(e)) => fail(format!("UDP {host}:{port} 不可达：{e}")), Err(_) => fail(format!(
                        "UDP {host}:{port} 超时无回应（状态未知，不假装在线）")), } } else {
                match tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host.as_str(), port as u16))).await {
                    Ok(Ok(_)) => done(format!("TCP {host}:{port} 可达（{}ms）", t0.elapsed().as_millis())),
                    Ok(Err(e)) => fail(format!("TCP {host}:{port} 不可达：{e}")),
                    Err(_) => fail(format!("TCP {host}:{port} 连接超时")), } } }
        "url" => url_action(ctx, step, target, &cfg).await,
        "disk_cleanup_safe" => disk_cleanup_safe_action(ctx, step, target, &cfg).await, "dns" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            if host.is_empty() { return Err("DNS 检查须填 host".into()); }
            let record = { let r = s(&cfg, "record_type");
                if r.is_empty() { "A".into() } else { r.to_uppercase() } };
            let values: Vec<String> = if record == "A" || record == "AAAA" {
                tokio::net::lookup_host((host.as_str(), 0)).await .map_err(|e| format!("DNS 解析失败 {host}：{e}"))?
                    .map(|a| a.ip().to_string()).collect() } else {
                // TXT/MX/CNAME 等走系统 nslookup（缺失如实报错）
                let out = local_cmd(&format!("nslookup -type={record} {}", shell_quote(&host)), &cfg, &[]).await
                    .map_err(|e| format!("nslookup 查询 {record} {host} 失败：{e}"))?;
                out.lines().map(str::trim).filter(|l| !l.is_empty()) .map(str::to_string).collect() };
            if values.is_empty() {
                return fail(format!("DNS {record} {host} 无记录")); }
            let expect = s(&cfg, "expect_contains");
            if !expect.is_empty() && !values.iter().any(|v| v.contains(&expect)) {
                return fail(format!("DNS {record} {host} = {}，未包含期望 {expect}", values.join(","))); }
            // 变化检测：与上次记录比对（schedule_state 持久化）
            let key = format!("dns:{}:{record}:{host}", ctx.schedule.id);
            let mut state_kv = kv_read(&ctx.state, "schedule_state");
            let prev = state_kv.pointer(&format!("/dns/{}", key.replace('/', "_"))) .cloned().unwrap_or(Value::Null);
            let current = json!(values);
            if let Some(obj) = state_kv.as_object_mut() {
                let dns = obj.entry("dns").or_insert_with(|| json!({})); dns[key.replace('/', "_")] = current.clone(); }
            kv_write(&ctx.state, "schedule_state", state_kv);
            if b(&cfg, "fail_on_change") && !prev.is_null() && prev != current {
                return fail(format!("DNS {record} {host} 已变化：{prev} -> {current}")); }
            done(format!("DNS {record} {host} = {}", values.join(", "))) }
        "notify" | "remind" => {
            let title = { let t = s(&cfg, "title");
                if t.is_empty() { ctx.schedule.name.clone() } else { t } };
            let text = { let t = s(&cfg, "text");
                if t.is_empty() { s(&cfg, "message") } else { t } };
            let level = { let l = s(&cfg, "level");
                if l.is_empty() { "info".into() } else { l } };
            let channels: Vec<String> = cfg.get("channels") .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)) .collect())
                .unwrap_or_else(|| vec!["feed".into(), "toast".into()]);
            send_channels(ctx, &channels, &cfg, &title, &text, &level).await?;
            done(format!("已通知（{}）：{title} {text}", channels.join(","))) }
        "report" => {
            let runs = with_store_state(&ctx.state, |st| st.task_list(None, None, 500).map_err(friendly)) .unwrap_or_default();
            let mine: Vec<&lm_core::TaskRecord> = runs.iter() .filter(|t| t.schedule_id == ctx.schedule.id).collect();
            // S15：Partial/Unknown 不计成功
            let ok = mine.iter().filter(|t| t.status == lm_core::TaskStatus::Completed).count();
            let health = with_store_state(&ctx.state, |st| st.health_list().map_err(friendly)).unwrap_or_default();
            let offline = health.iter().filter(|h| h.status != "online").count();
            let title = { let t = s(&cfg, "title");
                if t.is_empty() { format!("{} 报告", ctx.schedule.name) } else { t } };
            let text = format!("{title}\n任务「{}」历史运行 {} 次，成功 {} 次；\
                连接健康 {} 个，离线 {} 个；生成时间 {}", ctx.schedule.name, mine.len(), ok, health.len(), offline,
                vars.get("now").and_then(|x| x.as_str()).unwrap_or(""));
            let path = s(&cfg, "path");
            if !path.is_empty() {
                let p = crate::settings_backend::expand_home(&path);
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent); }
                std::fs::write(&p, &text).map_err(|e| format!("写报告失败：{e}"))?; }
            let _ = ctx.app.emit("schedule-feed", json!({ "title": title, "text": text, "level": "info",
                "schedule_id": ctx.schedule.id, "at": now_secs() })); done(text) }
        "approval" => {
            // S05：只有引擎层批准过的那一步才放行；并行组/未批准
            // 直接到达动作层一律拒绝，不假装「审批已通过」
            if ctx.approved_step_id().as_deref() == Some(s(step, "id").as_str())
                && !s(step, "id").is_empty() {
                done("审批已通过".into())
            } else {
                Err(ActionFailure::pre_dispatch(
                    "审批步未获批准（或位于并行组），未执行"))
            } }
        "condition" => {
            let expr = { let e = s(&cfg, "expr");
                if e.is_empty() { s(&cfg, "expression") } else { e } };
            if expr.is_empty() { return Err("条件步须填 expr".into()); }
            // expr 里的 {{}} 先渲染为字面量再求值，或直接用变量名求值
            let value = if expr.contains("{{") {
                let rendered = sl::render_template(&expr, &v) .map_err(|e| format!("条件渲染失败：{e}"))?;
                sl::eval_expr(&rendered, &v) .unwrap_or_else(|_| json!(rendered)) } else {
                sl::eval_expr(&expr, &v).map_err(|e| format!("条件求值失败：{e}"))? };
            if sl::truthy(&value) { done(format!("条件成立：{expr} = {value}")) } else { fail(format!("条件不成立：{expr} = {value}")) } }
        "loop" => {
            let inner = cfg.get("step").cloned() .or_else(|| cfg.get("inner").cloned())
                .ok_or("循环步须配置内层 step {action,config}")?;
            let items: Vec<Value> = if let Some(arr) = cfg.get("items") .and_then(|x| x.as_array()) { arr.clone() }
                else {
                    let count = u(&cfg, "count", 0).min(100); (0..count).map(|i| json!(i)).collect() };
            if items.len() > 100 { return Err("循环次数上限 100".into()); }
            let mut outputs = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                // S06/S07：每项派发前查取消；内层幂等键逐项派生区分
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(format!(
                        "循环已取消：已完成 {} 项，后续未执行", outputs.len())));
                }
                let mut iv = v.clone(); iv.insert("item".into(), item.clone()); iv.insert("index".into(), json!(idx));
                let mut inner_target = target.clone();
                if let Some(obj) = inner_target.as_object_mut() {
                    obj.insert("_idempotency_key".into(), json!(
                        derive_idempotency_key(&s(target, "_idempotency_key"),
                            &format!("loop:{idx}"))));
                }
                let (out, _) = run_action(ctx.clone(), inner.clone(), inner_target, iv).await
                    .map_err(|e| ActionFailure::new(
                        format!("循环第 {} 项失败：{}", idx + 1, e.message),
                        e.class))?; outputs.push(out); }
            done(format!("循环 {} 项完成\n{}", outputs.len(), trunc(&outputs.join("\n"), 4096))) }
        "subtask" => {
            if ctx.depth >= 5 { return Err("子任务递归深度上限 5".into()); }
            let sub_id = { let i = s(&cfg, "schedule_id");
                if i.is_empty() { s(&cfg, "task_id") } else { i } };
            if sub_id.is_empty() { return Err("子任务须填 schedule_id".into()); }
            if sub_id == ctx.schedule.id { return Err("子任务不能调用自己".into()); }
            let sub = with_store_state(&ctx.state, |st| st.schedule_get_resolved(&sub_id).map_err(friendly))?
                .ok_or_else(|| format!("子任务不存在：{sub_id}"))?;
            if !is_pipeline(&sub) {
                return Err("子任务须为流水线任务（旧格式任务请先升级）".into()); }
            // S14：子任务统一 enabled 检查 + 原子 claim（防重入），
            // 不再 save_task 裸跑；父取消则不派发子任务。
            if !sub.enabled {
                return Err(ActionFailure::pre_dispatch(format!(
                    "子任务「{}」已禁用，未执行", sub.name)));
            }
            if ctx.cancelled() {
                return Err(ActionFailure::cancelled("运行已取消，子任务未派发"));
            }
            let mut sub_task = make_task(&sub, &format!("subtask:{}", ctx.run_id)); sub_task.parent_id = ctx.run_id.clone();
            sub_task.status = lm_core::TaskStatus::Queued;
            let sub_policies = spec_of(&sub).get("policies").cloned().unwrap_or_else(|| json!({}));
            match try_claim_run(&ctx.state, &sub_task,
                s(&sub_policies, "overlap") == "parallel") {
                Ok(lm_core::ScheduleClaim::Claimed) => {}
                Ok(lm_core::ScheduleClaim::ActiveExists(_)) =>
                    return Err(ActionFailure::no_effect(format!(
                        "子任务「{}」已有运行在进行，按防重入未重复执行", sub.name))),
                Err(e) => return Err(ActionFailure::pre_dispatch(format!(
                    "子任务启动占位持久化失败，拒绝启动：{e}"))),
            }
            let sub_id2 = sub_task.id.clone();
            // S14：带祖先持锁进子任务（同锁重入借用、不重复占 permit）
            Box::pin(execute_pipeline_child(ctx.app.clone(), ctx.state.clone(),
                sub_task, sub, format!("subtask:{}", ctx.run_id),
                cfg.get("variables").cloned().unwrap_or_else(|| json!({})),
                ctx.depth + 1, ctx.held_locks())).await;
            let finished = with_store_state(&ctx.state, |st| st.task_get(&sub_id2).map_err(friendly))?.unwrap_or_default_task();
            // S15：只有 Completed 算子任务成功；Partial/Unknown 不标 ok
            if finished.status == lm_core::TaskStatus::Completed {
                done(format!("子任务完成（{}）：{}", finished.status.as_str(), trunc(&finished.log, 2048)))
            } else if finished.status == lm_core::TaskStatus::Paused {
                Err(ActionFailure::applied(format!(
                    "子任务等待审批，父任务终止；批准子任务后请手动重跑（子运行 {sub_id2}）")))
            } else if finished.status == lm_core::TaskStatus::Unknown {
                Err(ActionFailure::unknown(format!(
                    "子任务结果未知，请核对：{}", finished.error)))
            } else {
                fail(format!("子任务{}：{}", finished.status.label(), finished.error)) } }
        "js_script" | "python" => {
            // 真解释器执行（node/python3），隔离环境+变量经 LM_VARS 传入；
            // 解释器缺失如实报错。非沙箱：与本地命令同权限，危险步走预授权门禁。
            let vars_json = Value::Object(v.clone()).to_string();
            let (program, args): (String, Vec<String>) = if action == "js_script" {
                let prog = { let p = s(&cfg, "node_path");
                    if p.is_empty() { "node".into() } else { p } }; (prog, vec!["-e".into(), body.clone()]) } else {
                let prog = { let p = s(&cfg, "python_path");
                    if p.is_empty() {
                        if cfg!(windows) { "python".into() } else { "python3".into() } } else { p } };
                (prog, vec!["-c".into(), body.clone()]) };
            if body.trim().is_empty() { return Err("脚本内容为空".into()); }
            let mut cmd = tokio::process::Command::new(&program);
            cmd.args(&args).env_clear().kill_on_drop(true) .env("LM_VARS", &vars_json);
            for k in ["PATH", "HOME", "LANG", "TMPDIR", "SystemRoot", "windir"] {
                if let Ok(val) = std::env::var(k) { cmd.env(k, val); } }
            let cwd = s(&cfg, "cwd");
            if !cwd.is_empty() { cmd.current_dir(crate::settings_backend::expand_home(&cwd)); }
            let out = cmd.output().await.map_err(|e| format!( "启动 {program} 失败（本机未安装或路径不对）：{e}"))?;
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            let err = String::from_utf8_lossy(&out.stderr).into_owned();
            if !err.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&err); }
            if out.status.success() {
                let parsed: Value = serde_json::from_str(text.trim()) .unwrap_or(Value::Null);
                Ok((text.clone(), extract_from(step, &text, &parsed, &Default::default()))) } else {
                fail(format!("{program} 退出码 {:?}\n{text}", out.status.code())) } }
        other => fail(format!("未知动作：{other}")), } }) }
trait DefaultTask { fn unwrap_or_default_task(self) -> lm_core::TaskRecord; }
impl DefaultTask for Option<lm_core::TaskRecord> {
    fn unwrap_or_default_task(self) -> lm_core::TaskRecord {
        self.unwrap_or_else(|| lm_core::TaskRecord::new("pipeline", "")) } }

#[cfg(test)]
#[path = "schedule_exec_tests.rs"]
mod auto_audit_tests;
