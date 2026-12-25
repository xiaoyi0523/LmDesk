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
/// 通用 guard 写校验：ai_always_allow 只能走专用命令
/// （ai_always_rule_add/remove，规则须绑定真实已批准审批），
/// 通用直写可伪造任意放行规则绕过绑定，一律拒绝；
/// ai_silent_perms 无专用命令，做严格值校验（只认已知布尔开关，
/// 未知键/非布尔拒绝），防塞入后端不认的放行字段。
fn validate_guard_state_write(key: &str, value: &serde_json::Value)
    -> Result<(), String> {
    match key {
        "ai_always_allow" => Err(
            "ai_always_allow 禁止通用直写：always 规则只能经 ai_always_rule_add 绑定已批准审批创建、经 ai_always_rule_remove 撤销".into()),
        "ai_silent_perms" => {
            const KNOWN: &[&str] = &[
                "aiSmartReview", "fullTrust", "silentRead", "silentWrite",
                "silentSqlReadonly", "silentCommand", "blockUnmentioned",
                "forbidLocal",
            ];
            let obj = value.as_object().ok_or_else(||
                "ai_silent_perms 必须是开关对象".to_string())?;
            for (k, v) in obj {
                if !KNOWN.contains(&k.as_str()) {
                    return Err(format!("ai_silent_perms 含未知开关 {k}，已拒绝写入"));
                }
                if !v.is_boolean() {
                    return Err(format!("ai_silent_perms.{k} 必须是布尔值"));
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[tauri::command]
pub(crate) fn guard_state_set(state: State<'_, AppState>, key: String,
    value: serde_json::Value, expected_version: Option<u64>)
    -> Result<lm_core::guard::GuardState, String> {
    if let Err(e) = validate_guard_state_write(&key, &value) {
        audit_event(state.inner(), "safety", "guard_state_set_rejected",
            lm_core::AuditResult::Failed, &key, &e);
        return Err(e);
    }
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
            // 无人值守让位（W04）：Worker 常驻租约有效且任务真能
            // 被 Worker 完整执行时才让位，并以具体 slot 认领为
            // 准——认领已到登记跳过，宽限期内等认领，超时未认领
            // GUI 接管并登记 gui-claim 防 Worker 再跑。oneshot
            // 心跳/授权过期/B 档需凭证任务不让位，GUI 照常派发。
            let worker_owned = worker_owned_task_ids();
            let published_ids = published_task_ids();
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
                let mut slots = slots;
                if worker_owned.as_ref()
                    .map(|ids| ids.contains(&schedule.id)).unwrap_or(false)
                {
                    let claimed = worker_claimed_slot_ms(&schedule.id)
                        .unwrap_or(0);
                    let mut gui_slots: Vec<i64> = Vec::new();
                    let mut defer = false;
                    for slot in &slots {
                        if claimed >= slot.saturating_mul(1000) {
                            // Worker 已认领该 slot：登记跳过，
                            // 每个 slot 有且仅有一个可追溯决定
                            let _ = claim_occurrence(&state,
                                &schedule.id, *slot, "skipped");
                        } else if *slot >= now - 30 {
                            // 宽限期：等 Worker 认领，本轮不登记
                            // 终态，下一 tick 重新枚举同一 slot
                            defer = true;
                        } else {
                            // 超宽限未认领（daemon 假死/漏派）：
                            // GUI 接管执行，不漏派
                            gui_slots.push(*slot);
                        }
                    }
                    if gui_slots.is_empty() {
                        if !defer {
                            let mut updated = schedule.clone();
                            updated.next_run_at =
                                updated.next_run(now).unwrap_or(0);
                            let _ = with_store_state(&state, |s| {
                                s.schedule_upsert(updated).map_err(friendly)
                            });
                        }
                        continue;
                    }
                    slots = gui_slots;
                }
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
                // W04：GUI 派发已发布任务前登记 gui-claim，
                // Worker 跳过该 slot 防双跑
                if published_ids.contains(&schedule.id) {
                    if let Some(max_slot) = run_slots.iter().max() {
                        record_gui_claim(&schedule.id, *max_slot);
                    }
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
#[tauri::command]
pub(crate) async fn webhook_test(state: State<'_, AppState>,
    payload: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    webhook_notify(state.inner(), &payload.unwrap_or_else(|| serde_json::json!({
        "event": "test", "title": "LmDesk Webhook 测试", "at": now_secs() }))).await
}

#[cfg(test)]
mod tests;

// —— 以下为拆分出的子模块（保持原有外部路径不变）——
mod execution;
pub(crate) use execution::*;
#[allow(unused_imports)] use execution::*;
mod webhook;
pub(crate) use webhook::*;
#[allow(unused_imports)] use webhook::*;
