// 自动化大模块 API：桌面走后端 schedule_* 命令，浏览器预览用同字段
// 模拟数据（可增删改/执行/审批/回滚，标注模拟，方便看 UI 与动画）。
// 数据契约（S01/S02/S03/S12）：
// - Schedule 本体与 spec.schedule 的时间字段一律 Unix 秒（wire 与草稿同口径），
//   0 表示未设置，绝不发 null；UI 显示时 secToMs() 后再格式化，
//   输入框 getTime()/1000。历史/日历/版本接口后端已返回毫秒，不要再乘。
// - missed ∈ skip/run_once/run_all；concurrency（任务防重入）∈
//   skip_if_running/queue/allow_parallel，与 policies.concurrency
//   （目标并发数字）是两个概念，不要混写。
// - 编辑器内部形状与 wire 形状的差异只在 normalizeSchedule（fromWire）
//   与 toWireSchedule 两处转换：维护窗口 object↔array、任务变量
//   array↔object（保留 {value,secret}）、动作 config 字段别名/类型。
// - Tauri 命令参数名：Rust snake_case 参数在 JS 侧传 camelCase
//   （taskId/runId/jsonText），统一经 scheduleArgs 构造，勿手写键名。
import { inTauriEnv, invoke } from './invoke.js'
import { t as $t } from '../locales/index.js'

export const scheduleMock = !inTauriEnv()
const clone = (v) => JSON.parse(JSON.stringify(v ?? null))
export const tsOf = (v) => (v == null || v === '' ? null
  : typeof v === 'number' ? v : (Date.parse(v) || null))
/** 毫秒 -> Unix 秒（输入框 getTime() 入草稿/wire 用） */
export const msToSec = (ms) => (ms == null || ms === '' || Number.isNaN(Number(ms))
  ? 0 : Math.floor(Number(ms) / 1000))
/** Unix 秒 -> 毫秒（UI 显示用）；0/空返回 null */
export const secToMs = (sec) => (sec == null || sec === '' || !Number(sec)
  ? null : Number(sec) * 1000)
/** 任意时间值归一为 Unix 秒整数：秒原样、毫秒（>1e11）除 1000、
 *  ISO 字符串解析、null/空/非法 -> 0（wire 时间字段非 null） */
export function secOf(v) {
  if (v == null || v === '') return 0
  const n = typeof v === 'number' ? v : (Date.parse(v) || 0)
  if (!Number.isFinite(n) || n <= 0) return 0
  return Math.floor(Math.abs(n) > 1e11 ? n / 1000 : n)
}
export const MISSED_POLICIES = ['skip', 'run_once', 'run_all']
export const CONCURRENCY_POLICIES = ['skip_if_running', 'queue', 'allow_parallel']
const MISSED_ALIAS = { latest: 'run_once', once: 'run_once', all: 'run_all' }
export const normalizeMissed = (v) =>
  (MISSED_POLICIES.includes(v) ? v : (MISSED_ALIAS[v] || 'run_once'))
const OVERLAP_OF = { skip_if_running: 'skip', queue: 'queue', allow_parallel: 'parallel' }
const CONCURRENCY_OF = { skip: 'skip_if_running', queue: 'queue',
  parallel: 'allow_parallel', allow_parallel: 'allow_parallel',
  skip_if_running: 'skip_if_running' }
export const normalizeConcurrency = (v, overlap) =>
  (CONCURRENCY_POLICIES.includes(v) ? v : (CONCURRENCY_OF[overlap] || 'skip_if_running'))
/** 运行状态归一：后端 TaskStatus 用 completed，旧 mock/历史用 success */
export const normalizeRunStatus = (v) => (v === 'success' ? 'completed' : (v || ''))
const numOf = (v, d = 0) => {
  const n = Number(v)
  return v === '' || v == null || Number.isNaN(n) ? d : n
}

// ---------- spec 归一化（编辑器/模拟/导入共用，保证字段齐全） ----------
export function emptySpec() {
  return {
    group: '', important: false, targets: [], steps: [], triggers: [],
    schedule: { cron: '0 3 * * *', run_at: 0, jitter_sec: 0, weekdays: [],
      active_from: 0, active_to: 0, quiet_exempt: false, timezone: '' },
    policies: { overlap: 'skip', miss: 'run_once', concurrency: 4, lock_key: '',
      rate_qps: 0, batch_size: 0, quota_daily: 0,
      maintenance: { enabled: false, from: '02:00', to: '04:00', extra: [] },
      notify: { on_success: false, on_failure: true, consecutive: 1,
        channels: ['feed'], webhook_url: '',
        email: { host: '', to: '', port: 25, from: '' },
        system: { enabled: false, title_template: '', body_template: '',
          only_failure: true, sound: false, target: 'run' } } },
    variables: [], dependencies: [], danger_level: 'normal',
  }
}
export function emptyStep(action = 'local_command') {
  // timeout_secs 0 在后端会被 clamp 成 1 秒（S12），默认明确给 600；
  // 用户填 0 时 toWire 同样落 600，语义为「用默认」而非 1 秒/不限。
  return { id: 's' + Math.random().toString(36).slice(2, 9), name: '',
    action, config: {}, condition: 'success', parallel_group: '',
    timeout_secs: 600, retry_count: 0, extract: { var: '', path: '' }, rollback: '' }
}

// DAG IR 与预授权剥除纯函数在 schedule-dag.js，此处转出口
import { normalizeEdges, validateDagIr, stripAuthorizationFields }
  from './schedule-dag.js'
export { EDGE_CONDITIONS, normalizeEdgeCondition, normalizeEdges,
  validateDagIr, dagScheduleStep, validateScheduleDag,
  AUTHORIZATION_KEYS, stripAuthorizationFields, isExternalDraft,
  confirmExternalDraft } from './schedule-dag.js'

// ----- 动作 config：编辑器形状 <-> 后端执行器读取的字段（S12）-----
// 后端字段以 schedule_exec.rs / schedule_url.rs / schedule.rs 实际读取为准。
const linesToObject = (text, sep) => {
  const out = {}
  for (const line of String(text || '').split('\n')) {
    const i = line.indexOf(sep)
    if (i <= 0) continue
    out[line.slice(0, i).trim()] = line.slice(i + 1).trim()
  }
  return out
}
const objectToLines = (obj, sep) => (obj && typeof obj === 'object' && !Array.isArray(obj)
  ? Object.entries(obj).map(([k, v]) => `${k}${sep}${v ?? ''}`).join('\n') : '')
const csvToArray = (v) => (Array.isArray(v) ? v
  : String(v || '').split(/[,，]/).map(s => s.trim()).filter(Boolean))
const NUMERIC_CFG_KEYS = new Set(['keep', 'max_rows', 'batch_size', 'limit',
  'keep_days', 'max_delete', 'threshold_percent', 'max_bytes', 'max_items',
  'min_age_days', 'port', 'warn_days', 'threshold_bytes', 'expect_status',
  'max_redirects', 'timeout_secs', 'count', 'concurrency', 'max_times'])
