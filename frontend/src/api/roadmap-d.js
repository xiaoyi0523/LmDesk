// 路线图任务D 前端适配层：DIAG/ALERT/SPACE/CHECK/AI。
// Tauri 内走后端命令（roadmap_*，逻辑在 lm-monitor/lm-ai）；
// 浏览器预览走本文件等价纯逻辑兜底并由组件标注，不冒充真采集。
import { invoke, inTauriEnv } from './tauri.js'
import { confirmTerminalCommand } from '../components/safety/safety-runtime.js'
import { maskText } from '../components/safety/safety.js'
import { guardGet, guardSet } from './guard-state.js'

export const inTauri = () => inTauriEnv()

// ---------- 通用脱敏（与后端同口径） ----------
export const redactText = (text) => maskText(text)
  .replace(/\b\d{1,3}(\.\d{1,3}){3}\b/g, '*.*.*.*')

// ---------- DIAG ----------
export async function diagCollect(asset, section) {
  if (!inTauriEnv()) return null
  return invoke('roadmap_diag_collect', { asset, section })
}
export async function diagKill(asset, sessionId, mode, expectedUser, expectedHost) {
  if (!inTauriEnv()) throw new Error('浏览器预览不能终止真实会话')
  if (!(await confirmTerminalCommand(asset, `kill session ${sessionId} (${mode})`))) {
    throw new Error('已取消，未执行')
  }
  return invoke('roadmap_diag_kill', {
    asset, sessionId: String(sessionId), mode,
    expectedUser: expectedUser || null, expectedHost: expectedHost || null,
  })
}
/** 慢 SQL 排名（DIAG01）：sort=total_ms|avg_ms|exec_count|rows_examined */
export function rankSlow(rows, sort = 'total_ms', window = null, limit = 100) {
  let out = [...(rows || [])]
  if (window) out = out.filter((r) => r.last_seen_ms == null || (r.last_seen_ms >= window[0] && r.last_seen_ms <= window[1]))
  out.sort((a, b) => (Number(b[sort]) || 0) - (Number(a[sort]) || 0))
  return out.slice(0, Math.max(1, limit))
}
/** 统一时间轴对齐（DIAG03）：缺失桶全 null，前端画空白不插值 */
export function alignMetrics(points, fromMs, toMs, bucketMs) {
  if (bucketMs <= 0 || toMs < fromMs) return []
  const keys = ['qps', 'tps', 'cache_hit_percent', 'connections', 'host_cpu_percent', 'disk_latency_ms']
  const buckets = new Map()
  for (const p of points || []) {
    if (p.ts_ms < fromMs || p.ts_ms > toMs) continue
    const start = fromMs + Math.floor((p.ts_ms - fromMs) / bucketMs) * bucketMs
    if (!buckets.has(start)) buckets.set(start, [])
    buckets.get(start).push(p)
  }
  const out = []
  for (let t = fromMs; t <= toMs; t += bucketMs) {
    const pts = buckets.get(t) || []
    const row = { ts_ms: t }
    for (const k of keys) {
      const vals = pts.map((p) => p[k]).filter((v) => v != null)
      row[k] = vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : null
    }
    out.push(row)
  }
  return out
}
/** 健康报告（DIAG06）：未知项阻止「健康」结论 */
export function healthReport(findings) {
  if (!findings?.length) {
    return { score: null, grade: 'not_diagnosed', diagnosed: false, unknown_count: 0,
      score_basis: ['尚未运行诊断或无采集数据，不评分'], findings: [] }
  }
  const unknown = findings.filter((f) => f.status === 'unknown')
  let score = 100
  const basis = []
  for (const f of findings) {
    if (f.status === 'unknown') basis.push(`未知（不扣分、不可判健康）：${f.title}——${f.evidence}`)
    else if (f.deduction > 0) { score -= f.deduction; basis.push(`-${f.deduction}：${f.title}（${f.evidence}）`) }
  }
  score = Math.max(0, Math.min(100, score))
  const critical = findings.some((f) => f.status !== 'unknown' && f.severity === 'critical')
  const grade = critical || score < 60 ? 'critical'
    : unknown.length && score >= 90 ? 'unknown'
      : score >= 90 ? 'healthy' : 'attention'
  return { score, grade, diagnosed: true, unknown_count: unknown.length, score_basis: basis, findings }
}

