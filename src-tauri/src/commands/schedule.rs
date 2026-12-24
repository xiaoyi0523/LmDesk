//! 定时任务大模块命令层：dry-run/历史/日历/下次时间/模板/导入导出/
//! 版本/回收站/审批/心跳/事件触发/健康分/回放/全局变量，及通知渠道、
//! 触发器运行时（文件/连接/指标/心跳/webhook 监听）、执行 URL 与
//! disk_cleanup_safe 动作。版本/回收站/模板/全局变量/触发状态经
//! guard_state KV 加密存。新命令时间戳为毫秒 epoch；Schedule 本体秒。
use crate::*; use lm_core::schedule_logic as sl; use serde_json::{json, Map, Value};
use std::collections::HashMap as StdHashMap; use std::sync::{Mutex as StdMutex, OnceLock};

// S03 前后端契约（Tauri 默认 camelCase 映射，前端按此传参）：
// schedule_import{jsonText}、schedule_global_vars_set{variables}、
// schedule_runs{taskId,limit}（taskId 空串=全部，不传 null）、
// schedule_approve{runId,approved}、schedule_replay{runId}、
// schedule_template_save{taskId,name}、schedule_rollback{id,version}、
// schedule_calendar{from,to}、schedule_next_runs{expr,n}。
/// 区分「任务不存在」与「存储读取失败」：队列消费（S17）不能把
/// 读取失败一律当删除 ack 掉。
/// 执行入口取回密钥的 schedule（SecretRef 还原）；展示路径用
/// schedule_list 引用形态，不经此函数。
pub(crate) fn find_schedule_opt(state: &AppState, id: &str)
    -> Result<Option<lm_core::Schedule>, String> {
    with_store_state(state, |st| st.schedule_get_resolved(id).map_err(friendly)) }
fn find_schedule(state: &AppState, id: &str) -> Result<lm_core::Schedule, String> {
    find_schedule_opt(state, id)?.ok_or_else(|| "定时任务不存在".to_string()) }
/// S20：task_list 无 schedule_id 参数且单查上限 1000，全局取 1000
/// 再过滤会让低频任务历史消失。按 8 种状态分别下推查询（每状态
/// 最近 1000）再合并去重排序，窗口扩大到至多 8000 且走状态过滤；
/// 真正的 SQL schedule_id 下推需 lm-core 新接口（不在本文件范围）。
pub(crate) fn all_schedule_runs(state: &AppState) -> Vec<lm_core::TaskRecord> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for status in ["queued", "running", "paused", "completed", "partial",
        "failed", "cancelled", "unknown"] {
        let rows = with_store_state(state, |st| {
            st.task_list(None, Some(status), 1000).map_err(friendly)
        }).unwrap_or_default();
        for r in rows {
            if r.source == "schedule" && seen.insert(r.id.clone()) {
                out.push(r);
            }
        }
    }
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at)
        .then_with(|| b.id.cmp(&a.id)));
    out }
pub(crate) fn filter_schedule_runs(runs: Vec<lm_core::TaskRecord>,
    schedule_id: &str, limit: usize) -> Vec<lm_core::TaskRecord> {
    runs.into_iter().filter(|t| t.source == "schedule"
        && (schedule_id.is_empty() || t.schedule_id == schedule_id))
        .take(limit.max(1)).collect() }
fn schedule_runs_of(state: &AppState, schedule_id: &str, limit: usize)
    -> Vec<lm_core::TaskRecord> {
    filter_schedule_runs(all_schedule_runs(state), schedule_id, limit) }
// ---------- schedule_state 原子按键更新（S13/S11/S17/S18 共用） ----------
// 旧实现整份 KV 读-改-写 + 进程内缓存，fire_trigger 写 cooldown
// 会被 trigger_tick 尾部旧 kv 整体覆盖。现在每次只改目标键路径，
// R04：guard_state_update 在 BEGIN IMMEDIATE 内原子读-改-写
// （独立版本列 + 条件 UPDATE），跨进程真 CAS；进程内锁仅串行化
// 本进程更新。失败把 Err 抛给调用方感知。
fn schedule_state_lock() -> &'static StdMutex<()> {
    static LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| StdMutex::new(())) }
pub(crate) fn update_schedule_state<T>(state: &AppState,
    f: impl FnOnce(&mut Value) -> T) -> Result<T, String> {
    let _guard = schedule_state_lock().lock()
        .unwrap_or_else(|e| e.into_inner());
    // R04：读-改-写在同一 BEGIN IMMEDIATE 内（guard_state_update），
    // 跨进程靠 DB 写锁 + 条件 UPDATE，不再文本判断冲突重试。
    let mut f = Some(f);
    with_store_state(state, |st| {
        st.guard_state_update("schedule_state", |root| {
            if !root.is_object() { *root = json!({}); }
            f.take().expect("update closure once")(root)
        }).map(|(out, _)| out).map_err(friendly)
    }) }
/// 只写一个键路径（如 ["metric","{id}:0"]），不覆盖其他键。
pub(crate) fn state_set_path(state: &AppState, path: &[&str], value: Value)
    -> Result<(), String> {
    update_schedule_state(state, |root| set_path_value(root, path, value.clone())) }
pub(crate) fn set_path_value(root: &mut Value, path: &[&str], value: Value) {
    if path.is_empty() { *root = value; return; }
    if !root.is_object() { *root = json!({}); }
    let mut cur = root;
    for key in &path[..path.len() - 1] {
        let obj = cur.as_object_mut().expect("object");
        cur = obj.entry((*key).to_string()).or_insert_with(|| json!({}));
        if !cur.is_object() { *cur = json!({}); }
    }
    cur.as_object_mut().expect("object")
        .insert(path[path.len() - 1].to_string(), value); }
// ---------- S09 导入消毒 / S11 occurrence 唯一键（纯函数可测） ----------
pub(crate) fn strip_preauthorized(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("preauthorized");
            for child in map.values_mut() { strip_preauthorized(child); }
        }
        Value::Array(arr) => {
            for child in arr { strip_preauthorized(child); }
        }
        _ => {}
    } }
/// 导入一律落 disabled 草稿且不继承预授权：外部模板不能自带
/// 可执行授权，用户审查后手动启用才生效。
pub(crate) fn sanitize_imported(mut sch: lm_core::Schedule)
    -> lm_core::Schedule {
    sch.enabled = false;
    sch.last_run_at = 0;
    sch.next_run_at = 0;
    strip_preauthorized(&mut sch.payload);
    // R03：导入不继承密钥原值也不继承 SecretRef（引用指向源库
    // 记录），标密字段置空待用户重新填写。
    sch.payload = sl::strip_secrets(&sch.payload).0;
    // 旧式导入无动作字段时补「仅提醒」草稿，不静默丢任务
    if sch.payload.get("action").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
        if !sch.payload.is_object() { sch.payload = json!({}); }
        sch.payload["action"] = json!("remind");
    }
    sch }
/// R10：skip slot 原子登记到 schedule_occurrences 表（唯一键
/// + cursor 同事务）；已登记返回 false。run slot 的登记与
/// run stub/queue 同事务，见 schedule_gate::start_pipeline_run_occurrence。
pub(crate) fn claim_occurrence(state: &AppState, schedule_id: &str,
    scheduled_at: i64, status: &str) -> Result<bool, String> {
    let status = if status == "skipped_running" { "skipped" } else { status };
    match with_store_state(state, |st| st.occurrence_register(
        schedule_id, scheduled_at, status, None, None,
        process_owner(), RUN_LEASE_SECS, true, now_secs())
        .map_err(friendly))? {
        lm_core::OccurrenceRegister::Claimed => Ok(true),
        lm_core::OccurrenceRegister::AlreadyExists { .. } => Ok(false),
        lm_core::OccurrenceRegister::ActiveExists(_) => Ok(false),
    } }
pub(crate) fn occurrence_cursor(state: &AppState, schedule_id: &str) -> i64 {
    with_store_state(state, |st| st.occurrence_cursor(schedule_id)
        .map_err(friendly)).unwrap_or(0) }
/// 枚举 (base, now] 内全部计划时刻（保留 scheduled_at 身份），
/// cap 截断时返回 truncated=true 供调用方按 missed 策略收敛。
pub(crate) fn enumerate_slots(schedule: &lm_core::Schedule, base: i64,
    now: i64, cap: usize) -> (Vec<i64>, bool) {
    let mut slots = Vec::new();
    let mut cursor = base;
    loop {
        match schedule.next_run(cursor) {
            Some(t) if t <= now => {
                if slots.len() >= cap { return (slots, true); }
                slots.push(t);
                cursor = t;
            }
            _ => return (slots, false),
        }
    } }
pub(crate) fn missed_policy_of(schedule: &lm_core::Schedule) -> &'static str {
    let miss = schedule.spec()
        .and_then(|sp| sp.pointer("/policies/miss"))
        .and_then(|v| v.as_str()).unwrap_or("");
    match miss {
        "skip" => "skip",
        "latest" => "latest",
        "all" => "all",
        _ => match schedule.missed {
            lm_core::task_center::MissedPolicy::Skip => "skip",
            lm_core::task_center::MissedPolicy::RunOnce => "latest",
            lm_core::task_center::MissedPolicy::RunAll => "all",
        },
    } }
/// 把到期 slot 分成要跑/要跳过：正常 tick 全跑（上限 100，超出
/// 合并跳过并登记）；missed（启动/睡眠恢复/陈旧 slot）按策略
/// skip 全跳、latest 只跑最后一个、all 跑最近 100 个。
pub(crate) fn select_slots(slots: Vec<i64>, missed_mode: bool,
    policy: &str) -> (Vec<i64>, Vec<i64>) {
    const MAX_RUN: usize = 100;
    if slots.is_empty() { return (Vec::new(), Vec::new()); }
    if !missed_mode {
        if slots.len() <= MAX_RUN { return (slots, Vec::new()); }
        let skip = slots[..slots.len() - MAX_RUN].to_vec();
        return (slots[slots.len() - MAX_RUN..].to_vec(), skip);
    }
    match policy {
        "skip" => (Vec::new(), slots),
        "all" => {
            if slots.len() <= MAX_RUN { (slots, Vec::new()) }
            else {
                let skip = slots[..slots.len() - MAX_RUN].to_vec();
                (slots[slots.len() - MAX_RUN..].to_vec(), skip)
            }
        }
        _ => {
            let last = *slots.last().expect("non-empty");
            (vec![last], slots[..slots.len() - 1].to_vec())
        }
    } }
// ---------- 版本 / 回收站钩子（schedule_upsert/delete 命令调用） ----------
pub(crate) fn record_version_before_save(state: &AppState, incoming: &lm_core::Schedule) {
    if incoming.id.trim().is_empty() { return; }
    let Ok(old) = find_schedule(state, &incoming.id) else { return; };
    // core 版：事务化 + 版本号最大+1 + 快照只存 SecretRef 形态
    let _ = with_store_state(state, |st| st.schedule_record_version(
        &old, incoming, "保存前版本").map_err(friendly)); }
pub(crate) fn record_trash(state: &AppState, schedule: &lm_core::Schedule) {
    let _ = with_store_state(state, |st| st.schedule_record_trash(schedule)
        .map_err(friendly)); }
pub(crate) fn validate_dep_cycle(state: &AppState, incoming: &lm_core::Schedule) -> Result<(), String> {
    let mut schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    schedules.retain(|x| x.id != incoming.id); schedules.push(incoming.clone());
    let mut edges: StdHashMap<String, Vec<String>> = StdHashMap::new();
    for sch in &schedules {
        if let Some(spec) = sch.spec() {
            let deps = spec.get("dependencies").and_then(|v| v.as_array()) .map(|ds| ds.iter().map(|d| s(d, "task_id"))
                    .filter(|x| !x.is_empty()).collect()) .unwrap_or_default(); edges.insert(sch.id.clone(), deps); } }
    if let Some(cycle) = sl::find_cycle(&edges) {
        return Err(format!("任务依赖成环，禁止保存：{}", cycle.join(" -> "))); }
    Ok(()) }
// ---------- dry-run / 历史 / 日历 / 下次时间 ----------
#[tauri::command]
pub(crate) fn schedule_dry_run(state: State<'_, AppState>, schedule: lm_core::Schedule) -> Result<Value, String> {
    let mut warnings = Vec::new();
    if let Err(e) = schedule.validate() { warnings.push(e); }
    if let Err(e) = validate_dep_cycle(state.inner(), &schedule) { warnings.push(e); }
    // 输入可能是引用形态（编辑已保存任务）：先取回再预览，
    // 预览输出仍经 strip_secrets+redact，不回显原值。
    let mut schedule = schedule;
    match with_store_state(state.inner(), |st| st.resolve_secret_refs(
        &schedule.payload).map_err(friendly)) {
        Ok(payload) => schedule.payload = payload,
        Err(e) => warnings.push(format!("密钥引用取回失败：{e}")),
    }
    let spec = spec_of(&schedule);
    let mut vars = global_vars(state.inner());
    if let Some(v) = spec.get("variables") {
        for (k, val) in sl::parse_variables(v) { vars.insert(k, val); } }
    for (k, val) in builtin_vars_pub(&schedule) { vars.insert(k, val); }
    let assets = with_store_state(state.inner(), |st| st.list(None).map_err(friendly)).unwrap_or_default();
    let targets: Vec<Value> = spec.get("targets").and_then(|v| v.as_array()) .cloned().unwrap_or_default().iter().map(|t| {
            let asset_id = s(t, "asset_id");
            let exists = asset_id.is_empty() || assets.iter() .any(|a| lm_core::safety::normalize_id(&a.id)
                    == lm_core::safety::normalize_id(&asset_id)); json!({ "type": s(t, "type"), "label": s(t, "label"),
                "asset_id": asset_id, "exists": exists }) }).collect();
    for t in &targets {
        if t["exists"] == json!(false) { warnings.push(format!("目标缺失：连接 {}", t["asset_id"])); } }
    let steps: Vec<Value> = spec.get("steps").and_then(|v| v.as_array()) .cloned().unwrap_or_default().iter().map(|step| {
            let cfg = step.get("config").cloned().unwrap_or_else(|| json!({}));
            let preview = sl::render_value(&cfg, &vars) .map(|v| {
                    let (clean, _) = sl::strip_secrets(&v); lm_core::guard::redact_str(&clean.to_string()) })
                .unwrap_or_else(|e| format!("变量渲染失败：{e}"));
            let action = s(step, "action"); json!({ "id": s(step, "id"), "name": s(step, "name"),
                "action": action, "condition": s(step, "condition"), "parallel_group": s(step, "parallel_group"),
                "danger": sl::danger_of(&action), "is_write": sl::is_write_action(&action),
                "preview": preview.chars().take(1000).collect::<String>() }) }).collect();
    let mut next = Vec::new();
    let mut cursor = now_secs();
    let mut probe = schedule.clone(); probe.enabled = true;
    for _ in 0..5 {
        match probe.next_run(cursor) { Some(t) => { next.push(t * 1000); cursor = t; }
            None => break, } }
    Ok(json!({ "ok": warnings.is_empty(), "warnings": warnings, "kind": schedule.kind, "targets": targets, "steps": steps,
        "next_runs": next, "note": "dry-run 只校验与预览，不真执行；密钥已剥离显示" })) }
fn builtin_vars_pub(schedule: &lm_core::Schedule) -> Map<String, Value> {
    let now = now_secs();
    let local = now + i64::from(schedule.tz_offset_minutes) * 60;
    let dt = chrono::DateTime::from_timestamp(local, 0) .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap());
    let mut m = Map::new(); m.insert("now".into(), json!(dt.format("%Y-%m-%d %H:%M:%S").to_string()));
    m.insert("date".into(), json!(dt.format("%Y-%m-%d").to_string())); m.insert("timestamp".into(), json!(now));
    m.insert("task".into(), json!({ "name": schedule.name, "id": schedule.id }));
    m.insert("run".into(), json!({ "id": "dry-run" })); m.insert("trigger".into(), json!({ "reason": "dry_run" }));
    m.insert("target".into(), json!({ "name": "", "type": "local",
        "host": "", "port": null, "asset_id": "", "container": "" })); m }
