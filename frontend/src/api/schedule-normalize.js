// 自动化形状归一：动作 config / 任务 / 触发器 wire↔编辑器转换、草稿落形、
// 下次执行展开与摘要（由 schedule.js 拆出，schedule.js 转出口保持 API 不变）。
import { clone, numOf, secOf, secToMs, OVERLAP_OF, normalizeMissed, normalizeConcurrency,
  normalizeRunStatus, emptySpec, emptyStep } from './schedule-core.js'
import { parseCron, nextCronRuns, fmtTimeSec } from './schedule-cron.js'
import { normalizeEdges, validateDagIr, stripAuthorizationFields } from './schedule-dag.js'
import { t as $t } from '../locales/index.js'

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