// ---------- ALERT ----------
export async function alertEvaluate(rules, samples, observations) {
  if (inTauriEnv()) {
    return invoke('roadmap_alert_evaluate', { rules, samples, observations, mergeWindowMs: 300000 })
  }
  return { events: rules.flatMap((r) => evaluateRule(r, samples)), incidents: mergeIncidents(classifyObservations(observations)) }
}
/** 阈值状态机（ALERT01）：持续时长+恢复滞回，只报翻转 */
export function evaluateRule(rule, samples) {
  if (rule.enabled === false) return []
  const recovery = rule.recovery_threshold ?? rule.threshold
  const pts = (samples || []).filter((s) => s.target_id === rule.target_id && s.metric === rule.metric)
    .sort((a, b) => a.ts_ms - b.ts_ms)
  const events = []
  let firing = false, overSince = null, underSince = null
  for (const p of pts) {
    if (!firing) {
      if (p.value >= rule.threshold) {
        if (overSince == null) overSince = p.ts_ms
        if (p.ts_ms - overSince >= (rule.duration_secs || 0) * 1000) {
          firing = true; underSince = null
          events.push({ rule_id: rule.id, target_id: rule.target_id, kind: 'firing', ts_ms: p.ts_ms, value: p.value, message: `${rule.name} 持续超阈 ${p.value}` })
        }
      } else overSince = null
    } else if (p.value <= recovery) {
      if (underSince == null) underSince = p.ts_ms
      if (p.ts_ms - underSince >= (rule.recovery_duration_secs || 0) * 1000) {
        firing = false; overSince = null
        events.push({ rule_id: rule.id, target_id: rule.target_id, kind: 'recovered', ts_ms: p.ts_ms, value: p.value, message: `${rule.name} 已恢复 ${p.value}` })
      }
    } else underSince = null
  }
  return events
}
const DETECT_LABEL = {
  server_offline: '服务器离线', container_exited: '容器异常退出',
  container_restart_frequent: '容器频繁重启', database_unavailable: '数据库不可用',
  slow_query: '慢查询', backup_overdue: '备份逾期',
}
/** 故障分类（ALERT02）：采集失败/权限不足不冒充目标故障 */
export function classifyObservations(obs) {
  const out = []
  for (const o of obs || []) {
    if (o.status === 'ok') continue
    if (o.status === 'target_fault' && o.value != null && o.threshold != null && o.value < o.threshold) continue
    const label = DETECT_LABEL[o.kind] || o.kind
    const [severity, title] = o.status === 'target_fault'
      ? [['server_offline', 'database_unavailable', 'container_exited'].includes(o.kind) ? 'critical' : 'warn', `${o.target_name}：${label}`]
      : ['unknown', `${o.target_name}：${label} ${o.status === 'collect_failed' ? '采集失败' : '权限不足'}，无法判断`]
    out.push({
      id: `${o.target_id}-${o.kind}-${o.ts_ms}`, fingerprint: `${o.target_id}:${o.kind}:${o.status}`,
      target_id: o.target_id, title, severity, state: 'active',
      first_seen_ms: o.ts_ms, last_seen_ms: o.ts_ms, count: 1, detail: o.detail || '',
      silenced_until_ms: null, merged_ids: [], history: [`created@${o.ts_ms}`],
    })
  }
  return out
}
export function mergeIncidents(incidents, windowMs = 300000) {
  const byFp = new Map(); const order = []
  for (const inc of incidents || []) {
    const existing = byFp.get(inc.fingerprint)
    if (existing && inc.first_seen_ms - existing.last_seen_ms <= windowMs && existing.state !== 'resolved') {
      existing.count += inc.count
      existing.last_seen_ms = Math.max(existing.last_seen_ms, inc.last_seen_ms)
      existing.merged_ids.push(inc.id)
      existing.history.push(`merged:${inc.id}@${inc.first_seen_ms}`)
    } else { order.push(inc.fingerprint); byFp.set(inc.fingerprint, { ...inc }) }
  }
  return order.map((fp) => byFp.get(fp))
}
export async function alertPreview(channel, incident) {
  if (inTauriEnv()) return invoke('roadmap_alert_preview', { channel, incident })
  const title = redactText(incident.title)
  const body = redactText(`${incident.detail || ''}\n目标：${incident.target_id}\n级别：${incident.severity}\n次数：${incident.count}`)
  if (channel === 'feishu') return { msg_type: 'text', content: { text: `${title}\n${body}` } }
  if (channel === 'dingtalk') return { msgtype: 'markdown', markdown: { title, text: `### ${title}\n\n${body}` } }
  if (channel === 'wecom') return { msgtype: 'markdown', markdown: { content: `**${title}**\n${body}` } }
  if (channel === 'webhook') return { event: 'lmdesk.alert', title, body, severity: incident.severity, target_id: incident.target_id, count: incident.count }
  return { title, body }
}
/** 桌面通知（ALERT03 先行渠道）：Web Notification，拒绝时返回 false 由组件内提示 */
export async function desktopNotify(title, body) {
  if (typeof Notification === 'undefined') return false
  if (Notification.permission === 'default') await Notification.requestPermission()
  if (Notification.permission !== 'granted') return false
  new Notification(redactText(title), { body: redactText(body) })
  return true
}
/** 磁盘耗尽预测（ALERT04）：历史不足不输出确定预测 */
export function diskForecast(points, totalBytes) {
  const pts = [...(points || [])].sort((a, b) => a[0] - b[0])
  const span = pts.length > 1 ? pts[pts.length - 1][0] - pts[0][0] : 0
  if (pts.length < 4 || span < 3 * 86400000) {
    return { status: 'insufficient_history', eta_ms: null, growth_bytes_per_day: null, basis: `历史样本 ${pts.length} 个、跨度 ${(span / 86400000).toFixed(1)} 天，不足 4 个样本/3 天，不输出确定预测` }
  }
  const n = pts.length
  const xs = pts.map((p) => p[0] / 86400000); const ys = pts.map((p) => p[1])
  const mx = xs.reduce((a, b) => a + b, 0) / n; const my = ys.reduce((a, b) => a + b, 0) / n
  const denom = xs.reduce((a, x) => a + (x - mx) ** 2, 0)
  const slope = denom === 0 ? 0 : xs.reduce((a, x, i) => a + (x - mx) * (ys[i] - my), 0) / denom
  if (slope <= 0) return { status: 'stable', eta_ms: null, growth_bytes_per_day: slope, basis: '用量无增长趋势' }
  const last = pts[pts.length - 1]
  return {
    status: 'exhausting', eta_ms: last[0] + ((totalBytes - last[1]) / slope) * 86400000,
    growth_bytes_per_day: slope, basis: `${n} 个样本线性回归：增长 ${slope.toFixed(0)} 字节/天`,
  }
}
export function certLevel(daysLeft, warnDays = 30, criticalDays = 7) {
  if (daysLeft < 0) return 'expired'
  if (daysLeft <= criticalDays) return 'critical'
  if (daysLeft <= warnDays) return 'warn'
  return 'ok'
}