fn run_shape(r: &lm_core::TaskRecord) -> Value {
    let detail = r.payload.get("run_detail").cloned() .unwrap_or_else(|| json!({}));
    let waiting = !detail.get("waiting_approval") .map(|v| v.is_null()).unwrap_or(true);
    let status = if waiting && r.status == lm_core::TaskStatus::Paused { "awaiting_approval".to_string()
    } else { r.status.as_str().to_string() };
    let mut steps = Vec::new();
    if let Some(arr) = detail.get("steps").and_then(|v| v.as_array()) {
        for step in arr {
            let targets = step.get("targets").and_then(|v| v.as_array()) .cloned().unwrap_or_default();
            if targets.is_empty() { steps.push(json!({ "id": step["step_id"], "name": step["name"],
                    "action": step["action"], "status": step["status"], "duration_ms": step["duration_ms"], "target_label": "",
                    "output": "", "error": "", "targets": [] })); } else {
                for t in &targets { steps.push(json!({ "id": step["step_id"], "name": step["name"], "action": step["action"],
                        "status": t["status"], "duration_ms": step["duration_ms"],
                        "target_label": t["target"],
                        "output": json!(lm_core::guard::redact_str(
                            t["output"].as_str().unwrap_or(""))),
                        "error": json!(lm_core::guard::redact_str(
                            t["error"].as_str().unwrap_or(""))),
                        "targets": targets })); } } } }
    json!({ "id": r.id, "task_id": r.schedule_id, "task_name": r.title,
        "trigger": detail.get("trigger").cloned().unwrap_or_else(|| json!("")),
        "status": status, "started_at": r.started_at * 1000, "finished_at": r.finished_at * 1000,
        "duration_ms": if r.finished_at > r.started_at { (r.finished_at - r.started_at) * 1000 } else { 0 },
        "summary": lm_core::guard::redact_str(&r.log)
            .chars().take(500).collect::<String>(),
        "error": lm_core::guard::redact_str(&r.error), "steps": steps }) }
#[tauri::command]
pub(crate) fn schedule_runs(state: State<'_, AppState>, task_id: String, limit: usize) -> Result<Vec<Value>, String> {
    Ok(schedule_runs_of(state.inner(), &task_id, limit.min(500)).iter() .map(run_shape).collect()) }