const rename = (cfg, from, to) => {
  if (cfg[from] !== undefined && cfg[to] === undefined) cfg[to] = cfg[from]
  delete cfg[from]
}
/** wire config -> 编辑器 config（别名归一、object 展开为可编辑文本） */
export function configFromWire(action, rawCfg = {}) {
  const cfg = clone(rawCfg) || {}
  if (cfg.cwd !== undefined) rename(cfg, 'cwd', 'workdir')
  if (cfg.env && typeof cfg.env === 'object') cfg.env = objectToLines(cfg.env, '=')
  switch (action) {
    case 'backup_db':
      rename(cfg, 'dest', 'dir'); rename(cfg, 'database', 'schema')
      if (Array.isArray(cfg.tables)) cfg.tables = cfg.tables.join(',')
      break
    case 'sync':
      if (Array.isArray(cfg.items)) cfg.items = JSON.stringify(cfg.items, null, 2)
      break
    case 'cleanup_data':
      rename(cfg, 'condition', 'where'); rename(cfg, 'batch', 'batch_size'); break
    case 'slow_query': rename(cfg, 'top', 'limit'); delete cfg.threshold_ms; break
    case 'compress': case 'decompress': rename(cfg, 'source', 'path'); break
    case 'cleanup_files': delete cfg.max_size_mb; break
    case 'disk_analysis': rename(cfg, 'threshold', 'threshold_percent'); break
    case 'disk_cleanup_safe': delete cfg.safe_only; delete cfg.feed_result; break
    case 'health': {
      const th = cfg.thresholds || {}
      if (th.cpu !== undefined) cfg.threshold_cpu = th.cpu
      if (th.memory !== undefined) cfg.threshold_memory = th.memory
      if (th.disk !== undefined) cfg.threshold_disk = th.disk
      delete cfg.thresholds; delete cfg.timeout_ms; break }
    case 'cert_check': rename(cfg, 'domain', 'host'); break
    case 'redis_bigkeys':
      if (cfg.threshold_bytes !== undefined && cfg.threshold_kb === undefined)
        cfg.threshold_kb = Math.round(cfg.threshold_bytes / 1024)
      delete cfg.threshold_bytes; delete cfg.top; break
    case 'port_probe':
      if (cfg.timeout_ms !== undefined && cfg.timeout_secs === undefined)
        cfg.timeout_secs = Math.max(1, Math.ceil(numOf(cfg.timeout_ms) / 1000))
      delete cfg.timeout_ms; break
    case 'url':
      if (cfg.headers && typeof cfg.headers === 'object')
        cfg.headers = objectToLines(cfg.headers, ': ')
      if (cfg.query && typeof cfg.query === 'object')
        cfg.query = Object.entries(cfg.query)
          .map(([k, v]) => `${k}=${encodeURIComponent(v ?? '')}`).join('&')
      rename(cfg, 'expect_text', 'contains'); delete cfg.auth; break
    case 'dns':
      rename(cfg, 'domain', 'host'); rename(cfg, 'record', 'record_type')
      rename(cfg, 'type', 'record_type'); rename(cfg, 'expect', 'expect_contains'); break
    case 'notify': case 'remind':
      rename(cfg, 'body', 'text')
      if (Array.isArray(cfg.channels)) cfg.channels = cfg.channels.join(',')
      if (cfg.email && typeof cfg.email === 'object') {
        cfg.email_to = cfg.email.to || ''; cfg.email_host = cfg.email.host || ''
      } else if (typeof cfg.email === 'string') cfg.email_to = cfg.email
      break
    case 'loop':
      rename(cfg, 'step', 'inner')
      if (Array.isArray(cfg.items)) cfg.items = JSON.stringify(cfg.items)
      if (cfg.inner && typeof cfg.inner === 'object') {
        const innerCfg = cfg.inner.config || {}
        if (Object.keys(innerCfg).every(k => k === 'command')) {
          cfg.inner_action = cfg.inner.action || ''
          cfg.inner_command = innerCfg.command || ''
          delete cfg.inner
        }
      }
      break
    case 'subtask':
      if (cfg.variables && typeof cfg.variables === 'object')
        cfg.params = objectToLines(cfg.variables, '=')
      delete cfg.variables; break
    case 'js_script': case 'python':
      rename(cfg, 'body', 'code'); rename(cfg, 'interpreter', 'python_path'); break
    default: break
  }
  return cfg
}
/** 编辑器 config -> wire config（后端执行器实际读取的字段名与类型） */
export function configToWire(action, rawCfg = {}) {
  const cfg = clone(rawCfg) || {}
  rename(cfg, 'workdir', 'cwd')
  if (typeof cfg.env === 'string') {
    cfg.env = linesToObject(cfg.env, '=')
    if (!Object.keys(cfg.env).length) delete cfg.env
  }
  switch (action) {
    case 'sql': delete cfg.database; delete cfg.transaction; delete cfg.max_rows; break
    case 'backup_db':
      rename(cfg, 'dest', 'dir'); rename(cfg, 'database', 'schema')
      cfg.tables = csvToArray(cfg.tables)
      delete cfg.mode; delete cfg.compress; break
    case 'sync':
      if (typeof cfg.items === 'string') {
        const text = cfg.items.trim()
        if (!text) delete cfg.items
        else {
          let parsed
          try { parsed = JSON.parse(text) } catch {
            throw new Error($t('数据同步 items 须为 JSON 数组（每项含 id/category/table/description/sql）'))
          }
          if (!Array.isArray(parsed))
            throw new Error($t('数据同步 items 须为 JSON 数组（每项含 id/category/table/description/sql）'))
          cfg.items = parsed
        }
      }
      break
    case 'cleanup_data':
      rename(cfg, 'condition', 'where'); rename(cfg, 'batch', 'batch_size'); break
    case 'slow_query': rename(cfg, 'top', 'limit'); delete cfg.threshold_ms; break
    case 'transfer': delete cfg.resume; break
    case 'compress': case 'decompress': rename(cfg, 'source', 'path'); break
    case 'cleanup_files': delete cfg.max_size_mb; break
    case 'disk_analysis': rename(cfg, 'threshold', 'threshold_percent'); break
    case 'disk_cleanup_safe': delete cfg.safe_only; delete cfg.feed_result; break
    case 'health': {
      const th = {}
      if (numOf(cfg.threshold_cpu) > 0) th.cpu = numOf(cfg.threshold_cpu)
      if (numOf(cfg.threshold_memory) > 0) th.memory = numOf(cfg.threshold_memory)
      if (numOf(cfg.threshold_disk) > 0) th.disk = numOf(cfg.threshold_disk)
      if (Object.keys(th).length) cfg.thresholds = th
      delete cfg.threshold_cpu; delete cfg.threshold_memory
      delete cfg.threshold_disk; delete cfg.timeout_ms; break }
    case 'restart_service': delete cfg.via; break
    case 'cert_check': rename(cfg, 'domain', 'host'); break
    case 'patrol': delete cfg.scope; break
    case 'redis_bigkeys':
      if (cfg.threshold_kb !== undefined && cfg.threshold_bytes === undefined)
        cfg.threshold_bytes = Math.round(numOf(cfg.threshold_kb) * 1024)
      delete cfg.threshold_kb; delete cfg.top; break
    case 'port_probe':
      if (cfg.timeout_ms !== undefined && cfg.timeout_secs === undefined)
        cfg.timeout_secs = Math.max(1, Math.ceil(numOf(cfg.timeout_ms) / 1000))
      delete cfg.timeout_ms; break
    case 'url':
      if (typeof cfg.headers === 'string') {
        cfg.headers = linesToObject(cfg.headers, ':')
        if (!Object.keys(cfg.headers).length) delete cfg.headers
      }
      if (typeof cfg.query === 'string') {
        const q = cfg.query.trim()
        if (!q) delete cfg.query
        else if (q.startsWith('{')) {
          try { cfg.query = JSON.parse(q) } catch {
            throw new Error($t('URL Query 参数须为 a=1&b=2 或 JSON 对象'))
          }
        } else cfg.query = Object.fromEntries(new URLSearchParams(q))
      }
      rename(cfg, 'expect_text', 'contains'); delete cfg.auth; break
    case 'dns':
      rename(cfg, 'domain', 'host'); rename(cfg, 'record', 'record_type')
      rename(cfg, 'type', 'record_type'); rename(cfg, 'expect', 'expect_contains'); break
    case 'notify': case 'remind': {
      rename(cfg, 'body', 'text')
      if (cfg.channels !== undefined) cfg.channels = csvToArray(cfg.channels)
      const email = (cfg.email && typeof cfg.email === 'object') ? cfg.email : {}
      if (cfg.email_to !== undefined) email.to = cfg.email_to
      if (cfg.email_host !== undefined) email.host = cfg.email_host
      if (typeof cfg.email === 'string' && !email.to) email.to = cfg.email
      if (Object.keys(email).length) cfg.email = email; else delete cfg.email
      delete cfg.email_to; delete cfg.email_host; break }
    case 'report': delete cfg.kind; break
    case 'approval': delete cfg.on_timeout; delete cfg.timeout_hours; break
    case 'condition': delete cfg.then_steps; delete cfg.else_steps; break
    case 'loop': {
      if (typeof cfg.items === 'string') {
        const text = cfg.items.trim()
        if (!text) delete cfg.items
        else if (text.startsWith('[')) {
          try { cfg.items = JSON.parse(text) } catch {
            throw new Error($t('循环 items 须为 JSON 数组，或留空改用次数'))
          }
        }
        // 非 JSON 的旧「列表变量名」原样保留，后端会按 count 处理并在
        // 运行记录如实呈现，不在此静默丢弃用户填写内容。
      }
      if (cfg.inner_action) {
        cfg.inner = { action: cfg.inner_action,
          config: cfg.inner_command ? { command: cfg.inner_command } : {} }
      }
      delete cfg.inner_action; delete cfg.inner_command
      delete cfg.concurrency; delete cfg.max_times; break }
    case 'subtask':
      if (typeof cfg.params === 'string') {
        cfg.variables = linesToObject(cfg.params, '=')
        if (!Object.keys(cfg.variables).length) delete cfg.variables
      }
      delete cfg.params; break
    case 'js_script': case 'python':
      rename(cfg, 'code', 'body'); rename(cfg, 'interpreter', 'python_path'); break
    case 'terminal_script': delete cfg.prompt; break
    default: break
  }
  // 表单 num 输入是字符串，后端 as_u64 不认字符串：已知数值键统一转数字；
  // timeout_secs=0 删除，让后端用其默认值（url 30s / port_probe 5s），
  // 不被 clamp 成 1 秒。
  for (const k of Object.keys(cfg)) {
    if (NUMERIC_CFG_KEYS.has(k) && cfg[k] !== '' && cfg[k] != null)
      cfg[k] = numOf(cfg[k])
  }
  if (cfg.timeout_secs === 0) delete cfg.timeout_secs
  return cfg
}