// ---------- SPACE ----------
export function emptySpaceStore() {
  return { schema_version: 1, projects: [], refs: [], relations: [], sessions: {}, favorites: [] }
}
export function validateSpaceStore(store) {
  if (!store || typeof store !== 'object') throw new Error('项目空间数据损坏')
  for (const k of ['projects', 'refs', 'relations', 'favorites']) {
    if (!Array.isArray(store[k])) throw new Error(`项目空间字段 ${k} 损坏`)
  }
  if (!store.sessions || typeof store.sessions !== 'object') throw new Error('项目空间 sessions 损坏')
  return { ...emptySpaceStore(), ...store, schema_version: 1 }
}
export async function loadSpaceStore() {
  const saved = await guardGet('space_state', null)
  return saved ? validateSpaceStore(saved) : emptySpaceStore()
}
export async function saveSpaceStore(store) {
  await guardSet('space_state', validateSpaceStore(store))
}
export async function spaceApply(store, op, payload, assets) {
  if (inTauriEnv()) {
    const r = await invoke('roadmap_space_apply', { store, op, payload, assets: assets || [] })
    await saveSpaceStore(r.store)
    return r
  }
  const next = JSON.parse(JSON.stringify(store))
  let result = null
  if (op === 'add_project') {
    if (!payload.name?.trim()) throw new Error('项目名称不能为空')
    if (next.projects.some((p) => p.id === payload.id)) throw new Error('项目 id 已存在')
    next.projects.push(payload)
  } else if (op === 'link') {
    if (!next.projects.some((p) => p.id === payload.project_id)) throw new Error('项目不存在')
    const existing = next.refs.find((r) => r.project_id === payload.project_id && r.asset_id === payload.asset_id && r.env === payload.env)
    if (existing) existing.role = payload.role; else next.refs.push(payload)
  } else if (op === 'unlink') {
    next.refs = next.refs.filter((r) => !(r.project_id === payload.project_id && r.asset_id === payload.asset_id && r.env === payload.env))
  } else if (op === 'delete_project') {
    next.projects = next.projects.filter((p) => p.id !== payload.project_id)
    next.refs = next.refs.filter((r) => r.project_id !== payload.project_id)
    delete next.sessions[payload.project_id]
  } else if (op === 'save_session') {
    next.sessions[payload.project_id] = payload
  } else if (op === 'restore') {
    const session = next.sessions[payload.project_id]
    const ids = new Set((assets || []).map((a) => a.id))
    result = session ? {
      project_id: payload.project_id, active_tab_id: session.active_tab_id,
      terminal_layout: session.terminal_layout,
      tabs: session.tabs.map((tab) => ({ tab, reconnect_available: !tab.asset_id || ids.has(tab.asset_id), auto_run: false })),
    } : null
  } else if (op === 'delete_relation') {
    next.relations = next.relations.filter((r) => JSON.stringify(r) !== JSON.stringify(payload))
  } else if (op === 'add_relation') {
    if (!next.relations.some((r) => JSON.stringify(r) === JSON.stringify(payload))) next.relations.push(payload)
  } else if (op === 'jump') {
    const hosts = next.relations.filter((r) => r.kind === 'database_host' && r.from_id === payload.database_asset_id).map((r) => r.to_id)
    const containers = next.relations.filter((r) => r.kind === 'container_service' && (r.to_id === payload.database_asset_id || hosts.includes(r.to_id))).map((r) => r.from_id)
    result = {
      database_asset_id: payload.database_asset_id, host_asset_ids: [...new Set(hosts)],
      container_ids: [...new Set(containers)],
      window_from_ms: payload.at_ms - payload.window_ms, window_to_ms: payload.at_ms + payload.window_ms,
    }
  } else if (op === 'toggle_favorite') {
    const i = next.favorites.indexOf(payload.item_id)
    if (i >= 0) { next.favorites.splice(i, 1); result = false } else { next.favorites.push(payload.item_id); result = true }
  } else if (op === 'resolve') {
    result = resolveRefs(next, payload.project_id, assets || [])
  } else if (op === 'search') {
    result = searchSpace(next, payload.items || [], payload.query || '', payload.project_id || null)
  } else throw new Error(`未知项目空间操作：${op}`)
  await saveSpaceStore(next)
  return { store: next, result }
}
export function resolveRefs(store, projectId, assets) {
  const byId = new Map((assets || []).map((a) => [a.id, a]))
  return (store.refs || []).filter((r) => r.project_id === projectId).map((r) => {
    const asset = byId.get(r.asset_id) || null
    const target_label = asset
      ? (asset.host ? `${asset.kind}://${asset.host}${asset.port ? ':' + asset.port : ''}${asset.database ? '/' + asset.database : ''}` : `${asset.name}（${asset.kind}）`)
      : '连接已删除（引用失效）'
    return { ...r, asset, target_label }
  })
}
export function searchSpace(store, items, query, projectId) {
  const q = String(query || '').trim().toLowerCase()
  return (items || [])
    .filter((i) => !projectId || i.project_id === projectId)
    .map((item) => {
      let score = 0
      const title = item.title.toLowerCase()
      if (!q) score = 0
      else if (title === q) score += 100
      else if (title.startsWith(q)) score += 60
      else if (title.includes(q)) score += 40
      if (q && (item.keywords || '').toLowerCase().includes(q)) score += 15
      if (q && ((item.env || '').toLowerCase().includes(q) || item.project_name.toLowerCase().includes(q))) score += 10
      const favorite = (store.favorites || []).includes(item.id)
      return { item, score: score + (favorite ? 25 : 0), favorite, _raw: score }
    })
    .filter((h) => !q || h._raw > 0)
    .sort((a, b) => b.score - a.score)
    .map(({ _raw, ...h }) => h)
}