#[tauri::command]
pub(crate) fn schedule_calendar(state: State<'_, AppState>, from: i64, to: i64)
    -> Result<Vec<Value>, String> {
    let (from_s, to_s) = if from > 100_000_000_000 { (from / 1000, to / 1000) } else { (from, to) };
    if to_s <= from_s { return Err("日历范围无效（to 须大于 from）".into()); }
    let schedules = with_store_state(state.inner(), |st| st.schedule_list().map_err(friendly))?;
    let mut events = Vec::new();
    for sch in schedules.iter().filter(|x| x.enabled) {
        let spec = spec_of(sch);
        let mut cursor = from_s - 1;
        let mut mine = Vec::new();
        for _ in 0..200 {
            match sch.next_run(cursor) { Some(t) if t < to_s => { mine.push(json!({ "task_id": sch.id, "name": sch.name,
                        "at": t * 1000, "kind": sch.kind, "enabled": sch.enabled, "important": spec.get("important")
                            .and_then(|v| v.as_bool()).unwrap_or(false), "group": s(&spec, "group") })); cursor = t; }
                _ => break, } }
        // S20：每任务 200 次上限截断必须带提示数据，前端据此
        // 显示「高频任务仅展示前 200 次」，不能让月视图假装为空
        let truncated = mine.len() >= 200
            && sch.next_run(cursor).map(|t| t < to_s).unwrap_or(false);
        for e in &mut mine {
            e["truncated"] = json!(truncated);
            e["notice"] = json!(if truncated {
                "该任务在此范围内执行次数超过 200，仅展示前 200 次"
            } else { "" });
        }
        events.extend(mine); }
    events.sort_by_key(|e| e["at"].as_i64().unwrap_or(0)); Ok(events) }
#[tauri::command]
pub(crate) fn schedule_next_runs(expr: String, n: usize)
    -> Result<Vec<i64>, String> {
    let off = i64::from(lm_core::task_center::system_tz_offset_minutes()) * 60;
    let runs = sl::cron_next_runs_naive(&expr, now_secs() + off, n.min(100))?;
    Ok(runs.into_iter().map(|t| (t - off) * 1000).collect()) }
// ---------- 模板 / 导入导出 ----------
fn template_desc(t: &Value) -> String {
    let steps = t.pointer("/payload/spec/steps").and_then(|v| v.as_array()) .map(|ss| ss.iter().map(|st| s(st, "name"))
            .collect::<Vec<_>>().join(" → ")) .unwrap_or_default();
    let kind = s(t, "kind");
    let when = match kind.as_str() { "daily" => format!("每天 {:02}:{:02}",
            t["hour"].as_u64().unwrap_or(0), t["minute"].as_u64().unwrap_or(0)),
        "cron" => t.pointer("/payload/spec/schedule/cron") .and_then(|v| v.as_str()).unwrap_or("").to_string(), _ => kind, };
    if steps.is_empty() { when } else { format!("{when} · {steps}") } }
#[tauri::command]
pub(crate) fn schedule_templates(state: State<'_, AppState>)
    -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    if let Some(arr) = sl::builtin_templates().as_array() {
        for (i, t) in arr.iter().enumerate() { out.push(json!({ "id": format!("builtin-{i}"), "name": t["name"],
                "desc": template_desc(t), "builtin": true, "schedule": { "kind": t["kind"], "hour": t["hour"],
                    "minute": t["minute"], "payload": t["payload"] } })); } }
    let user = kv_read(state.inner(), "schedule_templates");
    if let Some(arr) = user.get("items").and_then(|v| v.as_array()) {
        for (i, t) in arr.iter().enumerate() { out.push(json!({ "id": format!("user-{i}"), "name": t["name"],
                "desc": template_desc(t), "builtin": false, "schedule": { "kind": t["kind"], "hour": t["hour"],
                    "minute": t["minute"], "cron_expr": t["cron_expr"], "interval_minutes": t["interval_minutes"],
                    "weekday": t["weekday"],
                    "payload": sl::strip_secrets(&t["payload"]).0 } })); } }
    Ok(out) }
#[tauri::command]
pub(crate) fn schedule_template_save(state: State<'_, AppState>, task_id: String, name: String) -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &task_id)?;
    let item = json!({ "name": if name.trim().is_empty() { schedule.name.clone() } else { name },
        "kind": schedule.kind, "builtin": false, "created_at": now_secs() * 1000,
        // 模板不带密钥原值也不带 SecretRef，套用后重新填写
        "payload": sl::strip_secrets(&schedule.payload).0,
        "cron_expr": schedule.cron_expr, "interval_minutes": schedule.interval_minutes,
        "hour": schedule.hour, "minute": schedule.minute, "weekday": schedule.weekday });
    let item_for_kv = item.clone();
    with_store_state(state.inner(), |st| st.guard_state_update(
        "schedule_templates", |kv| {
            if !kv.is_object() { *kv = json!({}); }
            if let Some(obj) = kv.as_object_mut() {
                let list = obj.entry("items")
                    .or_insert_with(|| json!([]));
                if let Some(arr) = list.as_array_mut() {
                    arr.push(item_for_kv);
                }
            }
        }).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "schedule_template_save",
        lm_core::AuditResult::Completed, &task_id, "任务另存为模板"); Ok(item) }
#[tauri::command]
pub(crate) fn schedule_export(state: State<'_, AppState>, ids: Vec<String>)
    -> Result<String, String> {
    let schedules = with_store_state(state.inner(), |st| st.schedule_list().map_err(friendly))?;
    let chosen: Vec<&lm_core::Schedule> = schedules.iter() .filter(|x| ids.is_empty() || ids.contains(&x.id)).collect();
    let mut stripped_all = Vec::new();
    let mut tasks = Vec::new();
    let mut crontab = String::new();
    for sch in &chosen {
        let raw = serde_json::to_value(sch).unwrap_or(Value::Null);
        let (clean, stripped) = sl::strip_secrets(&raw);
        for p in stripped { stripped_all.push(format!("{}:{p}", sch.name)); }
        tasks.push(clean);
        if sch.kind == "cron" {
            if let Some(spec) = sch.spec() {
                if let Some(step) = spec.pointer("/steps/0") {
                    if s(step, "action") == "local_command" {
                        let cmd = step.pointer("/config/command") .and_then(|v| v.as_str()).unwrap_or("");
                        if !cmd.is_empty() { crontab.push_str(&sl::to_crontab_line( &sch.name, &sch.cron_expr(), cmd)); } } } }
        } }
    audit_event(state.inner(), "schedule", "schedule_export", lm_core::AuditResult::Completed, "",
        &format!("导出 {} 个定时任务（密钥已剥离 {} 处）", tasks.len(), stripped_all.len()));
    Ok(json!({ "format": "lmdesk-schedule", "version": 1, "exported_at": now_secs() * 1000, "tasks": tasks, "crontab": crontab,
        "stripped_secrets": stripped_all, "note": "密钥不导出，导入后需重新填写" }).to_string()) }
#[tauri::command]
pub(crate) fn schedule_import(state: State<'_, AppState>, json_text: String)
    -> Result<Value, String> {
    let text = json_text.trim();
    let mut imported = Vec::new();
    let mut errors = Vec::new();
    let existing: Vec<String> = with_store_state(state.inner(), |st| st.schedule_list().map_err(friendly)).unwrap_or_default()
        .iter().map(|x| x.id.clone()).collect();
    let save_one = |sch: lm_core::Schedule, imported: &mut Vec<Value>, errors: &mut Vec<String>| {
        // S09：导入默认 disabled 草稿、不继承 preauthorized
        let mut sch = sanitize_imported(sch);
        if sch.id.is_empty() || existing.contains(&sch.id) { sch.id = lm_core::TaskRecord::new("pipeline", "").id; }
        match validate_dep_cycle(state.inner(), &sch) .and_then(|_| with_store_state(state.inner(),
                |st| st.schedule_upsert(sch.clone()).map_err(friendly))) { Ok(saved) => imported.push(json!({ "id": saved.id,
                "name": saved.name, "enabled": saved.enabled, "draft": true })), Err(e) => errors.push(format!("{}：{e}", sch.name)), } };
    if text.starts_with('{') || text.starts_with('[') {
        let parsed: Value = serde_json::from_str(text) .map_err(|e| format!("导入 JSON 解析失败：{e}"))?;
        let items: Vec<Value> = if let Some(arr) = parsed.as_array() { arr.clone()
        } else if let Some(arr) = parsed.get("tasks").and_then(|v| v.as_array()) { arr.clone() } else { vec![parsed] };
        for item in items {
            match serde_json::from_value::<lm_core::Schedule>(item) { Ok(sch) => save_one(sch, &mut imported, &mut errors),
                Err(e) => errors.push(format!("任务格式无效：{e}")), } } } else {
        for (cron, command, name) in sl::parse_crontab(text) {
            let sch: lm_core::Schedule = serde_json::from_value(json!({ "name": if name.is_empty() {
                    command.chars().take(30).collect::<String>() } else { name },
                "kind": "cron", "cron_expr": cron, "enabled": false, "payload": { "action": "pipeline", "spec": {
                    "group": "crontab 导入", "targets": [{ "type": "local", "label": "本机" }],
                    "steps": [{ "id": "s1", "name": "本地命令", "action": "local_command", "config": { "command": command },
                        "condition": "success", "timeout_secs": 600, "retry_count": 0 }],
                    "triggers": [{ "type": "time", "config": {} }], "schedule": { "cron": cron }, "policies": {},
                    "variables": {}, "dependencies": [] } } })) .map_err(|e| e.to_string())?;
            save_one(sch, &mut imported, &mut errors); }
        if imported.is_empty() && errors.is_empty() { errors.push("未识别到 crontab 行或 JSON 任务".into()); } }
    audit_event(state.inner(), "schedule", "schedule_import", lm_core::AuditResult::Completed, "",
        &format!("导入 {} 个定时任务（均为 disabled 草稿、未继承预授权），失败 {} 个", imported.len(), errors.len()));
    Ok(json!({ "imported": imported.len(), "tasks": imported, "errors": errors,
        "note": "导入任务默认为已禁用草稿且不继承预授权，审查目标与动作后手动启用；导出时剥离的密钥需重新填写" })) }
// ---------- 版本 / 回收站 / 审批 / 心跳 / 事件 / 健康 / 回放 / 全局变量 ----------
#[tauri::command]
pub(crate) fn schedule_versions(state: State<'_, AppState>, id: String)
    -> Result<Vec<Value>, String> {
    let kv = kv_read(state.inner(), "schedule_versions"); Ok(kv.get(&id).and_then(|v| v.as_array()).cloned().unwrap_or_default()
        .iter().map(|e| json!({ "version": e["version"], "at": e["at"].as_i64().unwrap_or(0) * 1000,
            "note": e.get("note").cloned() .unwrap_or_else(|| json!("保存前版本")),
            "schedule": sl::strip_secrets(&e["schedule"]).0 })).collect()) }
#[tauri::command]
pub(crate) fn schedule_rollback(state: State<'_, AppState>, id: String, version: u64) -> Result<lm_core::Schedule, String> {
    let kv = kv_read(state.inner(), "schedule_versions");
    let entry = kv.get(&id).and_then(|v| v.as_array()) .and_then(|arr| arr.iter()
            .find(|e| e["version"].as_u64() == Some(version))) .cloned().ok_or_else(|| format!("版本 {version} 不存在"))?;
    let mut sch: lm_core::Schedule = serde_json::from_value( entry["schedule"].clone()).map_err(|e| e.to_string())?;
    sch.id = id.clone();
    // S09：恢复历史版本不直接启用，落 disabled 待用户审查后开启
    sch.enabled = false;
    record_version_before_save(state.inner(), &sch);
    let saved = with_store_state(state.inner(), |st| st.schedule_upsert(sch).map_err(friendly))?;
    purge_pending_queue(state.inner(), &saved.id);
    audit_event(state.inner(), "schedule", "schedule_rollback", lm_core::AuditResult::Completed, &id,
        &format!("定时任务回滚到版本 {version}（已禁用，审查后手动启用）")); Ok(saved) }
#[tauri::command]
pub(crate) fn schedule_trash_list(state: State<'_, AppState>)
    -> Result<Vec<Value>, String> {
    let kv = kv_read(state.inner(), "schedule_trash");
    Ok(kv.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() .iter().map(|e| json!({
            "deleted_at": e["deleted_at"].as_i64().unwrap_or(0) * 1000,
            "schedule": sl::strip_secrets(&e["schedule"]).0 })).collect()) }
#[tauri::command]
pub(crate) fn schedule_trash_restore(state: State<'_, AppState>, id: String)
    -> Result<lm_core::Schedule, String> {
    let kv = kv_read(state.inner(), "schedule_trash");
    let entry = kv.get("items").and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|e|
            e.pointer("/schedule/id").and_then(|v| v.as_str())
                == Some(id.as_str())).cloned())
        .ok_or_else(|| "回收站中无此任务".to_string())?;
    let mut sch: lm_core::Schedule =
        serde_json::from_value(entry["schedule"].clone())
            .map_err(|e| e.to_string())?;
    // S09：回收站恢复不直接启用；先落库成功再移出回收站，
    // upsert 失败时回收站副本不丢
    sch.enabled = false;
    let saved = with_store_state(state.inner(), |st| st.schedule_upsert(sch).map_err(friendly))?;
    // 原子移除回收站条目（guard_state_update 同事务读-改-写）
    let _ = with_store_state(state.inner(), |st| st.guard_state_update(
        "schedule_trash", |kv| {
            if let Some(arr) = kv.get_mut("items")
                .and_then(|v| v.as_array_mut()) {
                arr.retain(|e| e.pointer("/schedule/id")
                    .and_then(|v| v.as_str()) != Some(id.as_str()));
            }
        }).map_err(friendly));
    purge_pending_queue(state.inner(), &saved.id);
    audit_event(state.inner(), "schedule", "schedule_trash_restore", lm_core::AuditResult::Completed, &id,
        "定时任务从回收站恢复（已禁用，审查后手动启用）");
    Ok(saved) }
fn save_task_pub(state: &AppState, task: &lm_core::TaskRecord) {
    // R10：guarded CAS 写，取消/未知/终态不被旧状态覆盖
    let _ = save_task(state, task); }
#[tauri::command]
pub(crate) fn schedule_approve<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, run_id: String, approved: bool)
    -> Result<lm_core::TaskRecord, String> {
    let mut task = with_store_state(state.inner(), |st| st.task_get(&run_id).map_err(friendly))?
        .ok_or_else(|| "运行记录不存在".to_string())?;
    let waiting = task.payload.pointer("/run_detail/waiting_approval") .cloned().unwrap_or(Value::Null);
    if waiting.is_null() || task.status != lm_core::TaskStatus::Paused {
        return Err("该运行不在等待审批状态".into()); }
    let schedule = find_schedule(state.inner(), &task.schedule_id)?; audit_event(state.inner(), "schedule", "schedule_approve",
        if approved { lm_core::AuditResult::Completed }
        else { lm_core::AuditResult::Cancelled }, &run_id, &format!("任务「{}」审批{}", schedule.name,
            if approved { "通过" } else { "拒绝" }));
    if !approved {
        // S05 拒绝也走 CAS：与另一窗口的批准竞争时只有一个生效
        let claimed = with_store_state(state.inner(), |st| st.task_transition_status_owned(
            &run_id, lm_core::TaskStatus::Paused, lm_core::TaskStatus::Failed,
            process_owner(), now_secs())
            .map_err(friendly))?;
        if !claimed { return Err("该运行已被其他窗口处理，不再等待审批".into()); }
        task.status = lm_core::TaskStatus::Failed; task.finished_at = now_secs(); task.error = "审批被拒绝，流水线终止".into();
        task.detail = String::new();
        if let Some(obj) = task.payload.as_object_mut() { obj["run_detail"]["waiting_approval"] = Value::Null; }
        save_task_pub(state.inner(), &task);
        let _ = with_store_state(state.inner(), |st| st.occurrence_finish(
            &run_id, "failed").map_err(friendly));
        let _ = app.emit("schedule-run-finished", json!({ "run_id": task.id, "schedule_id": schedule.id,
            "status": "failed", "error": task.error }));
        return Ok(task); }
    // R03：resume.vars 落库是 SecretRef，审批恢复显式取回原值；
    // task 本体保持引用形态落库/返回，密钥不进历史与日志。
    let resolved_task = with_store_state(state.inner(), |st| st.task_get_resolved(&run_id).map_err(friendly))?
        .ok_or_else(|| "运行记录不存在".to_string())?;
    let resume_json = resolved_task.payload.pointer("/run_detail/resume") .cloned().unwrap_or_else(|| json!({}));
    let mut vars: Map<String, Value> = resume_json.get("vars") .and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for (k, v) in global_vars(state.inner()) { vars.entry(k).or_insert(v); }
    let resume = Resume { start_index: resume_json["step_index"].as_u64().unwrap_or(0) as usize, vars,
        results: resume_json.get("results").and_then(|v| v.as_array()) .cloned().unwrap_or_default(),
        prev_ok: resume_json["prev_ok"].as_bool().unwrap_or(true),
        any_failed: resume_json["any_failed"].as_bool().unwrap_or(false),
        approved_step: resume_json["step_index"].as_u64().map(|n| n as usize), };
    // R11 原子转换：多窗口重复审批只有一个能把 paused 切到 running
    let claimed = with_store_state(state.inner(), |st| st.task_transition_status_owned(
        &run_id, lm_core::TaskStatus::Paused, lm_core::TaskStatus::Running,
        process_owner(), now_secs())
        .map_err(friendly))?;
    if !claimed { return Err("该运行已被其他窗口处理，不再等待审批".into()); }
    task.status = lm_core::TaskStatus::Running;
    task.detail = String::new(); save_task_pub(state.inner(), &task);
    let task2 = task.clone();
    let st = state.inner().clone(); tauri::async_runtime::spawn(async move {
        execute_pipeline(app, st, task2, schedule, "approval".into(), json!({}), Some(resume), 0, false).await; }); Ok(task) }
#[tauri::command]
pub(crate) fn schedule_heartbeat(state: State<'_, AppState>, id: String, token: String) -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &id)?;
    let spec = spec_of(&schedule);
    let expected = spec.get("triggers").and_then(|v| v.as_array())
        .and_then(|ts| ts.iter().find(|t| s(t, "type") == "heartbeat"))
        .map(|t| s(t.get("config").unwrap_or(&Value::Null), "token")) .unwrap_or_default();
    if !expected.is_empty() && token != expected {
        return Err("心跳 token 不匹配".into()); }
    // S17：心跳落盘失败要感知并报错，不能假装已记录
    let now = now_secs();
    state_set_path(state.inner(), &["heartbeat", &id],
        json!({ "last_ping": now, "alerted_for": 0, "registered_at": now }))
        .map_err(|e| format!("心跳记录失败：{e}"))?;
    Ok(json!({ "ok": true, "id": id, "at": now * 1000 })) }
#[tauri::command]
pub(crate) fn schedule_trigger_event<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, kind: String, payload: Value)
    -> Result<Value, String> {
    let fired = fire_feed_event(&app, state.inner(), &kind, &payload); Ok(json!({ "fired": fired, "kind": kind })) }
#[tauri::command]
pub(crate) fn schedule_health(state: State<'_, AppState>)
    -> Result<Value, String> {
    let schedules = with_store_state(state.inner(), |st| st.schedule_list().map_err(friendly))?;
    let mut per_task = Vec::new();
    let mut all_stats = Vec::new();
    let mut scores = Vec::new();
    // S20：一次按状态合并取回再按任务分组，不再每任务重复读全局列表
    let all_runs = all_schedule_runs(state.inner());
    for sch in &schedules {
        let runs = filter_schedule_runs(all_runs.clone(), &sch.id, 100);
        let stats: Vec<sl::RunStat> = runs.iter().map(|r| sl::RunStat {
            status: r.status.as_str().into(), started_at: r.started_at,
            finished_at: r.finished_at, error: r.error.clone() }).collect(); all_stats.extend(stats.clone());
        let health = sl::health_score(&stats);
        if let Some(score) = health["score"].as_f64() { scores.push(score); }
        let mut trend: Vec<i64> = runs.iter().take(20) .map(|r| if r.finished_at > r.started_at {
                (r.finished_at - r.started_at) * 1000 } else { 0 }).collect(); trend.reverse();
        per_task.push(json!({ "id": sch.id, "name": sch.name, "score": health["score"], "success_rate": health["success_rate"],
            "avg_ms": health["avg_duration_ms"], "trend": trend, "last_status": health["last_status"],
            "last_error": health["last_error"], "enabled": sch.enabled })); }
    let now = now_secs();
    let mut heat: std::collections::BTreeMap<(i64, i64), u64> = std::collections::BTreeMap::new();
    let mut heat_truncated: Vec<String> = Vec::new();
    for sch in schedules.iter().filter(|x| x.enabled) {
        let off = i64::from(sch.tz_offset_minutes) * 60;
        let mut cursor = now;
        let mut counted = 0usize;
        for _ in 0..200 {
            match sch.next_run(cursor) { Some(t) if t < now + 7 * 86400 => {
                    let local = t + off;
                    let day = (local.div_euclid(86400) + 4).rem_euclid(7);
                    let hour = local.rem_euclid(86400) / 3600; *heat.entry((day, hour)).or_default() += 1; cursor = t; counted += 1; }
                _ => break, } }
        if counted >= 200 && sch.next_run(cursor)
            .map(|t| t < now + 7 * 86400).unwrap_or(false) {
            heat_truncated.push(sch.id.clone());
        } }
    let clusters: Vec<Value> = sl::failure_clusters(&all_stats).iter()
        .map(|c| json!({ "kind": c["category"], "label": c["category"],
            "count": c["count"], "sample": c["sample"] })).collect(); Ok(json!({ "score": if scores.is_empty() { Value::Null }
            else { json!((scores.iter().sum::<f64>()
                / scores.len() as f64).round()) }, "tasks": per_task, "heatmap": heat.iter().map(|((day, hour), count)| json!({
            "day": day, "hour": hour, "count": count })).collect::<Vec<_>>(), "clusters": clusters,
        "heatmap_notice": if heat_truncated.is_empty() { "" }
            else { "部分高频任务热力图仅统计未来 7 天内前 200 次" },
        "heatmap_truncated": !heat_truncated.is_empty(),
        "heatmap_truncated_tasks": heat_truncated })) }
#[tauri::command]
pub(crate) fn schedule_replay<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, run_id: String)
    -> Result<lm_core::TaskRecord, String> {
    let run = with_store_state(state.inner(), |st| st.task_get(&run_id).map_err(friendly))?
        .ok_or_else(|| "运行记录不存在".to_string())?;
    let schedule = find_schedule(state.inner(), &run.schedule_id)?;
    let mut extra = Map::new();
    if let Some(vars) = run.payload.pointer("/run_detail/variables") .and_then(|v| v.as_object()) {
        for (k, v) in vars {
            let text = v.as_str().unwrap_or("");
            // 标密变量展示值是 ***，回放不拿掩码覆盖已解析的密钥变量
            if text == "***" { continue; }
            extra.insert(k.clone(),
                serde_json::from_str(text).unwrap_or_else(|_| json!(text))); } }
    audit_event(state.inner(), "schedule", "schedule_replay", lm_core::AuditResult::Completed, &run_id, "用历史输入变量回放重跑");
    Ok(start_pipeline_run(app, state.inner().clone(), &schedule, &format!("replay:{run_id}"), Value::Object(extra), true)) }
/// 从运行记录识别失败的（步骤下标 -> 失败目标下标集）。
/// 旧记录没有 run_detail 时返回空——调用方必须报错，绝不退化整任务重跑。
pub(crate) fn failed_step_targets(run_payload: &Value)
    -> Vec<(usize, Vec<usize>)> {
    let mut out = Vec::new();
    let Some(steps) = run_payload.pointer("/run_detail/steps")
        .and_then(|v| v.as_array()) else { return out };
    for (i, step) in steps.iter().enumerate() {
        let mut idxs = Vec::new();
        if let Some(targets) = step.get("targets").and_then(|v| v.as_array()) {
            for t in targets {
                let status = t.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if matches!(status, "failed" | "timeout") {
                    if let Some(idx) = t.get("target_index")
                        .and_then(|v| v.as_u64()) { idxs.push(idx as usize); }
                }
            }
        }
        if !idxs.is_empty() { out.push((i, idxs)); }
    }
    out
}
/// 裁剪 spec：只保留失败步骤，步骤目标只留失败目标（step.config.targets
/// 优先，其次 spec.targets 写回该步）。其余步骤/成功目标不重跑。
pub(crate) fn retry_spec_of(spec: &Value, failed: &[(usize, Vec<usize>)])
    -> Option<Value> {
    let steps = spec.get("steps").and_then(|v| v.as_array())?;
    let spec_targets = spec.get("targets").and_then(|v| v.as_array())
        .cloned().unwrap_or_default();
    let mut kept = Vec::new();
    for (step_idx, target_idxs) in failed {
        let mut step = steps.get(*step_idx)?.clone();
        let own = step.pointer("/config/targets").and_then(|v| v.as_array())
            .cloned().unwrap_or_else(|| spec_targets.clone());
        let subset: Vec<Value> = target_idxs.iter()
            .filter_map(|i| own.get(*i).cloned()).collect();
        if subset.is_empty() { return None; }
        if !step["config"].is_object() { step["config"] = json!({}); }
        step["config"]["targets"] = Value::Array(subset);
        kept.push(step);
    }
    if kept.is_empty() { return None; }
    let mut out = spec.clone();
    out["steps"] = Value::Array(kept);
    Some(out)
}
/// 只重试失败目标（场景链阶段 1）：首页失败卡/运行中心/历史共用。
/// 识别不了失败目标（旧记录无详情）明确报错，不整任务重跑。
#[tauri::command]
pub(crate) fn schedule_retry_failed<R: tauri::Runtime>(app: tauri::AppHandle<R>,
    state: State<'_, AppState>, run_id: String)
    -> Result<lm_core::TaskRecord, String> {
    let run = with_store_state(state.inner(), |st| st.task_get(&run_id).map_err(friendly))?
        .ok_or_else(|| "运行记录不存在".to_string())?;
    let failed = failed_step_targets(&run.payload);
    if failed.is_empty() {
        return Err("这次运行没有可识别的失败目标（旧记录可能没有步骤详情），已拒绝整任务重跑；请在运行中心核对后手动运行".into());
    }
    let schedule = find_schedule(state.inner(), &run.schedule_id)?;
    let spec = retry_spec_of(&spec_of(&schedule), &failed)
        .ok_or_else(|| "任务定义已变更，失败目标对不上当前步骤/目标，已拒绝重试".to_string())?;
    audit_event(state.inner(), "schedule", "schedule_retry_failed",
        lm_core::AuditResult::Completed, &run_id,
        &format!("只重试失败目标：{} 个步骤", failed.len()));
    Ok(start_pipeline_run_with_spec(app, state.inner().clone(), &schedule,
        &format!("retry:{run_id}"), json!({}), spec))
}
#[tauri::command]
pub(crate) fn schedule_global_vars_get(state: State<'_, AppState>)
    -> Result<Vec<Value>, String> {
    let raw = kv_read(state.inner(), "schedule_global_vars");
    let mut out = Vec::new();
    if let Some(obj) = raw.get("variables").and_then(|v| v.as_object()) .or_else(|| raw.as_object()) {
        for (k, v) in obj {
            let secret = v.get("secret").and_then(|x| x.as_bool()) .unwrap_or(false); out.push(json!({ "key": k,
                "value": if secret { json!("") }
                    else { v.get("value").cloned() .unwrap_or_else(|| v.clone()) }, "secret": secret })); } }
    out.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str())); Ok(out) }
#[tauri::command]
pub(crate) fn schedule_global_vars_set(state: State<'_, AppState>, variables: Value) -> Result<Vec<Value>, String> {
    let incoming = variables.get("variables").cloned().unwrap_or(variables);
    let normalized: Map<String, Value> = if let Some(arr) = incoming.as_array() { arr.iter().filter_map(|item| {
            let key = item.get("key").and_then(|v| v.as_str())?.to_string();
            Some((key, json!({ "value": item.get("value").cloned() .unwrap_or(Value::Null),
                "secret": item.get("secret").cloned() .unwrap_or_else(|| json!(false)) }))) }).collect()
    } else if let Some(obj) = incoming.as_object() { obj.clone() } else {
        return Err("全局变量须为 [{key,value,secret}] 或对象".into()); };
    let old = kv_read(state.inner(), "schedule_global_vars");
    let old_vars = old.get("variables").and_then(|v| v.as_object()) .cloned().unwrap_or_default();
    // R03：标密全局变量原值进 task_secrets，KV 只留 SecretRef；
    // 空值回存保留已有引用（不回显原值的编辑约定）。
    let mut out = Map::new();
    let mut keep_refs = std::collections::HashSet::new();
    for (k, v) in &normalized {
        let secret = v.get("secret").and_then(|x| x.as_bool()).unwrap_or(false);
        let value = v.get("value").cloned().unwrap_or_else(|| v.clone());
        if secret {
            let empty = value.is_null()
                || value.as_str().map(|x| x.is_empty()).unwrap_or(false);
            if empty {
                if let Some(old_ref) = old_vars.get(k)
                    .and_then(|o| o.get("secret_ref"))
                    .and_then(|r| r.as_str()) {
                    keep_refs.insert(old_ref.to_string());
                    out.insert(k.clone(), json!({ "value": "",
                        "secret": true, "secret_ref": old_ref }));
                    continue;
                }
                // 旧形态明文在加密 KV 里：空值回存时迁入 secret 表
                if let Some(old_value) = old_vars.get(k)
                    .and_then(|o| o.get("value")).cloned()
                    .filter(|x| !x.is_null()
                        && !x.as_str().map(|t| t.is_empty()).unwrap_or(false)) {
                    let ref_id = with_store_state(state.inner(), |st| st.secret_put(
                        "global", "schedule_global_vars",
                        &format!("variables.{k}"), &old_value)
                        .map_err(friendly))?;
                    keep_refs.insert(ref_id.clone());
                    out.insert(k.clone(), json!({ "value": "",
                        "secret": true, "secret_ref": ref_id }));
                    continue;
                }
                out.insert(k.clone(), json!({ "value": "",
                    "secret": true }));
            } else {
                let ref_id = with_store_state(state.inner(), |st| st.secret_put(
                    "global", "schedule_global_vars",
                    &format!("variables.{k}"), &value).map_err(friendly))?;
                keep_refs.insert(ref_id.clone());
                out.insert(k.clone(), json!({ "value": "",
                    "secret": true, "secret_ref": ref_id }));
            }
        } else {
            out.insert(k.clone(), json!({ "value": value, "secret": false }));
        }
    }
    let out_len = out.len();
    with_store_state(state.inner(), |st| {
        st.guard_state_set("schedule_global_vars",
            json!({ "variables": out }), None).map_err(friendly)?;
        st.secret_prune_owner("global", "schedule_global_vars",
            &keep_refs).map_err(friendly)?;
        Ok::<(), String>(())
    })?;
    audit_event(state.inner(), "schedule", "schedule_global_vars_set", lm_core::AuditResult::Completed, "",
        &format!("全局变量更新 {out_len} 个（密钥分离加密存、不回显）")); schedule_global_vars_get(state) }
// ---------- 通知渠道 ----------
/// 系统通知标题/正文模板：{{task.name}} {{status}} {{error}}
/// {{duration}} {{run.id}}，未知变量原样保留不编造。
pub(crate) fn render_notify_template(tpl: &str, vars: &[(&str, String)]) -> String {
    let mut out = tpl.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}
fn trunc_pub(text: &str) -> String { lm_core::guard::redact_str(text).chars().take(500).collect() }
pub(crate) async fn send_channels<R: tauri::Runtime>(ctx: &Ctx<R>, channels: &[String], cfg: &Value,
    title: &str, text: &str, level: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for ch in channels {
        let r = match ch.as_str() { "feed" => {
                let _ = ctx.app.emit("schedule-feed", json!({ "title": title, "text": text, "level": level,
                    "schedule_id": ctx.schedule.id, "run_id": ctx.run_id, "at": now_secs() * 1000 })); Ok(()) }
            "toast" => {
                let _ = ctx.app.emit("schedule-toast", json!({ "title": title, "text": text, "level": level,
                    "schedule_id": ctx.schedule.id, "run_id": ctx.run_id })); Ok(()) }
            "webhook" => {
                // 任务自带地址优先；留空用设置页「Webhook 默认地址」，
                // 再空回退告警面板的全局 webhook_config。
                let url = { let u = s(cfg, "webhook_url");
                    if u.is_empty() { global_setting_str(&ctx.state,
                        "setting:general/Webhook/默认地址") } else { u } };
                if url.is_empty() { webhook_notify(&ctx.state, &json!({ "event": "schedule_notify", "title": title,
                        "text": lm_core::guard::redact_str(text), "level": level, "schedule_id": ctx.schedule.id,
                        "at": now_secs() })).await.map(|_| ()) } else { post_webhook(&url, b(cfg, "allow_private"), &json!({
                        "title": title, "text": lm_core::guard::redact_str(text), "level": level, "at": now_secs() })).await } }
            "system" => {
                // 系统通知参数：policies.notify.system（开关/仅失败/声音/
                // 点击跳转）或 notify 动作 config 的 system_* 扁平字段；
                // 标题/正文模板已在 notify_result 渲染进 system_title/body。
                let sys = cfg.get("system").cloned().unwrap_or_else(|| json!({}));
                let enabled = sys.get("enabled").and_then(|v| v.as_bool())
                    .unwrap_or_else(|| cfg.get("system_enabled")
                        .and_then(|v| v.as_bool()).unwrap_or(true));
                let only_failure = sys.get("only_failure").and_then(|v| v.as_bool())
                    .unwrap_or_else(|| b(cfg, "system_only_failure"));
                let failed = cfg.get("_failed").and_then(|v| v.as_bool())
                    .unwrap_or(level != "info");
                // 全局「禁止系统通知」开关（设置页/顶栏）：后端直发也须
                // 尊重，禁止期间只进应用内；截止时刻过期自动恢复。
                let prohibited = {
                    let on = read_global_setting(&ctx.state,
                        "setting:general/系统通知/禁止系统通知")
                        .map(|v| v.trim() == "true").unwrap_or(false);
                    let until = read_global_setting(&ctx.state,
                        "setting:general/系统通知/禁止截止")
                        .and_then(|v| v.trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    on && (until == 0 || now_secs() * 1000 < until)
                };
                if prohibited || !enabled || (only_failure && !failed) { Ok(()) } else {
                    let sound = sys.get("sound").and_then(|v| v.as_bool())
                        .unwrap_or_else(|| b(cfg, "system_sound"));
                    let jump = sys.get("target").and_then(|v| v.as_str())
                        .unwrap_or_else(|| cfg.get("system_target")
                            .and_then(|v| v.as_str()).unwrap_or("run"));
                    let target = match jump {
                        "schedule" => json!({ "kind": "open-schedule",
                            "taskId": ctx.schedule.id }),
                        "home" => json!({ "kind": "home" }),
                        "none" => Value::Null,
                        _ => json!({ "kind": "open-run",
                            "taskId": ctx.schedule.id, "runId": ctx.run_id }),
                    };
                    let t = s(cfg, "system_title");
                    let bd = s(cfg, "system_body");
                    crate::commands::notify::send_system_notification(&ctx.app,
                        &crate::commands::notify::SystemNotify {
                            title: if t.is_empty() { title } else { &t },
                            body: if bd.is_empty() { text } else { &bd },
                            sound, target })
                } }
            "email" => {
                // 统一配置：设置页全局 SMTP 为底，任务只覆盖收件人；
                // 旧任务自带 host 等字段非空时回退用旧配置，不丢。
                let email = cfg.get("email").cloned().unwrap_or_else(|| json!({}));
                let resolved = resolve_mail_config(&email,
                    &global_mail_config(&ctx.state));
                smtp_send(&resolved, title, text).await }
            other => Err(format!("未知通知渠道：{other}")), };
        if let Err(e) = r { errors.push(format!("{ch}: {e}")); } }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("；")) } }
async fn post_webhook(url: &str, allow_private: bool, payload: &Value)
    -> Result<(), String> {
    match lm_ai::local_web::fetch_url_risk_resolved(url) { lm_ai::local_web::FetchRisk::Block(reason) => return Err(reason),
        lm_ai::local_web::FetchRisk::Private(_) if !allow_private => {
            return Err("Webhook 为内网地址，需显式 allow_private".into()); }
        _ => {} }
    let client = reqwest::Client::builder() .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none()) .build().map_err(friendly)?;
    let resp = client.post(url).json(payload).send().await.map_err(friendly)?;
    if resp.status().is_success() { Ok(()) }
    else { Err(format!("Webhook HTTP {}", resp.status())) } }
