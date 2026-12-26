// 自动化洞察纯逻辑（第 4 批）：发布前行级 diff、双时区下次执行、
// 运行进度推导、Worker 心跳可信度、失败重试计划、任务依赖检查、
// 运行与配置版本绑定。全部纯函数可单测；后端没有的字段如实标注
// 来源（derived=true 表示前端按动作列表推导，不冒充后端真字段）。
import { normalizeSchedule, scheduleSummary } from '../../api/schedule.js'
import { actionOf, triggerOf } from './schedule-meta.js'
import { t as $t } from '../../locales/index.js'

const SECRET_RE = /password|passwd|secret|token|api[-_]?key|credential/i
const showVal = (key, v) => {
  if (v == null || v === '') return '—'
  if (SECRET_RE.test(key)) return $t('（已变更，不显示值）')
  if (typeof v === 'boolean') return v ? $t('是') : $t('否')
  const s = typeof v === 'object' ? JSON.stringify(v) : String(v)
  return s.length > 160 ? s.slice(0, 160) + '…' : s
}

/** 多行文本行级 diff（LCS）：返回 [{kind:'same'|'add'|'del', text}] */
export function lineDiff(before, after) {
  const a = String(before ?? '').split('\n')
  const b = String(after ?? '').split('\n')
  const dp = Array.from({ length: a.length + 1 },
    () => new Array(b.length + 1).fill(0))
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1
        : Math.max(dp[i + 1][j], dp[i][j + 1])
  const out = []
  let i = 0, j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { out.push({ kind: 'same', text: a[i] }); i++; j++ }
    else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ kind: 'del', text: a[i++] })
    else out.push({ kind: 'add', text: b[j++] })
  }
  while (i < a.length) out.push({ kind: 'del', text: a[i++] })
  while (j < b.length) out.push({ kind: 'add', text: b[j++] })
  return out
}

const configLines = (cfg = {}) => Object.entries(cfg)
  .filter(([, v]) => v !== '' && v != null && v !== false)
  .map(([k, v]) => `${k} = ${showVal(k, v)}`).join('\n')

/**
 * 发布/保存前详细 diff：字段级增删改 + 每步配置行级 diff。
 * 返回 [{label, kind:'add'|'del'|'change', from, to, lines?}]
 * lines 为行级 diff（多行配置才有），密钥值永不回显。
 */
export function detailedDiff(beforeRaw, afterRaw) {
  const a = normalizeSchedule(beforeRaw || {})
  const b = normalizeSchedule(afterRaw || {})
  const rows = []
  const push = (label, va, vb) => {
    if (String(va ?? '') === String(vb ?? '')) return
    rows.push({ label, kind: !va ? 'add' : !vb ? 'del' : 'change',
      from: showVal(label, va), to: showVal(label, vb) })
  }
  push('任务名称', a.name, b.name)
  push('分组', a.payload.spec.group, b.payload.spec.group)
  push('调度', scheduleSummary(a), scheduleSummary(b))
  push('任务时区', a.tz_name || a.payload.spec.schedule.timezone,
    b.tz_name || b.payload.spec.schedule.timezone)
  push('启用状态', a.enabled ? '启用' : '停用', b.enabled ? '启用' : '停用')
  push('重要程度', a.payload.spec.important ? '重要' : '普通',
    b.payload.spec.important ? '重要' : '普通')
  push('危险等级', a.payload.spec.danger_level, b.payload.spec.danger_level)
  push('任务超时（秒）', a.timeout_secs, b.timeout_secs)
  push('并发上限', a.payload.spec.policies.concurrency,
    b.payload.spec.policies.concurrency)
  push('错过策略', a.payload.spec.policies.missed,
    b.payload.spec.policies.missed)
  const nameList = (list, fn) => list.map(fn).join('、')
  push('目标', nameList(a.payload.spec.targets, t => t.label || t.host),
    nameList(b.payload.spec.targets, t => t.label || t.host))
  push('触发器', nameList(a.payload.spec.triggers, t => triggerOf(t.type).label),
    nameList(b.payload.spec.triggers, t => triggerOf(t.type).label))
  push('依赖', nameList(a.payload.spec.dependencies, d => d.task_id),
    nameList(b.payload.spec.dependencies, d => d.task_id))
  // 变量：逐个比对，标密变量只报变更不显示值
  const varMap = (s) => new Map(s.payload.spec.variables.map(v => [v.key, v]))
  const va = varMap(a), vb = varMap(b)
  for (const key of new Set([...va.keys(), ...vb.keys()])) {
    const x = va.get(key), y = vb.get(key)
    if (x && y && x.value === y.value && !!x.secret === !!y.secret) continue
    rows.push({ label: $t('变量 {0}', [key]),
      kind: !x ? 'add' : !y ? 'del' : 'change',
      from: x ? (x.secret ? $t('（密钥，不显示值）') : showVal(key, x.value)) : '—',
      to: y ? (y.secret ? $t('（密钥，不显示值）') : showVal(key, y.value)) : '—' })
  }
  // 步骤：按 id 对齐（无 id 按序号），新增/删除/配置行级 diff
  const stepKey = (s, i) => s.id || `#${i}`
  const sa = new Map(a.payload.spec.steps.map((s, i) => [stepKey(s, i), s]))
  const sb = new Map(b.payload.spec.steps.map((s, i) => [stepKey(s, i), s]))
  for (const [key, y] of sb) {
    const x = sa.get(key)
    const label = $t('步骤 {0}', [y.name || actionOf(y.action).label])
    if (!x) {
      rows.push({ label, kind: 'add', from: '—',
        to: actionOf(y.action).label,
        lines: lineDiff('', configLines(y.config)) })
      continue
    }
    const headA = `${x.name}|${x.action}|${x.condition}|${x.timeout_secs}|${x.retry_count}`
    const headB = `${y.name}|${y.action}|${y.condition}|${y.timeout_secs}|${y.retry_count}`
    const lines = lineDiff(configLines(x.config), configLines(y.config))
    if (headA !== headB || lines.some(l => l.kind !== 'same'))
      rows.push({ label, kind: 'change',
        from: actionOf(x.action).label, to: actionOf(y.action).label,
        lines: lines.filter(l => l.kind !== 'same') })
  }
  for (const [key, x] of sa)
    if (!sb.has(key))
      rows.push({ label: $t('步骤 {0}', [x.name || actionOf(x.action).label]),
        kind: 'del', from: actionOf(x.action).label, to: '—',
        lines: lineDiff(configLines(x.config), '') })
  // 步骤顺序变化（同集合不同序）
  const orderA = a.payload.spec.steps.map((s, i) => stepKey(s, i)).join(',')
  const orderB = b.payload.spec.steps.map((s, i) => stepKey(s, i)).join(',')
  if (orderA !== orderB
    && [...sa.keys()].sort().join() === [...sb.keys()].sort().join())
    rows.push({ label: '步骤顺序', kind: 'change',
      from: nameList(a.payload.spec.steps, s => s.name || actionOf(s.action).label),
      to: nameList(b.payload.spec.steps, s => s.name || actionOf(s.action).label) })
  return rows
}