// ---------- CHECK ----------
export async function checkEvaluate(items, observations, prevReport, trigger = 'manual') {
  if (inTauriEnv()) {
    return invoke('roadmap_check_evaluate', { items, observations, prevReport: prevReport || null, trigger })
  }
  const now = Date.now()
  const report = evaluateCheck(items, observations, `check-${now}`, trigger, now, now)
  const diff = diffReports(prevReport, report)
  return { report, diff, markdown: exportCheckMarkdown(report, diff), summary: abnormalSummary(report) }
}
export function evaluateCheck(items, observations, id, trigger, started, finished) {
  const conclusions = (items || []).map((item) => {
    const obs = (observations || []).find((o) => o.item_id === item.id)
    let status = 'not_collected', actual = null, sampled = null, detail = '未采集'
    if (obs) {
      sampled = obs.sampled_at_ms; detail = obs.detail || ''
      if (obs.status === 'collected' && obs.value != null) {
        actual = obs.value
        const fail = item.fail_threshold ?? item.warn_threshold
        status = item.fail_threshold != null && actual >= fail ? 'fail' : actual >= item.warn_threshold ? 'warn' : 'ok'
      } else if (obs.status === 'collected') { status = 'not_collected'; detail = '已采集但无数值' }
      else status = obs.status
    }
    return {
      item_id: item.id, name: item.name, project_id: item.project_id, env: item.env || '',
      target_id: item.target_id, target_name: item.target_name, sampled_at_ms: sampled,
      actual, warn_threshold: item.warn_threshold, fail_threshold: item.fail_threshold ?? null,
      unit: item.unit || '', status, detail, detail_ref: item.detail_ref || '',
    }
  })
  return {
    id, project_id: items?.[0]?.project_id || '', env: items?.[0]?.env || '',
    started_at_ms: started, finished_at_ms: finished, trigger, conclusions,
  }
}
const isProblem = (c) => c.status === 'warn' || c.status === 'fail'
const isUnknown = (c) => !['ok', 'warn', 'fail'].includes(c.status)
export function diffReports(prev, curr) {
  return curr.conclusions.map((c) => {
    const p = prev?.conclusions.find((x) => x.item_id === c.item_id)
    let change
    if (!p) change = isProblem(c) ? 'new' : isUnknown(c) ? 'unknown' : 'unchanged_ok'
    else if (isProblem(c) && isProblem(p)) change = 'persistent'
    else if (isProblem(c)) change = 'new'
    else if (isProblem(p) && c.status === 'ok') change = 'recovered'
    else if (isUnknown(c)) change = 'unknown'
    else change = 'unchanged_ok'
    return { item_id: c.item_id, name: c.name, change, prev_status: p?.status || null, curr_status: c.status }
  })
}
const STATUS_LABEL = {
  ok: '正常', warn: '警告', fail: '异常', not_collected: '未采集',
  permission_denied: '权限不足', offline: '离线', unsupported: '不支持', timeout: '超时',
}
export function exportCheckMarkdown(report, diff) {
  const lines = [
    `# 巡检报告 ${report.id}`, '',
    `- 项目：${report.project_id}`, `- 环境：${report.env || '-'}`,
    `- 触发：${report.trigger === 'scheduled' ? '计划巡检' : '手动巡检'}`, '',
    '| 检查项 | 目标 | 实际值 | 阈值 | 状态 | 变化 | 详情 |',
    '|---|---|---|---|---|---|---|',
  ]
  for (const c of report.conclusions) {
    const change = { new: '新增', persistent: '持续', recovered: '已恢复', unknown: '未知' }[
      diff?.find((d) => d.item_id === c.item_id)?.change] || '-'
    lines.push(`| ${redactText(c.name)} | ${redactText(c.target_name)} | ${c.actual == null ? '-' : c.actual.toFixed(1) + c.unit} | ${c.warn_threshold}${c.unit} | ${STATUS_LABEL[c.status] || '未知'} | ${change} | ${redactText(c.detail).replaceAll('|', '\\|')} |`)
  }
  return lines.join('\n')
}
export function abnormalSummary(report) {
  const problems = report.conclusions.filter(isProblem)
  const unknowns = report.conclusions.filter(isUnknown)
  if (!problems.length && !unknowns.length) return `巡检正常：${report.conclusions.length} 项全部通过（项目 ${report.project_id} ${report.env}）`
  return `巡检发现 ${problems.length} 个问题、${unknowns.length} 项未知（项目 ${report.project_id} ${report.env}）：\n`
    + [...problems, ...unknowns].map((c) => `- [${STATUS_LABEL[c.status]}] ${c.name}（${redactText(c.target_name)}）`).join('\n')
}
/** 有界并发采集（CHECK01）：单项超时只标该项，其余照常 */
export async function runChecks(items, maxConcurrency, timeoutMs, collector) {
  const results = new Map()
  let index = 0
  async function worker() {
    while (index < items.length) {
      const item = items[index++]
      try {
        const obs = await Promise.race([
          collector(item),
          new Promise((resolve) => setTimeout(() => resolve({
            item_id: item.id, sampled_at_ms: Date.now(), value: null, status: 'timeout',
            detail: `采集超时（>${timeoutMs}ms），其余检查项不受影响`,
          }), timeoutMs)),
        ])
        results.set(item.id, obs)
      } catch (e) {
        results.set(item.id, {
          item_id: item.id, sampled_at_ms: Date.now(), value: null,
          status: 'offline', detail: String(e?.message || e),
        })
      }
    }
  }
  await Promise.all(Array.from({ length: Math.max(1, Math.min(maxConcurrency, items.length || 1)) }, worker))
  return items.map((i) => results.get(i.id))
}