// ---------- 邮件通知统一配置 ----------
// 设置页「邮件通知」为全局 SMTP：非密字段存 setting: 键，密码走
// task_secrets 加密分离存储（secret_put，owner=global/mail_notify），
// 绝不进 setting 明文/前端镜像。任务通知策略勾邮件时默认用全局，
// 只可覆盖收件人；旧任务自带 host/port/from/username/password/
// encryption 非空时按字段回退旧配置（兼容迁移，不丢已配任务）。
pub(crate) fn global_setting_str(state: &AppState, key: &str) -> String {
    read_global_setting(state, key).map(|raw| {
        let raw = raw.trim();
        serde_json::from_str::<Value>(raw).ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| raw.trim_matches('"').to_string())
    }).unwrap_or_default().trim().to_string()
}
fn mail_password_ref() -> String {
    lm_core::secret_refs::secret_ref_for("global", "mail_notify", "password")
}
fn global_mail_password(state: &AppState) -> String {
    with_store_state(state, |st| st.secret_get_by_ref(&mail_password_ref())
        .map_err(friendly)).ok().flatten()
        .and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}
pub(crate) fn global_mail_config(state: &AppState) -> Value {
    let g = |name: &str| global_setting_str(state,
        &format!("setting:general/邮件通知/{name}"));
    let port = g("SMTP 端口").parse::<u64>().unwrap_or(0);
    json!({ "host": g("SMTP 服务器"), "port": port,
        "encryption": g("加密方式"), "username": g("账号"),
        "password": global_mail_password(state),
        "from": g("发件人"), "to": g("默认收件人") })
}
/// 全局为底、任务覆盖：收件人恒可覆盖；SMTP 字段（host/port/from/
/// username/password/encryption/tls）仅当任务自带 host 非空时才
/// 覆盖（旧任务回退读取），否则用全局——防旧 emptySpec 默认
/// port=25 之类占位值把全局 465 顶掉。
pub(crate) fn resolve_mail_config(task: &Value, global: &Value) -> Value {
    let mut out = if global.is_object() { global.clone() } else { json!({}) };
    let task_has_host = !s(task, "host").is_empty();
    if let (Some(dst), Some(src)) = (out.as_object_mut(), task.as_object()) {
        for (k, v) in src {
            if k != "to" && !task_has_host { continue; }
            let nonempty = match v {
                Value::String(x) => !x.trim().is_empty(),
                Value::Number(n) => n.as_u64().map(|x| x > 0).unwrap_or(false),
                Value::Bool(b) => *b,
                _ => false,
            };
            if nonempty { dst.insert(k.clone(), v.clone()); }
        }
    }
    out
}
#[tauri::command]
pub(crate) fn mail_notify_status(state: State<AppState>) -> Result<Value, String> {
    let cfg = global_mail_config(state.inner());
    Ok(json!({ "has_password": !s(&cfg, "password").is_empty(),
        "configured": !s(&cfg, "host").is_empty() }))
}
#[tauri::command]
pub(crate) fn mail_notify_password_set(state: State<AppState>,
    password: String) -> Result<(), String> {
    if password.is_empty() { return Err("SMTP 密码不能为空".into()); }
    with_store_state(state.inner(), |st| st.secret_put(
        "global", "mail_notify", "password", &json!(password))
        .map(|_| ()).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "mail_password_set",
        lm_core::AuditResult::Completed, "", "SMTP 密码已加密保存（不回显）");
    Ok(())
}
#[tauri::command]
pub(crate) fn mail_notify_password_clear(state: State<AppState>)
    -> Result<(), String> {
    with_store_state(state.inner(), |st| st.secret_prune_owner(
        "global", "mail_notify", &std::collections::HashSet::new())
        .map(|_| ()).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "mail_password_clear",
        lm_core::AuditResult::Completed, "", "SMTP 密码已清除");
    Ok(())
}
#[tauri::command]
pub(crate) async fn mail_notify_test(state: State<'_, AppState>,
    to: Option<String>) -> Result<String, String> {
    let mut cfg = global_mail_config(state.inner());
    if let Some(t) = to.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
        cfg["to"] = json!(t);
    }
    if s(&cfg, "host").is_empty() {
        return Err("尚未配置 SMTP 服务器，请先在设置页「邮件通知」填写".into());
    }
    smtp_send(&cfg, "LmDesk 测试邮件",
        "这是一封 LmDesk 邮件通知测试邮件，收到说明统一配置已通。").await?;
    audit_event(state.inner(), "schedule", "mail_notify_test",
        lm_core::AuditResult::Completed, "", "测试邮件已发送");
    Ok(format!("测试邮件已发送到 {}", s(&cfg, "to")))
}
/// 加密方式归一：encryption=ssl/starttls/none；旧 tls=true 按端口
/// 推断（587 STARTTLS，其余 SSL 直连）；未配时按端口推断
/// （465 SSL、587 STARTTLS、其余明文）。
pub(crate) fn mail_encryption(cfg: &Value, port: u16) -> &'static str {
    match s(cfg, "encryption").to_ascii_lowercase().as_str() {
        "ssl" | "tls" => "ssl",
        "starttls" => "starttls",
        "none" | "plain" => "none",
        _ if b(cfg, "tls") => if port == 587 { "starttls" } else { "ssl" },
        _ => match port { 465 => "ssl", 587 => "starttls", _ => "none" },
    }
}
fn smtp_tls_connector() -> Result<tokio_rustls::TlsConnector, String> {
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("SMTP TLS 配置失败：{e}"))?
        .with_root_certificates(roots).with_no_client_auth();
    Ok(tokio_rustls::TlsConnector::from(std::sync::Arc::new(config)))
}
async fn smtp_tls_upgrade(stream: tokio::net::TcpStream, host: &str)
    -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| format!("SMTP 服务器名无效：{host}"))?;
    tokio::time::timeout(std::time::Duration::from_secs(15),
        smtp_tls_connector()?.connect(name, stream)).await
        .map_err(|_| "SMTP TLS 握手超时".to_string())?
        .map_err(|e| format!("SMTP TLS 握手失败：{e}"))
}
/// SMTP 会话（AUTH LOGIN）：greeting 已读时 expect_greeting=false
/// （STARTTLS 升级后服务端不再发 greeting）。
async fn smtp_session<S>(stream: S, cfg: &Value, subject: &str, body: &str,
    expect_greeting: bool) -> Result<(), String>
where S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let clean = |x: &str| x.replace(['\r', '\n'], " ").trim().to_string();
    let to_list: Vec<String> = s(cfg, "to").split([',', ';'])
        .map(|x| clean(x)).filter(|x| !x.is_empty()).collect();
    let from = { let f = clean(&s(cfg, "from"));
        if f.is_empty() { "lmdesk@localhost".into() } else { f } };
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = tokio::io::BufReader::new(reader).lines();
    async fn expect<R: tokio::io::AsyncBufRead + Unpin>(
        lines: &mut tokio::io::Lines<R>, codes: &[&str]) -> Result<String, String> {
        let mut last; loop {
            let line = tokio::time::timeout(std::time::Duration::from_secs(15),
                lines.next_line()).await
                .map_err(|_| "SMTP 响应超时".to_string())?
                .map_err(friendly)?.ok_or("SMTP 连接被关闭")?; last = line;
            if last.len() >= 4 && last.as_bytes()[3] == b' ' { break; }
            if last.len() < 4 { break; } }
        if codes.iter().any(|c| last.starts_with(c)) { Ok(last) }
        else { Err(format!("SMTP 响应异常：{last}")) } }
    macro_rules! send { ($cmd:expr) => {{
        writer.write_all(format!("{}\r\n", $cmd).as_bytes()).await
            .map_err(friendly)?; }}; }
    if expect_greeting { expect(&mut lines, &["220"]).await?; }
    send!("EHLO lmdesk"); expect(&mut lines, &["250"]).await?;
    let user = s(cfg, "username");
    if !user.is_empty() {
        let enc = |x: &str| b64_encode(x.as_bytes()); send!("AUTH LOGIN");
        expect(&mut lines, &["334"]).await?; send!(enc(&user));
        expect(&mut lines, &["334"]).await?;
        send!(enc(&s(cfg, "password"))); expect(&mut lines, &["235"]).await?; }
    send!(format!("MAIL FROM:<{from}>")); expect(&mut lines, &["250"]).await?;
    for to in &to_list {
        send!(format!("RCPT TO:<{to}>"));
        expect(&mut lines, &["250", "251"]).await?;
    }
    send!("DATA"); expect(&mut lines, &["354"]).await?;
    // 正文点填充：行首 '.' 双写，避免提前结束 DATA
    let stuffed = body.replace('\r', "").split('\n')
        .map(|l| if l.starts_with('.') { format!(".{l}") } else { l.to_string() })
        .collect::<Vec<_>>().join("\r\n");
    send!(format!("From: {from}\r\nTo: {}\r\nSubject: {}\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n.",
        to_list.join(", "), clean(subject), stuffed));
    expect(&mut lines, &["250"]).await?; send!("QUIT"); Ok(())
}
/// SMTP 发送：明文 / SSL 直连 / STARTTLS 三种加密，AUTH LOGIN。
async fn smtp_send(cfg: &Value, subject: &str, body: &str) -> Result<(), String> {
    let host = s(cfg, "host");
    if host.is_empty() || s(cfg, "to").is_empty() {
        return Err("邮件渠道未配置：请在设置页「邮件通知」填写 SMTP 服务器与默认收件人（任务可覆盖收件人）".into()); }
    let port = cfg.get("port").and_then(|v| v.as_u64())
        .filter(|p| *p > 0).unwrap_or(25) as u16;
    let encryption = mail_encryption(cfg, port);
    let stream = tokio::time::timeout(std::time::Duration::from_secs(15),
        tokio::net::TcpStream::connect((host.as_str(), port))).await
        .map_err(|_| "SMTP 连接超时".to_string())?
        .map_err(|e| format!("SMTP 连接失败：{e}"))?;
    match encryption {
        "ssl" => {
            let tls = smtp_tls_upgrade(stream, &host).await?;
            smtp_session(tls, cfg, subject, body, true).await
        }
        "starttls" => {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
            let (reader, mut writer) = stream.into_split();
            let mut lines = tokio::io::BufReader::new(reader).lines();
            async fn expect(lines: &mut tokio::io::Lines<
                tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>>,
                codes: &[&str]) -> Result<(), String> {
                let mut last; loop {
                    let line = tokio::time::timeout(
                        std::time::Duration::from_secs(15), lines.next_line()).await
                        .map_err(|_| "SMTP 响应超时".to_string())?
                        .map_err(friendly)?.ok_or("SMTP 连接被关闭")?; last = line;
                    if last.len() >= 4 && last.as_bytes()[3] == b' ' { break; }
                    if last.len() < 4 { break; } }
                if codes.iter().any(|c| last.starts_with(c)) { Ok(()) }
                else { Err(format!("SMTP 响应异常：{last}")) } }
            expect(&mut lines, &["220"]).await?;
            writer.write_all(b"EHLO lmdesk\r\n").await.map_err(friendly)?;
            expect(&mut lines, &["250"]).await?;
            writer.write_all(b"STARTTLS\r\n").await.map_err(friendly)?;
            expect(&mut lines, &["220"]).await?;
            let reader = lines.into_inner().into_inner();
            let stream = reader.reunite(writer)
                .map_err(|_| "SMTP 连接状态异常".to_string())?;
            let tls = smtp_tls_upgrade(stream, &host).await?;
            smtp_session(tls, cfg, subject, body, false).await
        }
        _ => smtp_session(stream, cfg, subject, body, true).await,
    }
}
pub(crate) async fn notify_result<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState,
    schedule: &lm_core::Schedule, spec: &Value, task: &lm_core::TaskRecord) {
    let notify = spec.pointer("/policies/notify").cloned() .unwrap_or_else(|| json!({}));
    let failed = matches!(task.status, lm_core::TaskStatus::Failed
        | lm_core::TaskStatus::Partial);
    let on_success = notify.get("on_success").and_then(|v| v.as_bool()) .unwrap_or(false);
    let on_failure = notify.get("on_failure").and_then(|v| v.as_bool()) .unwrap_or(true);
    if (failed && !on_failure) || (!failed && !on_success) { return; }
    if failed {
        let consecutive = u(&notify, "consecutive", 1).max(1) as usize;
        if consecutive > 1 {
            let runs = schedule_runs_of(state, &schedule.id, 50);
            let streak = runs.iter() .take_while(|r| matches!(r.status,
                    lm_core::TaskStatus::Failed | lm_core::TaskStatus::Partial)) .count();
            if streak < consecutive { return; } }
        let _ = app.emit("task-failed", json!({ "id": task.id, "run_id": task.id,
            "schedule_id": schedule.id, "title": task.title, "error": task.error })); }
    let channels: Vec<String> = notify.get("channels") .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
        .unwrap_or_else(|| vec!["feed".into(), "toast".into()]);
    let ctx = Ctx { app: app.clone(), state: state.clone(), schedule: schedule.clone(), spec: spec.clone(),
        run_id: task.id.clone(), depth: 0 };
    let title = format!("定时任务「{}」{}", schedule.name, task.status.label());
    let text = if failed { trunc_pub(&task.error) }
        else { format!("运行完成，耗时 {} 秒", (task.finished_at - task.started_at).max(0)) };
    let level = if failed {
        if b(spec, "important") { "urgent" } else { "warning" } } else { "info" };
    let mut notify_cfg = notify.clone();
    if let Some(obj) = notify_cfg.as_object_mut() {
        obj.insert("_failed".into(), json!(failed));
        let sys = notify.get("system").cloned().unwrap_or_else(|| json!({}));
        let vars: Vec<(&str, String)> = vec![
            ("task.name", schedule.name.clone()),
            ("status", task.status.label().to_string()),
            ("error", trunc_pub(&task.error)),
            ("duration", format!("{}", (task.finished_at - task.started_at).max(0))),
            ("run.id", task.id.clone()),
        ];
        if let Some(tpl) = sys.get("title_template").and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty()) {
            obj.insert("system_title".into(),
                json!(render_notify_template(tpl, &vars)));
        }
        if let Some(tpl) = sys.get("body_template").and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty()) {
            obj.insert("system_body".into(),
                json!(render_notify_template(tpl, &vars)));
        }
    }
    if let Err(e) = send_channels(&ctx, &channels, &notify_cfg, &title, &text, level).await {
        audit_event(state, "schedule", "schedule_notify_failed", lm_core::AuditResult::Failed, &task.id, &e); } }
