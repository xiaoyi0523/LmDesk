// 定时任务大模块 API：桌面走后端 schedule_* 命令，浏览器预览用同字段
// 模拟数据（可增删改/执行/审批/回滚，标注模拟，方便看 UI 与动画）。
// 数据契约见工程根《定时任务模块开发文档.md》与父级集成说明：
// Schedule{ id,name,kind,interval_minutes,hour,minute,weekday,
//   tz_offset_minutes,tz_name,missed,concurrency,notify_on_failure,enabled,
//   payload,anchor_at,last_run_at,next_run_at,timeout_secs }
// payload = { action:'pipeline', spec:{ group,important,targets,steps,
//   triggers,schedule,policies,variables,dependencies,danger_level } }
// 时间戳统一毫秒 epoch（数字）；后端若回 ISO 字符串，fmt 层兼容解析。
import { inTauriEnv, invoke } from './invoke.js'
import { t as $t } from '../locales/index.js'

export const scheduleMock = !inTauriEnv()
const clone = (v) => JSON.parse(JSON.stringify(v ?? null))
export const tsOf = (v) => (v == null || v === '' ? null
  : typeof v === 'number' ? v : (Date.parse(v) || null))

// ---------- spec 归一化（编辑器/模拟/导入共用，保证字段齐全） ----------
export function emptySpec() {
  return {
    group: '', important: false, targets: [], steps: [], triggers: [],
    schedule: { cron: '0 3 * * *', run_at: null, jitter_sec: 0, weekdays: [],
      active_from: null, active_to: null, quiet_exempt: false, timezone: '' },
    policies: { overlap: 'skip', miss: 'latest', concurrency: 1, lock_key: '',
      rate_qps: 0, batch_size: 0, quota_daily: 0,
      maintenance: { enabled: false, from: '02:00', to: '04:00' },
      notify: { on_success: false, on_failure: true, consecutive: 1,
        channels: ['feed'], webhook_url: '', email: '' } },
    variables: [], dependencies: [], danger_level: 'normal',
  }
}
export function emptyStep(action = 'local_command') {
  return { id: 's' + Math.random().toString(36).slice(2, 9), name: '',
    action, config: {}, condition: 'success', parallel_group: '',
    timeout_secs: 0, retry_count: 0, extract: { var: '', path: '' }, rollback: '' }
}
export function normalizeSchedule(raw = {}) {
  const s = clone(raw) || {}
  const spec = { ...emptySpec(), ...(s.payload?.spec || {}) }
  spec.schedule = { ...emptySpec().schedule, ...(spec.schedule || {}) }
  spec.policies = { ...emptySpec().policies, ...(spec.policies || {}) }
  spec.policies.maintenance = { ...emptySpec().policies.maintenance, ...(spec.policies.maintenance || {}) }
  spec.policies.notify = { ...emptySpec().policies.notify, ...(spec.policies.notify || {}) }
  spec.targets = Array.isArray(spec.targets) ? spec.targets : []
  spec.steps = (Array.isArray(spec.steps) ? spec.steps : []).map(st => ({ ...emptyStep(st.action), ...st, config: st.config || {} }))
  spec.triggers = Array.isArray(spec.triggers) ? spec.triggers : []
  spec.variables = Array.isArray(spec.variables) ? spec.variables : []
  spec.dependencies = Array.isArray(spec.dependencies) ? spec.dependencies : []
  return {
    id: s.id || '', name: s.name || '', kind: s.kind || 'cron',
    interval_minutes: s.interval_minutes ?? 60, hour: s.hour ?? 3,
    minute: s.minute ?? 0, weekday: s.weekday ?? 1,
    tz_offset_minutes: s.tz_offset_minutes ?? -new Date().getTimezoneOffset(),
    tz_name: s.tz_name || '', missed: s.missed || spec.policies.miss || 'latest',
    concurrency: s.concurrency ?? spec.policies.concurrency ?? 1,
    notify_on_failure: s.notify_on_failure ?? spec.policies.notify.on_failure ?? true,
    enabled: s.enabled !== false, anchor_at: tsOf(s.anchor_at),
    last_run_at: tsOf(s.last_run_at), next_run_at: tsOf(s.next_run_at),
    timeout_secs: s.timeout_secs ?? 0, last_status: s.last_status || '',
    payload: { action: 'pipeline', spec },
  }
}
export function newSchedule(partial = {}) {
  const s = normalizeSchedule(partial)
  if (!s.payload.spec.steps.length) s.payload.spec.steps = [emptyStep()]
  if (!s.payload.spec.targets.length)
    s.payload.spec.targets = [{ type: 'local', asset_id: '', label: $t('本机'), host: '', port: 0, container: '' }]
  return s
}

