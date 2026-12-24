// SAFE04 审计 + TASK01-04 任务/定时 的命令桥（浏览器预览降级本地存储）。
import { invoke, inTauriEnv } from './invoke.js'
import { t as $t } from '../locales/index.js'

const LS_KEY = 'lmdesk-safety-tasks-local'
function localLoad() {
  try { return JSON.parse(localStorage.getItem(LS_KEY) || '{"audit":[],"tasks":[],"schedules":[]}') }
  catch { return { audit: [], tasks: [], schedules: [] } }
}
function localSave(v) { try { localStorage.setItem(LS_KEY, JSON.stringify(v)) } catch {} }
const uid = () => `local-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`

export async function auditAppend(entry) {
  if (inTauriEnv()) return invoke('audit_append', { entry })
  const db = localLoad()
  const saved = { ...entry, id: entry.id || uid(), created_at: entry.created_at || Math.floor(Date.now() / 1000) }
  db.audit.unshift(saved); localSave(db); return saved
}
export async function auditList(filter = {}) {
  if (inTauriEnv()) return invoke('audit_list', { filter })
  return localLoad().audit.filter(e =>
    (!filter.project || e.project === filter.project)
    && (!filter.entrypoint || e.entrypoint === filter.entrypoint)
    && (!filter.result || e.result === filter.result)
    && (!filter.task_id || e.task_id === filter.task_id)
    && (!filter.source || (e.source || '').includes(filter.source))
    && (!filter.target || (e.target || '').includes(filter.target) || (e.asset_name || '').includes(filter.target)))
    .slice(0, filter.limit || 200)
}
export async function taskUpsert(task) {
  const plain = { ...task }; delete plain._run; delete plain._cancelRequested
  // 前端 camelCase -> 后端 snake_case
  const record = {
    id: plain.id || '', kind: plain.kind, title: plain.title || '', source: plain.source || '',
    project: plain.project || '', asset_id: plain.assetId || plain.asset_id || '',
    target: plain.target || '', status: plain.status || 'queued',
    progress: plain.progress ?? -1,
    started_at: Math.floor((plain.startedAt || plain.started_at || 0) / (plain.startedAt > 1e12 ? 1000 : 1)),
    finished_at: Math.floor((plain.finishedAt || plain.finished_at || 0) / (plain.finishedAt > 1e12 ? 1000 : 1)),
    error: plain.error || '', detail: plain.detail || '',
    supports_pause: !!plain.supportsPause, supports_cancel: plain.supportsCancel !== false,
    supports_retry: !!plain.supportsRetry, is_write: !!plain.isWrite,
    resume_offset: plain.resumeOffset ?? null,
  }
  if (inTauriEnv()) return invoke('task_upsert', { task: record })
  const db = localLoad()
  const i = db.tasks.findIndex(t => t.id === record.id)
  if (i >= 0) db.tasks[i] = record; else db.tasks.unshift(record)
  localSave(db); return record
}
export async function taskList(project, status, limit) {
  if (inTauriEnv()) return invoke('task_list', { project: project || null, status: status || null, limit: limit || 0 })
  return localLoad().tasks
}
export async function taskClearFinished() {
  if (inTauriEnv()) return invoke('task_clear_finished')
  const db = localLoad(); const before = db.tasks.length
  db.tasks = db.tasks.filter(t => !['completed', 'partial', 'failed', 'cancelled'].includes(t.status))
  localSave(db); return before - db.tasks.length
}
export async function taskReconcile() {
  if (inTauriEnv()) return invoke('task_reconcile')
  return []
}
export async function scheduleUpsert(schedule) {
  if (inTauriEnv()) return invoke('schedule_upsert', { schedule })
  const db = localLoad(); const saved = { ...schedule, id: schedule.id || uid() }
  const i = db.schedules.findIndex(s => s.id === saved.id)
  if (i >= 0) db.schedules[i] = saved; else db.schedules.unshift(saved)
  localSave(db); return saved
}
export async function scheduleList() {
  if (inTauriEnv()) return invoke('schedule_list')
  return localLoad().schedules
}
export async function scheduleDelete(id) {
  if (inTauriEnv()) return invoke('schedule_delete', { id })
  const db = localLoad(); db.schedules = db.schedules.filter(s => s.id !== id)
  localSave(db); return true
}

export async function auditCount(filter = {}) {
  if (inTauriEnv()) return invoke('audit_count', { filter })
  return (await auditList(filter)).length
}
export async function auditVerify() {
  if (inTauriEnv()) return invoke('audit_verify')
  return { ok: true, tampered_id: null, mock: true }
}
export async function auditExport(format = 'json', filter = {}) {
  if (inTauriEnv()) return invoke('audit_export', { format, filter })
  const rows = await auditList(filter)
  return { format, count: rows.length, content: JSON.stringify(rows, null, 2), mock: true }
}
export async function auditPrune(beforeTs) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能清理审计记录'))
  return invoke('audit_prune', { cutoff: beforeTs, confirm: true })
}
export async function taskGet(id) {
  if (inTauriEnv()) return invoke('task_get', { id })
  return localLoad().tasks.find(t => t.id === id) || null
}
export async function taskAction(id, action) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能对任务执行暂停/取消/重试'))
  return invoke('task_action', { id, action })
}
export async function scheduleRunNow(id) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能立即执行自动化'))
  return invoke('schedule_run_now', { id })
}
export async function webhookTest(payload = null) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能发送 Webhook'))
  return invoke('webhook_test', { payload })
}
export async function redactPreview(text, rules = null) {
  if (inTauriEnv()) return invoke('redact_preview', { text, rules })
  return { redacted: text, hits: {}, exits: [], mock: true }
}
export async function snapshotRestorePlan(id, current) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能生成恢复计划'))
  return invoke('snapshot_restore_plan', { id, current })
}
export async function snapshotRestoreExecute(id, assetId, current, force = false) {
  if (!inTauriEnv()) throw new Error($t('浏览器预览不能执行快照恢复'))
  return invoke('snapshot_restore_execute', { id, assetId, current, force })
}
