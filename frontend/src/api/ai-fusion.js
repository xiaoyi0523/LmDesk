// AI 全域融合中心后端契约客户端（前端侧）。
// 契约命令：ai_fusion_overview / ai_fusion_run_create / ai_fusion_run_list /
// ai_fusion_run_get / ai_fusion_incident_list / ai_fusion_knowledge_search /
// ai_fusion_knowledge_add / ai_fusion_model_console / ai_fusion_diagnose /
// ai_fusion_plan_validate。后端并行实现中：参数同时给扁平 camelCase 与
// request/entry 结构体两种形态（Tauri 按名取参，多余键忽略），返回做
// snake/camel 容错归一。拿不到数据如实抛错，绝不造假数据兜底。
import { invoke, inTauriEnv } from './invoke.js'
import { t as $t } from '../locales/index.js'

export const FUSION_COMMANDS = [
  'ai_fusion_overview', 'ai_fusion_run_create', 'ai_fusion_run_list',
  'ai_fusion_run_get', 'ai_fusion_incident_list', 'ai_fusion_knowledge_search',
  'ai_fusion_knowledge_add', 'ai_fusion_model_console', 'ai_fusion_diagnose',
  'ai_fusion_plan_validate',
]

async function call(cmd, args = {}) {
  if (!inTauriEnv())
    throw new Error($t('浏览器预览没有后端数据，请在桌面端查看'))
  const res = await invoke(cmd, args)
  if (res == null) throw new Error($t('后端未返回数据（{0}）', [cmd]))
  return res
}

const pick = (obj, keys, fallback = null) => {
  if (!obj || typeof obj !== 'object') return fallback
  for (const k of keys) if (obj[k] != null) return obj[k]
  return fallback
}
const asArray = (v) => (Array.isArray(v) ? v : [])
const listOf = (res, keys) => Array.isArray(res) ? res
  : asArray(pick(res, keys, []))
const str = (v) => (v == null ? '' : String(v))

/** 类型化上下文信封：asset_id/selection/scene 一并带给 AI，不只文本。 */
export function buildContext({ scene = 'general', asset = null,
  selection = null, evidenceRefs = [], environment = '' } = {}) {
  return {
    version: 1,
    scene: str(scene) || 'general',
    asset_id: asset?.id != null ? String(asset.id) : null,
    asset_name: asset?.name || '',
    asset_type: asset?.type || '',
    environment: environment
      || asset?.raw?.extra?.config?.env || asset?.extra?.config?.env || '',
    selection: selection && typeof selection === 'object' ? selection : null,
    evidence_refs: asArray(evidenceRefs).map(String),
    consent: { scope: 'read', allow_write: false },
    created_at_ms: Date.now(),
  }
}

/** 把上下文渲染成可见文本行（当前 AI 面板只预填文本时也不丢类型信息）。 */
export function contextLines(ctx) {
  if (!ctx) return ''
  const lines = [`scene: ${ctx.scene}`]
  if (ctx.asset_id) lines.push(`asset_id: ${ctx.asset_id}`)
  if (ctx.asset_name) lines.push(`asset: ${ctx.asset_name}${ctx.asset_type ? ` (${ctx.asset_type})` : ''}`)
  if (ctx.environment) lines.push(`environment: ${ctx.environment}`)
  if (ctx.selection && Object.keys(ctx.selection).length)
    lines.push(`selection: ${JSON.stringify(ctx.selection)}`)
  if (ctx.evidence_refs?.length)
    lines.push(`evidence_refs: ${ctx.evidence_refs.join(', ')}`)
  return lines.join('\n')
}

export function normalizeOverview(res) {
  const stats = pick(res, ['stats', 'counts', 'summary_stats'], {}) || {}
  return {
    generatedAtMs: pick(res, ['generated_at_ms', 'generatedAtMs', 'at_ms']),
    headline: str(pick(res, ['headline', 'title'], '')),
    summary: str(pick(res, ['summary', 'briefing', 'text'], '')),
    attention: listOf(res, ['attention', 'items', 'highlights', 'alerts'])
      .map((it, i) => ({
        id: str(pick(it, ['id', 'incident_id', 'key'], `att-${i}`)),
        title: str(pick(it, ['title', 'name', 'headline'], '')),
        detail: str(pick(it, ['detail', 'summary', 'description', 'error'], '')),
        severity: str(pick(it, ['severity', 'level', 'status'], '')),
        assetId: pick(it, ['asset_id', 'assetId', 'target_id']),
        scene: str(pick(it, ['scene', 'kind'], 'briefing')),
      })),
    stats: Object.entries(stats)
      .filter(([, v]) => v != null && typeof v !== 'object')
      .map(([k, v]) => ({ key: k, value: v })),
    raw: res,
  }
}