const variablesToEditor = (v) => {
  if (Array.isArray(v)) return v.map(x => (x && typeof x === 'object'
    ? { key: x.key || '', value: x.value ?? '', secret: !!x.secret }
    : { key: '', value: x ?? '', secret: false }))
  if (v && typeof v === 'object') return Object.entries(v).map(([key, val]) =>
    (val && typeof val === 'object' && ('value' in val || 'secret' in val)
      ? { key, value: val.value ?? '', secret: !!val.secret }
      : { key, value: val ?? '', secret: false }))
  return []
}
const maintenanceToEditor = (m) => {
  const base = emptySpec().policies.maintenance
  if (Array.isArray(m)) {
    if (!m.length) return { ...base }
    const [first, ...extra] = m
    return { enabled: true, from: first?.from || base.from,
      to: first?.to || base.to, extra }
  }
  if (m && typeof m === 'object')
    return { ...base, ...m, extra: Array.isArray(m.extra) ? m.extra : [] }
  return { ...base }
}
const emailToEditor = (email) => {
  const base = emptySpec().policies.notify.email
  if (typeof email === 'string') return { ...base, to: email }
  if (email && typeof email === 'object') return { ...base, ...email }
  return { ...base }
}

/** wire/旧形状 -> 编辑器草稿形状。旧 remind/script 等非 pipeline payload
 *  原样保留（只附加编辑器需要的 spec 占位），toWire 时剥离占位、
 *  不删除旧 payload 内容。 */
