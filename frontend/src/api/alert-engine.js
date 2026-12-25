// 统一告警引擎（场景链阶段 1）：监控页、AlertPanel、自动化指标触发器
// 共用一份阈值与评估。字段以后端为准：metric=cpu/memory/disk/port
// （非 mem/cpu_percent）、duration_secs/silence_secs、conn 触发器
// type=conn + on/asset_id。评估状态机与后端 lm-core AlertEngine
// 同口径：连续次数 + 持续时长同时满足才 firing、回滞带内不算恢复、
// 静默窗口过后才 reminder、恢复发 recovered。告警统一落告警中心
// （去重、静默、确认、恢复通知），喂首页 feed 与 feed 触发器。
import { t as $t } from '../locales/index.js'
import { reactive } from 'vue'
import { traceFromIncident, attachTraceToDraft, tracePromptSuffix }
  from './trace-chain.js'

export const ALERT_METRICS = ['cpu', 'memory', 'disk', 'port']
export const METRIC_LABEL = { cpu: 'CPU', memory: '内存', disk: '磁盘', port: '监听端口' }

const METRIC_ALIAS = {
  cpu_percent: 'cpu', cpu_usage: 'cpu', mem: 'memory',
  memory_percent: 'memory', mem_percent: 'memory',
  disk_percent: 'disk', disk_usage: 'disk', ports: 'port',
  listen_port: 'port', listening: 'port',
}
export const canonicalMetric = (m) => {
  const k = String(m || '').toLowerCase()
  return METRIC_ALIAS[k] || (ALERT_METRICS.includes(k) ? k : k)
}

const num = (v, d) => (v == null || v === '' || Number.isNaN(Number(v)) ? d : Number(v))

/** 任意来源规则 -> canonical。来源：AlertPanel 旧形状
 *  {target_id,metric:cpu_percent,recovery_threshold}、AutomationCenter
 *  {metric,threshold,duration_secs,silence_secs}、自动化触发器 config
 *  {metric,threshold,hysteresis,op,duration_secs}、后端 AlertRule。 */
export function normalizeAlertRule(rule = {}) {
  const threshold = num(rule.threshold, 90)
  // recovery_threshold（绝对恢复线）-> hysteresis 回滞带
  const hysteresis = rule.hysteresis != null ? num(rule.hysteresis, 0)
    : rule.recovery_threshold != null
      ? Math.max(0, threshold - num(rule.recovery_threshold, threshold))
      : 5
  const opRaw = String(rule.op || 'ge').toLowerCase()
  const op = { '>': 'gt', '>=': 'ge', '<': 'lt', '<=': 'le' }[opRaw] || opRaw
  return {
    id: String(rule.id || 'manual-eval'),
    name: String(rule.name || ''),
    asset_id: String(rule.asset_id ?? rule.assetId ?? rule.target_id ?? '*'),
    metric: canonicalMetric(rule.metric || 'cpu'),
    op: ['gt', 'ge', 'lt', 'le'].includes(op) ? op : 'ge',
    threshold,
    hysteresis: Math.abs(hysteresis),
    consecutive: Math.max(1, Math.floor(num(rule.consecutive, 1)) || 1),
    duration_secs: Math.max(0, num(rule.duration_secs ?? rule.duration_sec, 0)),
    silence_secs: Math.max(0, num(rule.silence_secs ?? rule.silence_sec, 0)),
    enabled: rule.enabled !== false,
    ...(rule.linked_schedule_id
      ? { linked_schedule_id: String(rule.linked_schedule_id) } : {}),
  }
}

/** 自动化指标触发器 config -> 告警规则（同一份阈值语义）。
 *  触发器只盯本机（后端 trigger_tick 采本机），asset_id='local'。 */
export function ruleFromTriggerConfig(cfg = {}, id = 'trigger') {
  return normalizeAlertRule({ ...cfg, id, asset_id: cfg.asset_id || 'local' })
}
/** 告警规则 -> 自动化指标触发器 config（canonical 字段）。 */
export function triggerConfigFromRule(rule = {}) {
  const r = normalizeAlertRule(rule)
  return { metric: r.metric, op: r.op === 'gt' ? '>' : r.op === 'lt' ? '<' : r.op,
    threshold: r.threshold, hysteresis: r.hysteresis,
    duration_secs: r.duration_secs }
}