// ---------- cron 解析与下次执行（5 段 / 6 段含秒，与 crontab 语义一致） ----------
function parseField(field, min, max) {
  const out = new Set()
  for (const part of String(field).split(',')) {
    const [range, stepRaw] = part.split('/')
    const step = Math.max(1, parseInt(stepRaw, 10) || 1)
    let lo = min, hi = max
    if (range !== '*') {
      const [a, b] = range.split('-')
      lo = parseInt(a, 10); hi = b == null ? lo : parseInt(b, 10)
      if (Number.isNaN(lo) || Number.isNaN(hi)) return null
    }
    for (let v = lo; v <= hi; v += step) if (v >= min && v <= max) out.add(v)
  }
  return out.size ? out : null
}
export function parseCron(expr) {
  const f = String(expr || '').trim().split(/\s+/).filter(Boolean)
  if (f.length !== 5 && f.length !== 6) return null
  const hasSec = f.length === 6
  const [sec, min, hour, dom, mon, dow] = hasSec ? f : ['0', ...f]
  const sets = {
    sec: parseField(sec, 0, 59), min: parseField(min, 0, 59),
    hour: parseField(hour, 0, 23), dom: parseField(dom, 1, 31),
    mon: parseField(mon, 1, 12), dow: parseField(dow, 0, 7),
    domAny: dom === '*', dowAny: dow === '*', hasSec,
  }
  if (Object.values(sets).some(v => v === null)) return null
  if (sets.dow.has(7)) { sets.dow.delete(7); sets.dow.add(0) }
  return sets
}
function cronMatch(c, d) {
  if (!c.sec.has(d.getSeconds()) || !c.min.has(d.getMinutes()) ||
      !c.hour.has(d.getHours()) || !c.mon.has(d.getMonth() + 1)) return false
  const domOk = c.dom.has(d.getDate()), dowOk = c.dow.has(d.getDay())
  // crontab 语义：dom 与 dow 都受限时取或
  if (!c.domAny && !c.dowAny) return domOk || dowOk
  return domOk && dowOk
}
/** expr 下 n 次执行时刻（毫秒数组）；非法表达式返回 [] */
export function nextCronRuns(expr, n = 5, fromMs = Date.now()) {
  const c = parseCron(expr)
  if (!c) return []
  const out = []
  const d = new Date(fromMs)
  d.setMilliseconds(0)
  if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
  else { d.setSeconds(0); d.setMinutes(d.getMinutes() + 1) }
  const limit = fromMs + 4 * 366 * 86400000
  let guard = 0
  while (out.length < n && d.getTime() < limit && guard++ < 2000000) {
    if (!c.mon.has(d.getMonth() + 1)) { d.setMonth(d.getMonth() + 1, 1); d.setHours(0, 0, 0, 0); continue }
    const domOk = c.dom.has(d.getDate()), dowOk = c.dow.has(d.getDay())
    const dayOk = (!c.domAny && !c.dowAny) ? (domOk || dowOk) : (domOk && dowOk)
    if (!dayOk) { d.setDate(d.getDate() + 1); d.setHours(0, 0, 0, 0); continue }
    if (!c.hour.has(d.getHours())) { d.setHours(d.getHours() + 1, 0, 0, 0); continue }
    if (!c.min.has(d.getMinutes())) { d.setMinutes(d.getMinutes() + 1, 0, 0); continue }
    if (cronMatch(c, d)) {
      out.push(d.getTime())
      if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
      else d.setMinutes(d.getMinutes() + 1)
    } else if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
    else d.setMinutes(d.getMinutes() + 1)
  }
  return out
}
/** 任意 kind 的下一次执行（模拟与日历展开用）；无下次返回 null */
export function computeNext(task, fromMs = Date.now()) {
  const s = normalizeSchedule(task)
  if (!s.enabled) return null
  const spec = s.payload.spec
  if (s.kind === 'once') {
    const at = tsOf(spec.schedule.run_at) ?? s.anchor_at
    return at && at > fromMs ? at : null
  }
  if (s.kind === 'cron') return nextCronRuns(spec.schedule.cron, 1, fromMs)[0] ?? null
  if (s.kind === 'interval') {
    const step = Math.max(1, s.interval_minutes) * 60000
    const anchor = s.anchor_at || fromMs
    if (anchor > fromMs) return anchor
    return anchor + (Math.floor((fromMs - anchor) / step) + 1) * step
  }
  // daily / weekly
  const d = new Date(fromMs)
  d.setHours(s.hour, s.minute, 0, 0)
  if (s.kind === 'daily') {
    if (d.getTime() <= fromMs) d.setDate(d.getDate() + 1)
    return d.getTime()
  }
  let add = (s.weekday - d.getDay() + 7) % 7
  if (add === 0 && d.getTime() <= fromMs) add = 7
  d.setDate(d.getDate() + add)
  return d.getTime()
}
export function expandRuns(task, fromMs, toMs, cap = 200) {
  const out = []
  let cursor = fromMs - 1
  while (out.length < cap) {
    const next = computeNext({ ...task, enabled: true }, cursor)
    if (next == null || next > toMs) break
    if (next >= fromMs) out.push(next)
    cursor = next
    if (task.kind === 'once') break
  }
  return out
}

