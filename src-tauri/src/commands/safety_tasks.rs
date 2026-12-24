//! 安全守卫 + 任务中心命令层（审计三·29-40 + 持久化总览）。
//! 后端为权威：安全状态/快照加密落连接库，定时任务由进程内调度器
//! 真执行（SQL/脚本/传输/巡检/备份/同步/提醒），暂停/取消/重试
//! 经执行器注册表真生效，放行/拒绝/静默/恢复/任务/告警全审计。

use crate::*;
use std::collections::HashMap as StdHashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn audit_event(state: &AppState, entrypoint: &str, action: &str,
    result: lm_core::AuditResult, target: &str, detail: &str) {
    let _ = with_store_state(state, |s| {
        s.audit_append(lm_core::AuditEntry {
            id: String::new(), created_at: now_secs(), project: String::new(),
            asset_id: String::new(), asset_name: String::new(), env: String::new(),
            target: target.into(), entrypoint: entrypoint.into(),
            action: action.into(), result, task_id: String::new(),
            detail: detail.into(), source: String::new(),
        }).map_err(friendly).map(|_| ())
    });
}

// ---------- 加密状态 KV（33/持久化） ----------
#[tauri::command]
pub(crate) fn guard_state_get(state: State<'_, AppState>, key: String)
    -> Result<Option<lm_core::guard::GuardState>, String> {
    with_store(&state, |s| s.guard_state_get(&key).map_err(friendly))
}
#[tauri::command]
pub(crate) fn guard_state_set(state: State<'_, AppState>, key: String,
    value: serde_json::Value, expected_version: Option<u64>)
    -> Result<lm_core::guard::GuardState, String> {
    let out = with_store(&state, |s| {
        s.guard_state_set(&key, value, expected_version).map_err(friendly)
    })?;
    audit_event(state.inner(), "safety", "guard_state_set",
        lm_core::AuditResult::Completed, &key,
        &format!("安全状态 {key} 已更新到版本 {}", out.version));
    Ok(out)
}
/// 脱敏预览/自定义规则试跑（34）：返回掩码文本与命中类别，不回原文。
#[tauri::command]
pub(crate) fn redact_preview(state: State<'_, AppState>, text: String,
    rules: Option<Vec<lm_core::guard::CustomRedactRule>>)
    -> Result<serde_json::Value, String> {
    let rules = match rules {
        Some(r) => {
            for rule in &r { rule.validate(&text)?; }
            r
        }
        None => with_store(&state, |s| Ok(s.custom_redact_rules()))
            .unwrap_or_default(),
    };
    let (redacted, hits) = lm_core::guard::redact_full(&text, &rules);
    Ok(serde_json::json!({ "redacted": redacted, "hits": hits,
        "exits": lm_core::guard::REDACT_EXITS }))
}

// ---------- 加密快照（35/39） ----------
#[tauri::command]
pub(crate) fn snapshot_save(state: State<'_, AppState>, id: String, title: String,
    asset_id: String, payload: serde_json::Value)
    -> Result<lm_core::guard::SnapshotMeta, String> {
    let meta = with_store(&state, |s| {
        s.snapshot_save(&id, &title, &asset_id, &payload).map_err(friendly)
    })?;
    audit_event(state.inner(), "safety", "snapshot_save",
        lm_core::AuditResult::Completed, &meta.id,
        &format!("快照「{title}」加密落库 {} 字节", meta.bytes));
    Ok(meta)
}
#[tauri::command]
pub(crate) fn snapshot_list(state: State<'_, AppState>)
    -> Result<Vec<lm_core::guard::SnapshotMeta>, String> {
    with_store(&state, |s| s.snapshot_list().map_err(friendly))
}
#[tauri::command]
pub(crate) fn snapshot_get(state: State<'_, AppState>, id: String)
    -> Result<Option<serde_json::Value>, String> {
    with_store(&state, |s| s.snapshot_get(&id).map_err(friendly))
}
#[tauri::command]
pub(crate) fn snapshot_delete(state: State<'_, AppState>, id: String)
    -> Result<bool, String> {
    let ok = with_store(&state, |s| s.snapshot_delete(&id).map_err(friendly))?;
    if ok {
        audit_event(state.inner(), "safety", "snapshot_delete",
            lm_core::AuditResult::Completed, &id, "快照已清理");
    }
    Ok(ok)
}
#[tauri::command]
pub(crate) fn snapshot_usage(state: State<'_, AppState>)
    -> Result<serde_json::Value, String> {
    let (count, bytes) = with_store(&state, |s| s.snapshot_usage().map_err(friendly))?;
    Ok(serde_json::json!({ "count": count, "bytes": bytes,
        "max_bytes": lm_core::guard::SNAPSHOT_TOTAL_MAX_BYTES,
        "single_max_bytes": lm_core::guard::SNAPSHOT_MAX_BYTES,
        "near_limit": bytes as f64 > lm_core::guard::SNAPSHOT_TOTAL_MAX_BYTES as f64 * 0.8 }))
}
fn snapshot_changes(payload: &serde_json::Value)
    -> Result<Vec<lm_core::guard::RowChange>, String> {
    let raw = payload.get("changes").cloned().unwrap_or(serde_json::json!([]));
    serde_json::from_value(raw).map_err(|e| format!("快照变更集格式无效：{e}"))
}
#[tauri::command]
pub(crate) fn snapshot_restore_plan(state: State<'_, AppState>, id: String,
    current: std::collections::BTreeMap<String,
        Option<std::collections::BTreeMap<String, Option<String>>>>)
    -> Result<lm_core::guard::RestorePlan, String> {
    let payload = with_store(&state, |s| s.snapshot_get(&id).map_err(friendly))?
        .ok_or_else(|| "快照不存在或已清理".to_string())?;
    Ok(lm_core::guard::changeset_restore_plan(&snapshot_changes(&payload)?, &current))
}
fn quote_ident(kind: AssetKind, ident: &str) -> String {
    match kind {
        AssetKind::Mysql | AssetKind::Doris | AssetKind::Starrocks =>
            format!("`{}`", ident.replace('`', "``")),
        _ => format!("\"{}\"", ident.replace('"', "\"\"")),
    }
}
fn sql_literal(v: &Option<String>) -> String {
    match v {
        None => "NULL".into(),
        Some(s) => format!("'{}'", s.replace('\'', "''")),
    }
}
/// 真恢复执行（39）：按计划逆序生成 SQL 逐条执行，冲突默认拦截；
/// force=true 时继续执行并如实标注部分成功，全程审计。
#[tauri::command]
pub(crate) async fn snapshot_restore_execute(state: State<'_, AppState>,
    asset: Asset, id: String, force: Option<bool>,
    current: std::collections::BTreeMap<String,
        Option<std::collections::BTreeMap<String, Option<String>>>>)
    -> Result<serde_json::Value, String> {
    let payload = with_store(&state, |s| s.snapshot_get(&id).map_err(friendly))?
        .ok_or_else(|| "快照不存在或已清理".to_string())?;
    let plan = lm_core::guard::changeset_restore_plan(&snapshot_changes(&payload)?, &current);
    if !plan.conflicts.is_empty() && force != Some(true) {
        return Err(format!("恢复存在 {} 处冲突，已拦截：{}",
            plan.conflicts.len(), plan.conflicts.join("；")));
    }
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let mut done = 0usize;
    let mut errors = Vec::new();
    for op in &plan.ops {
        let table = quote_ident(asset.kind, &op.table);
        let where_pk = op.pk.iter()
            .map(|(k, v)| format!("{}={}", quote_ident(asset.kind, k),
                sql_literal(&Some(v.clone()))))
            .collect::<Vec<_>>().join(" AND ");
        let sql = match op.action.as_str() {
            "delete_inserted" => format!("DELETE FROM {table} WHERE {where_pk}"),
            "restore_deleted" => {
                let vals = op.values.clone().unwrap_or_default();
                let cols = vals.keys().map(|k| quote_ident(asset.kind, k))
                    .collect::<Vec<_>>().join(",");
                let vs = vals.values().map(sql_literal).collect::<Vec<_>>().join(",");
                format!("INSERT INTO {table} ({cols}) VALUES ({vs})")
            }
            _ => {
                let vals = op.values.clone().unwrap_or_default();
                let sets = vals.iter()
                    .map(|(k, v)| format!("{}={}", quote_ident(asset.kind, k), sql_literal(v)))
                    .collect::<Vec<_>>().join(",");
                format!("UPDATE {table} SET {sets} WHERE {where_pk}")
            }
        };
        match driver.execute(&params, &sql).await {
            Ok(_) => done += 1,
            Err(e) => errors.push(format!("{} {}: {}", op.action, op.table, friendly(e))),
        }
    }
    let status = if errors.is_empty() { "restored" } else { "partial" };
    let _ = with_store(&state, |s| s.snapshot_update_status(&id, status).map_err(friendly));
    audit_event(state.inner(), "safety", "snapshot_restore",
        if errors.is_empty() { lm_core::AuditResult::Completed }
        else { lm_core::AuditResult::Partial },
        &id, &format!("恢复 {done}/{} 步，冲突 {} 处，失败 {} 步",
            plan.ops.len(), plan.conflicts.len(), errors.len()));
    Ok(serde_json::json!({ "done": done, "total": plan.ops.len(),
        "conflicts": plan.conflicts, "errors": errors, "status": status }))
}

// ---------- 审计（40） ----------
#[tauri::command]
pub(crate) fn audit_append(state: State<'_, AppState>, entry: lm_core::AuditEntry)
    -> Result<lm_core::AuditEntry, String> {
    with_store(&state, |s| s.audit_append(entry).map_err(friendly))
}
#[tauri::command]
pub(crate) fn audit_list(state: State<'_, AppState>, filter: lm_core::AuditFilter)
    -> Result<Vec<lm_core::AuditEntry>, String> {
    with_store(&state, |s| s.audit_list(&filter).map_err(friendly))
}
#[tauri::command]
pub(crate) fn audit_count(state: State<'_, AppState>, filter: lm_core::AuditFilter)
    -> Result<usize, String> {
    with_store(&state, |s| s.audit_count(&filter).map_err(friendly))
}
#[tauri::command]
pub(crate) fn audit_verify(state: State<'_, AppState>)
    -> Result<serde_json::Value, String> {
    let bad = with_store(&state, |s| s.audit_verify_chain().map_err(friendly))?;
    Ok(serde_json::json!({ "ok": bad.is_none(), "tampered_id": bad }))
}
#[tauri::command]
pub(crate) fn audit_export(state: State<'_, AppState>, filter: lm_core::AuditFilter,
    format: String) -> Result<String, String> {
    let mut f = filter;
    f.limit = 1000;
    let rows = with_store(&state, |s| s.audit_list(&f).map_err(friendly))?;
    let rules = with_store(&state, |s| Ok(s.custom_redact_rules())).unwrap_or_default();
    let clean = |t: &str| lm_core::guard::redact_full(t, &rules).0;
    match format.as_str() {
        "csv" => {
            let mut out = String::from("id,created_at,project,asset_name,env,target,entrypoint,action,result,detail\n");
            for r in &rows {
                let cells = [r.id.clone(), r.created_at.to_string(), r.project.clone(),
                    r.asset_name.clone(), r.env.clone(), clean(&r.target),
                    r.entrypoint.clone(), r.action.clone(),
                    r.result.as_str().into(), clean(&r.detail)];
                out.push_str(&cells.iter()
                    .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
                    .collect::<Vec<_>>().join(","));
                out.push('\n');
            }
            Ok(out)
        }
        _ => serde_json::to_string_pretty(&rows).map_err(friendly),
    }
}
#[tauri::command]
pub(crate) fn audit_prune(state: State<'_, AppState>, cutoff: i64, confirm: bool)
    -> Result<usize, String> {
    if !confirm { return Err("清理审计需二次确认".into()); }
    let n = with_store(&state, |s| s.audit_prune(cutoff).map_err(friendly))?;
    audit_event(state.inner(), "safety", "audit_prune",
        lm_core::AuditResult::Completed, "", &format!("清理 {n} 条旧审计"));
    Ok(n)
}

// ---------- 任务中心（29/30/32） ----------
/// 生产者统一注册（32）：传输/备份/同步/巡检/诊断等外部任务镜像进
/// 任务中心，详情/取消/历史同一入口。失败只记日志不阻断原任务。
pub(crate) fn record_external_task(state: &AppState, task: lm_core::TaskRecord) {
    // guarded：已取消/终态的镜像不被旧进度覆盖（R10）
    let _ = with_store_state(state, |s| s.task_upsert_guarded(task, None)
        .map_err(friendly));
}
#[tauri::command]
pub(crate) fn task_upsert(state: State<'_, AppState>, task: lm_core::TaskRecord)
    -> Result<lm_core::TaskRecord, String> {
    if !task.id.trim().is_empty() {
        if let Ok(Some(old)) = with_store(&state, |s| s.task_get(&task.id).map_err(friendly)) {
            if !lm_core::task_center::valid_transition(old.status, task.status) {
                return Err(format!("任务状态不能从 {} 转到 {}",
                    old.status.label(), task.status.label()));
            }
        }
    }
    // R10：guarded CAS 写，终态/取消不被旧状态覆盖
    with_store(&state, |s| s.task_upsert_guarded(task, Some(process_owner()))
        .map_err(friendly))?
        .ok_or_else(|| "任务状态已被更新（取消/未知/终态），拒绝覆盖".to_string())
}
#[tauri::command]
pub(crate) fn task_list(state: State<'_, AppState>, project: Option<String>,
    status: Option<String>, limit: usize)
    -> Result<Vec<lm_core::TaskRecord>, String> {
    with_store(&state, |s| {
        s.task_list(project.as_deref(), status.as_deref(), limit).map_err(friendly)
    })
}
#[tauri::command]
pub(crate) fn task_get(state: State<'_, AppState>, id: String)
    -> Result<Option<lm_core::TaskRecord>, String> {
    with_store(&state, |s| s.task_get(&id).map_err(friendly))
}
#[tauri::command]
pub(crate) fn task_clear_finished(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| s.task_clear_finished().map_err(friendly))
}
#[tauri::command]
pub(crate) fn task_reconcile(state: State<'_, AppState>)
    -> Result<Vec<lm_core::TaskRecord>, String> {
    with_store(&state, |s| s.task_reconcile_on_startup().map_err(friendly))
}

/// 执行器注册表：运行中任务的控制句柄（取消/暂停真生效，30）。
pub(crate) struct TaskControl {
    pub cancel: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub pid: Arc<StdMutex<Option<u32>>>,
    pub kind: String,
}
fn task_controls() -> &'static StdMutex<StdHashMap<String, Arc<TaskControl>>> {
    static MAP: OnceLock<StdMutex<StdHashMap<String, Arc<TaskControl>>>> = OnceLock::new();
    MAP.get_or_init(|| StdMutex::new(StdHashMap::new()))
}
pub(crate) fn register_task_control(id: &str, kind: &str) -> Arc<TaskControl> {
    let ctl = Arc::new(TaskControl {
        cancel: Arc::new(AtomicBool::new(false)),
        paused: Arc::new(AtomicBool::new(false)),
        pid: Arc::new(StdMutex::new(None)),
        kind: kind.into(),
    });
    if let Ok(mut m) = task_controls().lock() { m.insert(id.into(), ctl.clone()); }
    ctl
}
pub(crate) fn unregister_task_control(id: &str) {
    if let Ok(mut m) = task_controls().lock() { m.remove(id); }
}
fn signal_pid(pid: u32, sig: &str) -> bool {
    #[cfg(unix)]
    {
        std::process::Command::new("kill").arg(sig).arg(pid.to_string())
            .status().map(|s| s.success()).unwrap_or(false)
    }
    #[cfg(not(unix))]
    { let _ = (pid, sig); false }
}

#[tauri::command]
pub(crate) async fn task_action<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>,
    id: String, action: String) -> Result<lm_core::TaskRecord, String> {
    let mut task = with_store(&state, |s| s.task_get(&id).map_err(friendly))?
        .ok_or_else(|| "任务不存在".to_string())?;
    let ctl = task_controls().lock().ok()
        .and_then(|m| m.get(&id).cloned());
    let from_status = task.status;
    match action.as_str() {
        "pause" => {
            let ctl = ctl.ok_or("任务不在运行中，无法暂停")?;
            let pid = ctl.pid.lock().ok().and_then(|p| *p);
            match pid {
                Some(pid) if signal_pid(pid, "-STOP") => {
                    ctl.paused.store(true, Ordering::SeqCst);
                    task.status = lm_core::TaskStatus::Paused;
                }
                _ => return Err(format!(
                    "{} 类任务不支持暂停（仅本地脚本进程可暂停），未做假暂停", ctl.kind)),
            }
        }
        "resume" => {
            let ctl = ctl.ok_or("任务不在运行中，无法继续")?;
            let pid = ctl.pid.lock().ok().and_then(|p| *p);
            match pid {
                Some(pid) if signal_pid(pid, "-CONT") => {
                    ctl.paused.store(false, Ordering::SeqCst);
                    task.status = lm_core::TaskStatus::Running;
                }
                _ => return Err("继续失败：进程不存在或信号发送失败".into()),
            }
        }
        "cancel" => {
            if task.status.is_finished() {
                return Err(format!("任务已{}，不能取消", task.status.label()));
            }
            if let Some(ctl) = &ctl {
                ctl.cancel.store(true, Ordering::SeqCst);
                if let Some(pid) = ctl.pid.lock().ok().and_then(|p| *p) {
                    let _ = signal_pid(pid, "-TERM");
                }
            }
            let _ = transfer_cancel(app.state::<AppState>(), id.clone());
            task.status = if task.is_write && ctl.is_some() {
                lm_core::TaskStatus::Unknown
            } else {
                lm_core::TaskStatus::Cancelled
            };
            task.finished_at = now_secs();
            task.error = if task.status == lm_core::TaskStatus::Unknown {
                "已请求取消，写入结果未知，请核对目标数据".into()
            } else { "已取消".into() };
        }
        "retry" => {
            if let Some(reason) = task.retry_block_reason() {
                return Err(reason.into());
            }
            if task.payload.get("action").and_then(|v| v.as_str()).is_none() {
                return Err("该任务没有可重跑的执行 payload，无法重试（不做假重试）".into());
            }
            let mut next = task.clone();
            next.id = String::new();
            next.parent_id = task.id.clone();
            next.attempt = task.attempt + 1;
            next.status = lm_core::TaskStatus::Queued;
            next.error = String::new();
            next.finished_at = 0;
            let saved = with_store(&state, |s| s.task_upsert(next).map_err(friendly))?;
            audit_event(state.inner(), "task", "task_retry",
                lm_core::AuditResult::Completed, &saved.id,
                &format!("任务 {} 第 {} 次尝试", task.title, saved.attempt));
            spawn_task_execution(app, state.inner().clone(), saved.clone());
            return Ok(saved);
        }
        other => return Err(format!("未知任务操作：{other}")),
    }
    // R10：状态转移带 status/owner 条件，竞态下只有一个生效；
    // 转移成功后再 guarded 写详情，终态不被旧状态覆盖。
    if task.status != from_status {
        let claimed = with_store(&state, |s| s.task_transition_status_owned(
            &id, from_status, task.status, process_owner(), now_secs())
            .map_err(friendly))?;
        if !claimed {
            return Err("任务状态已被其他窗口更新，请刷新后重试".into());
        }
        if matches!(task.status, lm_core::TaskStatus::Cancelled
            | lm_core::TaskStatus::Unknown) {
            let _ = with_store(&state, |s| s.occurrence_finish(
                &id, task.status.as_str()).map_err(friendly));
        }
    }
    let saved = with_store(&state, |s| s.task_upsert_guarded(
        task, Some(process_owner())).map_err(friendly))?
        .ok_or_else(|| "任务状态已被更新，拒绝覆盖".to_string())?;
    audit_event(state.inner(), "task", &format!("task_{action}"),
        lm_core::AuditResult::Completed, &saved.id,
        &format!("任务「{}」{}", saved.title, saved.status.label()));
    Ok(saved)
}

// ---------- 定时任务真执行（29/31） ----------
#[tauri::command]
pub(crate) fn schedule_upsert(state: State<'_, AppState>, schedule: lm_core::Schedule)
    -> Result<lm_core::Schedule, String> {
    // 大模块钩子：依赖环检测 + 保存前版本快照
    validate_dep_cycle(state.inner(), &schedule)?;
    record_version_before_save(state.inner(), &schedule);
    let saved = with_store(&state, |s| s.schedule_upsert(schedule).map_err(friendly))?;
    // AUTO-02：禁用即清掉已排队待跑的运行，不等出队时再拦
    if !saved.enabled { purge_pending_queue(state.inner(), &saved.id); }
    audit_event(state.inner(), "task", "schedule_upsert",
        lm_core::AuditResult::Completed, &saved.id,
        &format!("定时任务「{}」已保存，下次执行 {}", saved.name, saved.next_run_at));
    Ok(saved)
}
#[tauri::command]
pub(crate) fn schedule_list(state: State<'_, AppState>)
    -> Result<Vec<lm_core::Schedule>, String> {
    let mut schedules = with_store(&state, |s| s.schedule_list().map_err(friendly))?;
    // 附带 last_status（含 awaiting_approval）；S20 按状态合并
    // 取回，避免全局最近 1000 条把低频任务的最近状态挤掉
    let runs = all_schedule_runs(state.inner());
    for sch in &mut schedules {
        if let Some(run) = runs.iter().find(|t| t.schedule_id == sch.id) {
            let waiting = run.status == lm_core::TaskStatus::Paused
                && !run.payload.pointer("/run_detail/waiting_approval")
                    .map(|v| v.is_null()).unwrap_or(true);
            sch.last_status = if waiting { "awaiting_approval".into() }
                else { run.status.as_str().into() };
        }
    }
    Ok(schedules)
}
#[tauri::command]
pub(crate) fn schedule_delete(state: State<'_, AppState>, id: String)
    -> Result<bool, String> {
    // 大模块钩子：删除进回收站可恢复
    if let Ok(schedules) = with_store(&state, |s| s.schedule_list().map_err(friendly)) {
        if let Some(sch) = schedules.iter().find(|x| x.id == id) {
            record_trash(state.inner(), sch);
        }
    }
    let deleted = with_store(&state, |s| s.schedule_delete(&id).map_err(friendly))?;
    // AUTO-02：删除即清掉排队项（含持久化副本）
    purge_pending_queue(state.inner(), &id);
    if deleted {
        audit_event(state.inner(), "schedule", "schedule_delete",
            lm_core::AuditResult::Completed, &id, "定时任务删除（已进回收站）");
    }
    Ok(deleted)
}
#[tauri::command]
pub(crate) async fn schedule_run_now<R: tauri::Runtime>(app: tauri::AppHandle<R>,
    state: State<'_, AppState>, id: String)
    -> Result<lm_core::TaskRecord, String> {
    let schedule = with_store(&state, |s| s.schedule_list().map_err(friendly))?
        .into_iter().find(|s| s.id == id)
        .ok_or_else(|| "定时任务不存在".to_string())?;
    Ok(start_schedule_run(app, state.inner().clone(), &schedule, "manual", 0))
}

fn start_schedule_run<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, scheduled_at: i64)
    -> lm_core::TaskRecord {
    // 大模块：流水线规格走 schedule_exec 引擎（含门禁/策略）；
    // S11 计划时刻随 extra 透传，运行记录可追溯到具体 slot。
    // R10：定时 slot 走 occurrence 原子登记（slot+stub 同事务）。
    if is_pipeline(schedule) {
        let extra = serde_json::json!({ "scheduled_at": scheduled_at,
            "occurrence_key": format!("{}:{scheduled_at}", schedule.id) });
        return if scheduled_at > 0 {
            start_pipeline_run_occurrence(app, state, schedule, trigger,
                extra, scheduled_at)
        } else {
            start_pipeline_run(app, state, schedule, trigger, extra,
                trigger == "manual")
        };
    }
    // 非流水线：先取回密钥的最新 schedule（传入可能是引用形态）
    let resolved = with_store_state(&state, |s| s.schedule_get_resolved(
        &schedule.id).map_err(friendly)).ok().flatten()
        .unwrap_or_else(|| schedule.clone());
    let schedule = &resolved;
    let action = schedule.payload.get("action").and_then(|v| v.as_str())
        .unwrap_or("remind").to_string();
    let mut task = lm_core::TaskRecord::new(&action, &schedule.name);
    task.source = "schedule".into();
    task.schedule_id = schedule.id.clone();
    task.payload = schedule.payload.clone();
    if scheduled_at > 0 {
        if let Some(obj) = task.payload.as_object_mut() {
            obj.insert("scheduled_at".into(),
                serde_json::json!(scheduled_at));
            obj.insert("trigger".into(), serde_json::json!(trigger));
        }
    }
    task.asset_id = schedule.payload.get("target_asset_id")
        .and_then(|v| v.as_str()).unwrap_or("").into();
    task.supports_retry = true;
    task.supports_pause = action == "script";
    task.is_write = matches!(action.as_str(),
        "sql" | "script" | "transfer" | "sync" | "backup");
    task.status = lm_core::TaskStatus::Queued;
    let saved = if scheduled_at > 0 {
        // R10：occurrence + run stub + 租约同事务登记
        let allow_parallel = schedule.concurrency
            == lm_core::task_center::ConcurrencyPolicy::AllowParallel;
        match with_store_state(&state, |s| s.occurrence_register(
            &schedule.id, scheduled_at, "claimed", Some(&task), None,
            process_owner(), RUN_LEASE_SECS, allow_parallel, now_secs())
            .map_err(friendly)) {
            Ok(lm_core::OccurrenceRegister::Claimed) => {
                with_store_state(&state, |s| s.task_get(&task.id)
                    .map_err(friendly)).ok().flatten()
                    .unwrap_or_else(|| task.clone())
            }
            Ok(lm_core::OccurrenceRegister::AlreadyExists {
                status, run_id }) => {
                audit_event(&state, "schedule",
                    "schedule_occurrence_duplicate",
                    lm_core::AuditResult::Cancelled, &schedule.id,
                    &format!("slot {scheduled_at} 已登记（{status}），不重复派发"));
                return with_store_state(&state, |s| s.task_get(&run_id)
                    .map_err(friendly)).ok().flatten()
                    .unwrap_or_else(|| {
                        let mut dup = task.clone();
                        dup.status = lm_core::TaskStatus::Cancelled;
                        dup.error = format!(
                            "同一计划时刻已登记（{status}），不重复执行");
                        dup
                    });
            }
            Ok(lm_core::OccurrenceRegister::ActiveExists(_)) => {
                let mut skipped = task.clone();
                skipped.status = lm_core::TaskStatus::Cancelled;
                skipped.error = "上次未结束，按防重入策略跳过".into();
                skipped.started_at = now_secs();
                skipped.finished_at = now_secs();
                let _ = with_store_state(&state, |s| s.occurrence_register(
                    &schedule.id, scheduled_at, "cancelled",
                    Some(&skipped), None, process_owner(),
                    RUN_LEASE_SECS, true, now_secs()).map_err(friendly));
                return skipped;
            }
            Err(e) => {
                audit_event(&state, "schedule",
                    "schedule_occurrence_failed",
                    lm_core::AuditResult::Failed, &schedule.id,
                    &format!("slot {scheduled_at} 登记失败，未启动：{e}"));
                let mut failed = task.clone();
                failed.status = lm_core::TaskStatus::Cancelled;
                failed.error = format!("occurrence 登记失败，未启动：{e}");
                return failed;
            }
        }
    } else {
        match with_store_state(&state, |s| s.task_upsert(task.clone())
            .map_err(friendly)) {
            Ok(saved) => saved,
            Err(e) => {
                let mut failed = task.clone();
                failed.status = lm_core::TaskStatus::Cancelled;
                failed.error = format!("运行记录落库失败，未启动：{e}");
                return failed;
            }
        }
    };
    let mut updated = schedule.clone();
    updated.last_run_at = now_secs();
    updated.next_run_at = updated.next_run(now_secs()).unwrap_or(0);
    let _ = with_store_state(&state, |s| s.schedule_upsert(updated).map_err(friendly));
    spawn_task_execution(app, state, saved.clone());
    saved
}

/// R10 崩溃恢复：未派发 occurrence 重派（同 stub），已派发
/// 结果未知只审计不重跑，已结束收尾。每 tick 调用。
pub(crate) fn recover_occurrences<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: &AppState) {
    let items = match with_store_state(state, |s| s.occurrence_recover(
        now_secs()).map_err(friendly)) {
        Ok(v) => v,
        Err(e) => {
            audit_event(state, "schedule", "schedule_occurrence_recover_failed",
                lm_core::AuditResult::Failed, "",
                &format!("occurrence 崩溃恢复失败：{e}"));
            return;
        }
    };
    for item in items {
        match item.action.as_str() {
            "redispatch" => {
                let schedule = with_store_state(state, |s| s
                    .schedule_get_masked(&item.schedule_id)
                    .map_err(friendly)).ok().flatten();
                let stub = with_store_state(state, |s| s.task_get(
                    &item.run_id).map_err(friendly)).ok().flatten();
                let (Some(schedule), Some(stub)) = (schedule, stub)
                else {
                    audit_event(state, "schedule",
                        "schedule_occurrence_recover_skip",
                        lm_core::AuditResult::Cancelled, &item.schedule_id,
                        &format!("slot {} 未派发但任务/stub 缺失，未重派",
                            item.scheduled_at));
                    continue;
                };
                if !schedule.enabled {
                    let _ = with_store_state(state, |s| s
                        .occurrence_transition(&item.schedule_id,
                            item.scheduled_at, &["recoverable"],
                            "cancelled", Some("finished"), None)
                        .map_err(friendly));
                    continue;
                }
                audit_event(state, "schedule",
                    "schedule_occurrence_redispatch",
                    lm_core::AuditResult::Unknown, &item.schedule_id,
                    &format!("slot {} 崩溃前未派发，恢复重派",
                        item.scheduled_at));
                if is_pipeline(&schedule) {
                    start_pipeline_run_recovery(app.clone(), state.clone(),
                        &schedule, "recover",
                        serde_json::json!({
                            "scheduled_at": item.scheduled_at,
                            "occurrence_key": format!("{}:{}",
                                item.schedule_id, item.scheduled_at) }),
                        item.scheduled_at, stub);
                } else {
                    // 非流水线：重新 claim 同 stub 后派发
                    let claimed = with_store_state(state, |s| s
                        .occurrence_register(&item.schedule_id,
                            item.scheduled_at, "claimed", Some(&stub),
                            None, process_owner(), RUN_LEASE_SECS,
                            true, now_secs()).map_err(friendly));
                    if matches!(claimed,
                        Ok(lm_core::OccurrenceRegister::Claimed)) {
                        spawn_task_execution(app.clone(), state.clone(),
                            stub);
                    }
                }
            }
            "unknown" => audit_event(state, "schedule",
                "schedule_occurrence_unknown",
                lm_core::AuditResult::Unknown, &item.schedule_id,
                &format!("slot {} 派发后进程退出，结果未知，未自动重跑",
                    item.scheduled_at)),
            _ => {}
        }
    }
}

pub(crate) fn spawn_task_execution<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    task: lm_core::TaskRecord) {
    // 流水线任务重试：按 schedule_id 取原规格真重跑
    if task.payload.get("action").and_then(|v| v.as_str()) == Some("pipeline") {
        let schedule = with_store_state(&state, |s| s.schedule_get_resolved(
            &task.schedule_id).map_err(friendly)).ok().flatten();
        if let Some(schedule) = schedule {
            tauri::async_runtime::spawn(async move {
                execute_pipeline(app, state, task, schedule, "retry".into(),
                    serde_json::json!({}), None, 0, false).await;
            });
            return;
        }
    }
    // 非流水线执行取回密钥（payload 可能是引用形态）
    let mut task = task;
    if let Ok(payload) = with_store_state(&state, |s| s.resolve_secret_refs(
        &task.payload).map_err(friendly)) {
        task.payload = payload;
    }
    tauri::async_runtime::spawn(async move {
        let _ = execute_task(app, state, task).await;
    });
}

async fn execute_task<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    mut task: lm_core::TaskRecord) -> Result<(), String> {
    let action = task.payload.get("action").and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    let ctl = register_task_control(&task.id, &action);
    // R10 派发意图先落盘：之后崩溃按 unknown 分类不自动重跑
    let _ = with_store_state(&state, |s| s.occurrence_mark_dispatched(
        &task.id, process_owner()).map_err(friendly));
    task.status = lm_core::TaskStatus::Running;
    if task.started_at == 0 { task.started_at = now_secs(); }
    if save_task(&state, &task).is_err() {
        // 已被取消/未知：不派发
        unregister_task_control(&task.id);
        return Ok(());
    }
    let mut emit_task = task.clone();
    emit_task.payload = lm_core::schedule_logic::strip_secrets(
        &emit_task.payload).0;
    let _ = app.emit("task-updated", &emit_task);
    let timeout = task.payload.get("timeout_secs").and_then(|v| v.as_u64())
        .filter(|t| *t > 0).unwrap_or(600).min(86400);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(timeout),
        run_action(&app, &state, &task, &ctl)).await;
    unregister_task_control(&task.id);
    if ctl.cancel.load(Ordering::SeqCst) {
        if let Ok(Some(cur)) = with_store_state(&state,
            |s| s.task_get(&task.id).map_err(friendly)) {
            if matches!(cur.status, lm_core::TaskStatus::Cancelled
                | lm_core::TaskStatus::Unknown) {
                return Ok(());
            }
        }
    }
    task.finished_at = now_secs();
    match result {
        Ok(Ok(log)) => {
            task.status = lm_core::TaskStatus::Completed;
            task.progress = 1.0;
            task.log = log;
        }
        Ok(Err(e)) => {
            task.status = lm_core::TaskStatus::Failed;
            task.error = e;
        }
        Err(_) => {
            task.status = if task.is_write {
                lm_core::TaskStatus::Unknown
            } else { lm_core::TaskStatus::Failed };
            task.error = format!("执行超时（{timeout} 秒）{}", if task.is_write {
                "，写入结果未知请核对" } else { "" });
            if let Some(pid) = ctl.pid.lock().ok().and_then(|p| *p) {
                let _ = signal_pid(pid, "-TERM");
            }
        }
    }
    let _ = save_task(&state, &task);
    let _ = with_store_state(&state, |s| s.occurrence_finish(
        &task.id, task.status.as_str()).map_err(friendly));
    release_run_lease(&state, &task.id);
    let mut emit_task = task.clone();
    emit_task.payload = lm_core::schedule_logic::strip_secrets(
        &emit_task.payload).0;
    let _ = app.emit("task-updated", &emit_task);
    audit_event(&state, "task", "task_execute",
        match task.status {
            lm_core::TaskStatus::Completed => lm_core::AuditResult::Completed,
            lm_core::TaskStatus::Unknown => lm_core::AuditResult::Unknown,
            _ => lm_core::AuditResult::Failed,
        },
        &task.id, &format!("任务「{}」{}：{}", task.title,
            task.status.label(), task.error));
    if task.status == lm_core::TaskStatus::Failed {
        let notify = task.payload.get("notify_on_failure")
            .and_then(|v| v.as_bool()).unwrap_or(true);
        if notify {
            let _ = app.emit("task-failed", serde_json::json!({
                "id": task.id, "title": task.title, "error": task.error }));
            let _ = webhook_notify(&state, &serde_json::json!({
                "event": "task_failed", "title": task.title,
                "error": lm_core::guard::redact_str(&task.error),
                "task_id": task.id, "at": now_secs() })).await;
        }
    }
    Ok(())
}

fn find_asset(state: &AppState, payload: &serde_json::Value)
    -> Result<Asset, String> {
    let id = payload.get("target_asset_id").and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    if id.is_empty() { return Err("未选择目标连接".into()); }
    let assets = with_store_state(state, |s| s.list(None).map_err(friendly))?;
    assets.into_iter().find(|a| lm_core::safety::normalize_id(&a.id)
        == lm_core::safety::normalize_id(&id))
        .ok_or_else(|| format!("目标连接不存在：{id}"))
}

async fn run_action<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState,
    task: &lm_core::TaskRecord, ctl: &Arc<TaskControl>)
    -> Result<String, String> {
    let payload = &task.payload;
    let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
    match action {
        "remind" => {
            let _ = app.emit("schedule-remind", serde_json::json!({
                "title": task.title, "task_id": task.id }));
            Ok("已发送提醒".into())
        }
        "sql" => {
            let asset = find_asset(state, payload)?;
            let body = payload.get("body").and_then(|v| v.as_str()).unwrap_or("");
            let env = lm_core::safety::env_of_extra(&asset.extra);
            if lm_ai::tools::sql_is_write(body) && env.needs_protection()
                && payload.get("preauthorized").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!(
                    "目标「{}」为{}环境，写 SQL 定时执行需创建时预授权确认，未执行",
                    asset.name, env.label()));
            }
            let driver = driver_for(asset.kind)?;
            let params = resolve_db_params(state, &asset).await?;
            let results = driver.execute(&params, body).await.map_err(friendly)?;
            let summary: Vec<String> = results.iter().map(|r| {
                format!("返回 {} 行，影响 {} 行{}", r.rows.len(), r.affected,
                    if r.truncated { "（已截断）" } else { "" })
            }).collect();
            Ok(lm_core::guard::redact_str(&summary.join("；")))
        }
        "script" => run_script(payload, ctl).await,
        "transfer" => {
            let asset = find_asset(state, payload)?;
            let local = payload.get("local_path").and_then(|v| v.as_str())
                .unwrap_or("").to_string();
            let remote = payload.get("remote_path").and_then(|v| v.as_str())
                .unwrap_or("").to_string();
            if local.is_empty() || remote.is_empty() {
                return Err("传输任务须填本地与远端路径".into());
            }
            let direction = payload.get("direction").and_then(|v| v.as_str())
                .unwrap_or("upload");
            let tid = Some(task.id.clone());
            let n = match (asset.kind, direction) {
                (AssetKind::Ssh, "upload") => sftp_upload(
                    app.clone(), app.state::<AppState>(), asset, local, remote.clone(), tid).await?,
                (AssetKind::Ssh, _) => sftp_download(
                    app.clone(), app.state::<AppState>(), asset, remote, local.clone(), tid).await?,
                (AssetKind::Ftp, "upload") => ftp_upload(
                    app.clone(), app.state::<AppState>(), asset, local, remote.clone(), tid).await?,
                (AssetKind::Ftp, _) => ftp_download(
                    app.clone(), app.state::<AppState>(), asset, remote, local.clone(), tid).await?,
                (kind, _) => return Err(format!(
                    "{} 连接不支持文件传输任务", kind.as_str())),
            };
            Ok(format!("传输完成 {n} 字节"))
        }
        "check" => {
            let mut lines = Vec::new();
            if payload.get("target_asset_id").and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty()).unwrap_or(false) {
                let asset = find_asset(state, payload)?;
                let health = health_check_one_state(state, &asset).await?;
                let online = health.status == "online";
                lines.push(format!("连接「{}」{}（{}ms）{}", asset.name,
                    if online { "在线" } else { "离线" },
                    health.latency_ms.unwrap_or(0),
                    health.error.clone().unwrap_or_default()));
                if !online { return Err(lines.join("\n")); }
            }
            let thresholds = payload.get("thresholds").cloned()
                .unwrap_or(serde_json::json!({}));
            if !thresholds.as_object().map(|o| o.is_empty()).unwrap_or(true) {
                let monitor = state.monitor.clone();
                let sample = tokio::task::spawn_blocking(move || {
                    monitor.sample_local(lm_monitor::SampleOptions {
                        include_processes: false, ..Default::default() })
                }).await.map_err(friendly)??;
                let mut breaches = Vec::new();
                let mut check = |name: &str, value: f64| {
                    if let Some(limit) = thresholds.get(name).and_then(|v| v.as_f64()) {
                        lines.push(format!("{name} {value:.1}%（阈值 {limit}%）"));
                        if value > limit {
                            breaches.push(format!("{name} {value:.1}% 超过阈值 {limit}%"));
                        }
                    }
                };
                check("cpu", sample.cpu_usage_percent);
                check("memory", sample.memory.used_percent);
                if let Some(disk) = sample.disks.iter()
                    .max_by(|a, b| a.used_percent.partial_cmp(&b.used_percent)
                        .unwrap_or(std::cmp::Ordering::Equal)) {
                    check("disk", disk.used_percent);
                }
                if !breaches.is_empty() {
                    return Err(format!("{}\n{}", lines.join("\n"), breaches.join("；")));
                }
            }
            if lines.is_empty() {
                return Err("巡检任务未配置目标连接或阈值，无可执行项".into());
            }
            Ok(lines.join("\n"))
        }
        "backup" => {
            let dir = payload.get("dir").and_then(|v| v.as_str()).unwrap_or("");
            if dir.trim().is_empty() { return Err("备份任务须填备份目录".into()); }
            let path = backup_to_dir(state, dir)?;
            Ok(format!("连接库已备份到 {path}"))
        }
        "sync" => {
            let items_raw = payload.get("items").cloned()
                .ok_or("同步任务未配置同步项（items），请在同步页保存计划后创建")?;
            let items: Vec<lm_db::sync::SyncItem> = serde_json::from_value(items_raw)
                .map_err(|e| format!("同步项格式无效：{e}"))?;
            if items.is_empty() { return Err("同步项为空，未执行".into()); }
            let asset = find_asset(state, payload)?;
            let env = lm_core::safety::env_of_extra(&asset.extra);
            if env.needs_protection()
                && payload.get("preauthorized").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!("目标「{}」为{}环境，同步写入需预授权确认",
                    asset.name, env.label()));
            }
            let report = db_sync_execute(
                app.clone(), app.state::<AppState>(), asset, items).await?;
            if report.failed.is_empty() {
                Ok(format!("同步完成 {}/{} 项", report.success, report.total))
            } else {
                Err(format!("同步部分失败 {}/{}：{}", report.success, report.total,
                    report.failed.iter().map(|f| f.error.clone())
                        .collect::<Vec<_>>().join("；")))
            }
        }
        other => Err(format!("未知任务动作：{other}")),
    }
}

async fn run_script(payload: &serde_json::Value, ctl: &Arc<TaskControl>)
    -> Result<String, String> {
    let body = payload.get("body").and_then(|v| v.as_str()).unwrap_or("");
    if body.trim().is_empty() { return Err("脚本内容不能为空".into()); }
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", body]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", body]);
        c
    };
    cmd.env_clear();
    for key in ["PATH", "HOME", "USER", "LANG", "TERM", "SHELL", "TMPDIR", "TZ",
                "SystemRoot", "windir", "ComSpec", "PATHEXT"] {
        if let Ok(v) = std::env::var(key) { cmd.env(key, v); }
    }
    if let Some(cwd) = payload.get("cwd").and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty()) {
        cmd.current_dir(cwd);
    }
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动脚本失败：{e}"))?;
    if let Some(pid) = child.id() {
        if let Ok(mut p) = ctl.pid.lock() { *p = Some(pid); }
    }
    let cancel = ctl.cancel.clone();
    let output = tokio::select! {
        out = child.wait_with_output() => out.map_err(friendly)?,
        _ = async {
            while !cancel.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        } => return Err("脚本已取消".into()),
    };
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    if !err.trim().is_empty() {
        log.push_str("\n[stderr]\n");
        log.push_str(&err);
    }
    let log = lm_core::guard::redact_str(&log);
    if output.status.success() {
        Ok(if log.trim().is_empty() { "脚本执行成功（无输出）".into() } else { log })
    } else {
        Err(format!("脚本退出码 {:?}\n{}", output.status.code(), log))
    }
}