const OPS = {
  gt: (v, t) => v > t, ge: (v, t) => v >= t,
  lt: (v, t) => v < t, le: (v, t) => v <= t,
}
function recovered(op, value, threshold, hysteresis) {
  return (op === 'gt' || op === 'ge')
    ? value <= threshold - hysteresis
    : value >= threshold + hysteresis
}

/** 纯状态机：与 lm-core AlertEngine::ingest 逐条对齐。
 *  ingest(rule, sample{asset_id,metric,value,at(秒)}) -> event|null，
 *  event.kind: firing/reminder/recovered。 */
export function createAlertEngine() {
  const states = new Map()
  const keyOf = (ruleId, assetId, metric) => `${ruleId}${assetId}${metric}`
  function ingest(rawRule, sample) {
    const rule = normalizeAlertRule(rawRule)
    if (!rule.enabled) return null
    const assetId = String(sample?.asset_id ?? sample?.assetId ?? '')
    const metric = canonicalMetric(sample?.metric || rule.metric)
    if (rule.asset_id !== '*' && rule.asset_id !== assetId) return null
    if (rule.metric !== metric) return null
    const value = Number(sample?.value)
    const at = Number(sample?.at)
    if (!Number.isFinite(value) || !Number.isFinite(at)) return null
    const key = keyOf(rule.id, assetId, metric)
    let st = states.get(key)
    if (!st) {
      st = { breach_count: 0, breach_since: 0, firing: false,
        last_notified_at: 0, last_value: null }
      states.set(key, st)
    }
    st.last_value = value
    const mk = (kind) => ({ kind, rule_id: rule.id, rule_name: rule.name,
      asset_id: assetId, metric, value, threshold: rule.threshold, at,
      breach_count: st.breach_count,
      breach_secs: Math.max(0, at - st.breach_since) })
    if (st.firing) {
      if (recovered(rule.op, value, rule.threshold, rule.hysteresis)) {
        const ev = mk('recovered')
        st.firing = false; st.breach_count = 0; st.breach_since = 0
        return ev
      }
      if (rule.silence_secs > 0 && at - st.last_notified_at >= rule.silence_secs) {
        st.last_notified_at = at
        return mk('reminder')
      }
      return null
    }
    if (!OPS[rule.op](value, rule.threshold)) {
      st.breach_count = 0; st.breach_since = 0
      return null
    }
    if (st.breach_count === 0) st.breach_since = at
    st.breach_count += 1
    const breachSecs = Math.max(0, at - st.breach_since)
    if (st.breach_count >= rule.consecutive
        && (rule.duration_secs <= 0 || breachSecs >= rule.duration_secs)) {
      st.firing = true; st.last_notified_at = at
      return mk('firing')
    }
    return null
  }
  return {
    ingest,
    ingestMany(rules, samples) {
      const out = []
      for (const s of samples || [])
        for (const r of rules || []) {
          const ev = ingest(r, s)
          if (ev) out.push(ev)
        }
      return out
    },
    isFiring: (ruleId, assetId, metric) =>
      !!states.get(keyOf(ruleId, String(assetId), canonicalMetric(metric)))?.firing,
    reset: () => states.clear(),
  }
}

/** 一批样本对一条规则的离线评估（AutomationCenter/AlertPanel 手动评估
 *  与常驻引擎同一状态机，不再各算各的）。samples: [{value, at(秒)}]。 */
export function evaluateRuleSamples(rule, samples = []) {
  const canonical = normalizeAlertRule(rule)
  const engine = createAlertEngine()
  const sorted = [...samples].filter(s => s && s.at != null)
    .sort((a, b) => a.at - b.at)
  const events = [], evidence = []
  let state = 'ok', firedAt = null, recoveredAt = null, since = null
  for (const s of sorted) {
    const ev = engine.ingest(canonical, {
      asset_id: s.asset_id ?? s.assetId ?? canonical.asset_id,
      metric: s.metric || canonical.metric, value: s.value, at: s.at })
    if (ev) {
      events.push(ev)
      if (ev.kind === 'firing') { state = 'firing'; firedAt = ev.at }
      if (ev.kind === 'recovered') { state = 'recovered'; recoveredAt = ev.at }
    }
    const over = OPS[canonical.op](Number(s.value), canonical.threshold)
    if (over && since == null) since = s.at
    if (!over) since = null
    evidence.push({ at: s.at, value: s.value, over,
      state: engine.isFiring(canonical.id,
        s.asset_id ?? s.assetId ?? canonical.asset_id, canonical.metric)
        ? 'firing' : state === 'recovered' && !over ? 'recovered' : 'ok' })
  }
  const lastAt = sorted.length ? sorted[sorted.length - 1].at : null
  const silenced = state === 'firing' && canonical.silence_secs > 0
    && rule.acknowledged === true && firedAt != null && lastAt != null
    && lastAt - firedAt < canonical.silence_secs
  return { state, since, firedAt, recoveredAt, silenced,
    shouldNotify: state === 'firing' && !silenced, evidence, events,
    rule: canonical }
}

