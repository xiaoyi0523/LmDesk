//! SAFE04 审计 + TASK01-04 任务中心/定时 命令（逻辑在 lm-core）。
use crate::*;

#[tauri::command]
pub(crate) fn audit_append(
    state: State<'_, AppState>,
    entry: lm_core::AuditEntry,
) -> Result<lm_core::AuditEntry, String> {
    with_store(&state, |s| s.audit_append(entry).map_err(friendly))
}
#[tauri::command]
pub(crate) fn audit_list(
    state: State<'_, AppState>,
    filter: lm_core::AuditFilter,
) -> Result<Vec<lm_core::AuditEntry>, String> {
    with_store(&state, |s| s.audit_list(&filter).map_err(friendly))
}
#[tauri::command]
pub(crate) fn task_upsert(
    state: State<'_, AppState>,
    task: lm_core::TaskRecord,
) -> Result<lm_core::TaskRecord, String> {
    with_store(&state, |s| s.task_upsert(task).map_err(friendly))
}
#[tauri::command]
pub(crate) fn task_list(
    state: State<'_, AppState>,
    project: Option<String>,
    status: Option<String>,
    limit: usize,
) -> Result<Vec<lm_core::TaskRecord>, String> {
    with_store(&state, |s| {
        s.task_list(project.as_deref(), status.as_deref(), limit).map_err(friendly)
    })
}
#[tauri::command]
pub(crate) fn task_clear_finished(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| s.task_clear_finished().map_err(friendly))
}
/// TASK03：启动/打开任务中心时核对未完成任务（写入未知/传输可续/只读取消）。
#[tauri::command]
pub(crate) fn task_reconcile(
    state: State<'_, AppState>,
) -> Result<Vec<lm_core::TaskRecord>, String> {
    with_store(&state, |s| s.task_reconcile_on_startup().map_err(friendly))
}
#[tauri::command]
pub(crate) fn schedule_upsert(
    state: State<'_, AppState>,
    schedule: lm_core::Schedule,
) -> Result<lm_core::Schedule, String> {
    with_store(&state, |s| s.schedule_upsert(schedule).map_err(friendly))
}
#[tauri::command]
pub(crate) fn schedule_list(
    state: State<'_, AppState>,
) -> Result<Vec<lm_core::Schedule>, String> {
    with_store(&state, |s| s.schedule_list().map_err(friendly))
}
#[tauri::command]
pub(crate) fn schedule_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| s.schedule_delete(&id).map_err(friendly))
}