/// 进程内调度器（29/31）：每 5 秒 tick，到期真执行；启动首 tick
/// 按 missed 策略补跑；并发策略 SkipIfRunning/Queue/AllowParallel。
/// 应用退出后不执行（界面明示 EXIT_NOTE），下次启动补跑。
pub(crate) fn start_schedule_executor<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) { return; }
    tauri::async_runtime::spawn(async move {
        let mut first_tick = true;
        let mut prev_tick_at: i64 = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            // R10 崩溃恢复：未派发重派、已派发未知不重跑
            recover_occurrences(app.clone(), &state);
            let schedules = match with_store_state(&state, |s| {
                s.schedule_list().map_err(friendly)
            }) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let now = now_secs();
            // S11 睡眠/挂起恢复：tick 间隔远超 5 秒说明进程被
            // 睡眠或长阻塞，本轮到期 slot 按 missed 策略处理，
            // 不再只在 first_tick 补跑、睡醒只跑一次
            let gap = prev_tick_at > 0 && now - prev_tick_at > 20;
            for schedule in schedules.iter().filter(|s| s.enabled) {
                // 枚举 (cursor, now] 全部计划时刻，保留
                // scheduled_at 身份；cursor/slot 登记持久化在
                // schedule_occurrences 表，skip 也登记，
                // 重启不重算已跳过、同一 slot 不重复执行
                let stored_cursor = occurrence_cursor(&state, &schedule.id);
                let base = if stored_cursor > 0 {
                    stored_cursor
                } else if schedule.last_run_at > 0 {
                    schedule.last_run_at
                } else if schedule.next_run_at > 0 {
                    schedule.next_run_at - 1
                } else {
                    now
                };
                let (slots, truncated) =
                    enumerate_slots(schedule, base, now, 1000);
                if slots.is_empty() { continue; }
                let stale = slots.first()
                    .map(|t| *t < now - 120).unwrap_or(false);
                // 首 tick 只对真正错过的 slot 用 missed 策略，
                // 刚到期（10 秒内）的按正常触发跑
                let first_missed = first_tick && slots.first()
                    .map(|t| *t < now - 10).unwrap_or(false);
                let missed_mode = first_missed || gap || stale || truncated;
                let (run_slots, skip_slots) = select_slots(slots,
                    missed_mode, missed_policy_of(schedule));
                for slot in skip_slots {
                    match claim_occurrence(&state, &schedule.id, slot,
                        "skipped") {
                        Ok(_) => {}
                        Err(e) => audit_event(&state, "task",
                            "schedule_occurrence_failed",
                            lm_core::AuditResult::Failed, &schedule.id,
                            &format!("跳过 slot {slot} 登记失败：{e}")),
                    }
                }
                if run_slots.is_empty() {
                    // skip 策略也要推进 next_run_at 展示值，
                    // cursor 已由 occurrence 登记推进
                    let mut updated = schedule.clone();
                    updated.next_run_at =
                        updated.next_run(now).unwrap_or(0);
                    let _ = with_store_state(&state, |s| {
                        s.schedule_upsert(updated).map_err(friendly)
                    });
                    continue;
                }
                // AUTO-02：queued/paused 同样算占用；读失败按
                // 占用处理，查不清时不重复触发
                let running_this = active_count(&state, &schedule.id)
                    .unwrap_or(usize::MAX);
                if !is_pipeline(schedule)
                    && !schedule.should_start(running_this) {
                    if schedule.concurrency
                        == lm_core::task_center::ConcurrencyPolicy::Queue {
                        // 排队等上次结束：不登记 occurrence，
                        // 下一 tick 重新枚举这些 slot
                        continue;
                    }
                    for slot in &run_slots {
                        let _ = claim_occurrence(&state, &schedule.id,
                            *slot, "skipped_running");
                    }
                    let mut updated = schedule.clone();
                    updated.last_run_at = now;
                    updated.next_run_at = updated.next_run(now).unwrap_or(0);
                    let _ = with_store_state(&state, |s| {
                        s.schedule_upsert(updated).map_err(friendly)
                    });
                    audit_event(&state, "task", "schedule_skip_running",
                        lm_core::AuditResult::Cancelled, &schedule.id,
                        &format!("定时任务「{}」上次未结束，按策略跳过本次",
                            schedule.name));
                    continue;
                }
                for slot in run_slots {
                    // R10：occurrence 唯一键与 run stub/queue 在
                    // start_schedule_run 内同事务登记，登记失败
                    // fail-closed 不启动，重复登记不重复派发。
                    let _started = start_schedule_run(app.clone(),
                        state.clone(), schedule,
                        if missed_mode { "miss" } else { "time" }, slot);
                }
            }
            first_tick = false;
            // 大模块触发器 tick（文件/连接/指标/心跳/webhook/排队续跑）
            trigger_tick(app.clone(), state.clone()).await;
            // tick 结束时刻为基准：trigger 本身耗时不算睡眠，
            // 睡眠发生在 5 秒 sleep 期间会被 gap 检出
            prev_tick_at = now_secs();
        }
    });
}