// ---------- 监控采样 -> 指标样本 ----------
/** monitor-store 快照 -> canonical 指标样本（cpu/memory/disk/port）。
 *  asset_id 用监控源 id（local / ssh:<id> / docker:<id>），与规则
 *  asset_id 及下一步跳转的源映射一致。disk 取最满挂载点并带 mount；
 *  port 为监听端口数（无端口数据不编造样本）。 */
export function samplesFromSnapshot(source, sample, atSec = Math.floor(Date.now() / 1000)) {
  if (!source || !sample) return []
  const asset_id = source.id
  const out = []
  const push = (metric, value, extra = {}) => {
    if (value != null && Number.isFinite(Number(value)))
      out.push({ asset_id, metric, value: Number(value), at: atSec, ...extra })
  }
  push('cpu', sample.cpu?.usage)
  push('memory', sample.mem?.usage)
  const disks = (sample.disks || []).filter(d => d.usage != null)
  if (disks.length) {
    const worst = disks.reduce((a, b) => (b.usage > a.usage ? b : a))
    push('disk', worst.usage, { mount: worst.mount || '' })
  }
  if (sample.measured?.ports !== false && Array.isArray(sample.ports))
    push('port', sample.ports.filter(p => p.state === 'LISTEN').length)
  return out
}

/** 采样里最值得看的进程（CPU/内存告警高亮 pid 用）。 */
export function topProcess(sample, metric) {
  const list = sample?.processes || []
  if (!list.length) return null
  const score = metric === 'memory'
    ? (p) => p.memPct || p.memBytes || 0
    : (p) => p.cpu || 0
  return [...list].sort((a, b) => score(b) - score(a))[0] || null
}

// ---------- 告警中心（去重/静默/确认/恢复，持久化） ----------
const CENTER_KEY = 'lmdesk-alert-center-v1'
const RULES_KEY = 'lmdesk-alert-rules-v1'
export const alertCenter = reactive({
  rules: [],        // canonical 规则（用户在 AlertPanel/自动化中心维护）
  incidents: [],    // {id, rule_id, asset_id, source_id, source_name,
                    //  metric, state:firing|acked|silenced|recovered,
                    //  value, threshold, count, first_at, last_at,
                    //  silenced_until, snapshot}
  events: [],       // 最近事件流水（firing/reminder/recovered）
  loaded: false,
})
const listeners = new Set()
export const onAlertEvent = (fn) => { listeners.add(fn); return () => listeners.delete(fn) }

const storage = () => {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}
function persist() {
  const s = storage(); if (!s) return
  try {
    s.setItem(RULES_KEY, JSON.stringify(alertCenter.rules))
    s.setItem(CENTER_KEY, JSON.stringify({
      incidents: alertCenter.incidents.slice(0, 100),
      events: alertCenter.events.slice(0, 100) }))
  } catch { /* 存储不可用时仅内存 */ }
}
export function loadAlertCenter() {
  if (alertCenter.loaded) return alertCenter
  alertCenter.loaded = true
  const s = storage(); if (!s) return alertCenter
  try {
    const rules = JSON.parse(s.getItem(RULES_KEY) || '[]')
    if (Array.isArray(rules)) alertCenter.rules = rules.map(normalizeAlertRule)
    const center = JSON.parse(s.getItem(CENTER_KEY) || '{}')
    if (Array.isArray(center.incidents)) alertCenter.incidents = center.incidents
    if (Array.isArray(center.events)) alertCenter.events = center.events
  } catch { /* 损坏则从空开始，不编造 */ }
  return alertCenter
}
/** 默认规则：无用户规则时监控也要真产生告警（本机+SSH 源通用，
 *  asset_id='*'）。阈值偏保守 + 持续时长防尖峰误报。 */