// ---------- 触发器运行时 ----------
/// 触发状态每次读最新落盘值，不再用进程内缓存整份覆盖（S13）：
/// 缓存旧值 + 尾部整份 save 会把 fire_trigger 刚写的 cooldown
/// 和其他键的更新一起抹掉。写一律走 update_schedule_state 的
/// CAS 按键更新。
pub(crate) fn trigger_state(state: &AppState) -> Value {
    kv_read(state, "schedule_state") }
fn fire_trigger<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, schedule: &lm_core::Schedule, trigger_name: &str, cfg: &Value,
    extra: Value) -> bool {
    if !schedule.enabled { return false; }
    let cooldown = cfg.get("cooldown_sec").and_then(|v| v.as_i64()).unwrap_or(60);
    if cooldown > 0 {
        // cooldown 检查与登记在同一次 CAS 更新里原子完成，
        // 并发触发只有一个能通过；落盘失败不假装已触发
        let now = now_secs();
        let id = schedule.id.clone();
        match update_schedule_state(state, |root| {
            let last = root.pointer(&format!("/cooldown/{id}"))
                .and_then(|v| v.as_i64()).unwrap_or(0);
            if now - last < cooldown { false }
            else {
                set_path_value(root, &["cooldown", &id], json!(now));
                true
            }
        }) {
            Ok(true) => {}
            Ok(false) => return false,
            Err(e) => {
                audit_event(state, "schedule", "schedule_trigger_failed",
                    lm_core::AuditResult::Failed, &schedule.id,
                    &format!("触发器 {trigger_name} cooldown 登记失败，未触发：{e}"));
                return false;
            }
        } }
    audit_event(state, "schedule", "schedule_trigger", lm_core::AuditResult::Completed, &schedule.id,
        &format!("触发器 {trigger_name} 触发任务「{}」", schedule.name));
    start_pipeline_run(app.clone(), state.clone(), schedule, trigger_name, extra, false); true }
// ---------- S13 指标持续阈值 / 心跳状态机（纯函数） ----------
/// Pending(since>0,fired=false) -> Active(fired=true) -> Recovered
/// (回落到迟滞带外才重置)。持续越界满 duration 才 fire 且只
/// fire 一次；旧实现只有首次 edge 能 fire，duration>0 时首次
/// 未满时长、后续 edge=false，永远不触发。
pub(crate) fn metric_step(entry: &Value, value: f64, threshold: f64,
    hysteresis: f64, op: &str, duration: i64, now: i64) -> (Value, bool) {
    metric_step_for(entry, "cpu", value, threshold, hysteresis, op, duration, now) }
/// 场景链阶段 1：指标触发器与监控告警/AlertPanel 共用 lm-core
/// AlertEngine 一份评估（字段 conn/memory/duration_secs 以后端为准），
/// 不再自带第二套状态机。恢复时另发 alert_recovered feed 事件由
/// 调用方处理（见 trigger_tick metric 分支）。
pub(crate) fn metric_step_for(entry: &Value, metric: &str, value: f64,
    threshold: f64, hysteresis: f64, op: &str, duration: i64, now: i64)
    -> (Value, bool) {
    let (next, fire, _recovered) = lm_core::automation_alert::metric_trigger_step(
        entry, metric, value, threshold, hysteresis, op, duration, now);
    (next, fire) }
/// 心跳：last_ping=0（从未 ping）时首次见到先登记 registered_at
/// 起始点，之后超过 interval 仍无 ping 才超时触发一次；旧实现
/// last_ping=0 永不判超时。返回 (需落盘的新状态, 是否触发)。
pub(crate) fn heartbeat_step(hb: &Value, now: i64, interval: i64)
    -> (Option<Value>, bool) {
    let last_ping = hb["last_ping"].as_i64().unwrap_or(0);
    let alerted = hb["alerted_for"].as_i64().unwrap_or(0);
    let registered = hb["registered_at"].as_i64().unwrap_or(0);
    if last_ping > 0 {
        if now - last_ping > interval && alerted != last_ping {
            return (Some(json!({ "last_ping": last_ping,
                "alerted_for": last_ping, "registered_at": registered })),
                true);
        }
        return (None, false);
    }
    if registered <= 0 {
        return (Some(json!({ "last_ping": 0, "alerted_for": 0,
            "registered_at": now })), false);
    }
    if now - registered > interval && alerted != registered {
        return (Some(json!({ "last_ping": 0, "alerted_for": registered,
            "registered_at": registered })), true);
    }
    (None, false) }
/// 连接状态迁移是否触发：同 asset 多任务共用同一 prev 判断
/// （扇出），状态推进在全部任务判断完后统一做。
pub(crate) fn conn_transition_fires(prev: &str, status: &str,
    on: &str) -> bool {
    !prev.is_empty() && prev != status && status == on }
// ---------- S17 队列 ack/release 失败感知 + dead-letter ----------
pub(crate) const QUEUE_MAX_FAILURES: i64 = 30;
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum QueueOutcome { Ack, Release, DeadLetter }
/// 启动结果分类：已排队/持久化或读取失败留队列重试（失败次数
/// 达上限进 dead-letter），策略性跳过（禁用/维护/配额等）才 ack。
pub(crate) fn queue_start_outcome(status: lm_core::TaskStatus,
    error: &str, failures: i64) -> QueueOutcome {
    if status != lm_core::TaskStatus::Cancelled {
        return QueueOutcome::Ack;
    }
    let retryable = error.contains("已排队等待")
        || error.contains("持久化失败")
        || error.contains("读取任务状态失败")
        || error.contains("防重入状态读取失败");
    if !retryable { return QueueOutcome::Ack; }
    if error.contains("已排队等待") { return QueueOutcome::Release; }
    if failures >= QUEUE_MAX_FAILURES {
        QueueOutcome::DeadLetter
    } else { QueueOutcome::Release } }
fn ack_pending_checked(state: &AppState, item: &lm_core::QueuedScheduleRun)
    -> Result<bool, String> {
    with_store_state(state, |st| {
        st.schedule_queue_ack(&item.schedule_id, &item.claim_token)
            .map_err(friendly) }) }
fn release_pending_checked(state: &AppState,
    item: &lm_core::QueuedScheduleRun) -> Result<bool, String> {
    with_store_state(state, |st| {
        st.schedule_queue_release(&item.schedule_id, &item.claim_token)
            .map_err(friendly) }) }
/// ack 失败必须感知：审计留痕，行还在库里靠租约过期重领，
/// 不能假装已消费。Ok(false)=令牌已失效（别人重领）同样留痕。
fn ack_or_audit(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    match ack_pending_checked(state, item) {
        Ok(true) => {
            let _ = state_set_path(state,
                &["queue_failures", &item.schedule_id], json!(0));
        }
        Ok(false) => audit_event(state, "schedule",
            "schedule_queue_ack_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            "排队项 ack 未生效（领取令牌已失效），将靠租约过期重领核对"),
        Err(e) => audit_event(state, "schedule",
            "schedule_queue_ack_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            &format!("排队项 ack 失败，保留待租约过期重领：{e}")),
    } }
fn release_or_audit(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    match release_pending_checked(state, item) {
        Ok(true) => {}
        Ok(false) => audit_event(state, "schedule",
            "schedule_queue_release_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            "排队项 release 未生效（领取令牌已失效），将靠租约过期重领"),
        Err(e) => audit_event(state, "schedule",
            "schedule_queue_release_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            &format!("排队项 release 失败，保留待租约过期重领：{e}")),
    } }
/// 记一次队列处理失败并返回累计次数（持久化，重启不归零）。
fn bump_queue_failure(state: &AppState, schedule_id: &str) -> i64 {
    let id = schedule_id.to_string();
    update_schedule_state(state, |root| {
        let n = root.pointer(&format!("/queue_failures/{id}"))
            .and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        set_path_value(root, &["queue_failures", &id], json!(n));
        n
    }).unwrap_or(1) }
/// 进 dead-letter：先落标记（原因/次数/时间）成功才 ack，
/// 标记失败则 release 保留，不静默丢弃。
fn dead_letter_or_release(state: &AppState,
    item: &lm_core::QueuedScheduleRun, reason: &str, failures: i64) {
    let mark = state_set_path(state, &["dead_letter", &item.schedule_id],
        json!({ "reason": reason, "failures": failures, "at": now_secs(),
            "trigger": item.trigger, "queued_at": item.queued_at }));
    match mark {
        Ok(()) => {
            audit_event(state, "schedule", "schedule_queue_dead_letter",
                lm_core::AuditResult::Failed, &item.schedule_id,
                &format!("排队运行连续失败 {failures} 次进 dead-letter：{reason}"));
            ack_or_audit(state, item);
        }
        Err(e) => {
            audit_event(state, "schedule", "schedule_queue_dead_letter",
                lm_core::AuditResult::Failed, &item.schedule_id,
                &format!("dead-letter 标记落盘失败，排队项保留：{e}"));
            release_or_audit(state, item);
        }
    } }
pub(crate) fn fire_feed_event<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, kind: &str, payload: &Value) -> usize {
    let schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    let mut fired = 0;
    for sch in schedules.iter().filter(|x| x.enabled && is_pipeline(x)) {
        let spec = spec_of(sch);
        if let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "feed") {
                let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
                let event = s(&cfg, "event");
                if event.is_empty() || event == kind {
                    if fire_trigger(app, state, sch, &format!("feed:{kind}"), &cfg, json!({ "event": payload })) { fired += 1; }
                } } } }
    fired }
fn shell_quote_pub(v: &str) -> String { format!("'{}'", v.replace('\'', "'\\''")) }
async fn file_signature(state: &AppState, cfg: &Value, path: &str) -> String {
    let asset_id = s(cfg, "asset_id");
    if asset_id.is_empty() {
        let expanded = crate::settings_backend::expand_home(path);
        match std::fs::metadata(&expanded) { Ok(meta) => {
                let mtime = meta.modified().ok() .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()).unwrap_or(0); format!("{mtime}:{}", meta.len()) }
            Err(_) => "missing:0".into(), } } else {
        let assets = with_store_state(state, |st| st.list(None).map_err(friendly)).unwrap_or_default();
        let Some(asset) = assets.into_iter().find(|a|
            lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(&asset_id)) else {
            return "missing-asset:0".into(); };
        match ssh_conn_state(state, &asset).await { Ok(conn) => {
                let cmd = format!( "stat -c '%Y:%s' {} 2>/dev/null || echo missing:0", shell_quote_pub(path));
                conn.exec_command(&cmd).await .map(|o| o.stdout.trim().to_string()) .unwrap_or_else(|_| "error:0".into()) }
            Err(_) => "error:0".into(), } } }
