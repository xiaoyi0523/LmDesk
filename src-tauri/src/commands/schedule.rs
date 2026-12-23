//! 定时任务大模块命令层：dry-run/历史/日历/下次时间/模板/导入导出/
//! 版本/回收站/审批/心跳/事件触发/健康分/回放/全局变量，及通知渠道、
//! 触发器运行时（文件/连接/指标/心跳/webhook 监听）、执行 URL 与
//! disk_cleanup_safe 动作。版本/回收站/模板/全局变量/触发状态经
//! guard_state KV 加密存。新命令时间戳为毫秒 epoch；Schedule 本体秒。
use crate::*; use lm_core::schedule_logic as sl; use serde_json::{json, Map, Value};
use std::collections::HashMap as StdHashMap; use std::sync::{Mutex as StdMutex, OnceLock};

fn find_schedule(state: &AppState, id: &str) -> Result<lm_core::Schedule, String> {
    with_store_state(state, |st| st.schedule_list().map_err(friendly))? .into_iter().find(|x| x.id == id)
        .ok_or_else(|| "定时任务不存在".to_string()) }
fn schedule_runs_of(state: &AppState, schedule_id: &str, limit: usize)
    -> Vec<lm_core::TaskRecord> { with_store_state(state, |st| st.task_list(None, None, 1000).map_err(friendly))
        .unwrap_or_default().into_iter() .filter(|t| t.source == "schedule"
            && (schedule_id.is_empty() || t.schedule_id == schedule_id)) .take(limit.max(1)).collect() }
// ---------- 版本 / 回收站钩子（schedule_upsert/delete 命令调用） ----------
pub(crate) fn record_version_before_save(state: &AppState, incoming: &lm_core::Schedule) {
    if incoming.id.trim().is_empty() { return; }
    let Ok(old) = find_schedule(state, &incoming.id) else { return; };
    if serde_json::to_string(&old).ok() == serde_json::to_string(incoming).ok() {
        return; }
    let mut kv = kv_read(state, "schedule_versions");
    if let Some(obj) = kv.as_object_mut() {
        let list = obj.entry(incoming.id.clone()).or_insert_with(|| json!([]));
        if let Some(arr) = list.as_array_mut() {
            let version = arr.len() as u64 + 1; arr.push(json!({ "version": version, "at": now_secs(), "note": "保存前版本",
                "schedule": serde_json::to_value(&old).unwrap_or(Value::Null) }));
            if arr.len() > 20 { arr.drain(..arr.len() - 20); } } }
    kv_write(state, "schedule_versions", kv); }
pub(crate) fn record_trash(state: &AppState, schedule: &lm_core::Schedule) {
    let mut kv = kv_read(state, "schedule_trash");
    if let Some(obj) = kv.as_object_mut() {
        let list = obj.entry("items").or_insert_with(|| json!([]));
        if let Some(arr) = list.as_array_mut() { arr.push(json!({ "deleted_at": now_secs(),
                "schedule": serde_json::to_value(schedule).unwrap_or(Value::Null) }));
            if arr.len() > 50 { arr.drain(..arr.len() - 50); } } }
    kv_write(state, "schedule_trash", kv); }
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
    let spec = spec_of(&schedule);
    let mut vars = global_vars(state.inner());
    if let Some(v) = spec.get("variables").and_then(|x| x.as_object()) {
        for (k, val) in v { vars.insert(k.clone(), val.clone()); } }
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
                    "output": "", "error": "" })); } else {
                for t in targets { steps.push(json!({ "id": step["step_id"], "name": step["name"], "action": step["action"],
                        "status": t["status"], "duration_ms": step["duration_ms"],
                        "target_label": t["target"], "output": t["output"], "error": t["error"] })); } } } }
    json!({ "id": r.id, "task_id": r.schedule_id, "task_name": r.title,
        "trigger": detail.get("trigger").cloned().unwrap_or_else(|| json!("")),
        "status": status, "started_at": r.started_at * 1000, "finished_at": r.finished_at * 1000,
        "duration_ms": if r.finished_at > r.started_at { (r.finished_at - r.started_at) * 1000 } else { 0 },
        "summary": r.log.chars().take(500).collect::<String>(), "error": r.error, "steps": steps }) }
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
        for _ in 0..200 {
            match sch.next_run(cursor) { Some(t) if t < to_s => { events.push(json!({ "task_id": sch.id, "name": sch.name,
                        "at": t * 1000, "kind": sch.kind, "enabled": sch.enabled, "important": spec.get("important")
                            .and_then(|v| v.as_bool()).unwrap_or(false), "group": s(&spec, "group") })); cursor = t; }
                _ => break, } } }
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
                    "weekday": t["weekday"], "payload": t["payload"] } })); } }
    Ok(out) }