// ---------- 格式化 ----------
export function fmtTime(ms) {
  const t = tsOf(ms)
  if (!t) return '—'
  const d = new Date(t), p = (v) => String(v).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}
export function fmtCountdown(ms, now = Date.now()) {
  const t = tsOf(ms)
  if (!t) return '—'
  let diff = Math.floor((t - now) / 1000)
  if (diff <= 0) return $t('即将执行')
  const d = Math.floor(diff / 86400); diff %= 86400
  const h = Math.floor(diff / 3600), m = Math.floor((diff % 3600) / 60), sec = diff % 60
  const p = (v) => String(v).padStart(2, '0')
  if (d > 0) return $t('{0}天 {1}小时后', [d, h])
  if (h > 0) return `${p(h)}:${p(m)}:${p(sec)}`
  return `${p(m)}:${p(sec)}`
}
export function fmtDuration(ms) {
  if (ms == null) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  if (ms < 60000) return `${(ms / 1000).toFixed(1)}s`
  return `${Math.floor(ms / 60000)}m ${Math.round((ms % 60000) / 1000)}s`
}
const WEEK = ['周日', '周一', '周二', '周三', '周四', '周五', '周六']
export function scheduleSummary(task) {
  const s = normalizeSchedule(task)
  const p = (v) => String(v).padStart(2, '0')
  switch (s.kind) {
    case 'cron': return `cron ${s.payload.spec.schedule.cron}`
    case 'once': return $t('一次性 {0}', [fmtTime(s.payload.spec.schedule.run_at ?? s.anchor_at)])
    case 'interval': return s.interval_minutes >= 60 && s.interval_minutes % 60 === 0
      ? $t('每 {0} 小时', [s.interval_minutes / 60]) : $t('每 {0} 分钟', [s.interval_minutes])
    case 'daily': return $t('每天 {0}', [`${p(s.hour)}:${p(s.minute)}`])
    case 'weekly': return `${$t(WEEK[s.weekday] || '周一')} ${p(s.hour)}:${p(s.minute)}`
    default: return s.kind
  }
}

// ---------- 命令封装（桌面真命令 / 浏览器模拟） ----------
async function call(cmd, args, mockFn) {
  if (inTauriEnv()) return invoke(cmd, args)
  await new Promise(r => setTimeout(r, 120))
  return mockFn()
}
export const scheduleList = () => call('schedule_list', {}, () => mockList())
export const scheduleUpsert = (schedule) =>
  call('schedule_upsert', { schedule }, () => mockUpsert(schedule))
export const scheduleDelete = (id) => call('schedule_delete', { id }, () => mockDelete(id))
export const scheduleRunNow = (id) => call('schedule_run_now', { id }, () => mockRunNow(id))
export const scheduleDryRun = (schedule) =>
  call('schedule_dry_run', { schedule }, () => mockDryRun(schedule))
