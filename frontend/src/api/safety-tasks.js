// SAFE04 审计 + TASK01-04 任务/定时 的命令桥（浏览器预览降级本地存储）。
import { invoke, inTauriEnv } from './invoke.js'
import { t as $t } from '../locales/index.js'

const LS_KEY = 'lmdesk-safety-tasks-local'
function localLoad() {
  try {
    const raw = localStorage.getItem(LS_KEY)
    if (raw) return JSON.parse(raw)
  } catch { return { audit: [], tasks: [], schedules: [] } }
  // 浏览器模拟种子：审计/任务页首开有示例数据，桌面端读真实记录
  const nowS = Math.floor(Date.now() / 1000)
  const seed = {
    audit: [
      { id: 'mock-audit-1', project: '', entrypoint: 'sql', source: 'ai-agent',
        target: 'orders', asset_name: $t('订单库 MySQL'), result: 'approved',
        detail: $t('模拟审计：只读查询已放行'), created_at: nowS - 3600 },
      { id: 'mock-audit-2', project: '', entrypoint: 'terminal', source: 'ai-agent',
        target: 'rm -rf /var/log/old', asset_name: $t('应用服务器 SSH'),
        result: 'blocked', detail: $t('模拟审计：危险命令已拦截'), created_at: nowS - 7200 },
      { id: 'mock-audit-3', project: '', entrypoint: 'automation', source: 'worker',
        target: $t('订单库每日备份'), asset_name: $t('订单库 MySQL'),
        result: 'failed', detail: $t('模拟审计：备份因磁盘不足失败'), created_at: nowS - 18000 },
    ],
    tasks: [
      { id: 'mock-task-1', kind: 'backup', title: $t('订单库每日备份（模拟）'),
        source: 'schedule', project: '', asset_id: '1', target: 'order_db',
        status: 'failed', progress: 0.62, started_at: nowS - 18000,
        finished_at: nowS - 17400, error: $t('磁盘空间不足（模拟）'),
        detail: '', supports_pause: false, supports_cancel: true,
        supports_retry: true, is_write: true, resume_offset: null },
      { id: 'mock-task-2', kind: 'patrol', title: $t('生产巡检（模拟）'),
        source: 'schedule', project: '', asset_id: '1', target: '',
        status: 'completed', progress: 1, started_at: nowS - 7200,
        finished_at: nowS - 7140, error: '', detail: $t('3 个连接正常（模拟）'),
        supports_pause: false, supports_cancel: true, supports_retry: true,
        is_write: false, resume_offset: null },
      { id: 'mock-task-3', kind: 'export', title: $t('导出订单报表（模拟）'),
        source: 'manual', project: '', asset_id: '1', target: 'orders',
        status: 'running', progress: 0.45, started_at: nowS - 600,
        finished_at: 0, error: '', detail: '', supports_pause: true,
        supports_cancel: true, supports_retry: false, is_write: false,
        resume_offset: null },
    ],
    schedules: [],
  }
  localSave(seed)
  return seed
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
  if (!inTauriEnv()) { // 浏览器模拟清理本地示例记录
    const db = localLoad(); const before = db.audit.length
    db.audit = db.audit.filter(e => (e.created_at || 0) >= (beforeTs || 0))
    localSave(db); return { pruned: before - db.audit.length, mock: true }
  }
  return invoke('audit_prune', { cutoff: beforeTs, confirm: true })
}
export async function taskGet(id) {
  if (inTauriEnv()) return invoke('task_get', { id })
  return localLoad().tasks.find(t => t.id === id) || null
}
export async function taskAction(id, action) {
  if (!inTauriEnv()) { // 浏览器模拟状态流转，不真正执行
    const db = localLoad()
    const t = db.tasks.find(x => x.id === id)
    if (t) {
      t.status = { pause: 'paused', resume: 'running', cancel: 'cancelled',
        retry: 'queued' }[action] || t.status
      if (action === 'retry') { t.progress = 0; t.error = '' }
      localSave(db)
    }
    return { ok: true, mock: true, status: t?.status || '' }
  }
  return invoke('task_action', { id, action })
}
export async function scheduleRunNow(id) {
  if (!inTauriEnv())
    return { ok: true, mock: true, message: $t('浏览器模拟执行，未真正运行自动化') }
  return invoke('schedule_run_now', { id })
}
export async function webhookTest(payload = null) {
  if (!inTauriEnv())
    return { ok: true, mock: true, status: 200,
      message: $t('浏览器模拟发送，未真正发出 Webhook') }
  return invoke('webhook_test', { payload })
}
export async function redactPreview(text, rules = null) {
  if (inTauriEnv()) return invoke('redact_preview', { text, rules })
  return { redacted: text, hits: {}, exits: [], mock: true }
}
export async function snapshotRestorePlan(id, current) {
  if (!inTauriEnv())
    return { mock: true, id, steps: [$t('模拟恢复计划：校验快照'), $t('模拟恢复计划：逐表恢复')],
      warnings: [$t('浏览器模拟，未真正生成恢复计划')] }
  return invoke('snapshot_restore_plan', { id, current })
}
export async function snapshotRestoreExecute(id, assetId, current, force = false) {
  if (!inTauriEnv())
    return { ok: true, mock: true, message: $t('浏览器模拟恢复，未真正写回数据') }
  return invoke('snapshot_restore_execute', { id, assetId, current, force })
}