#[tauri::command]
pub(crate) fn schedule_template_save(state: State<'_, AppState>, task_id: String, name: String) -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &task_id)?;
    let mut kv = kv_read(state.inner(), "schedule_templates");
    let item = json!({ "name": if name.trim().is_empty() { schedule.name.clone() } else { name },
        "kind": schedule.kind, "builtin": false, "created_at": now_secs() * 1000,
        "payload": schedule.payload, "cron_expr": schedule.cron_expr, "interval_minutes": schedule.interval_minutes,
        "hour": schedule.hour, "minute": schedule.minute, "weekday": schedule.weekday });
    if let Some(obj) = kv.as_object_mut() {
        let list = obj.entry("items").or_insert_with(|| json!([]));
        if let Some(arr) = list.as_array_mut() { arr.push(item.clone()); } }
    kv_write(state.inner(), "schedule_templates", kv); audit_event(state.inner(), "schedule", "schedule_template_save",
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
    let save_one = |mut sch: lm_core::Schedule, imported: &mut Vec<Value>, errors: &mut Vec<String>| {
        if sch.id.is_empty() || existing.contains(&sch.id) { sch.id = lm_core::TaskRecord::new("pipeline", "").id; }
        sch.last_run_at = 0;
        match validate_dep_cycle(state.inner(), &sch) .and_then(|_| with_store_state(state.inner(),
                |st| st.schedule_upsert(sch.clone()).map_err(friendly))) { Ok(saved) => imported.push(json!({ "id": saved.id,
                "name": saved.name })), Err(e) => errors.push(format!("{}：{e}", sch.name)), } };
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
                "kind": "cron", "cron_expr": cron, "enabled": true, "payload": { "action": "pipeline", "spec": {
                    "group": "crontab 导入", "targets": [{ "type": "local", "label": "本机" }],
                    "steps": [{ "id": "s1", "name": "本地命令", "action": "local_command", "config": { "command": command },
                        "condition": "success", "timeout_secs": 600, "retry_count": 0 }],
                    "triggers": [{ "type": "time", "config": {} }], "schedule": { "cron": cron }, "policies": {},
                    "variables": {}, "dependencies": [] } } })) .map_err(|e| e.to_string())?;
            save_one(sch, &mut imported, &mut errors); }
        if imported.is_empty() && errors.is_empty() { errors.push("未识别到 crontab 行或 JSON 任务".into()); } }
    audit_event(state.inner(), "schedule", "schedule_import", lm_core::AuditResult::Completed, "",
        &format!("导入 {} 个定时任务，失败 {} 个", imported.len(), errors.len()));
    Ok(json!({ "imported": imported.len(), "tasks": imported, "errors": errors, "note": "导出时剥离的密钥需重新填写" })) }