export function normalizeIncident(it, i = 0) {
  return {
    id: str(pick(it, ['id', 'incident_id'], `incident-${i}`)),
    title: str(pick(it, ['title', 'name', 'summary'], '')),
    detail: str(pick(it, ['detail', 'description', 'error'], '')),
    severity: str(pick(it, ['severity', 'level'], '')),
    state: str(pick(it, ['state', 'status'], '')),
    assetId: pick(it, ['asset_id', 'assetId', 'target_id']),
    assetName: str(pick(it, ['asset_name', 'assetName', 'target_name'], '')),
    startedAtMs: pick(it, ['started_at_ms', 'startedAtMs', 'first_seen_ms', 'ts_ms']),
    updatedAtMs: pick(it, ['updated_at_ms', 'updatedAtMs', 'last_seen_ms']),
    timeline: asArray(pick(it, ['timeline', 'events'], [])).map((e, j) => ({
      id: str(pick(e, ['id'], `ev-${j}`)),
      tsMs: pick(e, ['ts_ms', 'tsMs', 'at_ms', 'time_ms']),
      title: str(pick(e, ['title', 'name', 'kind'], '')),
      detail: str(pick(e, ['detail', 'description', 'error'], '')),
      severity: str(pick(e, ['severity', 'level', 'status'], '')),
    })),
    evidence: asArray(pick(it, ['evidence', 'evidence_refs', 'refs'], []))
      .map((e, j) => (typeof e === 'string'
        ? { id: e, title: e, detail: '', kind: '' }
        : {
          id: str(pick(e, ['id', 'ref'], `ref-${j}`)),
          title: str(pick(e, ['title', 'name', 'kind'], '')),
          detail: str(pick(e, ['detail', 'summary', 'description'], '')),
          kind: str(pick(e, ['kind', 'source'], '')),
        })),
    raw: it,
  }
}

export function normalizeRun(it, i = 0) {
  const steps = asArray(pick(it, ['steps', 'events', 'journal'], []))
  return {
    id: str(pick(it, ['id', 'run_id'], `run-${i}`)),
    title: str(pick(it, ['title', 'name', 'summary'], '')),
    scene: str(pick(it, ['scene', 'kind'], '')),
    status: str(pick(it, ['status', 'state'], '')),
    assetId: pick(it, ['asset_id', 'assetId']),
    createdAtMs: pick(it, ['created_at_ms', 'createdAtMs', 'started_at_ms']),
    updatedAtMs: pick(it, ['updated_at_ms', 'updatedAtMs', 'finished_at_ms']),
    summary: str(pick(it, ['summary', 'result', 'detail'], '')),
    steps: steps.map((s, j) => ({
      id: str(pick(s, ['id'], `step-${j}`)),
      title: str(pick(s, ['title', 'name', 'kind', 'action'], '')),
      status: str(pick(s, ['status', 'state'], '')),
      detail: str(pick(s, ['detail', 'summary', 'error', 'output'], '')),
      tsMs: pick(s, ['ts_ms', 'tsMs', 'at_ms', 'created_at_ms']),
    })),
    evidence: normalizeIncident(it).evidence,
    raw: it,
  }
}

export function normalizeDiagnosis(res) {
  const texts = (keys) => asArray(pick(res, keys, [])).map((x) =>
    (typeof x === 'string' ? x
      : str(pick(x, ['title', 'text', 'detail', 'summary', 'name'], ''))))
    .filter(Boolean)
  return {
    runId: pick(res, ['run_id', 'runId', 'id']),
    summary: str(pick(res, ['summary', 'diagnosis', 'text', 'conclusion'], '')),
    facts: texts(['facts', 'findings']),
    hypotheses: texts(['hypotheses', 'causes', 'candidates']),
    recommendations: texts(['recommendations', 'suggestions', 'next_steps', 'actions']),
    evidence: normalizeIncident(res).evidence,
    plan: pick(res, ['plan', 'proposal']),
    raw: res,
  }
}