export const DEFAULT_ALERT_RULES = [
  { id: 'default-cpu', name: 'CPU 持续高位', asset_id: '*', metric: 'cpu',
    op: 'ge', threshold: 92, hysteresis: 7, consecutive: 1,
    duration_secs: 120, silence_secs: 1800, enabled: true },
  { id: 'default-memory', name: '内存持续高位', asset_id: '*', metric: 'memory',
    op: 'ge', threshold: 92, hysteresis: 5, consecutive: 1,
    duration_secs: 120, silence_secs: 1800, enabled: true },
  { id: 'default-disk', name: '磁盘将满', asset_id: '*', metric: 'disk',
    op: 'ge', threshold: 90, hysteresis: 3, consecutive: 1,
    duration_secs: 0, silence_secs: 3600, enabled: true },
]
export function effectiveAlertRules() {
  loadAlertCenter()
  const user = alertCenter.rules.filter(r => r.enabled)
  return user.length ? user : DEFAULT_ALERT_RULES.map(normalizeAlertRule)
}
export function saveAlertRules(rules) {
  loadAlertCenter()
  alertCenter.rules = (rules || []).map(normalizeAlertRule)
  persist()
  return alertCenter.rules
}

const incidentId = (ev) => `${ev.rule_id}|${ev.asset_id}|${ev.metric}`
/** 事件落告警中心：同 rule+asset+metric 去重合并（count++、更新值），
 *  静默期内 reminder 不再通知，recovered 关闭 incident 并发恢复通知。
 *  返回 {incident, notify} —— notify 决定是否弹通知/喂 feed 触发器。 */
export function recordAlertEvent(ev, context = {}) {
  loadAlertCenter()
  const id = incidentId(ev)
  let inc = alertCenter.incidents.find(i => i.id === id
    && i.state !== 'recovered')
  const nowSec = ev.at
  let notify = false
  if (ev.kind === 'recovered') {
    if (inc) {
      inc.state = 'recovered'; inc.recovered_at = nowSec
      inc.value = ev.value; inc.last_at = nowSec
      notify = true
    }
  } else {
    if (!inc) {
      inc = { id, rule_id: ev.rule_id, rule_name: ev.rule_name || '',
        asset_id: ev.asset_id, source_id: context.source_id || ev.asset_id,
        source_name: context.source_name || '', source_kind: context.source_kind || '',
        ssh_asset_id: context.ssh_asset_id || '',
        metric: ev.metric, state: 'firing', value: ev.value,
        threshold: ev.threshold, count: 0, first_at: nowSec,
        last_at: nowSec, silenced_until: 0, snapshot: context.snapshot || null }
      alertCenter.incidents.unshift(inc)
      notify = true
    } else {
      // 已有未恢复 incident：去重合并；静默/已确认期间不重复通知，
      // reminder 且过了静默才再通知
      const silenced = inc.state === 'silenced'
        && inc.silenced_until > nowSec
      if (ev.kind === 'reminder' && !silenced && inc.state !== 'acked')
        notify = true
      if (inc.state === 'silenced' && !silenced) inc.state = 'firing'
    }
    inc.count += 1
    inc.value = ev.value; inc.last_at = nowSec
    if (context.snapshot) inc.snapshot = context.snapshot
    if (context.source_name) inc.source_name = context.source_name
  }
  alertCenter.events.unshift({ ...ev, at_ms: nowSec * 1000 })
  alertCenter.events = alertCenter.events.slice(0, 100)
  alertCenter.incidents = alertCenter.incidents.slice(0, 100)
  persist()
  const out = { incident: inc || null, notify }
  for (const fn of listeners) { try { fn(ev, out) } catch { /* 监听方自理 */ } }
  return out
}
export function ackIncident(id) {
  const inc = alertCenter.incidents.find(i => i.id === id)
  if (inc && inc.state === 'firing') { inc.state = 'acked'; persist() }
  return inc || null
}
export function silenceIncident(id, secs = 3600, nowSec = Math.floor(Date.now() / 1000)) {
  const inc = alertCenter.incidents.find(i => i.id === id)
  if (inc && inc.state !== 'recovered') {
    inc.state = 'silenced'; inc.silenced_until = nowSec + secs; persist()
  }
  return inc || null
}
export const activeIncidents = () =>
  alertCenter.incidents.filter(i => i.state !== 'recovered')