// ---------- AI ----------
export async function aiSqlInsight(input) {
  if (inTauriEnv()) return invoke('roadmap_ai_sql_insight', { input })
  const facts = []
  const inferences = []
  const scope = [`SQL 文本 ${input.sql.length} 字符`]
  if (input.schema?.trim()) { facts.push('已提供表结构材料'); scope.push(`表结构 ${input.schema.length} 字符`) }
  if (input.plan?.trim()) {
    facts.push('已提供执行计划材料'); scope.push(`执行计划 ${input.plan.length} 字符`)
    if (/seq scan|type: all|full table/i.test(input.plan)) inferences.push('执行计划疑似全表扫描，待结合行数与选择性验证')
  }
  if (input.slow_samples?.length) { facts.push(`慢查询样本 ${input.slow_samples.length} 条`); scope.push(`慢查询样本 ${input.slow_samples.length} 条`) }
  const indexed = new Set((input.existing_indexes || []).flatMap((ix) => (ix.split(':')[1] || '').split(',').map((c) => c.trim().toLowerCase())))
  for (const m of input.sql.matchAll(/\b(?:where|and|or|on)\s+(?:\w+\.)?(\w+)/gi)) {
    if (!indexed.has(m[1].toLowerCase())) inferences.push(`过滤列 ${m[1]} 未见于已提供索引列清单，可能缺索引（待验证）`)
  }
  return {
    system_prompt: '你是数据库性能诊断助手。回答分已观测事实、待验证推断、建议三段，生成的 SQL 只供人工确认。',
    user_prompt: redactText(`SQL：\n${input.sql}\n表结构：\n${input.schema || ''}\n执行计划：\n${input.plan || ''}`),
    facts, inferences, data_scope: scope,
  }
}
export async function aiHealth(input, events, modelText) {
  if (inTauriEnv()) {
    return invoke('roadmap_ai_health', { input, events: events || [], windowMs: 300000, modelText: modelText || null })
  }
  const raw = (input.check_lines || []).map(redactText)
  const summary = modelText?.trim() ? {
    summary: modelText, model_fallback: false, raw_check_lines: raw,
  } : {
    summary: `项目 ${input.project_name} 健康摘要（模型不可用，基于原始巡检结果）：问题 ${input.problem_count} 个、未知 ${input.unknown_count} 项。`
      + (input.trend_lines?.length ? `\n变化趋势：${input.trend_lines.join('；')}` : '')
      + (input.todo_items?.length ? `\n待处理：${input.todo_items.join('；')}` : ''),
    model_fallback: true, raw_check_lines: raw,
  }
  summary.data_scope = [
    `项目名：${input.project_name}`, `巡检结论 ${raw.length} 行（已脱敏）`,
    `趋势 ${input.trend_lines?.length || 0} 行、待处理 ${input.todo_items?.length || 0} 项`,
    '不发送连接凭据、密码与令牌',
  ]
  summary.redacted_preview = redactText(raw.join('\n'))
  return { summary, correlations: correlateTimeline(events || [], 300000) }
}
export function correlateTimeline(events, windowMs) {
  const timed = (events || []).filter((e) => e.ts_ms != null).sort((a, b) => a.ts_ms - b.ts_ms)
  const clusters = []
  for (const e of timed) {
    const last = clusters[clusters.length - 1]
    if (last && e.ts_ms - last[last.length - 1].ts_ms <= windowMs) last.push(e)
    else clusters.push([e])
  }
  return clusters.map((cluster) => {
    const kinds = [...new Set(cluster.map((e) => e.kind))].sort()
    const missing = [['host', '缺同一时间段主机指标'], ['database', '缺数据库指标/慢查询'],
      ['container', '缺容器状态/退出记录'], ['log', '缺对应日志片段']]
      .filter(([k]) => !kinds.includes(k)).map(([, label]) => label)
    return {
      window_from_ms: cluster[0].ts_ms, window_to_ms: cluster[cluster.length - 1].ts_ms,
      evidence_ids: cluster.map((e) => e.id), kinds,
      judgment: kinds.length >= 2
        ? `${kinds.length} 类证据在时间窗内共现（${cluster.map((e) => e.title).join('；')}），疑似相关，需逐项确认因果`
        : `仅 ${kinds.length} 类证据，证据不足以关联判断`,
      missing,
    }
  })
}
export function planFingerprint(steps) {
  let hash = 0xcbf29ce484222325n
  for (const s of steps) {
    for (const byte of new TextEncoder().encode(`${s.target}|${s.action}|${s.impact_scope}|${s.recoverable};`)) {
      hash ^= BigInt(byte)
      hash = (hash * 0x100000001b3n) & 0xffffffffffffffffn
    }
  }
  return hash.toString(16).padStart(16, '0')
}
export async function aiPlan(steps, approvedFingerprint, completedIds) {
  if (inTauriEnv()) {
    return invoke('roadmap_ai_plan', { steps, approvedFingerprint: approvedFingerprint || null, completedIds: completedIds || [] })
  }
  const fingerprint = planFingerprint(steps)
  return {
    plan: { steps, fingerprint },
    approval_valid: !!approvedFingerprint && approvedFingerprint === fingerprint
      && steps.every((s) => s.approval === 'approved'),
    remaining: steps.filter((s) => !(completedIds || []).includes(s.id)),
  }
}
export async function aiDoc(kb, title) {
  if (inTauriEnv()) return invoke('roadmap_ai_doc', { kb, title })
  const selected = (kb.materials || []).filter((m) => m.selected)
  let markdown = `# ${redactText(title)}\n\n`
  if (!selected.length) markdown += '（未选定任何材料，未生成内容）\n'
  for (const m of selected) {
    markdown += `## ${redactText(m.title)}\n\n> 来源：${redactText(m.source)} · 类型：${m.kind}\n\n${redactText(m.content)}\n\n`
  }
  if (selected.length) {
    markdown += '## 材料来源清单\n\n' + selected.map((m) => `- ${redactText(m.title)}（${redactText(m.source)}）`).join('\n')
  }
  return { markdown, sources: (kb.materials || []).map((m) => `${m.title}（${m.source}）`) }
}

export async function alertAction(incident, action) {
  if (!inTauriEnv()) throw new Error('浏览器预览不能执行告警动作')
  return invoke('roadmap_alert_action', { incident, action })
}