/// 执行器每 tick 调用：排队续跑 + 文件/连接/指标/心跳触发 + webhook 监听。
pub(crate) async fn trigger_tick<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    // AUTO-02：排队续跑（含重启后从 KV 恢复的排队项）；执行前复查
    // 任务仍存在且未禁用，禁用/删除的排队项直接取消并落审计，
    // 绝不因为「排队时还启用」就跑已禁用的任务。
    // R11 原子领取：行先打租约不删除，启动/丢弃后才 ack；
    // 中途崩溃租约过期自动重领。仍活跃则 release 回队列。
    match claim_pending_queue(&state) {
        Err(e) => audit_event(&state, "schedule", "schedule_queue_claim_failed",
            lm_core::AuditResult::Failed, "",
            &format!("排队项领取失败，本轮未启动排队运行：{e}")),
        Ok(items) => for item in items {
            let (id, trigger, extra) =
                (&item.schedule_id, &item.trigger, item.extra.clone());
            // S17：区分任务真删除（ack）与读取失败（留重试/
            // dead-letter），find_schedule 的 Err 不再一律当删除
            match find_schedule_opt(&state, id) {
                Err(e) => {
                    let failures = bump_queue_failure(&state, id);
                    if failures >= QUEUE_MAX_FAILURES {
                        dead_letter_or_release(&state, &item,
                            &format!("读取任务失败：{e}"), failures);
                    } else {
                        audit_event(&state, "schedule",
                            "schedule_queue_retry",
                            lm_core::AuditResult::Failed, id,
                            &format!("读取任务失败（第 {failures} 次），排队项保留待重试：{e}"));
                        release_or_audit(&state, &item);
                    } }
                Ok(None) => { audit_event(&state, "schedule", "schedule_queue_drop",
                    lm_core::AuditResult::Cancelled, id,
                    "排队运行已取消：任务已被删除");
                    ack_or_audit(&state, &item); }
                Ok(Some(sch)) if !sch.enabled => {
                    audit_event(&state, "schedule", "schedule_queue_drop",
                        lm_core::AuditResult::Cancelled, id,
                        &format!("排队运行已取消：任务「{}」已被禁用", sch.name));
                    ack_or_audit(&state, &item); }
                Ok(Some(sch)) => match active_count(&state, id) {
                    Ok(0) => { let scheduled_at = extra.get("scheduled_at")
                            .and_then(|v| v.as_i64()).unwrap_or(0);
                        let started = if scheduled_at > 0 {
                            start_pipeline_run_occurrence(app.clone(),
                                state.clone(), &sch, trigger, extra,
                                scheduled_at)
                        } else {
                            start_pipeline_run(app.clone(),
                                state.clone(), &sch, trigger, extra, false)
                        };
                        // S17：启动失败（持久化/读取失败）不 ack，
                        // 留队列重试，达上限进 dead-letter；已排队
                        // 等待 release；策略跳过/真启动才 ack
                        let failures = if started.status
                            == lm_core::TaskStatus::Cancelled
                            && !started.error.contains("已排队等待") {
                            bump_queue_failure(&state, id)
                        } else { 0 };
                        match queue_start_outcome(started.status,
                            &started.error, failures) {
                            QueueOutcome::Ack => ack_or_audit(&state, &item),
                            QueueOutcome::Release =>
                                release_or_audit(&state, &item),
                            QueueOutcome::DeadLetter =>
                                dead_letter_or_release(&state, &item,
                                    &started.error, failures),
                        } }
                    Ok(_) => release_or_audit(&state, &item),
                    Err(e) => {
                        let failures = bump_queue_failure(&state, id);
                        if failures >= QUEUE_MAX_FAILURES {
                            dead_letter_or_release(&state, &item,
                                &format!("防重入状态读取失败：{e}"), failures);
                        } else {
                            audit_event(&state, "schedule",
                                "schedule_queue_retry",
                                lm_core::AuditResult::Failed, id,
                                &format!("防重入状态读取失败（第 {failures} 次），排队项保留待重试：{e}"));
                            release_or_audit(&state, &item);
                        } }
                }
            }
        }
    }
    let schedules = with_store_state(&state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    let pipelines: Vec<&lm_core::Schedule> = schedules.iter() .filter(|x| x.enabled && is_pipeline(x)).collect();
    // S18：无启用流水线也要卸载全部 webhook 监听，不能直接 return
    ensure_webhook_listeners(&app, &state, &pipelines);
    if pipelines.is_empty() { return; }
    // 本 tick 只读快照做判断；写一律按键 CAS 落盘（S13），
    // 不再整份覆盖。本地镜像同步更新供同 tick 后续判断。
    let mut kv = trigger_state(&state);
    let health = with_store_state(&state, |st| st.health_list().map_err(friendly)).unwrap_or_default();
    let has_metric = pipelines.iter().any(|sch| spec_of(sch) .get("triggers").and_then(|v| v.as_array())
        .map(|ts| ts.iter().any(|t| s(t, "type") == "metric"
            || (s(t, "type") == "feed"
                && s(t.get("config").unwrap_or(&Value::Null), "event") == "disk_full")))
        .unwrap_or(false));
    let metric_sample = if has_metric {
        // 采样名额 CAS 领取，多实例只有一个采样
        let now = now_secs();
        let claimed = update_schedule_state(&state, |root| {
            let last = root.pointer("/metric_last_sample")
                .and_then(|v| v.as_i64()).unwrap_or(0);
            if now - last >= 15 {
                set_path_value(root, &["metric_last_sample"], json!(now));
                true
            } else { false }
        }).unwrap_or(false);
        if claimed {
            let monitor = state.monitor.clone(); tokio::task::spawn_blocking(move || monitor.sample_local(
                lm_monitor::SampleOptions { include_processes: false, ..Default::default() })).await.ok().and_then(|r| r.ok())
        } else { None } } else { None };
    // S13 同 asset 多任务扇出：prev 状态本 tick 只读一次，
    // 每个任务都拿同一 prev 判断，循环结束才统一推进状态，
    // 先扫描的任务不再把变化消费掉让后续任务错过
    let mut conn_prev: StdHashMap<String, String> = StdHashMap::new();
    let mut conn_current: StdHashMap<String, String> = StdHashMap::new();
    for sch in &pipelines {
        let spec = spec_of(sch);
        let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array())
        else { continue; };
        for (ti, t) in triggers.iter().enumerate() {
            let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
            let key = format!("{}:{ti}", sch.id);
            match s(t, "type").as_str() { "heartbeat" => {
                    let interval = cfg.get("interval_sec") .and_then(|v| v.as_i64()).unwrap_or(3600);
                    let hb = kv.pointer(&format!("/heartbeat/{}", sch.id)) .cloned().unwrap_or(Value::Null);
                    let (new_hb, fire) = heartbeat_step(&hb, now_secs(), interval);
                    if let Some(new_hb) = new_hb {
                        set_path_value(&mut kv, &["heartbeat", &sch.id],
                            new_hb.clone());
                        if let Err(e) = state_set_path(&state,
                            &["heartbeat", &sch.id], new_hb) {
                            audit_event(&state, "schedule",
                                "schedule_trigger_state_failed",
                                lm_core::AuditResult::Failed, &sch.id,
                                &format!("心跳状态落盘失败：{e}"));
                            continue;
                        }
                    }
                    if fire {
                        let last_ping = hb["last_ping"].as_i64().unwrap_or(0);
                        fire_trigger(&app, &state, sch, "heartbeat_timeout", &cfg, json!({ "last_ping": last_ping,
                                "interval_sec": interval })); } }
                "conn" => {
                    let asset_id = s(&cfg, "asset_id");
                    let Some(h) = health.iter().find(|h| h.asset_id == asset_id)
                    else { continue; };
                    let on = { let o = s(&cfg, "on");
                        if o.is_empty() { "offline".into() } else { o } };
                    let prev = conn_prev.entry(asset_id.clone())
                        .or_insert_with(|| kv.pointer(&format!("/conn/{asset_id}"))
                            .and_then(|v| v.as_str()).unwrap_or("").to_string())
                        .clone();
                    conn_current.insert(asset_id.clone(), h.status.clone());
                    if conn_transition_fires(&prev, &h.status, &on) {
                        fire_trigger(&app, &state, sch, &format!("conn:{on}"), &cfg,
                            json!({ "asset_id": asset_id, "status": h.status, "latency_ms": h.latency_ms })); }
                    if on == "latency" {
                        let threshold = cfg.get("threshold_ms") .and_then(|v| v.as_f64()).unwrap_or(1000.0);
                        let hyst = cfg.get("hysteresis_ms") .and_then(|v| v.as_f64()).unwrap_or(100.0);
                        let active = kv.pointer(&format!("/conn_latency/{key}")) .and_then(|v| v.as_bool()).unwrap_or(false);
                        let (edge, new_active) = sl::threshold_edge( h.latency_ms.unwrap_or(0) as f64, threshold, hyst,
                            ">", active);
                        if new_active != active {
                            set_path_value(&mut kv,
                                &["conn_latency", &key], json!(new_active));
                            let _ = state_set_path(&state,
                                &["conn_latency", &key], json!(new_active));
                        }
                        if edge { fire_trigger(&app, &state, sch, "conn:latency", &cfg, json!({ "asset_id": asset_id,
                                    "latency_ms": h.latency_ms })); } } }
                "metric" => {
                    let Some(sample) = &metric_sample else { continue; };
                    let metric = s(&cfg, "metric");
                    let value = match metric.as_str() { "cpu" => sample.cpu_usage_percent,
                        "memory" => sample.memory.used_percent, "disk" => sample.disks.iter()
                            .map(|d| d.used_percent).fold(0.0f64, f64::max), _ => continue, };
                    let threshold = cfg.get("threshold") .and_then(|v| v.as_f64()).unwrap_or(90.0);
                    let hyst = cfg.get("hysteresis") .and_then(|v| v.as_f64()).unwrap_or(5.0);
                    let op = { let o = s(&cfg, "op");
                        if o.is_empty() { ">".into() } else { o } };
                    // 字段以后端 canonical duration_secs 为准，兼容存量 duration_sec
                    let duration = cfg.get("duration_secs")
                        .or_else(|| cfg.get("duration_sec"))
                        .and_then(|v| v.as_i64()).unwrap_or(0);
                    let entry = kv.pointer(&format!("/metric/{key}")) .cloned().unwrap_or_else(|| json!({}));
                    // S13 持续阈值状态机：满时长才触发、只触发一次
                    let (new_entry, fire) = metric_step_for(&entry, &metric, value,
                        threshold, hyst, &op, duration, now_secs());
                    if new_entry != entry {
                        set_path_value(&mut kv, &["metric", &key],
                            new_entry.clone());
                        if let Err(e) = state_set_path(&state,
                            &["metric", &key], new_entry.clone()) {
                            audit_event(&state, "schedule",
                                "schedule_trigger_state_failed",
                                lm_core::AuditResult::Failed, &sch.id,
                                &format!("指标触发状态落盘失败，未触发：{e}"));
                            continue;
                        }
                    }
                    if fire && !fire_trigger(&app, &state, sch, &format!("metric:{metric}"), &cfg,
                            json!({ "metric": metric, "value": value, "threshold": threshold })) {
                        // 被 cooldown 挡下不算已触发，下次采样重试
                        let mut retry = new_entry.clone();
                        retry["fired"] = json!(false);
                        set_path_value(&mut kv, &["metric", &key],
                            retry.clone());
                        let _ = state_set_path(&state,
                            &["metric", &key], retry);
                    } }
                "file" => {
                    let path = s(&cfg, "path");
                    if path.is_empty() { continue; }
                    let poll = cfg.get("poll_secs").and_then(|v| v.as_i64()) .unwrap_or(15).max(5);
                    let entry = kv.pointer(&format!("/file/{key}")) .cloned().unwrap_or_else(|| json!({}));
                    if now_secs() - entry["checked_at"].as_i64().unwrap_or(0)
                        < poll { continue; }
                    let sig = file_signature(&state, &cfg, &path).await;
                    let prev_sig = entry["sig"].as_str().unwrap_or("").to_string();
                    let debounce = cfg.get("debounce_sec") .and_then(|v| v.as_i64()).unwrap_or(5);
                    let pending_since = entry["pending_since"] .as_i64().unwrap_or(0);
                    let mut new_entry = json!({ "sig": sig, "checked_at": now_secs(), "pending_since": pending_since,
                        "over": entry["over"].clone() });
                    let mut fire: Option<&str> = None;
                    if prev_sig.is_empty() {
                        // 首次只记基线
                    } else if sig != prev_sig {
                        if pending_since == 0 { new_entry["pending_since"] = json!(now_secs());
                            new_entry["sig"] = json!(prev_sig); } else if now_secs() - pending_since >= debounce {
                            new_entry["pending_since"] = json!(0); fire = Some("file_change"); } else {
                            new_entry["sig"] = json!(prev_sig); } } else if pending_since > 0
                        && now_secs() - pending_since >= debounce { new_entry["pending_since"] = json!(0);
                        fire = Some("file_change"); }
                    let size_threshold = cfg.get("size_threshold_bytes") .and_then(|v| v.as_u64()).unwrap_or(0);
                    if size_threshold > 0 && fire.is_none() {
                        let size = sig.rsplit(':').next() .and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                        let was_over = entry["over"].as_bool().unwrap_or(false);
                        let over = size > size_threshold; new_entry["over"] = json!(over);
                        if over && !was_over { fire = Some("file_size"); } }
                    set_path_value(&mut kv, &["file", &key],
                        new_entry.clone());
                    if let Err(e) = state_set_path(&state,
                        &["file", &key], new_entry) {
                        audit_event(&state, "schedule",
                            "schedule_trigger_state_failed",
                            lm_core::AuditResult::Failed, &sch.id,
                            &format!("文件触发状态落盘失败，未触发：{e}"));
                        continue;
                    }
                    if let Some(name) = fire {
                        fire_trigger(&app, &state, sch, name, &cfg, json!({ "path": path, "sig": sig })); } }
                "feed" => {
                    // feed 触发器生产者（阶段 0 点火）：task_failed 查
                    // 真失败运行记录（水位去重、排除自身防自循环）；
                    // disk_full 用本机磁盘采样边沿触发。
                    // cert_expiring/bigkey 暂无真信号源，不编造事件。
                    let event = s(&cfg, "event");
                    match event.as_str() {
                        "task_failed" => {
                            let wm = kv.pointer(&format!("/feed_failed/{key}"))
                                .and_then(|v| v.as_i64()).unwrap_or(0);
                            if wm == 0 {
                                // 首次只记水位，不拿历史失败开火
                                let _ = state_set_path(&state,
                                    &["feed_failed", &key], json!(now_secs()));
                                set_path_value(&mut kv,
                                    &["feed_failed", &key], json!(now_secs()));
                            } else {
                                let failed = with_store_state(&state, |st|
                                    st.task_list(None, Some("failed"), 50)
                                        .map_err(friendly))
                                    .unwrap_or_default();
                                let fresh: Vec<_> = failed.iter()
                                    .filter(|r| r.source == "schedule"
                                        && r.schedule_id != sch.id
                                        && r.finished_at > wm)
                                    .collect();
                                if let Some(latest) = fresh.iter()
                                    .max_by_key(|r| r.finished_at) {
                                    let fired = fire_trigger(&app, &state, sch,
                                        "feed:task_failed", &cfg,
                                        json!({ "event": "task_failed",
                                            "run_id": latest.id,
                                            "schedule_id": latest.schedule_id,
                                            "title": latest.title,
                                            "error": latest.error,
                                            "finished_at": latest.finished_at }));
                                    if fired {
                                        let next = latest.finished_at;
                                        let _ = state_set_path(&state,
                                            &["feed_failed", &key], json!(next));
                                        set_path_value(&mut kv,
                                            &["feed_failed", &key], json!(next));
                                    }
                                }
                            }
                        }
                        "disk_full" => {
                            let Some(sample) = &metric_sample else { continue; };
                            let threshold = cfg.get("threshold")
                                .and_then(|v| v.as_f64()).unwrap_or(90.0);
                            let value = sample.disks.iter()
                                .map(|d| d.used_percent)
                                .fold(0.0f64, f64::max);
                            let was = kv.pointer(&format!("/feed_disk/{key}"))
                                .and_then(|v| v.as_bool()).unwrap_or(false);
                            let over = value >= threshold;
                            if over != was {
                                let _ = state_set_path(&state,
                                    &["feed_disk", &key], json!(over));
                                set_path_value(&mut kv,
                                    &["feed_disk", &key], json!(over));
                            }
                            if over && !was {
                                fire_trigger(&app, &state, sch,
                                    "feed:disk_full", &cfg,
                                    json!({ "event": "disk_full",
                                        "used_percent": value,
                                        "threshold": threshold }));
                            }
                        }
                        _ => {}
                    } }
                _ => {} } } }
    // conn 状态在所有任务都判断完后统一推进（扇出不互消费）
    for (asset_id, status) in conn_current {
        if conn_prev.get(&asset_id) != Some(&status) {
            let _ = state_set_path(&state, &["conn", &asset_id],
                json!(status));
        }
    } }