export const scheduleRuns = (taskId, limit = 50) =>
  call('schedule_runs', { task_id: taskId || null, limit }, () => mockRuns(taskId, limit))
export const scheduleCalendar = (from, to) =>
  call('schedule_calendar', { from, to }, () => mockCalendar(from, to))
export const scheduleNextRuns = (expr, n = 5) =>
  call('schedule_next_runs', { expr, n }, () => nextCronRuns(expr, n))
export const scheduleTemplates = () => call('schedule_templates', {}, () => clone(mock.templates))
export const scheduleTemplateSave = (taskId, name) =>
  call('schedule_template_save', { task_id: taskId, name }, () => mockTemplateSave(taskId, name))
export const scheduleExport = (ids) => call('schedule_export', { ids }, () => mockExport(ids))
export const scheduleImport = (json) => call('schedule_import', { json }, () => mockImport(json))
export const scheduleVersions = (id) => call('schedule_versions', { id }, () => clone(mock.versions[id] || []))
export const scheduleRollback = (id, version) =>
  call('schedule_rollback', { id, version }, () => mockRollback(id, version))
export const scheduleTrashList = () => call('schedule_trash_list', {}, () => clone(mock.trash))
export const scheduleTrashRestore = (id) =>
  call('schedule_trash_restore', { id }, () => mockTrashRestore(id))
export const scheduleApprove = (runId, approved) =>
  call('schedule_approve', { run_id: runId, approved }, () => mockApprove(runId, approved))
export const scheduleHealth = () => call('schedule_health', {}, () => mockHealth())
export const scheduleReplay = (runId) => call('schedule_replay', { run_id: runId }, () => mockReplay(runId))
export const scheduleGlobalVarsGet = () =>
  call('schedule_global_vars_get', {}, () => clone(mock.globalVars))
export const scheduleGlobalVarsSet = (vars) =>
  call('schedule_global_vars_set', { vars }, () => { mock.globalVars = clone(vars); return clone(vars) })