export function normalizeSchedule(raw = {}) {
  const s = clone(raw) || {}
  const rawPayload = (s.payload && typeof s.payload === 'object') ? s.payload : {}
  const isPipeline = !rawPayload.action || rawPayload.action === 'pipeline'
  const specIn = isPipeline && rawPayload.spec && typeof rawPayload.spec === 'object'
    ? rawPayload.spec : {}
  const spec = { ...emptySpec(), ...specIn }
  spec.schedule = { ...emptySpec().schedule, ...(specIn.schedule || {}) }
  if (!specIn.schedule?.cron && s.cron_expr) spec.schedule.cron = s.cron_expr
  spec.schedule.run_at = secOf(specIn.schedule?.run_at ?? s.run_at)
  spec.schedule.active_from = secOf(spec.schedule.active_from)
  spec.schedule.active_to = secOf(spec.schedule.active_to)
  spec.schedule.jitter_sec = numOf(spec.schedule.jitter_sec)
  spec.schedule.weekdays = Array.isArray(spec.schedule.weekdays)
    ? spec.schedule.weekdays.map(v => numOf(v)) : []
  spec.policies = { ...emptySpec().policies, ...(specIn.policies || {}) }
  spec.policies.maintenance = maintenanceToEditor(specIn.policies?.maintenance)
  spec.policies.notify = { ...emptySpec().policies.notify,
    ...(specIn.policies?.notify || {}) }
  spec.policies.notify.email = emailToEditor(specIn.policies?.notify?.email)
  spec.policies.notify.channels = Array.isArray(spec.policies.notify.channels)
    ? spec.policies.notify.channels : ['feed']
  spec.policies.notify.system = { ...emptySpec().policies.notify.system,
    ...(specIn.policies?.notify?.system || {}) }
  // 开关与渠道双向对齐：system.enabled 以 channels 含 system 为准回填
  if (specIn.policies?.notify?.system?.enabled === undefined)
    spec.policies.notify.system.enabled =
      spec.policies.notify.channels.includes('system')
  spec.policies.concurrency = numOf(spec.policies.concurrency, 4) || 4
  const missed = normalizeMissed(s.missed ?? specIn.policies?.miss)
  const concurrency = normalizeConcurrency(s.concurrency, specIn.policies?.overlap)
  spec.policies.miss = missed
  spec.policies.overlap = OVERLAP_OF[concurrency]
  spec.targets = (Array.isArray(spec.targets) ? spec.targets : [])
    .map(tg => ({ ...tg, port: numOf(tg?.port) }))
  spec.steps = (Array.isArray(spec.steps) ? spec.steps : []).map(st => {
    const step = {
      ...emptyStep(st.action), ...st,
      config: configFromWire(st.action, st.config || {}),
      timeout_secs: numOf(st.timeout_secs) > 0 ? numOf(st.timeout_secs) : 600,
      retry_count: numOf(st.retry_count),
      extract: { var: '', path: '', ...(st.extract || {}) },
    }
    // R01 节点字段：approval 屏障、节点实际目标、汇合策略只在
    // 原始节点带了时保留归一，不给存量线性步骤无谓加字段。
    if (st.approval !== undefined) step.approval = !!st.approval
    if (st.target_asset_id !== undefined)
      step.target_asset_id = String(st.target_asset_id || '')
    if (st.target_type !== undefined) step.target_type = String(st.target_type || '')
    if (st.target_label !== undefined) step.target_label = String(st.target_label || '')
    const join = st.join_policy || st.join
    if (join !== undefined) { step.join_policy = join; delete step.join }
    return step
  })
  spec.triggers = (Array.isArray(spec.triggers) ? spec.triggers : [])
    .map(triggerFromWire)
  spec.variables = variablesToEditor(specIn.variables)
  spec.dependencies = Array.isArray(spec.dependencies) ? spec.dependencies : []
  // R01 DAG IR：edges 存在即 DAG 模式，原样归一保留（id/条件规范化）；
  // 无 edges 的存量线性任务不补字段，避免无谓改变其执行语义。
  if (Array.isArray(specIn.edges)) spec.edges = normalizeEdges(specIn.edges)
  else delete spec.edges
  return {
    id: s.id || '', name: s.name || '', kind: s.kind || 'cron',
    interval_minutes: numOf(s.interval_minutes, 60) || 60,
    hour: numOf(s.hour, 3), minute: numOf(s.minute), weekday: numOf(s.weekday, 1),
    tz_offset_minutes: s.tz_offset_minutes ?? -new Date().getTimezoneOffset(),
    tz_name: s.tz_name || spec.schedule.timezone || '',
    missed, concurrency,
    notify_on_failure: s.notify_on_failure ?? spec.policies.notify.on_failure ?? true,
    enabled: s.enabled !== false,
    anchor_at: secOf(s.anchor_at), last_run_at: secOf(s.last_run_at),
    next_run_at: secOf(s.next_run_at),
    timeout_secs: numOf(s.timeout_secs),
    failure_policy: s.failure_policy || '',
    cron_expr: s.cron_expr || spec.schedule.cron || '',
    run_at: spec.schedule.run_at,
    last_status: normalizeRunStatus(s.last_status),
    payload: isPipeline
      ? { ...rawPayload, action: 'pipeline', spec }
      : { ...rawPayload, spec },
  }
}
/** 编辑器草稿 -> Rust Schedule wire DTO（唯一出口，upsert/dry-run 共用） */
export function toWireSchedule(raw = {}) {
  const s = normalizeSchedule(raw)
  const isPipeline = s.payload.action === 'pipeline'
  let payload
  if (isPipeline) {
    const spec = clone(s.payload.spec)
    spec.schedule.run_at = secOf(spec.schedule.run_at)
    spec.schedule.active_from = secOf(spec.schedule.active_from)
    spec.schedule.active_to = secOf(spec.schedule.active_to)
    spec.policies.miss = s.missed
    spec.policies.overlap = OVERLAP_OF[s.concurrency]
    const maint = spec.policies.maintenance || {}
    spec.policies.maintenance = maint.enabled
      ? [{ from: maint.from || '02:00', to: maint.to || '04:00' },
        ...(Array.isArray(maint.extra) ? maint.extra : [])]
      : []
    spec.variables = Object.fromEntries((spec.variables || [])
      .filter(v => v && String(v.key || '').trim())
      .map(v => [String(v.key).trim(),
        { value: v.value ?? '', secret: !!v.secret }]))
    spec.triggers = (spec.triggers || [])
      .map(tr => triggerToWire(tr, spec.targets))
    spec.steps = (spec.steps || []).map(st => ({
      ...st,
      config: configToWire(st.action, st.config || {}),
      timeout_secs: numOf(st.timeout_secs) > 0 ? numOf(st.timeout_secs) : 600,
      retry_count: numOf(st.retry_count),
    }))
    if (Array.isArray(spec.edges)) spec.edges = normalizeEdges(spec.edges)
    payload = { ...s.payload, action: 'pipeline', spec }
    // R02：未确认的外部草稿落库前递归剥除全部授权字段（含 spec/
    // payload 顶层与嵌套 loop/rollback/subtask），标记保留到用户
    // 在编辑器确认启用（confirmExternalDraft）为止。
    if (spec.external_draft === true) stripAuthorizationFields(payload)
    // R01 保存前校验：启用中或外部草稿的 DAG 必须校验通过才落库；
    // 停用存量任务允许先停用再修，不被校验挡住停用操作。
    if (Array.isArray(spec.edges) && (s.enabled || spec.external_draft === true)) {
      const v = validateDagIr(spec.steps, spec.edges)
      if (!v.ok) throw new Error(v.errors.join('；'))
    }
  } else {
    // 旧 payload：剥离编辑器占位 spec，其余字段原样发回，不静默删除。
    payload = { ...s.payload }
    delete payload.spec
  }
  return {
    id: s.id, name: s.name, kind: s.kind,
    interval_minutes: numOf(s.interval_minutes, 60) || 60,
    hour: numOf(s.hour), minute: numOf(s.minute), weekday: numOf(s.weekday),
    tz_offset_minutes: numOf(s.tz_offset_minutes,
      -new Date().getTimezoneOffset()),
    missed: s.missed, concurrency: s.concurrency,
    notify_on_failure: !!s.notify_on_failure, enabled: !!s.enabled,
    payload,
    anchor_at: secOf(s.anchor_at), last_run_at: secOf(s.last_run_at),
    next_run_at: secOf(s.next_run_at),
    tz_name: s.tz_name || '', timeout_secs: numOf(s.timeout_secs),
    failure_policy: s.failure_policy || '',
    cron_expr: s.kind === 'cron'
      ? (s.payload.spec?.schedule?.cron || s.cron_expr || '')
      : (s.cron_expr || ''),
    run_at: secOf(s.payload.spec?.schedule?.run_at ?? s.run_at),
    last_status: s.last_status || '',
  }
}
// ----- 触发器形状收口（阶段 0 告警字段对齐，以后端为准）-----
// 后端 canonical：type=conn（非 connection）、metric=memory（非 mem）、
// duration_secs（非 duration_sec）、conn 配置 on/asset_id、
// heartbeat interval_sec、file size_threshold_bytes。
// normalize 把存量旧形状迁到 canonical 编辑器形状，toWire 只发
// 后端形状，保存校验不再因字段不一致被拒/永不触发。
export function triggerFromWire(raw = {}) {
  const cfg = { ...(raw.config || {}) }
  let type = raw.type || 'time'
  if (type === 'connection') type = 'conn'
  if (cfg.metric === 'mem') cfg.metric = 'memory'
  if (cfg.duration_sec !== undefined && cfg.duration_secs === undefined)
    cfg.duration_secs = cfg.duration_sec
  delete cfg.duration_sec
  if (type === 'conn' && cfg.event !== undefined && cfg.on === undefined)
    cfg.on = cfg.event
  if (type === 'conn') delete cfg.event
  if (type === 'heartbeat') {
    if (cfg.interval_min !== undefined && cfg.interval_sec === undefined)
      cfg.interval_sec = numOf(cfg.interval_min) * 60
    delete cfg.interval_min; delete cfg.grace_min
  }
  if (type === 'file') {
    if (cfg.threshold_mb !== undefined && cfg.size_threshold_bytes === undefined)
      cfg.size_threshold_bytes = Math.round(numOf(cfg.threshold_mb) * 1024 * 1024)
    delete cfg.threshold_mb
  }
  for (const k of ['threshold', 'duration_secs', 'threshold_ms',
    'debounce_sec', 'interval_sec', 'size_threshold_bytes'])
    if (cfg[k] !== undefined && cfg[k] !== '') cfg[k] = numOf(cfg[k])
  return { type, config: cfg }
}
export function triggerToWire(raw = {}, targets = []) {
  const tr = triggerFromWire(raw)
  const cfg = { ...tr.config }
  if (tr.type === 'conn' && !cfg.asset_id) {
    const hit = (targets || []).find(t => t?.asset_id)
    if (hit) cfg.asset_id = String(hit.asset_id)
  }
  return { type: tr.type, config: cfg }
}

