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
    // P12 每任务最近 100 条：window 分组一次轻量查询（不读
    // payload/log），单次遍历分组；旧实现全量宽记录每任务 clone
    // 一份再 filter，O(任务×记录×payload)，且低频任务会被全局
    // 每状态 1000 条上限挤掉
    let grouped = with_store_state(state.inner(), |st| {
        st.schedule_runs_recent_grouped(100).map_err(friendly)
    })?;
    let mut runs_by_schedule: StdHashMap<&str, Vec<&lm_core::ScheduleRunLight>> =
        StdHashMap::new();
    for run in &grouped {
        runs_by_schedule.entry(run.schedule_id.as_str()).or_default().push(run);
    }
    for sch in &schedules {
        let empty: Vec<&lm_core::ScheduleRunLight> = Vec::new();
        let runs = runs_by_schedule.get(sch.id.as_str()).unwrap_or(&empty);
        let stats: Vec<sl::RunStat> = runs.iter().map(|r| sl::RunStat {
            status: r.status.as_str().into(), started_at: r.started_at,
            finished_at: r.finished_at, error: r.error.clone() }).collect();
        let health = sl::health_score(&stats);
        all_stats.extend(stats);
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


#[cfg(test)]
mod tests;

// —— 以下为拆分出的子模块（保持原有外部路径不变）——
mod notify;
pub(crate) use notify::*;
#[allow(unused_imports)] use notify::*;
mod triggers;
pub(crate) use triggers::*;
#[allow(unused_imports)] use triggers::*;
mod webhook;
pub(crate) use webhook::*;
#[allow(unused_imports)] use webhook::*;
mod disk_cleanup;
pub(crate) use disk_cleanup::*;
#[allow(unused_imports)] use disk_cleanup::*;