// 常驻引擎单例：监控采样（面板/详情/常驻低频）统一喂这里
const residentEngine = createAlertEngine()
export function ingestMonitorSample(source, sample, atSec) {
  const samples = samplesFromSnapshot(source, sample, atSec)
  if (!samples.length) return []
  const rules = effectiveAlertRules()
  const top = topProcess(sample, 'cpu')
  const snapshot = {
    cpu: sample.cpu?.usage ?? null, memory: sample.mem?.usage ?? null,
    disk: samples.find(s => s.metric === 'disk')?.value ?? null,
    mount: samples.find(s => s.metric === 'disk')?.mount || '',
    load: sample.cpu?.load || [],
    top_process: top ? { pid: top.pid, name: top.name, cpu: top.cpu,
      mem_pct: top.memPct } : null,
    hostname: sample.source?.hostname || '',
  }
  const out = []
  for (const s of samples) {
    for (const rule of rules) {
      const ev = residentEngine.ingest(rule, s)
      if (!ev) continue
      const { incident, notify } = recordAlertEvent(ev, {
        source_id: source.id, source_name: source.name,
        source_kind: source.kind,
        ssh_asset_id: source.kind === 'ssh' ? String(source.asset?.id ?? '') : '',
        snapshot: { ...snapshot,
          top_process: topProcess(sample, ev.metric)
            ? { pid: topProcess(sample, ev.metric).pid,
                name: topProcess(sample, ev.metric).name,
                cpu: topProcess(sample, ev.metric).cpu,
                mem_pct: topProcess(sample, ev.metric).memPct }
            : snapshot.top_process },
      })
      out.push({ event: ev, incident, notify })
    }
  }
  return out
}
export const resetResidentEngine = () => residentEngine.reset()

// ---------- 告警下一步（意图构建） ----------
/** 排查命令（只预填不执行）：磁盘满 df+大目录、CPU top、
 *  内存进程排序、端口 ss。mount 经单引号转义防注入。 */