/** 外部/AI/DAG 草稿 -> 编辑器任务形状。支持三种入参：
 *  1. 完整任务 {name, payload:{spec}}；2. spec 骨架 {name, targets, steps, triggers}；
 *  3. AI/DAG 草稿 {name, schedule/cron, nodes, edges, target_asset_id}。
 *  结果恒停用未授权（enabled=false、递归剥全部授权字段、打
 *  external_draft 标记待用户审查确认），id 清空为新任务。
 *  DAG 校验不通过（环/悬空边/不可表达的边条件）直接抛错拒绝保存。 */
export function draftToSchedule(draft = {}) {
  // R02：先对整份外部草稿递归剥授权（顶层/spec/嵌套 loop/
  // rollback/subtask 参数），转换后再剥一次防字段改名带回。
  const d = stripAuthorizationFields(clone(draft) || {})
  let task
  if (Array.isArray(d.nodes)) {
    // R01：节点/边原样进入持久化 DAG IR，不再压成线性 condition。
    const edges = normalizeEdges(Array.isArray(d.edges) ? d.edges : [])
    const draftAsset = d.target_asset_id || d.targetAssetId || ''
    const usedIds = new Set(d.nodes.map(n => String(n?.id || '')).filter(Boolean))
    const steps = d.nodes.map((n, i) => {
      let id = String(n.id || '')
      if (!id) {
        id = `s${i + 1}`
        let k = 2
        while (usedIds.has(id)) id = `s${i + 1}-${k++}`
        usedIds.add(id)
      }
      const ownAsset = n.target_asset_id || n.targetAssetId
        || n.target?.asset_id || ''
      const assetId = ownAsset || draftAsset
      const config = { ...(n.config || {}) }
      // 编排器子任务节点把 subtask_id 放在节点上，执行器读 config.task_id
      if (n.action === 'subtask' && n.subtask_id && !config.task_id)
        config.task_id = n.subtask_id
      const incoming = edges.filter(e => e.to === id)
        .map(e => e.condition)
      const uniqCond = [...new Set(incoming)]
      return {
        ...emptyStep(n.action || 'patrol'),
        id, name: n.name || '',
        action: n.action || 'patrol',
        config,
        // condition 仅展示兼容：单入边取其谓词，多入边以 edges+join 为准
        condition: uniqCond.length === 1 ? uniqCond[0]
          : (n.condition || 'always'),
        parallel_group: n.parallel_group || '',
        // rollback 可为节点 id 或内嵌步骤对象（对象内授权已递归剥除）
        rollback: (typeof n.rollback === 'string' || (n.rollback && typeof n.rollback === 'object'))
          ? n.rollback : '',
        approval: !!n.approval,
        join_policy: n.join_policy || n.join || 'all',
        // 节点实际目标各自保留，不压成首个资产/默认类型
        target_asset_id: assetId ? String(assetId) : '',
        target_type: n.target_type || n.target?.type
          || (!ownAsset && draftAsset ? (d.target_type || '') : ''),
        target_label: n.target_label || n.target?.label
          || (!ownAsset && draftAsset ? (d.target_label || '') : ''),
        timeout_secs: numOf(n.timeout_secs) > 0 ? numOf(n.timeout_secs) : 600,
        retry_count: numOf(n.retry_count),
      }
    })
    const v = validateDagIr(steps, edges)
    if (!v.ok) throw new Error(v.errors.join('；'))
    // spec.targets 是全部节点目标的并集（列表/编辑器展示与无目标
    // 节点的回退），执行时每节点优先用自己的 target_asset_id。
    const targets = []
    const seenTarget = new Set()
    for (const st of steps) {
      if (!st.target_asset_id || seenTarget.has(st.target_asset_id)) continue
      seenTarget.add(st.target_asset_id)
      targets.push({ type: st.target_type || 'db',
        asset_id: st.target_asset_id, label: st.target_label || '',
        host: '', port: 0, container: '' })
    }
    if (!targets.length && Array.isArray(d.targets)) targets.push(...d.targets)
    const cron = d.cron || (typeof d.schedule === 'string'
      && parseCron(d.schedule) ? d.schedule : '')
    const baseSpec = (d.spec && typeof d.spec === 'object') ? d.spec : {}
    task = { name: d.name || '', kind: d.kind || 'cron', enabled: false,
      payload: { action: 'pipeline', spec: {
        ...emptySpec(), ...baseSpec, targets, steps, edges,
        triggers: Array.isArray(d.triggers) ? d.triggers
          : (Array.isArray(baseSpec.triggers) ? baseSpec.triggers : []),
        schedule: { ...emptySpec().schedule, ...(baseSpec.schedule || {}),
          ...(cron ? { cron } : {}) },
      } } }
  } else if (d.payload?.spec) {
    task = d
  } else {
    task = { name: d.name || '', kind: d.kind || 'cron', enabled: false,
      payload: { action: 'pipeline', spec: {
        ...emptySpec(),
        targets: d.targets || [], steps: d.steps || [],
        ...(Array.isArray(d.edges) ? { edges: normalizeEdges(d.edges) } : {}),
        triggers: d.triggers || [],
        schedule: { ...emptySpec().schedule, ...(d.schedule || {}) },
      } } }
  }
  const s = normalizeSchedule(task)
  s.id = ''
  s.enabled = false
  // R02 权威入口：标记外部草稿并再次递归剥除。执行器见到标记会
  // 在运行时再剥一次（防绕过前端直接落库的隐藏预授权）；用户在
  // 编辑器审查确认启用时才清除标记（confirmExternalDraft）。
  stripAuthorizationFields(s.payload)
  s.payload.spec.external_draft = true
  if (Array.isArray(s.payload.spec.edges)) {
    const v = validateDagIr(s.payload.spec.steps, s.payload.spec.edges)
    if (!v.ok) throw new Error(v.errors.join('；'))
  }
  if (!s.payload.spec.steps.length) s.payload.spec.steps = [emptyStep()]
  if (!s.payload.spec.targets.length)
    s.payload.spec.targets = [{ type: 'local', asset_id: '',
      label: $t('本机'), host: '', port: 0, container: '' }]
  return s
}

export function newSchedule(partial = {}) {
  const s = normalizeSchedule(partial)
  if (!s.payload.spec.steps.length) s.payload.spec.steps = [emptyStep()]
  if (!s.payload.spec.targets.length)
    s.payload.spec.targets = [{ type: 'local', asset_id: '', label: $t('本机'), host: '', port: 0, container: '' }]
  return s
}

// ---------- cron 解析与下次执行（5 段 / 6 段含秒，与 Rust parse_cron 同口径） ----------
const MONTH_NAMES = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN',
  'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC']