// ---------- S18 Webhook 监听：完整读 body / 去重 / 卸载 / 状态区分 ----------
pub(crate) const WEBHOOK_MAX_BODY: usize = 256 * 1024;
pub(crate) const WEBHOOK_MAX_HEADER: usize = 16 * 1024;
pub(crate) const WEBHOOK_READ_TIMEOUT_SECS: u64 = 10;
#[derive(Debug, PartialEq)]
pub(crate) enum WebhookParse {
    NeedMore,
    Error(u16, String),
    Ok(WebhookRequest),
}
#[derive(Debug, PartialEq)]
pub(crate) struct WebhookRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: StdHashMap<String, String>,
    pub body: Vec<u8>,
}
/// 增量解析：header 上限、Content-Length 边界、chunked 解码、
/// body 大小上限都在这里判定；数据不全返回 NeedMore 继续读，
/// 不再一次 read(64KB) 就当完整请求。
pub(crate) fn parse_webhook_request(buf: &[u8]) -> WebhookParse {
    let header_end = match buf.windows(4)
        .position(|w| w == b"\r\n\r\n") {
        Some(pos) => pos + 4,
        None => {
            if buf.len() > WEBHOOK_MAX_HEADER {
                return WebhookParse::Error(431, "请求头过大".into());
            }
            return WebhookParse::NeedMore;
        }
    };
    if header_end > WEBHOOK_MAX_HEADER {
        return WebhookParse::Error(431, "请求头过大".into());
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("");
    if method.is_empty() || target.is_empty() {
        return WebhookParse::Error(400, "请求行无效".into());
    }
    if method != "POST" && method != "GET" {
        return WebhookParse::Error(405, "仅支持 GET/POST".into());
    }
    let mut headers: StdHashMap<String, String> = StdHashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                if let Some(prev) = headers.get(&key) {
                    if prev != &val {
                        return WebhookParse::Error(400,
                            "Content-Length 不一致".into());
                    }
                }
            }
            headers.insert(key, val);
        }
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let raw_body = &buf[header_end..];
    let chunked = headers.get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let body = if chunked {
        match decode_chunked(raw_body) {
            Ok(Some(b)) => b,
            Ok(None) => return WebhookParse::NeedMore,
            Err(e) => return WebhookParse::Error(400, e),
        }
    } else if let Some(cl) = headers.get("content-length") {
        let Ok(len) = cl.parse::<usize>() else {
            return WebhookParse::Error(400, "Content-Length 无效".into());
        };
        if len > WEBHOOK_MAX_BODY {
            return WebhookParse::Error(413,
                format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
        }
        if raw_body.len() < len { return WebhookParse::NeedMore; }
        raw_body[..len].to_vec()
    } else if method == "POST" {
        return WebhookParse::Error(411,
            "缺少 Content-Length".into());
    } else {
        Vec::new()
    };
    if body.len() > WEBHOOK_MAX_BODY {
        return WebhookParse::Error(413,
            format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
    }
    WebhookParse::Ok(WebhookRequest { method, path, query, headers, body })
}
fn decode_chunked(buf: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(line_end) = buf[pos..].windows(2)
            .position(|w| w == b"\r\n").map(|i| pos + i) else {
            return Ok(None);
        };
        let size_text = String::from_utf8_lossy(&buf[pos..line_end])
            .into_owned();
        let size = usize::from_str_radix(
            size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "chunk 大小无效".to_string())?;
        let data_start = line_end + 2;
        if size == 0 {
            // 终止 chunk 后可跟 trailer，以空行结束；数据不全先等
            if buf.len() < data_start + 2 { return Ok(None); }
            return Ok(Some(out));
        }
        if out.len() + size > WEBHOOK_MAX_BODY {
            return Err(format!("请求体超过上限 {WEBHOOK_MAX_BODY} 字节"));
        }
        if buf.len() < data_start + size + 2 { return Ok(None); }
        if &buf[data_start + size..data_start + size + 2] != b"\r\n" {
            return Err("chunk 边界无效".into());
        }
        out.extend_from_slice(&buf[data_start..data_start + size]);
        pos = data_start + size + 2;
    }
}
/// 事件 ID：优先请求头，其次 payload 的 event_id/id 字段。
pub(crate) fn webhook_event_id(req: &WebhookRequest,
    payload: &Value) -> Option<String> {
    for key in ["x-lmdesk-event-id", "x-event-id", "idempotency-key"] {
        if let Some(v) = req.headers.get(key) {
            if !v.trim().is_empty() { return Some(v.trim().to_string()); }
        }
    }
    for key in ["event_id", "id"] {
        if let Some(v) = payload.get(key) {
            if let Some(s) = v.as_str() {
                if !s.trim().is_empty() { return Some(s.trim().to_string()); }
            } else if let Some(n) = v.as_i64() {
                return Some(n.to_string());
            }
        }
    }
    None
}
/// 事件去重登记（纯函数）：同 schedule 同 event_id 第二次返回
/// false；每任务保留最近 200 个事件 ID。
pub(crate) fn claim_webhook_event_value(root: &mut Value,
    schedule_id: &str, event_id: &str, now: i64) -> bool {
    if !root.is_object() { *root = json!({}); }
    let all = root.as_object_mut().expect("object")
        .entry("webhook_events".to_string())
        .or_insert_with(|| json!({}));
    if !all.is_object() { *all = json!({}); }
    let mine = all.as_object_mut().expect("object")
        .entry(schedule_id.to_string()).or_insert_with(|| json!({}));
    if !mine.is_object() { *mine = json!({}); }
    let map = mine.as_object_mut().expect("object");
    if map.contains_key(event_id) { return false; }
    map.insert(event_id.to_string(), json!(now));
    if map.len() > 200 {
        let mut entries: Vec<(i64, String)> = map.iter()
            .map(|(k, v)| (v.as_i64().unwrap_or(0), k.clone())).collect();
        entries.sort();
        for (_, k) in entries.into_iter().take(map.len() - 200) {
            map.remove(&k);
        }
    }
    true
}
fn webhook_listeners()
    -> &'static StdMutex<StdHashMap<u16, tokio::task::AbortHandle>> {
    static MAP: OnceLock<StdMutex<StdHashMap<u16, tokio::task::AbortHandle>>> =
        OnceLock::new();
    MAP.get_or_init(|| StdMutex::new(StdHashMap::new())) }
/// 按启用任务的 webhook 端口对账监听器：新端口启动、已禁用/
/// 删除任务的端口卸载（abort），不再只增不减。
fn ensure_webhook_listeners<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, pipelines: &[&lm_core::Schedule]) {
    let mut desired = std::collections::HashSet::new();
    for sch in pipelines {
        if let Some(triggers) = spec_of(sch).get("triggers") .and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let port = t.pointer("/config/port") .and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                if port > 0 { desired.insert(port); } } } }
    let mut to_start = Vec::new();
    if let Ok(mut map) = webhook_listeners().lock() {
        let stale: Vec<u16> = map.keys()
            .filter(|p| !desired.contains(p)).copied().collect();
        for port in stale {
            if let Some(handle) = map.remove(&port) {
                handle.abort();
                audit_event(state, "schedule", "webhook_listen_stopped",
                    lm_core::AuditResult::Completed, &port.to_string(),
                    &format!("Webhook 监听 127.0.0.1:{port} 已卸载（无启用任务）"));
            }
        }
        for port in &desired {
            if !map.contains_key(port) { to_start.push(*port); }
        }
    }
    for port in to_start {
        let (app, state) = (app.clone(), state.clone());
        // tokio::spawn 的 JoinHandle 有 abort_handle，禁用时卸载
        let handle = tokio::spawn(async move {
            let listener = match tokio::net::TcpListener::bind( ("127.0.0.1", port)).await { Ok(l) => l, Err(e) => {
                    audit_event(&state, "schedule", "webhook_listen_failed", lm_core::AuditResult::Failed, &port.to_string(),
                        &format!("Webhook 监听 127.0.0.1:{port} 失败：{e}"));
                    if let Ok(mut map) = webhook_listeners().lock() {
                        map.remove(&port);
                    }
                    return; } }; loop {
                let Ok((socket, _)) = listener.accept().await else { break; };
                let (app, state) = (app.clone(), state.clone()); tokio::spawn(async move {
                    handle_webhook_conn(&app, &state, port, socket).await;
                }); } });
        if let Ok(mut map) = webhook_listeners().lock() {
            // 启动期间可能已被卸载对账移除，避免僵尸登记
            if desired.contains(&port) {
                map.insert(port, handle.abort_handle());
            } else {
                handle.abort();
            }
        } } }
async fn handle_webhook_conn<R: tauri::Runtime>(app: &tauri::AppHandle<R>,
    state: &AppState, port: u16, mut socket: tokio::net::TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // 总时限内完整读到 Content-Length/chunked 边界
    let read_all = async {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match parse_webhook_request(&buf) {
                WebhookParse::Ok(req) => return Ok(req),
                WebhookParse::Error(status, msg) => {
                    return Err((status, msg));
                }
                WebhookParse::NeedMore => {}
            }
            if buf.len() > WEBHOOK_MAX_HEADER + WEBHOOK_MAX_BODY + 8192 {
                return Err((413, "请求过大".to_string()));
            }
            match socket.read(&mut chunk).await {
                Ok(0) => {
                    // 对端关闭：再解析一次，不完整如实 400
                    return match parse_webhook_request(&buf) {
                        WebhookParse::Ok(req) => Ok(req),
                        WebhookParse::Error(status, msg) => {
                            Err((status, msg))
                        }
                        WebhookParse::NeedMore => Err((400,
                            "请求不完整（body 未读满 Content-Length）"
                                .to_string())),
                    };
                }
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) => return Err((400, format!("读取请求失败：{e}"))),
            }
        }
    };
    let (status, body) = match tokio::time::timeout(
        std::time::Duration::from_secs(WEBHOOK_READ_TIMEOUT_SECS),
        read_all).await {
        Ok(Ok(req)) => handle_webhook(app, state, port, &req),
        Ok(Err((status, msg))) => (status,
            json!({ "ok": false, "status": "error", "error": msg })
                .to_string()),
        Err(_) => (408, json!({ "ok": false, "status": "error",
            "error": "请求读取超时" }).to_string()),
    };
    let resp = format!("HTTP/1.1 {status}\r\nContent-Type: \
        application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = socket.write_all(resp.as_bytes()).await;
    let _ = socket.shutdown().await;
}
fn handle_webhook<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, port: u16, req: &WebhookRequest) -> (u16, String) {
    let token_header = req.headers.get("x-lmdesk-token")
        .cloned().unwrap_or_default();
    let token_query = req.query.split('&')
        .find_map(|kv| kv.strip_prefix("token=")) .unwrap_or("").to_string();
    let body_text = String::from_utf8_lossy(&req.body).into_owned();
    let payload: Value = serde_json::from_str(&body_text)
        .unwrap_or_else(|_| json!({ "raw": body_text }));
    let event_id = webhook_event_id(req, &payload);
    let schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    // 含已禁用任务一起匹配，才能把「禁用被跳过」与「无此触发器」
    // 区分开返回，而不是一律 404 或假报 fired
    for sch in schedules.iter().filter(|x| is_pipeline(x)) {
        let spec = spec_of(sch);
        if let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
                if cfg.get("port").and_then(|v| v.as_u64()).unwrap_or(0)
                    != u64::from(port) { continue; }
                let expect_path = { let p = s(&cfg, "path");
                    if p.is_empty() { format!("/hook/{}", sch.id) } else { p } };
                if req.path != expect_path { continue; }
                let expect_token = s(&cfg, "token");
                if !expect_token.is_empty() && token_header != expect_token
                    && token_query != expect_token {
                    return (401, json!({ "ok": false, "status": "error",
                        "error": "token 不匹配" }).to_string()); }
                if !sch.enabled {
                    return (200, json!({ "ok": true, "fired": false,
                        "status": "skipped", "reason": "disabled",
                        "schedule_id": sch.id,
                        "event_id": event_id }).to_string());
                }
                // 事件去重：带 event_id 的重复投递不重复触发；
                // 去重登记落盘失败 fail-closed 返回 503 不触发
                if let Some(eid) = &event_id {
                    let now = now_secs();
                    let (sid, eid2) = (sch.id.clone(), eid.clone());
                    match update_schedule_state(state, |root| {
                        claim_webhook_event_value(root, &sid, &eid2, now)
                    }) {
                        Ok(true) => {}
                        Ok(false) => return (200, json!({ "ok": true,
                            "fired": false, "status": "duplicate",
                            "duplicate": true, "schedule_id": sch.id,
                            "event_id": eid }).to_string()),
                        Err(e) => return (503, json!({ "ok": false,
                            "status": "error",
                            "error": format!("事件去重登记失败，未触发：{e}"),
                            "schedule_id": sch.id,
                            "event_id": eid }).to_string()),
                    }
                }
                let fired = fire_trigger(app, state, sch, "webhook", &cfg,
                    json!({ "webhook": payload, "event_id": event_id }));
                return (200, json!({ "ok": true, "fired": fired,
                    "status": if fired { "fired" } else { "skipped" },
                    "reason": if fired { "" } else { "cooldown" },
                    "schedule_id": sch.id,
                    "event_id": event_id }).to_string()); } } }
    (404, json!({ "ok": false, "status": "error",
        "error": "无匹配的 webhook 触发器" }).to_string()) }