/** 双时区格式化：任务时区与本机时区同一时刻两行；同区只一行并标注。 */
export function dualTimezone(nextRunSec, taskTz, now = Date.now()) {
  if (!nextRunSec) return null
  const ms = nextRunSec * 1000
  const localTz = Intl.DateTimeFormat().resolvedOptions().timeZone || ''
  const fmt = (tz) => {
    try {
      return new Intl.DateTimeFormat('zh-CN', { timeZone: tz || undefined,
        month: '2-digit', day: '2-digit', hour: '2-digit',
        minute: '2-digit', hour12: false }).format(ms)
    } catch { return new Date(ms).toLocaleString() }
  }
  const tz = taskTz || localTz
  return { atMs: ms, taskTz: tz, localTz,
    taskText: fmt(tz), localText: fmt(localTz),
    sameZone: !taskTz || tz === localTz,
    overdue: ms < now }
}

/**
 * 运行进度：后端 steps 有真状态就用真字段；运行中但 steps 缺失时
 * 按任务动作列表前端推导（derived=true，界面须标注）。
 * 返回 {total, done, current, remaining, elapsedMs, derived, pct}
 */
export function runProgress(run, task, now = Date.now()) {
  const steps = Array.isArray(run?.steps) ? run.steps : []
  const started = run?.started_at || 0
  const elapsedMs = run?.duration_ms
    ?? (started ? Math.max(0, (run.finished_at || now) - started) : null)
  if (steps.length) {
    const done = steps.filter(s =>
      ['completed', 'success', 'skipped', 'failed', 'cancelled', 'timeout']
        .includes(s.status)).length
    const current = steps.find(s => s.status === 'running')
      || steps.find(s => s.status === 'awaiting_approval') || null
    return { total: steps.length, done, current,
      remaining: steps.length - done, elapsedMs, derived: false,
      pct: steps.length ? Math.round(done / steps.length * 100) : 0 }
  }
  const actions = task?.payload?.spec?.steps || []
  if (run?.status === 'running' && actions.length)
    return { total: actions.length, done: 0,
      current: { name: actions[0].name || actionOf(actions[0].action).label,
        action: actions[0].action, status: 'running' },
      remaining: actions.length, elapsedMs, derived: true, pct: 0 }
  return { total: 0, done: 0, current: null, remaining: 0,
    elapsedMs, derived: false, pct: 0 }
}

/**
 * Worker 心跳可信度：在线/过期/未知三档。
 * 刷新失败（stale）时绝不报在线——降为过期并带最后同步时间；
 * 无心跳记录为未知，不假装离线也不假装在线。
 */