export function normalizeKnowledge(res) {
  return listOf(res, ['items', 'results', 'entries']).map((it, i) => ({
    id: str(pick(it, ['id'], `kb-${i}`)),
    title: str(pick(it, ['title', 'name'], '')),
    content: str(pick(it, ['content', 'snippet', 'summary', 'detail'], '')),
    tags: asArray(pick(it, ['tags'], [])).map(String),
    assetId: pick(it, ['asset_id', 'assetId']),
    updatedAtMs: pick(it, ['updated_at_ms', 'updatedAtMs', 'created_at_ms']),
    raw: it,
  }))
}

export function normalizeModelConsole(res) {
  const usage = pick(res, ['usage', 'stats', 'totals'], {}) || {}
  const scope = pick(res, ['data_scope', 'dataScope', 'scope'], null)
  const privacy = pick(res, ['privacy', 'policy'], null)
  const lines = (v) => (Array.isArray(v) ? v.map(String)
    : v && typeof v === 'object'
      ? Object.entries(v).map(([k, val]) => `${k}: ${typeof val === 'object' ? JSON.stringify(val) : val}`)
      : v ? [String(v)] : [])
  return {
    models: listOf(res, ['models', 'routes']).map((m, i) => ({
      id: str(pick(m, ['id', 'name'], `model-${i}`)),
      name: str(pick(m, ['name', 'model', 'id'], '')),
      role: str(pick(m, ['role', 'purpose', 'scene'], '')),
      provider: str(pick(m, ['provider', 'base_url', 'endpoint'], '')),
      enabled: pick(m, ['enabled', 'active'], null),
    })),
    usage: Object.entries(usage)
      .filter(([, v]) => v != null && typeof v !== 'object')
      .map(([k, v]) => ({ key: k, value: v })),
    dataScope: lines(scope),
    privacy: lines(privacy),
    raw: res,
  }
}

export function normalizePlanValidation(res) {
  const issues = (keys) => asArray(pick(res, keys, [])).map((x) =>
    (typeof x === 'string' ? x
      : str(pick(x, ['message', 'detail', 'title', 'error'], JSON.stringify(x)))))
  return {
    valid: pick(res, ['valid', 'ok'], null),
    errors: issues(['errors', 'issues']),
    warnings: issues(['warnings']),
    summary: str(pick(res, ['summary', 'detail', 'message'], '')),
    raw: res,
  }
}

export const fusionOverview = async () =>
  normalizeOverview(await call('ai_fusion_overview'))
export const fusionIncidents = async (limit = 50) =>
  listOf(await call('ai_fusion_incident_list', { limit }),
    ['items', 'incidents']).map(normalizeIncident)
export const fusionDiagnose = async ({ incidentId, context }) =>
  normalizeDiagnosis(await call('ai_fusion_diagnose', {
    incidentId: String(incidentId), context,
    request: { incident_id: String(incidentId), context },
  }))
export const fusionRunCreate = async ({ scene, title, assetId, context }) =>
  normalizeRun(await call('ai_fusion_run_create', {
    scene, title, assetId: assetId ?? null, context,
    request: { scene, title, asset_id: assetId ?? null, context },
  }))
export const fusionRuns = async (limit = 50) =>
  listOf(await call('ai_fusion_run_list', { limit }), ['items', 'runs'])
    .map(normalizeRun)
export const fusionRunGet = async (id) =>
  normalizeRun(await call('ai_fusion_run_get', { id: String(id) }))
export const fusionKnowledgeSearch = async (query, limit = 30) =>
  normalizeKnowledge(await call('ai_fusion_knowledge_search',
    { query: String(query || ''), limit }))
export const fusionKnowledgeAdd = async ({ title, content, tags, assetId }) =>
  call('ai_fusion_knowledge_add', {
    title, content, tags: tags || [], assetId: assetId ?? null,
    entry: { title, content, tags: tags || [], asset_id: assetId ?? null },
  })
export const fusionModelConsole = async () =>
  normalizeModelConsole(await call('ai_fusion_model_console'))
export const fusionPlanValidate = async (plan, planText) =>
  normalizePlanValidation(await call('ai_fusion_plan_validate',
    { plan, planText: planText || '' }))

export const errText = (e) => String(e?.message || e || '')
export const fmtTime = (ms) => {
  const n = Number(ms)
  if (!n) return '—'
  const d = new Date(n)
  return Number.isNaN(d.getTime()) ? '—'
    : d.toLocaleString(undefined, { hour12: false })
}