// ---------- 版本 / 回收站 / 审批 / 心跳 / 事件 / 健康 / 回放 / 全局变量 ----------
#[tauri::command]
pub(crate) fn schedule_versions(state: State<'_, AppState>, id: String)
    -> Result<Vec<Value>, String> {
    let kv = kv_read(state.inner(), "schedule_versions"); Ok(kv.get(&id).and_then(|v| v.as_array()).cloned().unwrap_or_default()
        .iter().map(|e| json!({ "version": e["version"], "at": e["at"].as_i64().unwrap_or(0) * 1000,
            "note": e.get("note").cloned() .unwrap_or_else(|| json!("保存前版本")), "schedule": e["schedule"] })).collect()) }
#[tauri::command]
pub(crate) fn schedule_rollback(state: State<'_, AppState>, id: String, version: u64) -> Result<lm_core::Schedule, String> {
    let kv = kv_read(state.inner(), "schedule_versions");
    let entry = kv.get(&id).and_then(|v| v.as_array()) .and_then(|arr| arr.iter()
            .find(|e| e["version"].as_u64() == Some(version))) .cloned().ok_or_else(|| format!("版本 {version} 不存在"))?;
    let mut sch: lm_core::Schedule = serde_json::from_value( entry["schedule"].clone()).map_err(|e| e.to_string())?;
    sch.id = id.clone(); record_version_before_save(state.inner(), &sch);
    let saved = with_store_state(state.inner(), |st| st.schedule_upsert(sch).map_err(friendly))?;
    if !saved.enabled { purge_pending_queue(state.inner(), &saved.id); }
    audit_event(state.inner(), "schedule", "schedule_rollback", lm_core::AuditResult::Completed, &id,
        &format!("定时任务回滚到版本 {version}")); Ok(saved) }
#[tauri::command]
pub(crate) fn schedule_trash_list(state: State<'_, AppState>)
    -> Result<Vec<Value>, String> {
    let kv = kv_read(state.inner(), "schedule_trash");
    Ok(kv.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() .iter().map(|e| json!({
            "deleted_at": e["deleted_at"].as_i64().unwrap_or(0) * 1000, "schedule": e["schedule"] })).collect()) }
#[tauri::command]
pub(crate) fn schedule_trash_restore(state: State<'_, AppState>, id: String)
    -> Result<lm_core::Schedule, String> {
    let mut kv = kv_read(state.inner(), "schedule_trash");
    let mut found: Option<lm_core::Schedule> = None;
    if let Some(arr) = kv.get_mut("items").and_then(|v| v.as_array_mut()) {
        if let Some(pos) = arr.iter().position(|e|
            e.pointer("/schedule/id").and_then(|v| v.as_str())
                == Some(id.as_str())) {
            let entry = arr.remove(pos); found = serde_json::from_value(entry["schedule"].clone()).ok(); } }
    let sch = found.ok_or_else(|| "回收站中无此任务".to_string())?; kv_write(state.inner(), "schedule_trash", kv);
    let saved = with_store_state(state.inner(), |st| st.schedule_upsert(sch).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "schedule_trash_restore", lm_core::AuditResult::Completed, &id, "定时任务从回收站恢复");
    Ok(saved) }
fn save_task_pub(state: &AppState, task: &lm_core::TaskRecord) {
    let _ = with_store_state(state, |st| st.task_upsert(task.clone()).map_err(friendly)); }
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
    if !approved { task.status = lm_core::TaskStatus::Failed; task.finished_at = now_secs(); task.error = "审批被拒绝，流水线终止".into();
        task.detail = String::new();
        if let Some(obj) = task.payload.as_object_mut() { obj["run_detail"]["waiting_approval"] = Value::Null; }
        save_task_pub(state.inner(), &task);
        let _ = app.emit("schedule-run-finished", json!({ "run_id": task.id, "schedule_id": schedule.id,
            "status": "failed", "error": task.error }));
        return Ok(task); }
    let resume_json = task.payload.pointer("/run_detail/resume") .cloned().unwrap_or_else(|| json!({}));
    let mut vars: Map<String, Value> = resume_json.get("vars") .and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for (k, v) in global_vars(state.inner()) { vars.entry(k).or_insert(v); }
    let resume = Resume { start_index: resume_json["step_index"].as_u64().unwrap_or(0) as usize, vars,
        results: resume_json.get("results").and_then(|v| v.as_array()) .cloned().unwrap_or_default(),
        prev_ok: resume_json["prev_ok"].as_bool().unwrap_or(true),
        any_failed: resume_json["any_failed"].as_bool().unwrap_or(false),
        approved_step: resume_json["step_index"].as_u64().map(|n| n as usize), }; task.status = lm_core::TaskStatus::Running;
    task.detail = String::new(); save_task_pub(state.inner(), &task);
    let task2 = task.clone();
    let st = state.inner().clone(); tauri::async_runtime::spawn(async move {
        execute_pipeline(app, st, task2, schedule, "approval".into(), json!({}), Some(resume), 0).await; }); Ok(task) }
#[tauri::command]
pub(crate) fn schedule_heartbeat(state: State<'_, AppState>, id: String, token: String) -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &id)?;
    let spec = spec_of(&schedule);
    let expected = spec.get("triggers").and_then(|v| v.as_array())
        .and_then(|ts| ts.iter().find(|t| s(t, "type") == "heartbeat"))
        .map(|t| s(t.get("config").unwrap_or(&Value::Null), "token")) .unwrap_or_default();
    if !expected.is_empty() && token != expected {
        return Err("心跳 token 不匹配".into()); }
    let mut kv = trigger_state(state.inner());
    if let Some(obj) = kv.as_object_mut() {
        let hb = obj.entry("heartbeat").or_insert_with(|| json!({}));
        hb[&id] = json!({ "last_ping": now_secs(), "alerted_for": 0 }); }
    save_trigger_state(state.inner(), kv); Ok(json!({ "ok": true, "id": id, "at": now_secs() * 1000 })) }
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
    for sch in &schedules {
        let runs = schedule_runs_of(state.inner(), &sch.id, 100);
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
    for sch in schedules.iter().filter(|x| x.enabled) {
        let off = i64::from(sch.tz_offset_minutes) * 60;
        let mut cursor = now;
        for _ in 0..200 {
            match sch.next_run(cursor) { Some(t) if t < now + 7 * 86400 => {
                    let local = t + off;
                    let day = (local.div_euclid(86400) + 4).rem_euclid(7);
                    let hour = local.rem_euclid(86400) / 3600; *heat.entry((day, hour)).or_default() += 1; cursor = t; }
                _ => break, } } }
    let clusters: Vec<Value> = sl::failure_clusters(&all_stats).iter()
        .map(|c| json!({ "kind": c["category"], "label": c["category"],
            "count": c["count"], "sample": c["sample"] })).collect(); Ok(json!({ "score": if scores.is_empty() { Value::Null }
            else { json!((scores.iter().sum::<f64>()
                / scores.len() as f64).round()) }, "tasks": per_task, "heatmap": heat.iter().map(|((day, hour), count)| json!({
            "day": day, "hour": hour, "count": count })).collect::<Vec<_>>(), "clusters": clusters })) }
#[tauri::command]
pub(crate) fn schedule_replay<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, run_id: String)
    -> Result<lm_core::TaskRecord, String> {
    let run = with_store_state(state.inner(), |st| st.task_get(&run_id).map_err(friendly))?
        .ok_or_else(|| "运行记录不存在".to_string())?;
    let schedule = find_schedule(state.inner(), &run.schedule_id)?;
    let mut extra = Map::new();
    if let Some(vars) = run.payload.pointer("/run_detail/variables") .and_then(|v| v.as_object()) {
        for (k, v) in vars {
            let text = v.as_str().unwrap_or(""); extra.insert(k.clone(),
                serde_json::from_str(text).unwrap_or_else(|_| json!(text))); } }
    audit_event(state.inner(), "schedule", "schedule_replay", lm_core::AuditResult::Completed, &run_id, "用历史输入变量回放重跑");
    Ok(start_pipeline_run(app, state.inner().clone(), &schedule, &format!("replay:{run_id}"), Value::Object(extra), true)) }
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
    let mut out = Map::new();
    for (k, v) in &normalized {
        let secret = v.get("secret").and_then(|x| x.as_bool()).unwrap_or(false);
        let mut value = v.get("value").cloned().unwrap_or_else(|| v.clone());
        if secret && value.as_str().map(|x| x.is_empty()).unwrap_or(false) {
            if let Some(old_v) = old_vars.get(k) { value = old_v.get("value").cloned().unwrap_or(Value::Null); } }
        out.insert(k.clone(), json!({ "value": value, "secret": secret })); }
    kv_write(state.inner(), "schedule_global_vars", json!({ "variables": out }));
    audit_event(state.inner(), "schedule", "schedule_global_vars_set", lm_core::AuditResult::Completed, "",
        &format!("全局变量更新 {} 个（密钥加密存、不回显）", out.len())); schedule_global_vars_get(state) }