export function workerTrust(status = {}, { stale = false, lastSyncAt = null,
  now = Date.now(), freshMs = 90000 } = {}) {
  const hb = status.heartbeat_at_ms || null
  const ageMs = status.heartbeat_age_ms
    ?? (hb ? Math.max(0, now - hb) : null)
  if (stale)
    return { level: 'stale', label: '状态已过期', heartbeatAt: hb,
      ageMs, lastSyncAt }
  if (!hb && ageMs == null)
    return { level: 'unknown', label: '状态未知', heartbeatAt: null,
      ageMs: null, lastSyncAt }
  if (status.online && ageMs != null && ageMs <= freshMs)
    return { level: 'online', label: '在线', heartbeatAt: hb, ageMs, lastSyncAt }
  return { level: 'stale', label: '心跳已过期', heartbeatAt: hb,
    ageMs, lastSyncAt }
}

/**
 * 失败重试计划：已完成步骤（重试不重跑）、将重复执行的动作
 * （失败/未知/未执行步，写类动作标危险重复警告）。
 */
const WRITE_ACTIONS = new Set(['sql', 'cleanup_data', 'cleanup_files',
  'disk_cleanup_safe', 'transfer', 'compress', 'decompress', 'sync',
  'restart_service', 'local_command', 'ssh_command', 'docker_command',
  'terminal_script', 'js_script', 'python', 'notify', 'url'])
export function retryPlan(run) {
  const steps = Array.isArray(run?.steps) ? run.steps : []
  const done = steps.filter(s => ['completed', 'success'].includes(s.status))
  const repeat = steps.filter(s => !['completed', 'success', 'skipped']
    .includes(s.status))
  return {
    done: done.map(s => ({ name: s.name || actionOf(s.action).label,
      action: s.action })),
    repeat: repeat.map(s => ({ name: s.name || actionOf(s.action).label,
      action: s.action, status: s.status,
      mayDuplicate: WRITE_ACTIONS.has(s.action)
        || ['unknown', 'running'].includes(s.status) })),
    hasUnknown: steps.some(s => s.status === 'unknown'),
    derived: !steps.length,
  }
}

/**
 * 任务依赖检查：缺失依赖、循环依赖（给出环路径）、自依赖。
 * tasks 为 normalizeSchedule 后任务数组；返回 {ok, errors, edges}
 */
export function checkDependencies(tasks = []) {
  const byId = new Map(tasks.map(t => [String(t.id), t]))
  const errors = [], edges = []
  for (const t of tasks) {
    for (const dep of t.payload?.spec?.dependencies || []) {
      const depId = String(dep.task_id || '')
      if (!depId) continue
      edges.push({ from: depId, to: String(t.id), on: dep.on || 'success',
        fromName: byId.get(depId)?.name || depId, toName: t.name })
      if (depId === String(t.id))
        errors.push({ kind: 'self', taskId: String(t.id),
          message: $t('任务「{0}」依赖自己', [t.name]) })
      else if (!byId.has(depId))
        errors.push({ kind: 'missing', taskId: String(t.id), depId,
          message: $t('任务「{0}」依赖不存在的任务 {1}', [t.name, depId]) })
    }
  }
  // DFS 找环（只走存在的依赖边）
  const state = new Map(), stack = []
  const visit = (id) => {
    state.set(id, 1); stack.push(id)
    for (const dep of byId.get(id)?.payload?.spec?.dependencies || []) {
      const depId = String(dep.task_id || '')
      if (!byId.has(depId) || depId === id) continue
      if (state.get(depId) === 1) {
        const cycle = [...stack.slice(stack.indexOf(depId)), depId]
        errors.push({ kind: 'cycle', cycle,
          message: $t('循环依赖：{0}',
            [cycle.map(x => byId.get(x)?.name || x).join(' → ')]) })
      } else if (!state.get(depId)) visit(depId)
    }
    stack.pop(); state.set(id, 2)
  }
  for (const t of tasks) if (!state.get(String(t.id))) visit(String(t.id))
  // 同一环可能被多入口重复报，按 message 去重
  const seen = new Set()
  return { ok: !errors.length, edges,
    errors: errors.filter(e => !seen.has(e.message)
      && seen.add(e.message)) }
}

/**
 * 运行绑定配置版本：优先后端真字段（config_version/version/
 * schedule_version/快照），没有则按运行开始时间匹配版本历史
 * （started_at 之前最近一版，derived=true 标注推导）。
 */
export function runConfigVersion(run, versions = []) {
  const v = run?.config_version ?? run?.schedule_version ?? run?.version
  const snapshot = run?.config_snapshot || run?.schedule_snapshot || null
  if (v != null || snapshot)
    return { version: v ?? null, snapshot, derived: false }
  const started = run?.started_at || 0
  const sorted = [...versions].filter(x => x.at && x.at <= started)
    .sort((x, y) => y.at - x.at)
  if (sorted.length)
    return { version: sorted[0].version,
      snapshot: sorted[0].schedule || null, derived: true }
  return { version: null, snapshot: null, derived: false }
}