// ---------- Webhook（22：持久化配置/HMAC/重试/脱敏/SSRF） ----------
fn hmac_sha256_hex(secret: &str, body: &str) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("hmac key any length");
    mac.update(body.as_bytes());
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) async fn webhook_notify(state: &AppState, payload: &serde_json::Value)
    -> Result<serde_json::Value, String> {
    let config = with_store_state(state, |s| s.guard_state_get("webhook_config")
        .map_err(friendly))?;
    let Some(config) = config else {
        return Ok(serde_json::json!({ "skipped": true, "reason": "未配置 Webhook" }));
    };
    let cfg = config.value;
    if cfg.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty() {
        return Ok(serde_json::json!({ "skipped": true, "reason": "Webhook 地址为空" }));
    }
    webhook_send_inner(state, &cfg, payload).await
}
async fn webhook_send_inner(state: &AppState, cfg: &serde_json::Value,
    payload: &serde_json::Value) -> Result<serde_json::Value, String> {
    let url = cfg.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let allow_private = cfg.get("allow_private").and_then(|v| v.as_bool())
        .unwrap_or(false);
    match lm_ai::local_web::fetch_url_risk(&url) {
        lm_ai::local_web::FetchRisk::Block(reason) => return Err(reason),
        lm_ai::local_web::FetchRisk::Private(_) if !allow_private => {
            return Err("Webhook 地址为内网，需在配置中显式允许内网后发送".into());
        }
        _ => {}
    }
    let secret = cfg.get("secret").and_then(|v| v.as_str()).unwrap_or("");
    let body = lm_core::guard::redact_str(&payload.to_string());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build().map_err(friendly)?;
    let mut last_err = String::new();
    for attempt in 1..=3u32 {
        let mut req = client.post(&url)
            .header("content-type", "application/json")
            .body(body.clone());
        if !secret.is_empty() {
            req = req.header("x-lmdesk-signature",
                format!("sha256={}", hmac_sha256_hex(secret, &body)));
        }
        if let Some(headers) = cfg.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in headers {
                if let Some(v) = v.as_str() { req = req.header(k, v); }
            }
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                audit_event(state, "alert", "webhook_send",
                    lm_core::AuditResult::Completed, &url,
                    &format!("Webhook 发送成功（第 {attempt} 次尝试）"));
                return Ok(serde_json::json!({ "ok": true, "attempts": attempt,
                    "status": resp.status().as_u16() }));
            }
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = friendly(e),
        }
        if attempt < 3 {
            tokio::time::sleep(std::time::Duration::from_secs(
                u64::from(attempt) * 2)).await;
        }
    }
    audit_event(state, "alert", "webhook_send",
        lm_core::AuditResult::Failed, &url,
        &format!("Webhook 发送失败（重试 3 次）：{last_err}"));
    Err(format!("Webhook 发送失败（已重试 3 次）：{last_err}"))
}
#[tauri::command]
pub(crate) async fn webhook_test(state: State<'_, AppState>,
    payload: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    webhook_notify(state.inner(), &payload.unwrap_or_else(|| serde_json::json!({
        "event": "test", "title": "LmDesk Webhook 测试", "at": now_secs() }))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hmac_signature_stable() {
        assert_eq!(hmac_sha256_hex("secret", "hello"),
            hmac_sha256_hex("secret", "hello"));
        assert_eq!(hmac_sha256_hex("secret", "hello").len(), 64);
        assert_ne!(hmac_sha256_hex("secret", "hello"),
            hmac_sha256_hex("secret", "hellp"));
    }
    #[test]
    fn s11_missed_policy_spec_overrides_enum() {
        let mut sch: lm_core::Schedule = serde_json::from_value(
            serde_json::json!({ "id": "s1", "name": "t", "kind": "daily",
                "hour": 9, "minute": 0, "enabled": true,
                "missed": "skip",
                "payload": { "action": "remind" } })).unwrap();
        assert_eq!(missed_policy_of(&sch), "skip");
        sch.payload = serde_json::json!({ "action": "pipeline",
            "spec": { "policies": { "miss": "latest" },
                "steps": [], "targets": [], "triggers": [] } });
        assert_eq!(missed_policy_of(&sch), "latest");
        sch.payload = serde_json::json!({ "action": "pipeline",
            "spec": { "policies": { "miss": "all" },
                "steps": [], "targets": [], "triggers": [] } });
        assert_eq!(missed_policy_of(&sch), "all");
    }
    #[test]
    fn quote_and_literal_escape() {
        assert_eq!(quote_ident(AssetKind::Mysql, "a`b"), "`a``b`");
        assert_eq!(sql_literal(&Some("o'clock".into())), "'o''clock'");
        assert_eq!(sql_literal(&None), "NULL");
    }
}