// ---------- 通知渠道 ----------
fn trunc_pub(text: &str) -> String { lm_core::guard::redact_str(text).chars().take(500).collect() }
pub(crate) async fn send_channels<R: tauri::Runtime>(ctx: &Ctx<R>, channels: &[String], cfg: &Value,
    title: &str, text: &str, level: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for ch in channels {
        let r = match ch.as_str() { "feed" => {
                let _ = ctx.app.emit("schedule-feed", json!({ "title": title, "text": text, "level": level,
                    "schedule_id": ctx.schedule.id, "at": now_secs() * 1000 })); Ok(()) }
            "toast" => {
                let _ = ctx.app.emit("schedule-toast", json!({ "title": title, "text": text, "level": level })); Ok(()) }
            "webhook" => {
                let url = s(cfg, "webhook_url");
                if url.is_empty() { webhook_notify(&ctx.state, &json!({ "event": "schedule_notify", "title": title,
                        "text": lm_core::guard::redact_str(text), "level": level, "schedule_id": ctx.schedule.id,
                        "at": now_secs() })).await.map(|_| ()) } else { post_webhook(&url, b(cfg, "allow_private"), &json!({
                        "title": title, "text": lm_core::guard::redact_str(text), "level": level, "at": now_secs() })).await } }
            "system" => system_notify(title, text).await,
            "email" => {
                let email = cfg.get("email").cloned().unwrap_or_else(|| json!({})); smtp_send(&email, title, text).await }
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
/// 最小 SMTP（明文 + AUTH LOGIN）。tls=true 如实报错，不假发。
async fn smtp_send(cfg: &Value, subject: &str, body: &str) -> Result<(), String> {
    if b(cfg, "tls") {
        return Err("SMTP TLS 尚未接入，请用明文端口或 Webhook 渠道（未假装发送）".into()); }
    let host = s(cfg, "host");
    let to = s(cfg, "to");
    if host.is_empty() || to.is_empty() {
        return Err("邮件渠道须配置 email.host 与 email.to".into()); }
    let port = cfg.get("port").and_then(|v| v.as_u64()).unwrap_or(25) as u16;
    let from = { let f = s(cfg, "from");
        if f.is_empty() { "lmdesk@localhost".into() } else { f } }; use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let stream = tokio::time::timeout(std::time::Duration::from_secs(15),
        tokio::net::TcpStream::connect((host.as_str(), port))).await .map_err(|_| "SMTP 连接超时".to_string())?
        .map_err(|e| format!("SMTP 连接失败：{e}"))?;
    let (reader, mut writer) = stream.into_split();
    let mut lines = tokio::io::BufReader::new(reader).lines();
    async fn expect(lines: &mut tokio::io::Lines<
        tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>>, codes: &[&str]) -> Result<String, String> {
        let mut last; loop {
            let line = tokio::time::timeout(std::time::Duration::from_secs(15), lines.next_line()).await
                .map_err(|_| "SMTP 响应超时".to_string())? .map_err(friendly)?.ok_or("SMTP 连接被关闭")?; last = line;
            if last.len() >= 4 && last.as_bytes()[3] == b' ' { break; }
            if last.len() < 4 { break; } }
        if codes.iter().any(|c| last.starts_with(c)) { Ok(last) }
        else { Err(format!("SMTP 响应异常：{last}")) } }
    macro_rules! send { ($cmd:expr) => {{ writer.write_all(format!("{}\r\n", $cmd).as_bytes()).await .map_err(friendly)?; }}; }
    expect(&mut lines, &["220"]).await?; send!("EHLO lmdesk"); expect(&mut lines, &["250"]).await?;
    let user = s(cfg, "username");
    if !user.is_empty() {
        let enc = |x: &str| b64_encode(x.as_bytes()); send!("AUTH LOGIN");
        expect(&mut lines, &["334"]).await?; send!(enc(&user)); expect(&mut lines, &["334"]).await?;
        send!(enc(&s(cfg, "password"))); expect(&mut lines, &["235"]).await?; }
    send!(format!("MAIL FROM:<{from}>")); expect(&mut lines, &["250"]).await?; send!(format!("RCPT TO:<{to}>"));
    expect(&mut lines, &["250", "251"]).await?; send!("DATA"); expect(&mut lines, &["354"]).await?;
    send!(format!("From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n.", body.replace('\n', "\r\n")));
    expect(&mut lines, &["250"]).await?; send!("QUIT"); Ok(()) }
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
        let _ = app.emit("task-failed", json!({ "id": task.id, "title": task.title, "error": task.error })); }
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
    if let Err(e) = send_channels(&ctx, &channels, &notify, &title, &text, level).await {
        audit_event(state, "schedule", "schedule_notify_failed", lm_core::AuditResult::Failed, &task.id, &e); } }
// ---------- 触发器运行时 ----------
fn trigger_cache() -> &'static StdMutex<Option<Value>> { static CACHE: OnceLock<StdMutex<Option<Value>>> = OnceLock::new();
    CACHE.get_or_init(|| StdMutex::new(None)) }