const DOW_NAMES = ['SUN', 'MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT']
const CRON_ALIASES = { '@yearly': '0 0 1 1 *', '@annually': '0 0 1 1 *',
  '@monthly': '0 0 1 * *', '@weekly': '0 0 * * 0', '@daily': '0 0 * * *',
  '@midnight': '0 0 * * *', '@hourly': '0 * * * *', '@minutely': '* * * * *' }
function cronValue(tok, names, base) {
  const up = String(tok).toUpperCase()
  const i = names.indexOf(up)
  if (i >= 0) return base + i
  if (!/^\d+$/.test(tok)) return null
  return Number(tok)
}
function parseField(field, min, max, names = [], base = min) {
  const parts = String(field).split(',')
  if (parts.length > 64) return null
  const out = new Set()
  for (const part of parts) {
    if (!part) return null
    const seg = part.split('/')
    if (seg.length > 2) return null
    const [range, stepRaw] = seg
    let step = 1
    if (stepRaw !== undefined) {
      if (!/^\d+$/.test(stepRaw)) return null
      step = Number(stepRaw)
      // */0 非法；步长设上限防极端值（循环本身按值域有界）
      if (step < 1 || step > 100000) return null
    }
    let lo, hi
    if (range === '*' || range === '?') { lo = min; hi = max } else {
      const bounds = range.split('-')
      if (bounds.length > 2 || bounds.some(b => b === '')) return null
      lo = cronValue(bounds[0], names, base)
      if (lo === null) return null
      if (bounds.length === 2) {
        hi = cronValue(bounds[1], names, base)
        if (hi === null) return null
      } else hi = stepRaw !== undefined ? max : lo // 2/5 = 2..max 每 5
    }
    if (lo < min || hi > max || lo > hi) return null
    for (let v = lo; v <= hi; v += step) out.add(v)
  }
  return out.size ? out : null
}
export function parseCron(expr) {
  const raw = String(expr || '').trim()
  if (!raw || raw.length > 512) return null
  const f = (CRON_ALIASES[raw.toLowerCase()] || raw).split(/\s+/).filter(Boolean)
  if (f.length !== 5 && f.length !== 6) return null
  const hasSec = f.length === 6
  const [sec, min, hour, dom, mon, dow] = hasSec ? f : ['0', ...f]
  const sets = {
    sec: parseField(sec, 0, 59), min: parseField(min, 0, 59),
    hour: parseField(hour, 0, 23), dom: parseField(dom, 1, 31),
    mon: parseField(mon, 1, 12, MONTH_NAMES, 1),
    dow: parseField(dow, 0, 7, DOW_NAMES, 0),
    domAny: dom === '*' || dom === '?', dowAny: dow === '*' || dow === '?', hasSec,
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
/** expr 下 n 次执行时刻（毫秒数组，UI 预览用）；非法表达式返回 [] */
export function nextCronRuns(expr, n = 5, fromMs = Date.now()) {
  const c = parseCron(expr)
  if (!c) return []
  const want = Math.min(100, Math.max(0, Math.floor(n) || 0))
  const out = []
  const d = new Date(fromMs)
  d.setMilliseconds(0)
  if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
  else { d.setSeconds(0); d.setMinutes(d.getMinutes() + 1) }
  const limit = fromMs + 5 * 366 * 86400000
  let guard = 0
  while (out.length < want && d.getTime() < limit && guard++ < 600000) {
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
/** 任意 kind 的下一次执行（模拟与日历展开用）；入参任务时间字段为秒，
 *  返回毫秒（与日历接口 at 同口径）；无下次返回 null */
export function computeNext(task, fromMs = Date.now()) {
  const s = normalizeSchedule(task)
  if (!s.enabled) return null
  const spec = s.payload.spec
  if (s.kind === 'once') {
    const at = secToMs(spec.schedule.run_at || s.anchor_at)
    return at && at > fromMs ? at : null
  }
  if (s.kind === 'cron') return nextCronRuns(spec.schedule.cron, 1, fromMs)[0] ?? null
  if (s.kind === 'interval') {
    const step = Math.max(1, s.interval_minutes) * 60000
    const anchor = secToMs(s.anchor_at) || fromMs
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

// ---------- 格式化（fmtTime/fmtCountdown 入参毫秒：历史/日历/预览；
// 任务本体时间字段为秒，用 fmtTimeSec/fmtCountdownSec，勿混乘） ----------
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
export const fmtTimeSec = (sec) => fmtTime(secToMs(sec))
export const fmtCountdownSec = (sec, now = Date.now()) =>
  fmtCountdown(secToMs(sec), now)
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
    case 'once': return $t('一次性 {0}',
      [fmtTimeSec(s.payload.spec.schedule.run_at || s.anchor_at)])
    case 'interval': return s.interval_minutes >= 60 && s.interval_minutes % 60 === 0
      ? $t('每 {0} 小时', [s.interval_minutes / 60]) : $t('每 {0} 分钟', [s.interval_minutes])
    case 'daily': return $t('每天 {0}', [`${p(s.hour)}:${p(s.minute)}`])
    case 'weekly': return `${$t(WEEK[s.weekday] || '周一')} ${p(s.hour)}:${p(s.minute)}`
    default: return s.kind
  }
}

// ---------- 命令封装（桌面真命令 / 浏览器模拟） ----------
// Tauri 参数名契约（S03）：Rust 命令参数为 snake_case，Tauri 默认要求
// JS 侧传 camelCase（task_id->taskId、run_id->runId、json_text->jsonText），
// invoke.js 不做转换。所有参数统一经 scheduleArgs 构造并有契约测试锁定。
export const scheduleArgs = {
  list: () => ({}),
  upsert: (schedule) => ({ schedule: toWireSchedule(schedule) }),
  delete: (id) => ({ id }),
  runNow: (id) => ({ id }),
  dryRun: (schedule) => ({ schedule: toWireSchedule(schedule) }),
  // 全历史：后端 task_id 为 String，空字符串代表全部（不能传 null）
  runs: (taskId, limit = 50) => ({ taskId: taskId || '', limit }),
  // 日历范围与后端 at 均为毫秒，不要换算成秒
  calendar: (from, to) => ({ from, to }),
  nextRuns: (expr, n = 5) => ({ expr, n }),
  templates: () => ({}),
  templateSave: (taskId, name) => ({ taskId, name }),
  export: (ids) => ({ ids }),
  import: (jsonText) => ({ jsonText }),
  versions: (id) => ({ id }),
  rollback: (id, version) => ({ id, version }),
  trashList: () => ({}),
  trashRestore: (id) => ({ id }),
  approve: (runId, approved) => ({ runId, approved }),
  health: () => ({}),
  replay: (runId) => ({ runId }),
  retryFailed: (runId) => ({ runId }),
  globalVarsGet: () => ({}),
  globalVarsSet: (variables) => ({ variables }),
}
async function call(cmd, args, mockFn) {
  if (inTauriEnv()) return invoke(cmd, args)
  await new Promise(r => setTimeout(r, 120))
  return mockFn()
}
/** 历史记录状态归一（S20）：后端 completed 与旧 success 统一为 completed；
 *  started_at/finished_at 后端已是毫秒，不再乘 1000；未结束的 0 -> null */
export function normalizeRun(run = {}) {
  return { ...run,
    status: normalizeRunStatus(run.status),
    finished_at: run.finished_at || null,
    duration_ms: run.finished_at ? (run.duration_ms ?? null) : null,
    steps: (run.steps || []).map(st => ({ ...st,
      status: normalizeRunStatus(st.status) })),
  }
}
/** 立即执行/重试/回放的 toast 文案（S20）：区分入队与真执行完成，
 *  后端 schedule_run_now 返回 TaskRecord，status 多为 queued/running */
export function runNowToast(run, name) {
  switch (normalizeRunStatus(run?.status)) {
    case 'queued': return $t('「{0}」已入队，等待执行', [name])
    case 'running': return $t('「{0}」已开始执行', [name])
    case 'awaiting_approval': case 'paused':
      return $t('「{0}」等待审批', [name])
    case 'completed': return $t('「{0}」已执行完成', [name])
    case 'partial': return $t('「{0}」部分目标失败', [name])
    case 'failed': return $t('「{0}」执行失败', [name])
    case 'cancelled': return $t('「{0}」已取消，未执行', [name])
    case 'unknown': return $t('「{0}」结果未知，请核对历史', [name])
    default: return $t('「{0}」已提交执行', [name])
  }
}
export const scheduleList = () =>
  call('schedule_list', scheduleArgs.list(), () => mockList())
export const scheduleUpsert = (schedule) =>
  call('schedule_upsert', scheduleArgs.upsert(schedule), () => mockUpsert(schedule))
export const scheduleDelete = (id) =>
  call('schedule_delete', scheduleArgs.delete(id), () => mockDelete(id))
export const scheduleRunNow = (id) =>
  call('schedule_run_now', scheduleArgs.runNow(id), () => mockRunNow(id))
export const scheduleDryRun = (schedule) =>
  call('schedule_dry_run', scheduleArgs.dryRun(schedule), () => mockDryRun(schedule))
export const scheduleRuns = async (taskId, limit = 50) =>
  (await call('schedule_runs', scheduleArgs.runs(taskId, limit),
    () => mockRuns(taskId, limit)) || []).map(normalizeRun)
export const scheduleCalendar = (from, to) =>
  call('schedule_calendar', scheduleArgs.calendar(from, to),
    () => mockCalendar(from, to))
export const scheduleNextRuns = (expr, n = 5) =>
  call('schedule_next_runs', scheduleArgs.nextRuns(expr, n),
    () => nextCronRuns(expr, n))
export const scheduleTemplates = () =>
  call('schedule_templates', scheduleArgs.templates(), () => clone(mock.templates))
export const scheduleTemplateSave = (taskId, name) =>
  call('schedule_template_save', scheduleArgs.templateSave(taskId, name),
    () => mockTemplateSave(taskId, name))
export const scheduleExport = (ids) =>
  call('schedule_export', scheduleArgs.export(ids), () => mockExport(ids))
export const scheduleImport = (jsonText) =>
  call('schedule_import', scheduleArgs.import(jsonText),
    () => mockImport(jsonText))
export const scheduleVersions = (id) =>
  call('schedule_versions', scheduleArgs.versions(id),
    () => clone(mock.versions[id] || []))
export const scheduleRollback = (id, version) =>
  call('schedule_rollback', scheduleArgs.rollback(id, version),
    () => mockRollback(id, version))
export const scheduleTrashList = async () => {
  const rows = await call('schedule_trash_list', scheduleArgs.trashList(),
    () => clone(mock.trash)) || []
  // 后端返回 [{deleted_at(毫秒), schedule}]，统一摊平为任务对象
  return rows.map(r => (r && r.schedule
    ? { ...r.schedule, deleted_at: r.deleted_at } : r))
}
export const scheduleTrashRestore = (id) =>
  call('schedule_trash_restore', scheduleArgs.trashRestore(id),
    () => mockTrashRestore(id))
export const scheduleApprove = (runId, approved) =>
  call('schedule_approve', scheduleArgs.approve(runId, approved),
    () => mockApprove(runId, approved))
export const scheduleHealth = () =>
  call('schedule_health', scheduleArgs.health(), () => mockHealth())
export const scheduleReplay = (runId) =>
  call('schedule_replay', scheduleArgs.replay(runId), () => mockReplay(runId))
// 只重试失败目标（后端按运行记录裁剪步骤/目标；识别不了报错不整跑）
export const scheduleRetryFailed = (runId) =>
  call('schedule_retry_failed', scheduleArgs.retryFailed(runId),
    () => mockRetryFailed(runId))
export const scheduleGlobalVarsGet = () =>
  call('schedule_global_vars_get', scheduleArgs.globalVarsGet(),
    () => clone(mock.globalVars))
export const scheduleGlobalVarsSet = (variables) =>
  call('schedule_global_vars_set', scheduleArgs.globalVarsSet(variables),
    () => { mock.globalVars = clone(variables); return clone(variables) })

// ---------- 浏览器模拟数据（同字段，功能可演示） ----------
const H = 3600000, D = 86400000
function seedTask(id, name, kind, group, steps, extra = {}, specExtra = {}) {
  const s = newSchedule({ id, name, kind, ...extra })
  s.payload.spec.group = group
  s.payload.spec.steps = steps.map(([action, stepName, config]) =>
    ({ ...emptyStep(action), name: stepName, config: config || {} }))
  Object.assign(s.payload.spec, specExtra)
  s.next_run_at = msToSec(computeNext(s))
  return s
}
function seedMock() {
  const now = Date.now()
  const nowSec = msToSec(now) // 任务本体时间字段为秒；历史记录为毫秒
  const tasks = [
    seedTask('mock-1', '订单库每日备份', 'daily', '数据库',
      [['backup_db', '备份订单库', { schema: 'orders', keep: 7 }],
       ['notify', '推送结果', { title: '备份完成', text: '订单库备份完成', level: 'info' }]],
      { hour: 3, minute: 0, last_run_at: nowSec - 5 * 3600, last_status: 'failed' },
      { important: true, targets: [{ type: 'db', asset_id: '', label: '订单库 MySQL', host: '127.0.0.1', port: 3306, container: '' }] }),
    seedTask('mock-2', '接口探活', 'interval', '网络',
      [['url', '探活健康接口', { method: 'GET', url: 'https://example.com/health', expect_status: 200 }]],
      { interval_minutes: 5, anchor_at: nowSec - 180, last_run_at: nowSec - 120, last_status: 'completed' },
      { targets: [{ type: 'url', asset_id: '', label: 'example.com', host: 'example.com', port: 443, container: '' }] }),
    seedTask('mock-3', '每晚清理日志', 'cron', '运维',
      [['cleanup_files', '清理 30 天前日志', { path: '/var/log/app', keep_days: 30, max_delete: 500 }]],
      { last_run_at: nowSec - 9 * 3600, last_status: 'failed' },
      { schedule: { ...emptySpec().schedule, cron: '30 23 * * *' },
        targets: [{ type: 'ssh', asset_id: '', label: '生产服务器', host: '192.168.1.10', port: 22, container: '' }] }),
    seedTask('mock-4', '每周磁盘分析', 'weekly', '运维',
      [['disk_analysis', '扫描根目录', { path: '/', threshold_percent: 85 }]],
      { weekday: 1, hour: 9, minute: 0, last_run_at: nowSec - 3 * 86400, last_status: 'completed' }),
    seedTask('mock-5', '证书到期周检', 'weekly', '网络',
      [['cert_check', '检查网关证书', { host: 'example.com', warn_days: 21 }]],
      { weekday: 5, hour: 10, minute: 0, last_run_at: nowSec - 2 * 86400, last_status: 'completed' }),
    seedTask('mock-6', 'Redis 大 key 日检', 'daily', '数据库',
      [['redis_bigkeys', '扫描大 key', { threshold_kb: 1024, top: 50 }]],
      { hour: 4, minute: 30, last_run_at: nowSec - 4 * 3600, last_status: 'partial' },
      { targets: [{ type: 'redis', asset_id: '', label: '缓存 Redis', host: '127.0.0.1', port: 6379, container: '' }] }),
    seedTask('mock-7', '巡检日报', 'daily', '运维',
      [['patrol', '一键巡检', {}], ['report', '生成日报', { title: '巡检日报' }]],
      { hour: 8, minute: 30, last_run_at: nowSec - 26 * 3600, last_status: 'completed', enabled: false }),
    seedTask('mock-8', '凌晨发布检查', 'once', '运维',
      [['approval', '等待人工确认', { message: '确认发布窗口已开启' }],
       ['ssh_command', '执行发布检查', { command: 'systemctl is-active app' }]],
      { last_status: 'awaiting_approval' },
      { schedule: { ...emptySpec().schedule, run_at: nowSec + 2 * 86400 }, danger_level: 'high' }),
  ]
  tasks[7].next_run_at = nowSec + 2 * 86400
  const runs = []
  let rid = 0
  for (const task of tasks) {
    const n = task.id === 'mock-2' ? 24 : 12
    for (let i = 0; i < n; i++) {
      const started = now - (i + 1) * (task.id === 'mock-2' ? 5 * 60000 : 7 * H) - (i * 137 % 50) * 60000
      // mock-1 最近一次必失败：首页备份失败卡按它拉运行记录出四按钮
      const failed = (task.id === 'mock-1' && i === 0)
        || (i * 7 + task.id.charCodeAt(5)) % 6 === 0
      const diskFull = task.id === 'mock-1' && i === 0
      const failErr = diskFull ? $t('磁盘空间不足') : 'connect timeout after 10s'
      const dur = 800 + ((i * 1237 + task.id.charCodeAt(5) * 311) % 9000)
      runs.push({
        id: `run-${++rid}`, task_id: task.id, task_name: task.name,
        trigger: i % 5 === 4 ? 'manual' : 'schedule',
        status: failed ? 'failed' : (i % 9 === 8 ? 'partial' : 'completed'),
        started_at: started, finished_at: started + dur, duration_ms: dur,
        summary: failed ? (diskFull ? $t('模拟：磁盘空间不足')
          : $t('模拟：目标连接超时')) : $t('模拟：执行完成'),
        error: failed ? failErr : '',
        steps: task.payload.spec.steps.map(st => ({
          id: st.id, name: st.name || st.action, action: st.action,
          status: failed ? 'failed' : 'completed', duration_ms: Math.round(dur / 2),
          target_label: task.payload.spec.targets[0]?.label || '',
          output: failed ? '' : $t('模拟输出：ok'), error: failed ? failErr : '',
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
    tpl('tpl-backup', '每日备份数据库', '每天 03:00 备份并保留 7 份', 'daily', 'backup_db', { keep: 7 }, { hour: 3 }),
    tpl('tpl-disk', '每周磁盘分析', '每周一 09:00 扫描磁盘占用', 'weekly', 'disk_analysis', { path: '/', threshold_percent: 85 }, { weekday: 1, hour: 9 }),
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
    [['disk_analysis', '分析磁盘占用', { path: '/', threshold_percent: 85 }],
     ['disk_cleanup_safe', '安全磁盘清理',
       { preauthorized: false, max_bytes: 5368709120, max_items: 1000 }]],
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
    [['backup_db', '备份库', { keep: 7 }],
     ['local_command', '校验备份文件', { command: 'ls -lh ~/lmdesk-backups | tail -5' }],
     ['transfer', '上传备份', { direction: 'upload', local_path: '~/lmdesk-backups', remote_path: '/data/backup' }]],
    { hour: 3, minute: 30 })
  combo('tpl-disk-forecast', '磁盘预测清理', '预测写满前安全清理', 'daily',
    [['disk_analysis', '磁盘分析', { path: '/', threshold_percent: 85 }],
     ['disk_cleanup_safe', '安全清理', { preauthorized: false, max_bytes: 5368709120, max_items: 1000 }]],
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
      [['report', '生成周报', { title: '周报' }]], { weekday: 1, hour: 9 })],
    globalVars: [
      { key: 'backup_dir', value: '/data/backup', secret: false },
      { key: 'notify_token', value: '', secret: true },
    ],
    seq: 100,
  }
}
const mock = seedMock()
const mockList = () => clone(mock.tasks.map(t =>
  ({ ...t, next_run_at: t.enabled ? msToSec(computeNext(t)) : 0 })))
function mockUpsert(schedule) {
  // 浏览器模拟也走一遍 wire 往返，避免 mock 能存、桌面存不了（S01）
  const s = normalizeSchedule(toWireSchedule(schedule))
  if (!s.id) s.id = 'mock-' + (++mock.seq)
  s.next_run_at = s.enabled ? msToSec(computeNext(s)) : 0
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
    status: needsApproval ? 'awaiting_approval' : 'completed',
    started_at: now, finished_at: needsApproval ? null : now + 1200,
    duration_ms: needsApproval ? null : 1200,
    summary: needsApproval ? $t('模拟：等待审批') : $t('模拟：执行完成'), error: '',
    steps: task.payload.spec.steps.map(st => ({
      id: st.id, name: st.name || st.action, action: st.action,
      status: st.action === 'approval' ? 'awaiting_approval' : 'completed',
      duration_ms: 600, target_label: task.payload.spec.targets[0]?.label || '',
      output: $t('模拟输出：ok'), error: '',
    })),
  }
  mock.runs.unshift(run)
  task.last_run_at = msToSec(now)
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
  tasks: mock.tasks.filter(t => !ids?.length || ids.includes(t.id))
    .map(t => toWireSchedule(t)),
}, null, 2)
function mockImport(json) {
  const data = JSON.parse(json)
  const list = Array.isArray(data) ? data : (data.tasks || [])
  let imported = 0
  // 与后端 schedule_import 同口径：停用草稿、递归剥预授权（R02）
  for (const item of list) { mockUpsert(draftToSchedule(item)); imported++ }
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
  run.status = approved ? 'completed' : 'cancelled'
  run.finished_at = Date.now()
  run.duration_ms = run.finished_at - run.started_at
  run.summary = approved ? $t('模拟：审批通过并执行完成') : $t('模拟：审批已拒绝')
  for (const st of run.steps) if (st.status === 'awaiting_approval') st.status = approved ? 'completed' : 'cancelled'
  const task = mock.tasks.find(t => t.id === run.task_id)
  if (task) task.last_status = run.status
  return clone(run)
}
function mockRetryFailed(runId) {
  const run = mock.runs.find(r => r.id === runId)
  const task = run && mock.tasks.find(t => t.id === run.task_id)
  if (!run || !task) throw new Error($t('运行记录不存在'))
  const steps = run.run_detail?.steps || []
  const hasFailed = steps.some(st => (st.targets || [])
    .some(t => ['failed', 'timeout'].includes(t.status)))
  if (!hasFailed)
    throw new Error($t('这次运行没有可识别的失败目标，已拒绝整任务重跑'))
  return mockMakeRun(task, 'retry')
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
    const ok = rs.filter(r => r.status === 'completed').length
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