// ---------- 浏览器模拟数据（同字段，功能可演示） ----------
const H = 3600000, D = 86400000
function seedTask(id, name, kind, group, steps, extra = {}, specExtra = {}) {
  const s = newSchedule({ id, name, kind, ...extra })
  s.payload.spec.group = group
  s.payload.spec.steps = steps.map(([action, stepName, config]) =>
    ({ ...emptyStep(action), name: stepName, config: config || {} }))
  Object.assign(s.payload.spec, specExtra)
  s.next_run_at = computeNext(s)
  return s
}
function seedMock() {
  const now = Date.now()
  const tasks = [
    seedTask('mock-1', '订单库每日备份', 'daily', '数据库',
      [['backup_db', '备份订单库', { database: 'orders', keep: 7, compress: true }],
       ['notify', '推送结果', { title: '备份完成', level: 'info' }]],
      { hour: 3, minute: 0, last_run_at: now - 5 * H, last_status: 'success' },
      { important: true, targets: [{ type: 'db', asset_id: '', label: '订单库 MySQL', host: '127.0.0.1', port: 3306, container: '' }] }),
    seedTask('mock-2', '接口探活', 'interval', '网络',
      [['url', '探活健康接口', { method: 'GET', url: 'https://example.com/health', expect_status: 200 }]],
      { interval_minutes: 5, anchor_at: now - 3 * 60000, last_run_at: now - 2 * 60000, last_status: 'success' },
      { targets: [{ type: 'url', asset_id: '', label: 'example.com', host: 'example.com', port: 443, container: '' }] }),
    seedTask('mock-3', '每晚清理日志', 'cron', '运维',
      [['cleanup_files', '清理 30 天前日志', { path: '/var/log/app', keep_days: 30, max_delete: 500 }]],
      { last_run_at: now - 9 * H, last_status: 'failed' },
      { schedule: { ...emptySpec().schedule, cron: '30 23 * * *' },
        targets: [{ type: 'ssh', asset_id: '', label: '生产服务器', host: '192.168.1.10', port: 22, container: '' }] }),
    seedTask('mock-4', '每周磁盘分析', 'weekly', '运维',
      [['disk_analysis', '扫描根目录', { path: '/', threshold: 85 }]],
      { weekday: 1, hour: 9, minute: 0, last_run_at: now - 3 * D, last_status: 'success' }),
    seedTask('mock-5', '证书到期周检', 'weekly', '网络',
      [['cert_check', '检查网关证书', { domain: 'example.com', warn_days: 21 }]],
      { weekday: 5, hour: 10, minute: 0, last_run_at: now - 2 * D, last_status: 'success' }),
    seedTask('mock-6', 'Redis 大 key 日检', 'daily', '数据库',
      [['redis_bigkeys', '扫描大 key', { threshold_kb: 1024, top: 50 }]],
      { hour: 4, minute: 30, last_run_at: now - 4 * H, last_status: 'partial' },
      { targets: [{ type: 'redis', asset_id: '', label: '缓存 Redis', host: '127.0.0.1', port: 6379, container: '' }] }),
    seedTask('mock-7', '巡检日报', 'daily', '运维',
      [['patrol', '一键巡检', {}], ['report', '生成日报', { kind: 'daily' }]],
      { hour: 8, minute: 30, last_run_at: now - 26 * H, last_status: 'success', enabled: false }),
    seedTask('mock-8', '凌晨发布检查', 'once', '运维',
      [['approval', '等待人工确认', { message: '确认发布窗口已开启' }],
       ['ssh_command', '执行发布检查', { command: 'systemctl is-active app' }]],
      { last_status: 'awaiting_approval' },
      { schedule: { ...emptySpec().schedule, run_at: now + 2 * D }, danger_level: 'high' }),
  ]
  tasks[7].next_run_at = now + 2 * D
  const runs = []
  let rid = 0
  for (const task of tasks) {
    const n = task.id === 'mock-2' ? 24 : 12
    for (let i = 0; i < n; i++) {
      const started = now - (i + 1) * (task.id === 'mock-2' ? 5 * 60000 : 7 * H) - (i * 137 % 50) * 60000
      const failed = (i * 7 + task.id.charCodeAt(5)) % 6 === 0
      const dur = 800 + ((i * 1237 + task.id.charCodeAt(5) * 311) % 9000)
      runs.push({
        id: `run-${++rid}`, task_id: task.id, task_name: task.name,
        trigger: i % 5 === 4 ? 'manual' : 'schedule',
        status: failed ? 'failed' : (i % 9 === 8 ? 'partial' : 'success'),
        started_at: started, finished_at: started + dur, duration_ms: dur,
        summary: failed ? $t('模拟：目标连接超时') : $t('模拟：执行完成'),
        error: failed ? 'connect timeout after 10s' : '',
        steps: task.payload.spec.steps.map(st => ({
          id: st.id, name: st.name || st.action, action: st.action,
          status: failed ? 'failed' : 'success', duration_ms: Math.round(dur / 2),
          target_label: task.payload.spec.targets[0]?.label || '',
          output: failed ? '' : $t('模拟输出：ok'), error: failed ? 'connect timeout' : '',
        })),
      })
    }
  }
  runs.push({
    id: `run-${rid + 1}`, task_id: 'mock-8', task_name: tasks[7].name, trigger: 'manual',
    status: 'awaiting_approval', started_at: now - 12 * 60000, finished_at: null,
    duration_ms: null, summary: $t('模拟：等待审批'), error: '',
    steps: [{ id: 's-approval', name: '等待人工确认', action: 'approval',
      status: 'awaiting_approval', duration_ms: null, target_label: $t('本机'),
      output: '', error: '' }],
  })
  const tpl = (id, name, desc, kind, action, cfg, extra = {}) => {
    const s = seedTask(id, name, kind, '', [[action, name, cfg]], extra)
    s.id = ''
    return { id, name, desc, builtin: true, schedule: s }
  }
  const templates = [
    tpl('tpl-backup', '每日备份数据库', '每天 03:00 备份并保留 7 份', 'daily', 'backup_db', { keep: 7, compress: true }, { hour: 3 }),
    tpl('tpl-disk', '每周磁盘分析', '每周一 09:00 扫描磁盘占用', 'weekly', 'disk_analysis', { path: '/', threshold: 85 }, { weekday: 1, hour: 9 }),
    tpl('tpl-health', '每小时健康检查', '每小时探活目标连接', 'interval', 'health', {}, { interval_minutes: 60 }),
    tpl('tpl-clean', '每晚清理日志', '每晚清理 30 天前日志', 'cron', 'cleanup_files', { path: '/var/log', keep_days: 30 }),
    tpl('tpl-cert', '证书到期周检', '每周检查 TLS 证书剩余天数', 'weekly', 'cert_check', { warn_days: 21 }, { weekday: 5, hour: 10 }),
    tpl('tpl-redis', 'Redis 大 key 日检', '每天扫描 Redis 大 key', 'daily', 'redis_bigkeys', { threshold_kb: 1024 }, { hour: 4, minute: 30 }),
    tpl('tpl-url', '接口探活', '每 5 分钟请求健康接口并断言状态码', 'interval', 'url', { method: 'GET', expect_status: 200 }, { interval_minutes: 5 }),
    tpl('tpl-patrol', '巡检日报', '每天巡检并生成日报卡片', 'daily', 'patrol', {}, { hour: 8, minute: 30 }),
  ]
  // 用户例子：每晚磁盘清理（SSH）——每天 23:30、目标选 SSH 服务器、
  // 流水线 disk_analysis → disk_cleanup_safe，创建时只填目标与上限。
  const diskCleanup = seedTask('tpl-disk-cleanup-ssh', '每晚磁盘清理（SSH）', 'daily', '运维',
    [['disk_analysis', '分析磁盘占用', { path: '/', threshold: 85 }],
     ['disk_cleanup_safe', '安全磁盘清理',
       { safe_only: true, preauthorized: false, max_bytes: 5368709120, max_items: 1000, feed_result: true }]],
    { hour: 23, minute: 30 },
    { targets: [{ type: 'ssh', asset_id: '', label: 'SSH 服务器', host: '', port: 22, container: '' }] })
  diskCleanup.id = ''
  templates.unshift({ id: 'tpl-disk-cleanup-ssh', name: '每晚磁盘清理（SSH）',
    desc: '每天 23:30 在 SSH 服务器上先分析磁盘再安全清理，创建时只填目标与上限',
    builtin: true, schedule: diskCleanup })
  const combo = (id, name, desc, kind, steps, extra = {}, specExtra = {}) => {
    const s = seedTask(id, name, kind, '运维', steps, extra, specExtra); s.id = ''
    templates.push({ id, name, desc, builtin: true, schedule: s })
  }
  combo('tpl-backup-upload', '备份校验并上传', '备份后校验并上传到服务器', 'daily',
    [['backup_db', '备份库', { keep: 7, compress: true }],
     ['local_command', '校验备份文件', { command: 'ls -lh ~/lmdesk-backups | tail -5' }],
     ['transfer', '上传备份', { direction: 'upload', local_path: '~/lmdesk-backups', remote_path: '/data/backup' }]],
    { hour: 3, minute: 30 })
  combo('tpl-disk-forecast', '磁盘预测清理', '预测写满前安全清理', 'daily',
    [['disk_analysis', '磁盘分析', { path: '/', threshold: 85 }],
     ['disk_cleanup_safe', '安全清理', { safe_only: true, preauthorized: false, max_bytes: 5368709120, max_items: 1000 }]],
    { hour: 22 }, { targets: [{ type: 'ssh', asset_id: '', label: 'SSH 服务器', host: '', port: 22, container: '' }] })
  combo('tpl-slow-daily', '慢查询日报', '每天汇总慢查询生成日报', 'daily',
    [['slow_query', '慢查询采集', { limit: 50 }], ['report', '生成日报', { title: '慢查询日报' }]], { hour: 9 })
  combo('tpl-cert-remind', '证书到期提醒', '证书将过期提前提醒', 'weekly',
    [['cert_check', '证书检查', { warn_days: 21 }],
     ['notify', '推送提醒', { title: '证书到期提醒', channels: ['feed', 'system'] }]],
    { weekday: 1, hour: 9 })
  combo('tpl-container-rollback', '容器异常回滚', '容器不健康时回滚上一版本', 'interval',
    [['health', '健康检查', {}],
     ['docker_command', '回滚到上一镜像', { command: 'echo 请填写回滚命令' }]],
    { interval_minutes: 10 })
  const versions = {}
  for (const task of tasks) {
    versions[task.id] = [1, 2].map(v => ({
      version: v, at: now - v * D, note: v === 1 ? $t('模拟：创建任务') : $t('模拟：调整调度'),
      schedule: clone(task),
    }))
  }
  return {
    tasks, runs, templates, versions,
    trash: [seedTask('mock-trash-1', '旧版周报推送', 'weekly', '运维',
      [['report', '生成周报', { kind: 'weekly' }]], { weekday: 1, hour: 9 })],
    globalVars: [
      { key: 'backup_dir', value: '/data/backup', secret: false },
      { key: 'notify_token', value: '', secret: true },
    ],
    seq: 100,
  }
}
const mock = seedMock()
const mockList = () => clone(mock.tasks.map(t => ({ ...t, next_run_at: t.enabled ? computeNext(t) : null })))
function mockUpsert(schedule) {
  const s = normalizeSchedule(schedule)
  if (!s.id) s.id = 'mock-' + (++mock.seq)
  s.next_run_at = s.enabled ? computeNext(s) : null
  const i = mock.tasks.findIndex(t => t.id === s.id)
  if (i >= 0) mock.tasks[i] = s; else mock.tasks.push(s)
  const vers = mock.versions[s.id] || (mock.versions[s.id] = [])
  vers.push({ version: vers.length + 1, at: Date.now(), note: $t('模拟：保存'), schedule: clone(s) })
  return clone(s)
}
function mockDelete(id) {
  const i = mock.tasks.findIndex(t => t.id === id)
  if (i >= 0) mock.trash.unshift(mock.tasks.splice(i, 1)[0])
  return true
}
function mockMakeRun(task, trigger = 'manual') {
  const now = Date.now()
  const needsApproval = task.payload.spec.steps.some(st => st.action === 'approval')
  const run = {
    id: 'run-' + (++mock.seq), task_id: task.id, task_name: task.name, trigger,
    status: needsApproval ? 'awaiting_approval' : 'success',
    started_at: now, finished_at: needsApproval ? null : now + 1200,
    duration_ms: needsApproval ? null : 1200,
    summary: needsApproval ? $t('模拟：等待审批') : $t('模拟：执行完成'), error: '',
    steps: task.payload.spec.steps.map(st => ({
      id: st.id, name: st.name || st.action, action: st.action,
      status: st.action === 'approval' ? 'awaiting_approval' : 'success',
      duration_ms: 600, target_label: task.payload.spec.targets[0]?.label || '',
      output: $t('模拟输出：ok'), error: '',
    })),
  }
  mock.runs.unshift(run)
  task.last_run_at = now
  task.last_status = run.status
  return clone(run)
}
function mockRunNow(id) {
  const task = mock.tasks.find(t => t.id === id)
  if (!task) throw new Error($t('任务不存在'))
  return mockMakeRun(task)
}
function mockDryRun(schedule) {
  const s = normalizeSchedule(schedule)
  const dangerActions = ['cleanup_files', 'cleanup_data', 'restart_service', 'sql']
  return {
    ok: true,
    targets: s.payload.spec.targets.map(t => t.label || t.host || t.type),
    steps: s.payload.spec.steps.map(st => ({
      name: st.name || st.action, action: st.action,
      preview: $t('模拟：将执行 {0}', [st.config.command || st.config.sql || st.config.url || st.action]),
      danger: dangerActions.includes(st.action) || s.payload.spec.danger_level === 'high',
    })),
    warnings: s.payload.spec.targets.length ? [] : [$t('未选择目标')],
  }
}
const mockRuns = (taskId, limit) => clone(mock.runs
  .filter(r => !taskId || r.task_id === taskId)
  .sort((a, b) => b.started_at - a.started_at).slice(0, limit || 50))