fn trigger_state(state: &AppState) -> Value {
    if let Ok(mut guard) = trigger_cache().lock() {
        if guard.is_none() { *guard = Some(kv_read(state, "schedule_state")); }
        return guard.clone().unwrap_or_else(|| json!({})); }
    kv_read(state, "schedule_state") }
fn save_trigger_state(state: &AppState, value: Value) {
    if let Ok(mut guard) = trigger_cache().lock() { *guard = Some(value.clone()); }
    kv_write(state, "schedule_state", value); }
fn fire_trigger<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, schedule: &lm_core::Schedule, trigger_name: &str, cfg: &Value,
    extra: Value) -> bool {
    if !schedule.enabled { return false; }
    let cooldown = cfg.get("cooldown_sec").and_then(|v| v.as_i64()).unwrap_or(60);
    if cooldown > 0 {
        let kv = trigger_state(state);
        let last = kv.pointer(&format!("/cooldown/{}", schedule.id)) .and_then(|v| v.as_i64()).unwrap_or(0);
        if now_secs() - last < cooldown { return false; }
        let mut kv = kv;
        if let Some(obj) = kv.as_object_mut() {
            let cd = obj.entry("cooldown").or_insert_with(|| json!({})); cd[&schedule.id] = json!(now_secs()); }
        save_trigger_state(state, kv); }
    audit_event(state, "schedule", "schedule_trigger", lm_core::AuditResult::Completed, &schedule.id,
        &format!("触发器 {trigger_name} 触发任务「{}」", schedule.name));
    start_pipeline_run(app.clone(), state.clone(), schedule, trigger_name, extra, false); true }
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
    for (id, trigger, extra, _queued_at) in take_pending_queue(&state) {
        match find_schedule(&state, &id) {
            Err(_) => audit_event(&state, "schedule", "schedule_queue_drop",
                lm_core::AuditResult::Cancelled, &id,
                "排队运行已取消：任务已被删除"),
            Ok(sch) if !sch.enabled => audit_event(&state, "schedule",
                "schedule_queue_drop", lm_core::AuditResult::Cancelled, &id,
                &format!("排队运行已取消：任务「{}」已被禁用", sch.name)),
            Ok(sch) => {
                if active_count(&state, &id) == 0 {
                    start_pipeline_run(app.clone(), state.clone(), &sch, &trigger, extra, false);
                } else { queue_pending_run(&state, &id, &trigger, extra); } }
        }
    }
    let schedules = with_store_state(&state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    let pipelines: Vec<&lm_core::Schedule> = schedules.iter() .filter(|x| x.enabled && is_pipeline(x)).collect();
    if pipelines.is_empty() { return; }
    ensure_webhook_listeners(&app, &state, &pipelines);
    let mut kv = trigger_state(&state);
    let mut dirty = false;
    let health = with_store_state(&state, |st| st.health_list().map_err(friendly)).unwrap_or_default();
    let has_metric = pipelines.iter().any(|sch| spec_of(sch) .get("triggers").and_then(|v| v.as_array())
        .map(|ts| ts.iter().any(|t| s(t, "type") == "metric")).unwrap_or(false));
    let metric_sample = if has_metric {
        let last = kv.pointer("/metric_last_sample") .and_then(|v| v.as_i64()).unwrap_or(0);
        if now_secs() - last >= 15 {
            if let Some(obj) = kv.as_object_mut() { obj.insert("metric_last_sample".into(), json!(now_secs())); }
            dirty = true;
            let monitor = state.monitor.clone(); tokio::task::spawn_blocking(move || monitor.sample_local(
                lm_monitor::SampleOptions { include_processes: false, ..Default::default() })).await.ok().and_then(|r| r.ok())
        } else { None } } else { None };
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
                    let last_ping = hb["last_ping"].as_i64().unwrap_or(0);
                    let alerted = hb["alerted_for"].as_i64().unwrap_or(0);
                    if last_ping > 0 && now_secs() - last_ping > interval
                        && alerted != last_ping {
                        if let Some(obj) = kv.as_object_mut() {
                            let map = obj.entry("heartbeat") .or_insert_with(|| json!({}));
                            map[&sch.id] = json!({ "last_ping": last_ping, "alerted_for": last_ping }); }
                        dirty = true; fire_trigger(&app, &state, sch, "heartbeat_timeout", &cfg, json!({ "last_ping": last_ping,
                                "interval_sec": interval })); } }
                "conn" => {
                    let asset_id = s(&cfg, "asset_id");
                    let Some(h) = health.iter().find(|h| h.asset_id == asset_id)
                    else { continue; };
                    let on = { let o = s(&cfg, "on");
                        if o.is_empty() { "offline".into() } else { o } };
                    let prev = kv.pointer(&format!("/conn/{asset_id}")) .and_then(|v| v.as_str()).unwrap_or("").to_string();
                    if prev != h.status {
                        if let Some(obj) = kv.as_object_mut() {
                            let map = obj.entry("conn") .or_insert_with(|| json!({})); map[&asset_id] = json!(h.status); }
                        dirty = true;
                        if !prev.is_empty() && h.status == on { fire_trigger(&app, &state, sch, &format!("conn:{on}"), &cfg,
                                json!({ "asset_id": asset_id, "status": h.status, "latency_ms": h.latency_ms })); } }
                    if on == "latency" {
                        let threshold = cfg.get("threshold_ms") .and_then(|v| v.as_f64()).unwrap_or(1000.0);
                        let hyst = cfg.get("hysteresis_ms") .and_then(|v| v.as_f64()).unwrap_or(100.0);
                        let active = kv.pointer(&format!("/conn_latency/{key}")) .and_then(|v| v.as_bool()).unwrap_or(false);
                        let (edge, new_active) = sl::threshold_edge( h.latency_ms.unwrap_or(0) as f64, threshold, hyst,
                            ">", active);
                        if new_active != active {
                            if let Some(obj) = kv.as_object_mut() {
                                let map = obj.entry("conn_latency") .or_insert_with(|| json!({}));
                                map[&key] = json!(new_active); }
                            dirty = true; }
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
                    let duration = cfg.get("duration_sec") .and_then(|v| v.as_i64()).unwrap_or(0);
                    let entry = kv.pointer(&format!("/metric/{key}")) .cloned().unwrap_or_else(|| json!({}));
                    let active = entry["active"].as_bool().unwrap_or(false);
                    let since = entry["since"].as_i64().unwrap_or(0);
                    let breached = if op == "<" { value < threshold }
                        else { value > threshold };
                    let (edge, new_active) = sl::threshold_edge( value, threshold, hyst, &op, active);
                    let new_since = if breached && since == 0 { now_secs() }
                        else if !breached { 0 } else { since };
                    if new_active != active || new_since != since {
                        if let Some(obj) = kv.as_object_mut() {
                            let map = obj.entry("metric") .or_insert_with(|| json!({}));
                            map[&key] = json!({ "active": new_active, "since": new_since, "value": value }); }
                        dirty = true; }
                    let sustained = duration <= 0
                        || (new_since > 0 && now_secs() - new_since >= duration);
                    if edge && sustained { fire_trigger(&app, &state, sch, &format!("metric:{metric}"), &cfg,
                            json!({ "metric": metric, "value": value, "threshold": threshold })); } }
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
                    if let Some(obj) = kv.as_object_mut() {
                        let map = obj.entry("file") .or_insert_with(|| json!({})); map[&key] = new_entry; }
                    dirty = true;
                    if let Some(name) = fire { save_trigger_state(&state, kv.clone());
                        fire_trigger(&app, &state, sch, name, &cfg, json!({ "path": path, "sig": sig }));
                        kv = trigger_state(&state); } }
                _ => {} } } }
    if dirty { save_trigger_state(&state, kv); } }