// ---------- disk_cleanup_safe：只删知识库 safe 级垃圾 ----------
// SSH 扫描候选文件 -> lm-monitor 磁盘知识库分级，只删 safe；
// forbidden/caution/unknown 一律不删。未预授权只产出待确认清单进动态；
// 预授权范围受 max_bytes/max_items 上限约束，超限中止不删并告警；
// 删除逐项记录，删后复扫对账，结果进智能动态。
pub(crate) async fn disk_cleanup_safe_action<R: tauri::Runtime>(ctx: &Ctx<R>, _step: &Value, target: &Value, cfg: &Value) -> ActionOut {
    let asset_id = { let a = s(target, "asset_id");
        if a.is_empty() { s(cfg, "asset_id") } else { a } };
    let roots: Vec<String> = cfg.get("paths").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()) .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            let p = s(cfg, "path");
            if p.is_empty() { vec!["/var/log".into(), "/tmp".into(), "/var/cache".into()] } else { vec![p] } });
    let max_bytes = u(cfg, "max_bytes", 5 * 1024 * 1024 * 1024);
    let max_items = u(cfg, "max_items", 1000) as usize;
    let min_age_days = u(cfg, "min_age_days", 1);
    let scan_limit = u(cfg, "scan_limit", 20000).clamp(100, 100000);
    let preauthorized = b(cfg, "preauthorized") || b(&ctx.spec, "preauthorized"); enum Chan { Ssh(Asset), Local }
    let chan = if asset_id.is_empty() { Chan::Local } else {
        let assets = with_store_state(&ctx.state, |st| st.list(None).map_err(friendly))?;
        let asset = assets.into_iter().find(|a|
            lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(&asset_id)) .ok_or_else(|| format!("目标缺失：SSH 连接 {asset_id} 已被删除"))?;
        if asset.kind != AssetKind::Ssh {
            return Err("disk_cleanup_safe 目标须为 SSH 服务器（或本机）".into()); }
        Chan::Ssh(asset) };
    let run = |cmd: String| {
        let chan_ref = &chan;
        let state = ctx.state.clone(); async move {
            match chan_ref { Chan::Ssh(asset) => {
                    let conn = ssh_conn_state(&state, asset).await?;
                    let out = conn.exec_command(&cmd).await.map_err(friendly)?; Ok::<String, String>(out.stdout) }
                Chan::Local => {
                    let out = tokio::process::Command::new("sh") .args(["-c", &cmd]).kill_on_drop(true)
                        .output().await.map_err(friendly)?; Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } } } };
    let df_avail = |text: String| text.trim().parse::<i64>().unwrap_or(0);
    let df_before = df_avail(run( "df -B1 --output=avail / 2>/dev/null | tail -1".into()) .await.unwrap_or_default());
    let age = if min_age_days > 0 { format!("-mmin +{}", min_age_days * 1440) } else { String::new() };
    let scan_cmd = format!( "for d in {}; do find \"$d\" -xdev -type f {age} \
         -printf '%s\\t%p\\n' 2>/dev/null; done | head -n {scan_limit}", roots.iter().map(|r| shell_quote_pub(r))
            .collect::<Vec<_>>().join(" "));
    let scan_out = run(scan_cmd.clone()).await?;
    let mut candidates: Vec<(u64, String, String)> = Vec::new();
    let mut skipped = std::collections::BTreeMap::new();
    for line in scan_out.lines() {
        let Some((size, path)) = line.split_once('\t') else { continue; };
        let Ok(size) = size.trim().parse::<u64>() else { continue; };
        let knowledge = lm_monitor::disk_knowledge::identify(path);
        if knowledge.level == "safe" { candidates.push((size, path.to_string(), knowledge.title.to_string())); } else {
            *skipped.entry(knowledge.level).or_insert(0usize) += 1; } }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let total_bytes: u64 = candidates.iter().map(|c| c.0).sum();
    let summary = json!({ "roots": roots, "candidate_count": candidates.len(), "candidate_bytes": total_bytes,
        "skipped_by_level": skipped, "max_bytes": max_bytes, "max_items": max_items, "preauthorized": preauthorized,
        "items": candidates.iter().take(100).map(|(size, path, title)| json!({
            "path": path, "bytes": size, "title": title, "level": "safe" })) .collect::<Vec<_>>() });
    let feed = |title: &str, level: &str, text: String| {
        let _ = ctx.app.emit("schedule-feed", json!({ "title": title,
            "text": text, "level": level, "schedule_id": ctx.schedule.id, "at": now_secs() * 1000 })); };
    if total_bytes > max_bytes || candidates.len() > max_items { feed("磁盘清理超限中止", "warning", format!(
            "任务「{}」safe 候选 {} 项 {} 字节，超过预授权上限 \
             （{max_items} 项/{max_bytes} 字节），未删除任何文件", ctx.schedule.name, candidates.len(), total_bytes));
        return fail(format!("safe 候选 {} 项 {} 字节超过上限 \
            （{max_items} 项/{max_bytes} 字节），中止不删\n{}", candidates.len(), total_bytes, trunc_pub(&summary.to_string()))); }
    if !preauthorized { feed("磁盘清理待确认", "info", format!( "任务「{}」发现可清理垃圾 {} 项共 {} 字节（仅 safe 级），\
             未预授权，未自动删除；确认后在任务中开启 preauthorized", ctx.schedule.name, candidates.len(), total_bytes));
        let mut extracted = Map::new(); extracted.insert("pending_confirmation".into(), json!(true));
        extracted.insert("candidate_count".into(), json!(candidates.len()));
        extracted.insert("candidate_bytes".into(), json!(total_bytes));
        return Ok((format!("待确认：可清理 {} 项共 {} 字节（仅 safe 级，\
            禁删/谨慎/未识别已跳过），未预授权未删除\n{}", candidates.len(), total_bytes, trunc_pub(&summary.to_string())), extracted)); }
    let sudo = if b(cfg, "sudo") { "sudo -n " } else { "" };
    let mut records: Vec<Value> = Vec::new();
    let mut deleted_bytes = 0u64;
    for chunk in candidates.chunks(100) {
        let list = chunk.iter().map(|(_, p, _)| shell_quote_pub(p)) .collect::<Vec<_>>().join(" ");
        let cmd = format!("{sudo}rm -f -- {list}; \
            for f in {list}; do [ -e \"$f\" ] && echo \"FAIL\\t$f\"; done; echo DONE");
        let out = run(cmd).await.unwrap_or_else(|e| format!("FAIL\t{e}"));
        let failed: std::collections::HashSet<String> = out.lines()
            .filter_map(|l| l.strip_prefix("FAIL\t").map(str::to_string)) .collect();
        for (size, path, title) in chunk {
            let ok = !failed.contains(path);
            if ok { deleted_bytes += size; }
            records.push(json!({ "path": path, "bytes": size, "title": title,
                "status": if ok { "deleted" } else { "failed" } })); } }
    let rescan_out = run(scan_cmd).await.unwrap_or_default();
    let remaining_bytes: u64 = rescan_out.lines().filter_map(|line| {
        let (size, path) = line.split_once('\t')?;
        if lm_monitor::disk_knowledge::identify(path).level == "safe" { size.trim().parse::<u64>().ok() } else { None }
    }).sum();
    let df_after = df_avail(run( "df -B1 --output=avail / 2>/dev/null | tail -1".into()) .await.unwrap_or_default());
    let deleted_count = records.iter() .filter(|r| r["status"] == "deleted").count();
    let result = json!({ "deleted_count": deleted_count, "deleted_bytes": deleted_bytes,
        "remaining_safe_bytes": remaining_bytes, "df_avail_before": df_before, "df_avail_after": df_after,
        "df_freed_bytes": df_after - df_before, "records": records }); feed("磁盘清理完成", "info", format!(
        "任务「{}」删除 safe 垃圾 {deleted_count} 项共 {deleted_bytes} 字节，\
         复扫剩余 safe {remaining_bytes} 字节，df 可用变化 {} 字节", ctx.schedule.name, df_after - df_before));
    audit_event(&ctx.state, "schedule", "disk_cleanup_safe", lm_core::AuditResult::Completed, &ctx.schedule.id,
        &format!("删除 safe 垃圾 {deleted_count} 项 {deleted_bytes} 字节"));
    let mut extracted = Map::new(); extracted.insert("deleted_count".into(), json!(deleted_count));
    extracted.insert("deleted_bytes".into(), json!(deleted_bytes));
    extracted.insert("pending_confirmation".into(), json!(false));
    Ok((format!("磁盘清理完成：删除 {deleted_count}/{} 项共 {deleted_bytes} 字节，\
        复扫剩余 safe {remaining_bytes} 字节，df 可用变化 {} 字节\n{}", candidates.len(), df_after - df_before,
        trunc_pub(&result.to_string())), extracted)) }

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mail_config_global_default_and_task_override() {
        let global = json!({ "host": "smtp.example.com", "port": 465,
            "encryption": "ssl", "username": "ops@example.com",
            "password": "global-pw", "from": "ops@example.com",
            "to": "default@example.com" });
        // 任务只覆盖收件人：其余全用全局（旧默认 port=25 不顶全局）
        let r = resolve_mail_config(&json!({ "to": "task@example.com",
            "host": "", "port": 25, "from": "" }), &global);
        assert_eq!(s(&r, "host"), "smtp.example.com");
        assert_eq!(r["port"], json!(465));
        assert_eq!(s(&r, "to"), "task@example.com");
        assert_eq!(s(&r, "password"), "global-pw");
        // 旧任务自带 SMTP：字段非空回退旧配置，不被全局覆盖
        let legacy = resolve_mail_config(&json!({ "host": "mail.old.com",
            "port": 587, "to": "old@example.com", "username": "old",
            "password": "old-pw", "tls": true }), &global);
        assert_eq!(s(&legacy, "host"), "mail.old.com");
        assert_eq!(legacy["port"], json!(587));
        assert_eq!(s(&legacy, "password"), "old-pw");
        // 全局未配 + 任务未配：host 为空，发送时明确报错引导设置页
        let empty = resolve_mail_config(&json!({ "to": "a@b.c" }), &json!({}));
        assert!(s(&empty, "host").is_empty());
    }
    #[test]
    fn mail_encryption_inference() {
        assert_eq!(mail_encryption(&json!({ "encryption": "ssl" }), 25), "ssl");
        assert_eq!(mail_encryption(&json!({ "encryption": "starttls" }), 465),
            "starttls");
        assert_eq!(mail_encryption(&json!({ "encryption": "none" }), 465), "none");
        assert_eq!(mail_encryption(&json!({ "tls": true }), 587), "starttls");
        assert_eq!(mail_encryption(&json!({ "tls": true }), 465), "ssl");
        assert_eq!(mail_encryption(&json!({}), 465), "ssl");
        assert_eq!(mail_encryption(&json!({}), 587), "starttls");
        assert_eq!(mail_encryption(&json!({}), 25), "none");
    }
    #[test]
    fn b64_and_run_shape() {
        assert_eq!(b64_encode(b"user"), "dXNlcg==");
        assert_eq!(b64_encode(b"a"), "YQ==");
        let mut r = lm_core::TaskRecord::new("pipeline", "每晚磁盘清理（SSH）");
        r.schedule_id = "s1".into();
        r.status = lm_core::TaskStatus::Paused;
        r.started_at = 100;
        r.payload = json!({ "run_detail": { "trigger": "time",
            "waiting_approval": { "step_index": 1 },
            "steps": [{ "step_id": "s2", "name": "清理", "action": "disk_cleanup_safe",
                "status": "success", "duration_ms": 5,
                "targets": [{ "target": "服务器A", "status": "success",
                    "output": "ok", "error": "" }] }] } });
        let shape = run_shape(&r);
        assert_eq!(shape["status"], "awaiting_approval");
        assert_eq!(shape["started_at"], 100_000);
        assert_eq!(shape["steps"][0]["target_label"], "服务器A");
    }
    fn test_schedule(kind: &str) -> lm_core::Schedule {
        serde_json::from_value(json!({ "id": "s1", "name": "测试",
            "kind": kind, "interval_minutes": 1, "anchor_at": 1000,
            "enabled": true,
            "payload": { "action": "remind" } })).unwrap()
    }
    #[test]
    fn s09_import_sanitized_to_disabled_draft() {
        let mut sch = test_schedule("interval");
        sch.enabled = true;
        sch.last_run_at = 123;
        sch.payload = json!({ "action": "pipeline", "preauthorized": true,
            "spec": { "preauthorized": true, "steps": [
                { "action": "sql", "config": { "preauthorized": true } }] } });
        let clean = sanitize_imported(sch);
        assert!(!clean.enabled);
        assert_eq!(clean.last_run_at, 0);
        assert!(clean.payload.get("preauthorized").is_none());
        assert!(clean.payload.pointer("/spec/preauthorized").is_none());
        assert!(clean.payload
            .pointer("/spec/steps/0/config/preauthorized").is_none());
    }
    #[test]
    fn s11_enumerate_and_select_slots() {
        let sch = test_schedule("interval");
        let (slots, truncated) = enumerate_slots(&sch, 1000, 1300, 1000);
        assert!(!truncated);
        assert_eq!(slots, vec![1060, 1120, 1180, 1240, 1300]);
        // 正常 tick 全跑；missed 按策略 skip/latest/all
        assert_eq!(select_slots(slots.clone(), false, "skip").0.len(), 5);
        let (run, skip) = select_slots(slots.clone(), true, "skip");
        assert!(run.is_empty() && skip.len() == 5);
        let (run, skip) = select_slots(slots.clone(), true, "latest");
        assert_eq!(run, vec![1300]);
        assert_eq!(skip.len(), 4);
        let (run, skip) = select_slots(slots, true, "all");
        assert_eq!(run.len(), 5);
        assert!(skip.is_empty());
    }
    #[test]
    fn retry_failed_only_keeps_failed_step_targets() {
        let payload = json!({ "run_detail": { "steps": [
            { "targets": [
                { "target_index": 0, "status": "completed" },
                { "target_index": 1, "status": "failed" } ] },
            { "targets": [ { "target_index": 0, "status": "completed" } ] },
            { "targets": [ { "target_index": 2, "status": "timeout" } ] },
        ] } });
        let failed = failed_step_targets(&payload);
        assert_eq!(failed, vec![(0, vec![1]), (2, vec![2])]);
        let spec = json!({
            "targets": [ { "type": "local" }, { "type": "ssh", "asset_id": "a" },
                         { "type": "ssh", "asset_id": "b" } ],
            "steps": [
                { "id": "s1", "action": "backup_db", "config": {} },
                { "id": "s2", "action": "notify", "config": {} },
                { "id": "s3", "action": "shell", "config": {} },
            ] });
        let retry = retry_spec_of(&spec, &failed).expect("retry spec");
        let steps = retry["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 2, "成功步骤不重跑");
        assert_eq!(steps[0]["id"], "s1");
        assert_eq!(steps[0]["config"]["targets"].as_array().unwrap().len(), 1);
        assert_eq!(steps[0]["config"]["targets"][0]["asset_id"], "a");
        assert_eq!(steps[1]["config"]["targets"][0]["asset_id"], "b");
        // 旧记录无详情：识别为空，命令层报错不整任务重跑
        assert!(failed_step_targets(&json!({})).is_empty());
        // 目标下标对不上当前定义：拒绝
        assert!(retry_spec_of(&spec, &[(0, vec![9])]).is_none());
    }
    #[test]
    fn s13_metric_sustained_threshold_fires_once() {
        // 持续越界满 60 秒才触发（旧实现永不触发）
        let (e, fire) = metric_step(&json!({}), 95.0, 90.0, 5.0,
            ">", 60, 1000);
        assert!(!fire);
        let (e, fire) = metric_step(&e, 96.0, 90.0, 5.0, ">", 60, 1030);
        assert!(!fire);
        let (e, fire) = metric_step(&e, 96.0, 90.0, 5.0, ">", 60, 1060);
        assert!(fire);
        // 同一 episode 不重复触发
        let (e, fire) = metric_step(&e, 97.0, 90.0, 5.0, ">", 60, 1120);
        assert!(!fire);
        // 回落到迟滞带外恢复，再越界重新计时
        let (e, fire) = metric_step(&e, 80.0, 90.0, 5.0, ">", 60, 1180);
        assert!(!fire);
        assert_eq!(e["fired"], json!(false));
        let (_e, fire) = metric_step(&e, 95.0, 90.0, 5.0, ">", 0, 1240);
        assert!(fire);
    }
    #[test]
    fn notify_template_renders_known_vars_only() {
        let vars = vec![("task.name", "备份".to_string()),
            ("status", "失败".to_string()), ("error", "超时".to_string())];
        assert_eq!(render_notify_template(
            "「{{task.name}}」{{status}}：{{error}} {{unknown}}", &vars),
            "「备份」失败：超时 {{unknown}}");
    }
    #[test]
    fn s13_heartbeat_first_registration_then_timeout() {
        // last_ping=0 首次登记起始点，不立即触发
        let (hb, fire) = heartbeat_step(&json!({}), 1000, 3600);
        assert!(!fire);
        let hb = hb.expect("registered");
        assert_eq!(hb["registered_at"], json!(1000));
        // interval 内不触发，超过后触发一次
        let (none, fire) = heartbeat_step(&hb, 2000, 3600);
        assert!(none.is_none() && !fire);
        let (hb, fire) = heartbeat_step(&hb, 5000, 3600);
        assert!(fire);
        let hb = hb.expect("alerted");
        let (_none, fire) = heartbeat_step(&hb, 6000, 3600);
        assert!(!fire);
        // 有 ping 后按 last_ping 判超时
        let hb = json!({ "last_ping": 10000, "alerted_for": 0,
            "registered_at": 1000 });
        let (_hb, fire) = heartbeat_step(&hb, 14000, 3600);
        assert!(fire);
    }
    #[test]
    fn s13_conn_fanout_same_prev_for_all_tasks() {
        // 同 asset 两个任务共用同一 prev，都能看到迁移
        for _ in 0..2 {
            assert!(conn_transition_fires("online", "offline",
                "offline"));
        }
        assert!(!conn_transition_fires("", "offline", "offline"));
        assert!(!conn_transition_fires("offline", "offline",
            "offline"));
    }
    #[test]
    fn s13_set_path_preserves_cooldown() {
        let mut root = json!({ "cooldown": { "s1": 999 },
            "metric": { "s1:0": { "active": true } } });
        set_path_value(&mut root, &["metric", "s1:0"],
            json!({ "active": false }));
        // 按键更新不整体覆盖，cooldown 保留
        assert_eq!(root.pointer("/cooldown/s1")
            .and_then(|v| v.as_i64()), Some(999));
        assert_eq!(root.pointer("/metric/s1:0/active"),
            Some(&json!(false)));
    }
    #[test]
    fn s17_queue_outcome_classification() {
        use lm_core::TaskStatus;
        assert_eq!(queue_start_outcome(TaskStatus::Queued, "", 0),
            QueueOutcome::Ack);
        assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
            "任务已禁用，取消本次运行", 1), QueueOutcome::Ack);
        assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
            "上次未结束，已排队等待", 99), QueueOutcome::Release);
        assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
            "启动占位持久化失败，拒绝启动：x", 1),
            QueueOutcome::Release);
        assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
            "启动占位持久化失败，拒绝启动：x", QUEUE_MAX_FAILURES),
            QueueOutcome::DeadLetter);
    }
    #[test]
    fn s18_webhook_parse_full_body_and_limits() {
        // body 未读满 Content-Length -> NeedMore，不当完整请求
        let partial = b"POST /hook/s1 HTTP/1.1\r\nContent-Length: 10\r\n\r\n{\"a\":";
        assert_eq!(parse_webhook_request(partial), WebhookParse::NeedMore);
        let full = b"POST /hook/s1?token=t HTTP/1.1\r\nContent-Length: 7\r\nX-LmDesk-Event-Id: e1\r\n\r\n{\"a\":1}";
        match parse_webhook_request(full) {
            WebhookParse::Ok(req) => {
                assert_eq!(req.path, "/hook/s1");
                assert_eq!(req.body, b"{\"a\":1}");
                assert_eq!(webhook_event_id(&req, &json!({})),
                    Some("e1".to_string()));
            }
            other => panic!("expected Ok, got {other:?}"),
        }
        // 超上限直接 413，不等读完
        let big = format!("POST /hook/s1 HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            WEBHOOK_MAX_BODY + 1);
        assert!(matches!(parse_webhook_request(big.as_bytes()),
            WebhookParse::Error(413, _)));
        // POST 无 Content-Length -> 411
        let no_cl = b"POST /hook/s1 HTTP/1.1\r\nHost: x\r\n\r\n";
        assert!(matches!(parse_webhook_request(no_cl),
            WebhookParse::Error(411, _)));
        // chunked 完整解码
        let chunked = b"POST /hook/s1 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
        match parse_webhook_request(chunked) {
            WebhookParse::Ok(req) => assert_eq!(req.body, b"hello"),
            other => panic!("expected Ok, got {other:?}"),
        }
    }
    #[test]
    fn s18_webhook_event_dedupe() {
        let mut root = json!({});
        assert!(claim_webhook_event_value(&mut root, "s1", "e1", 100));
        assert!(!claim_webhook_event_value(&mut root, "s1", "e1", 101));
        assert!(claim_webhook_event_value(&mut root, "s2", "e1", 101));
    }
    #[test]
    fn s03_s20_runs_filter_empty_task_id_means_all() {
        let mk = |id: &str, sid: &str| {
            let mut r = lm_core::TaskRecord::new("pipeline", "t");
            r.id = id.into();
            r.source = "schedule".into();
            r.schedule_id = sid.into();
            r
        };
        let runs = vec![mk("a", "s1"), mk("b", "s2"), mk("c", "s1")];
        assert_eq!(filter_schedule_runs(runs.clone(), "", 10).len(), 3);
        let only = filter_schedule_runs(runs, "s1", 10);
        assert_eq!(only.len(), 2);
        assert!(only.iter().all(|r| r.schedule_id == "s1"));
    }
}