function mockCalendar(from, to) {
  const out = []
  for (const task of mock.tasks) {
    for (const at of expandRuns(task, from, to)) {
      out.push({ task_id: task.id, name: task.name, at, kind: task.kind,
        enabled: task.enabled, important: !!task.payload.spec.important,
        group: task.payload.spec.group || '' })
    }
  }
  return out.sort((a, b) => a.at - b.at)
}
function mockTemplateSave(taskId, name) {
  const task = mock.tasks.find(t => t.id === taskId)
  if (!task) throw new Error($t('任务不存在'))
  const tpl = { id: 'tpl-' + (++mock.seq), name: name || task.name,
    desc: $t('模拟：用户模板'), builtin: false, schedule: clone({ ...task, id: '' }) }
  mock.templates.unshift(tpl)
  return clone(tpl)
}
const mockExport = (ids) => JSON.stringify({
  app: 'LmDesk', kind: 'schedule-tasks', version: 1,
  tasks: mock.tasks.filter(t => !ids?.length || ids.includes(t.id)),
}, null, 2)
function mockImport(json) {
  const data = JSON.parse(json)
  const list = Array.isArray(data) ? data : (data.tasks || [])
  let imported = 0
  for (const item of list) { mockUpsert({ ...item, id: '' }); imported++ }
  return { imported }
}
function mockRollback(id, version) {
  const v = (mock.versions[id] || []).find(x => x.version === version)
  if (!v) throw new Error($t('版本不存在'))
  return mockUpsert(clone(v.schedule))
}
function mockTrashRestore(id) {
  const i = mock.trash.findIndex(t => t.id === id)
  if (i < 0) throw new Error($t('回收站中不存在该任务'))
  const task = mock.trash.splice(i, 1)[0]
  mock.tasks.push(task)
  return clone(task)
}
function mockApprove(runId, approved) {
  const run = mock.runs.find(r => r.id === runId)
  if (!run) throw new Error($t('运行记录不存在'))
  run.status = approved ? 'success' : 'cancelled'
  run.finished_at = Date.now()
  run.duration_ms = run.finished_at - run.started_at
  run.summary = approved ? $t('模拟：审批通过并执行完成') : $t('模拟：审批已拒绝')
  for (const st of run.steps) if (st.status === 'awaiting_approval') st.status = approved ? 'success' : 'cancelled'
  const task = mock.tasks.find(t => t.id === run.task_id)
  if (task) task.last_status = run.status
  return clone(run)
}
function mockReplay(runId) {
  const run = mock.runs.find(r => r.id === runId)
  const task = run && mock.tasks.find(t => t.id === run.task_id)
  if (!task) throw new Error($t('原任务不存在，无法回放'))
  return mockMakeRun(task, 'replay')
}
function mockHealth() {
  const tasks = mock.tasks.map(task => {
    const rs = mock.runs.filter(r => r.task_id === task.id && r.status !== 'awaiting_approval')
    const ok = rs.filter(r => r.status === 'success').length
    const rate = rs.length ? ok / rs.length : 1
    const avg = rs.length ? rs.reduce((a, r) => a + (r.duration_ms || 0), 0) / rs.length : 0
    return { id: task.id, name: task.name, enabled: task.enabled,
      score: Math.round(rate * 100), success_rate: rate, avg_ms: Math.round(avg),
      runs: rs.length, last_status: task.last_status || '',
      last_error: rs.find(r => r.error)?.error || '',
      trend: rs.slice(0, 14).reverse().map(r => r.duration_ms || 0) }
  })
  const heatmap = []
  for (let day = 0; day < 7; day++) for (let hour = 0; hour < 24; hour++) {
    const count = mock.tasks.filter(t => t.enabled).reduce((acc, t) => {
      const base = new Date(); base.setDate(base.getDate() + day); base.setHours(hour, 0, 0, 0)
      return acc + expandRuns(t, base.getTime(), base.getTime() + H - 1, 20).length
    }, 0)
    if (count) heatmap.push({ day, hour, count })
  }
  const clusters = [
    { kind: 'timeout', label: $t('连接超时'), count: mock.runs.filter(r => r.error.includes('timeout')).length },
    { kind: 'partial', label: $t('部分目标失败'), count: mock.runs.filter(r => r.status === 'partial').length },
    { kind: 'approval', label: $t('等待审批'), count: mock.runs.filter(r => r.status === 'awaiting_approval').length },
  ].filter(c => c.count > 0)
  const score = tasks.length ? Math.round(tasks.reduce((a, t) => a + t.score, 0) / tasks.length) : 100
  return { score, tasks, heatmap, clusters }
}