fn webhook_ports() -> &'static StdMutex<std::collections::HashSet<u16>> {
    static P: OnceLock<StdMutex<std::collections::HashSet<u16>>> = OnceLock::new();
    P.get_or_init(|| StdMutex::new(std::collections::HashSet::new())) }
fn ensure_webhook_listeners<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, pipelines: &[&lm_core::Schedule]) {
    let mut ports = std::collections::HashSet::new();
    for sch in pipelines {
        if let Some(triggers) = spec_of(sch).get("triggers") .and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let port = t.pointer("/config/port") .and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                if port > 0 { ports.insert(port); } } } }
    for port in ports {
        let fresh = webhook_ports().lock() .map(|mut set| set.insert(port)).unwrap_or(false);
        if !fresh { continue; }
        let (app, state) = (app.clone(), state.clone()); tauri::async_runtime::spawn(async move {
            let listener = match tokio::net::TcpListener::bind( ("127.0.0.1", port)).await { Ok(l) => l, Err(e) => {
                    audit_event(&state, "schedule", "webhook_listen_failed", lm_core::AuditResult::Failed, &port.to_string(),
                        &format!("Webhook 监听 127.0.0.1:{port} 失败：{e}"));
                    if let Ok(mut set) = webhook_ports().lock() { set.remove(&port); }
                    return; } }; loop {
                let Ok((mut socket, _)) = listener.accept().await else { break; };
                let (app, state) = (app.clone(), state.clone()); tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 65536];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let (status, body) = handle_webhook(&app, &state, port, &text);
                    let resp = format!("HTTP/1.1 {status}\r\nContent-Type: \
                        application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    let _ = socket.write_all(resp.as_bytes()).await; }); } }); } }
fn handle_webhook<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, port: u16, request: &str) -> (u16, String) {
    let first = request.lines().next().unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (path_only, query) = match path.split_once('?') { Some((p, q)) => (p.to_string(), q.to_string()),
        None => (path.clone(), String::new()), };
    let token_header = request.lines() .find_map(|l| l.to_ascii_lowercase().strip_prefix("x-lmdesk-token:")
            .map(|v| v.trim().to_string())) .unwrap_or_default();
    let token_query = query.split('&').find_map(|kv| kv.strip_prefix("token=")) .unwrap_or("").to_string();
    let body = request.split("\r\n\r\n").nth(1).unwrap_or("");
    let payload: Value = serde_json::from_str(body) .unwrap_or_else(|_| json!({ "raw": body }));
    let schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    for sch in schedules.iter().filter(|x| x.enabled && is_pipeline(x)) {
        let spec = spec_of(sch);
        if let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "webhook") {
                let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
                if cfg.get("port").and_then(|v| v.as_u64()).unwrap_or(0)
                    != u64::from(port) { continue; }
                let expect_path = { let p = s(&cfg, "path");
                    if p.is_empty() { format!("/hook/{}", sch.id) } else { p } };
                if path_only != expect_path { continue; }
                let expect_token = s(&cfg, "token");
                if !expect_token.is_empty() && token_header != expect_token
                    && token_query != expect_token {
                    return (401, json!({ "ok": false, "error": "token 不匹配" }).to_string()); }
                let fired = fire_trigger(app, state, sch, "webhook", &cfg, json!({ "webhook": payload }));
                return (200, json!({ "ok": true, "fired": fired, "schedule_id": sch.id }).to_string()); } } }
    (404, json!({ "ok": false, "error": "无匹配的 webhook 触发器" }).to_string()) }
pub(crate) async fn url_action<R: tauri::Runtime>(_ctx: &Ctx<R>, step: &Value, target: &Value, cfg: &Value)
    -> ActionOut {
    let url = { let u1 = s(cfg, "url");
        if u1.is_empty() { s(target, "host") } else { u1 } };
    if url.is_empty() { return Err("执行 URL 须填 url".into()); }
    let method = { let m = s(cfg, "method");
        if m.is_empty() { "GET".into() } else { m.to_uppercase() } };
    let allow_private = b(cfg, "allow_private");
    let max_redirects = u(cfg, "max_redirects", 5).min(20) as usize;
    let timeout = std::time::Duration::from_secs( u(cfg, "timeout_secs", 30).clamp(1, 600));
    let client = reqwest::Client::builder().timeout(timeout) .redirect(reqwest::redirect::Policy::none())
        .build().map_err(friendly)?;
    let mut current = url.clone();
    // query 参数拼接
    if let Some(q) = cfg.get("query").and_then(|x| x.as_object()) {
        let pairs: Vec<String> = q.iter().map(|(k, val)| format!( "{}={}", k, val.as_str().map(str::to_string)
                .unwrap_or_else(|| val.to_string()))).collect();
        if !pairs.is_empty() { current.push(if current.contains('?') { '&' } else { '?' });
            current.push_str(&pairs.join("&")); } }
    let mut redirects = 0usize; loop {
        // SSRF：每跳都校验（含 DNS 解析结果），内网默认拦截
        match lm_ai::local_web::fetch_url_risk_resolved(&current) {
            lm_ai::local_web::FetchRisk::Block(reason) => return Err(reason),
            lm_ai::local_web::FetchRisk::Private(reason) if !allow_private => {
                return Err(format!("URL 为内网地址已拦截（{reason}），\
                    需显式勾选 allow_private")); }
            _ => {} }
        let mut req = client.request( reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| format!("HTTP 方法无效：{method}"))?, &current);
        if let Some(headers) = cfg.get("headers").and_then(|x| x.as_object()) {
            for (k, val) in headers {
                if let Some(val) = val.as_str() { req = req.header(k, val); } } }
        if let Some(token) = cfg.get("bearer_token").and_then(|x| x.as_str()) .filter(|t| !t.is_empty()) {
            req = req.header("authorization", format!("Bearer {token}")); }
        if let (Some(user), Some(pass)) = ( cfg.get("basic_user").and_then(|x| x.as_str()),
            cfg.get("basic_password").and_then(|x| x.as_str())) { req = req.basic_auth(user, Some(pass)); }
        if let Some(body) = cfg.get("body") {
            if let Some(text) = body.as_str() {
                if !text.is_empty() { req = req.body(text.to_string()); } } else {
                req = req.header("content-type", "application/json") .body(body.to_string()); } }
        let resp = req.send().await .map_err(|e| format!("URL 请求失败：{}", friendly(e)))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            if let Some(loc) = resp.headers().get("location") .and_then(|h| h.to_str().ok()) { redirects += 1;
                if redirects > max_redirects {
                    return Err(format!("重定向超过上限 {max_redirects} 次")); }
                current = if loc.starts_with("http") { loc.to_string() }
                    else {
                        let base = current.split('/').take(3) .collect::<Vec<_>>().join("/");
                        format!("{base}{}", if loc.starts_with('/') { loc.to_string() } else { format!("/{loc}") }) };
                continue; } }
        let mut headers = StdHashMap::new();
        for (k, val) in resp.headers() {
            if let Ok(val) = val.to_str() { headers.insert(k.as_str().to_ascii_lowercase(), val.to_string()); } }
        let text = resp.text().await.map_err(friendly)?;
        let fails = sl::url_assertions(cfg, status, &text);
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let out = format!("{method} {url} -> {status}（重定向 {redirects} 次）\n{}", trunc(&text, 4096));
        if !fails.is_empty() {
            return Err(format!("URL 断言失败：{}\n{out}", fails.join("；"))); }
        return Ok((out, extract_from(step, &text, &parsed, &headers))); } }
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
        return Err(format!("safe 候选 {} 项 {} 字节超过上限 \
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
}

/// 系统通知：macOS osascript / Windows PowerShell Toast / Linux notify-send。
/// 命令缺失或失败如实报错，不假装送达。
async fn system_notify(title: &str, text: &str) -> Result<(), String> {
    let title = trunc_pub(title);
    let text = trunc_pub(text);
    let mut cmd = if cfg!(target_os = "macos") {
        let esc = |x: &str| x.replace('\\', "\\\\").replace('"', "\\\"");
        let mut c = tokio::process::Command::new("osascript");
        c.arg("-e").arg(format!("display notification \"{}\" with title \"LmDesk · {}\"", esc(&text), esc(&title)));
        c
    } else if cfg!(windows) {
        let esc = |x: &str| x.replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null;              $t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02);              $n = $t.GetElementsByTagName('text'); $n.Item(0).AppendChild($t.CreateTextNode('LmDesk · {}')) | Out-Null;              $n.Item(1).AppendChild($t.CreateTextNode('{}')) | Out-Null;              [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('LmDesk').Show([Windows.UI.Notifications.ToastNotification]::new($t))",
            esc(&title), esc(&text));
        let mut c = tokio::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        c
    } else {
        let mut c = tokio::process::Command::new("notify-send");
        c.arg(format!("LmDesk · {title}")).arg(&text);
        c
    };
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output())
        .await.map_err(|_| "系统通知超时".to_string())?
        .map_err(|e| format!("系统通知命令不可用：{e}"))?;
    if out.status.success() { Ok(()) }
    else { Err(format!("系统通知失败：{}", String::from_utf8_lossy(&out.stderr).trim())) }
}