export function alertDiagnoseCommand(incident) {
  const mount = String(incident?.snapshot?.mount || '/')
    .replace(/'/g, `'\\''`)
  switch (incident?.metric) {
    case 'disk':
      return `df -h && du -xh --max-depth=1 '${mount}' 2>/dev/null | sort -rh | head -20`
    case 'cpu': return 'top -o %CPU'
    case 'memory': return 'ps aux --sort=-%mem | head -20'
    case 'port': return 'ss -tlnp'
    default: return 'uptime && df -h && free -h'
  }
}
const sourceOf = (incident) => ({
  module: 'alert', label: $t("告警：{0}", [incident?.rule_name || incident?.metric || '']),
  // 全链路可追溯：诊断/AI/草稿落点都能点回原始告警与连接
  trace: traceFromIncident(incident) })
/** 本机源跳本地终端、SSH 源跳对应连接；Docker 源无终端落点返回 null
 *  （按钮禁用并说明，不做假按钮）。localTerminalId 由调用方给内置 id。 */
export function alertTerminalIntent(incident, localTerminalId) {
  const kind = incident?.source_kind
    || (incident?.source_id === 'local' ? 'local'
      : String(incident?.source_id || '').startsWith('ssh:') ? 'ssh' : '')
  const assetId = kind === 'local' ? localTerminalId
    : kind === 'ssh'
      ? (incident.ssh_asset_id
        || String(incident.source_id).slice(4))
      : null
  if (!assetId) return null
  return { kind: 'open-terminal', mode: 'prefill', source: sourceOf(incident),
    target: { assetId },
    payload: { command: alertDiagnoseCommand(incident) } }
}
export function alertMonitorIntent(incident) {
  const pid = incident?.snapshot?.top_process?.pid
  return { kind: 'open-monitor', mode: 'execute', source: sourceOf(incident),
    target: { monitorSourceId: incident?.source_id || 'local',
      monitorTab: incident?.metric === 'disk' ? 'disk'
        : incident?.metric === 'port' ? 'ports' : 'processes' },
    payload: { highlight: pid != null ? String(pid) : '' } }
}
export function alertAutomationDraftIntent(incident) {
  const metric = incident?.metric || 'cpu'
  const rule = { metric, threshold: incident?.threshold ?? 90,
    hysteresis: 5, duration_secs: 120 }
  return { kind: 'open-automation-draft', mode: 'prefill',
    source: sourceOf(incident), target: {},
    payload: { draft: attachTraceToDraft({
      name: $t("{0} {1}巡检", [incident?.source_name || '本机', METRIC_LABEL[metric] || metric]),
      enabled: false, authorized: false,
      targets: [{ type: incident?.source_kind === 'ssh' ? 'ssh' : 'local',
        asset_id: incident?.ssh_asset_id || '', label: incident?.source_name || '本机',
        host: '', port: 0, container: '' }],
      steps: [{ id: 's1', name: '一键巡检', action: 'patrol', config: {},
        timeout_secs: 600, approval: false }],
      triggers: [{ type: 'metric', config: triggerConfigFromRule(rule) }],
    }, traceFromIncident(incident)) } }
}
export function alertAskAiIntent(incident) {
  const s = incident?.snapshot || {}
  const lines = [
    $t("帮我分析这条监控告警，并给出排查与处置建议（只建议，不直接执行）："),
    $t("来源：{0}{1}", [incident?.source_name || incident?.source_id || '本机', s.hostname ? `（${s.hostname}）` : '']),
    $t("指标：{0} 当前 {1}，阈值 {2}，已触发 {3} 次", [METRIC_LABEL[incident?.metric] || incident?.metric, incident?.value, incident?.threshold, incident?.count || 1]),
    $t("快照：CPU {0}%，内存 {1}%，磁盘 {2}%{3}，负载 {4}", [s.cpu ?? '—', s.memory ?? '—', s.disk ?? '—', s.mount ? `（${s.mount}）` : '', (s.load || []).join('/') || '—']),
  ]
  if (s.top_process)
    lines.push($t("最耗资源进程：{0}（PID {1}，CPU {2}%，内存 {3}%）", [s.top_process.name, s.top_process.pid, s.top_process.cpu, s.top_process.mem_pct]))
  return { kind: 'ask-ai', mode: 'prefill', source: sourceOf(incident),
    target: incident?.ssh_asset_id ? { assetId: incident.ssh_asset_id } : {},
    payload: { context: { asset_id: incident?.ssh_asset_id || '',
        asset_name: incident?.source_name || '',
        selection: { incident_id: incident?.id || '' },
        time_range: incident?.first_at ? { from_ms: incident.first_at * 1000,
          to_ms: (incident.last_at || incident.first_at) * 1000 } : null,
        evidence: [{ id: `incident-${incident?.id || 'unknown'}`, kind: 'host',
          title: $t('{0}告警', [METRIC_LABEL[incident?.metric] || incident?.metric || '']),
          detail: lines.slice(1).join('；').slice(0, 500),
          source_ref: incident?.source_id || '' }],
        consent: { scope: 'read_only' } },
      text: lines.join('\n')
        + tracePromptSuffix(traceFromIncident(incident)) } }
}
/** 告警 -> 首页 feed 卡（与后端 feed item 同形状，action 带意图）。 */
export function alertFeedItems(incidents = activeIncidents()) {
  return incidents.filter(i => i.state === 'firing' || i.state === 'acked')
    .map(i => ({
      id: `alert:${i.id}`, kind: 'alert',
      level: i.metric === 'disk' && i.value >= 95 ? 'critical' : 'warning',
      icon: 'mdi-bell-alert-outline',
      title: $t("{0} {1}告警：{2}%", [i.source_name || '本机', METRIC_LABEL[i.metric] || i.metric, Math.round(i.value)]),
      body: $t("{0}（阈值 {1}%，已触发 {2} 次）", [i.rule_name || '阈值告警', i.threshold, i.count]),
      evidence: i.snapshot?.top_process
        ? $t("最耗资源：{0}（PID {1}）", [i.snapshot.top_process.name, i.snapshot.top_process.pid]) : '',
      score: 90, created_at_ms: (i.last_at || 0) * 1000,
      asset_id: i.ssh_asset_id || '', asset_name: i.source_name || '',
      metric_label: METRIC_LABEL[i.metric] || i.metric,
      metric_value: `${Math.round(i.value)}%`, spark: [],
      action: { kind: 'monitor', target: i.source_id || 'local',
        tab: i.metric === 'disk' ? 'disk' : 'processes', label: '看监控' },
      incident: i,
    }))
}
