// AI 全域融合中心后端契约客户端（前端侧）。
// 后端结构以 crates/lm-ai/src/orchestrator/{types,policy,journal}.rs 与
// src-tauri/src/commands/ai_fusion.rs 为准：ContextEnvelope 用 asset_ids
// 数组、selection 结构体、consent.scope 为 read_only|propose|
// execute_approved；诊断返回 {run,diagnosis,evidence,outbound_preview,
// fallback_reason,routing,usage,tools}；总览返回 {incidents{open,critical,
// top},runs_by_status,budget,scenes,availability_notes}。Tauri 参数名按
// camelCase 传（run_id -> runId）。拿不到数据如实抛错，绝不造假数据兜底。
import { invoke, inTauriEnv } from './invoke.js'
import { mockFusionCall } from '../mock/ai-fusion.js'
import { t as $t } from '../locales/index.js'

export const FUSION_COMMANDS = [
  'ai_fusion_overview', 'ai_fusion_run_create', 'ai_fusion_run_list',
  'ai_fusion_run_get', 'ai_fusion_incident_list', 'ai_fusion_knowledge_search',
  'ai_fusion_knowledge_add', 'ai_fusion_model_console', 'ai_fusion_diagnose',
  'ai_fusion_plan_validate', 'ai_fusion_plan_execute',
]

export const fusionIsMock = () => !inTauriEnv()
async function call(cmd, args = {}) {
  // 浏览器预览走同形状模拟数据（mock/ai-fusion.js，界面标注模拟）；
  // 桌面端走真命令，拿不到如实抛错，绝不造假兜底。
  if (!inTauriEnv()) {
    const res = await mockFusionCall(cmd, args)
    if (res == null) throw new Error($t('后端未返回数据（{0}）', [cmd]))
    return res
  }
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
const num = (v, fallback = 0) => {
  const n = Number(v)
  return Number.isFinite(n) ? n : fallback
}

// 后端 Selection 结构体只有这 8 个字段；其余选中引用（incident_id 等）
// 没有对应字段，按后端结构放进 evidence_refs（incident:<id> 形态）。
const SELECTION_KEYS = ['db', 'schema', 'table', 'query_id', 'shell_id',
  'path', 'scan_id', 'container_id']
const REF_KEYS = { incident_id: 'incident', attention_id: 'incident',
  knowledge_id: 'knowledge', task_id: 'task', run_id: 'run' }
const CONSENT_SCOPES = ['read_only', 'propose', 'execute_approved']
const DATA_SCOPES = ['summary', 'evidence', 'full']

/** 选区摘录上限：默认不发送整段 SQL/终端历史/文件内容（A03）。 */
export const EXCERPT_LIMIT = 2000
export function makeExcerpt(text, kind = 'text') {
  const raw = String(text || '').trim()
  if (!raw) return null
  return { excerpt: raw.slice(0, EXCERPT_LIMIT), excerpt_kind: kind }
}

function normalizeSelectionInput(selection, evidenceRefs) {
  const out = {}
  // A03：原位选区传字符串（如整段 SQL）时按摘录处理，截断后进
  // selection.excerpt，不再被丢弃或把错误摘要塞进 evidence_refs。
  if (typeof selection === 'string') {
    const ex = makeExcerpt(selection, 'sql')
    if (ex) Object.assign(out, ex)
    return out
  }
  if (!selection || typeof selection !== 'object') return out
  for (const [k, v] of Object.entries(selection)) {
    if (v == null || String(v) === '') continue
    if (SELECTION_KEYS.includes(k)) out[k] = String(v)
    else if (k === 'excerpt') out.excerpt = String(v).slice(0, EXCERPT_LIMIT)
    else if (k === 'excerpt_kind') out.excerpt_kind = String(v)
    else if (REF_KEYS[k]) evidenceRefs.push(`${REF_KEYS[k]}:${v}`)
    // 其余自由文本字段不进 evidence_refs（A03/A07 最小化）
  }
  return out
}

/** evidence_refs 只保留类型化引用 kind:id，自由文本丢弃。 */
export function sanitizeEvidenceRefs(refs) {
  return [...new Set(asArray(refs).map(String).filter((r) => {
    const i = r.indexOf(':')
    if (i <= 0) return false
    const kind = r.slice(0, i); const id = r.slice(i + 1)
    return /^[A-Za-z0-9_-]+$/.test(kind) && id.length > 0
      && id.length <= 200 && !/\s/.test(id)
  }))]
}

/** 类型化上下文信封，形状与后端 ContextEnvelope 一一对应。 */
export function buildContext({ scene = 'incident', asset = null, assets = null,
  assetIds = null, selection = null, evidenceRefs = [], environment = '',
  incidentId = null, projectId = '', snapshotRevision = '', timeRange = null,
  scope = 'read_only', allowWrite = false, allowModel = true,
  dataScope = 'evidence' } = {}) {
  const ids = []
  const pushId = (v) => {
    if (v != null && String(v) !== '' && !ids.includes(String(v)))
      ids.push(String(v))
  }
  asArray(assetIds).forEach(pushId)
  asArray(assets).forEach((a) => pushId(a?.id ?? a))
  pushId(asset?.id)
  const refs = sanitizeEvidenceRefs(evidenceRefs)
  const sel = normalizeSelectionInput(selection, refs)
  if (incidentId != null && String(incidentId) !== ''
    && !refs.includes(`incident:${incidentId}`))
    refs.push(`incident:${incidentId}`)
  const consentScope = CONSENT_SCOPES.includes(scope) ? scope : 'read_only'
  return {
    version: 1,
    context_id: '',
    scene: str(scene) || 'incident',
    project_id: str(projectId),
    asset_ids: ids,
    environment: environment
      || asset?.raw?.extra?.config?.env || asset?.extra?.config?.env || '',
    selection: sel,
    time_range: {
      from_ms: num(timeRange?.from_ms ?? timeRange?.fromMs),
      to_ms: num(timeRange?.to_ms ?? timeRange?.toMs),
    },
    evidence_refs: sanitizeEvidenceRefs(refs),
    consent: {
      scope: consentScope,
      // read_only 与 allow_write 互斥（后端 validate 会拒绝）
      allow_write: consentScope !== 'read_only' && !!allowWrite,
      allow_model: allowModel !== false,
      data_scope: DATA_SCOPES.includes(dataScope) ? dataScope : 'evidence',
    },
    snapshot_revision: str(snapshotRevision),
    created_at_ms: Date.now(),
  }
}

/** 把上下文渲染成可见文本行（AI 面板只预填文本时也不丢类型信息）。 */
export function contextLines(ctx, asset = null) {
  if (!ctx) return ''
  const lines = [`scene: ${ctx.scene}`]
  const ids = asArray(ctx.asset_ids)
  if (ids.length) lines.push(`asset_ids: ${ids.join(', ')}`)
  if (asset?.name)
    lines.push(`asset: ${asset.name}${asset.type ? ` (${asset.type})` : ''}`)
  if (ctx.environment) lines.push(`environment: ${ctx.environment}`)
  if (ctx.time_range?.from_ms || ctx.time_range?.to_ms)
    lines.push(`time_range_ms: ${ctx.time_range.from_ms || 0}..${ctx.time_range.to_ms || 'now'}`)
  if (ctx.selection && Object.keys(ctx.selection).length) {
    const { excerpt, ...rest } = ctx.selection
    if (Object.keys(rest).length)
      lines.push(`selection: ${JSON.stringify(rest)}`)
    if (excerpt)
      lines.push(`selection_excerpt(${ctx.selection.excerpt_kind || 'text'}): ${excerpt}`)
  }
  if (ctx.evidence_refs?.length)
    lines.push(`evidence_refs: ${ctx.evidence_refs.join(', ')}`)
  if (ctx.consent?.scope) lines.push(`consent_scope: ${ctx.consent.scope}`)
  return lines.join('\n')
}

/** 后端 Evidence：source/status/采集时间/jump_ref 全部保留。 */
export function normalizeEvidence(e, i = 0) {
  if (typeof e === 'string')
    return { id: e, source: '', kind: '', assetId: '', title: e, detail: '',
      eventAtMs: null, sampledAtMs: null, collectedAtMs: null,
      timeKind: 'unknown', sourceRef: null, status: '', hash: '',
      redactionLevel: '', ttlMs: 0, jumpRef: '', isRefOnly: true }
  const ref = (e.source_ref && typeof e.source_ref === 'object')
    ? e.source_ref : null
  return {
    id: str(pick(e, ['id'], `evidence-${i}`)),
    source: str(pick(e, ['source'], '')),
    kind: str(pick(e, ['kind'], '')),
    assetId: str(pick(e, ['asset_id'], '')),
    title: str(pick(e, ['title'], '')),
    detail: str(pick(e, ['detail'], '')),
    // A01 三时间 + 类别：历史事件/当前快照/时间未知分区展示
    eventAtMs: pick(e, ['event_at_ms']),
    sampledAtMs: pick(e, ['sampled_at_ms']),
    collectedAtMs: pick(e, ['collected_at_ms']),
    timeKind: str(pick(e, ['time_kind'], 'unknown')) || 'unknown',
    // A04 类型化源引用：跳转按行 ID 定位
    sourceRef: ref ? {
      source: str(ref.source), id: str(ref.id),
      assetId: str(ref.asset_id), atMs: num(ref.at_ms),
    } : null,
    status: str(pick(e, ['status'], '')),
    hash: str(pick(e, ['hash'], '')),
    redactionLevel: str(pick(e, ['redaction_level'], '')),
    ttlMs: num(pick(e, ['ttl_ms'])),
    jumpRef: str(pick(e, ['jump_ref'], '')),
    isRefOnly: false,
  }
}
const evidenceList = (v) => asArray(v).map(normalizeEvidence)

export function normalizeBudget(b) {
  if (!b || typeof b !== 'object') return null
  const daily = num(b.daily_token_limit)
  const used = num(b.used_today)
  return {
    dailyTokenLimit: daily,
    perRunTokenLimit: num(b.per_run_token_limit),
    usedToday: used,
    remainingToday: Math.max(0, daily - used),
    windowDay: str(b.window_day),
  }
}

/** 后端 Incident：无 timeline，只有首末出现/计数/来源/证据引用。 */
export function normalizeIncident(it, i = 0) {
  const refs = asArray(pick(it, ['evidence_refs'], [])).map(String)
  return {
    id: str(pick(it, ['id'], `incident-${i}`)),
    fingerprint: str(pick(it, ['fingerprint'], '')),
    scene: str(pick(it, ['scene'], '')),
    title: str(pick(it, ['title'], '')),
    detail: str(pick(it, ['detail'], '')),
    severity: str(pick(it, ['severity'], '')),
    state: str(pick(it, ['status'], '')),
    assetId: str(pick(it, ['asset_id'], '')) || null,
    assetName: str(pick(it, ['asset_name'], '')),
    sources: asArray(pick(it, ['sources'], [])).map(String),
    evidenceRefs: refs,
    evidence: evidenceList(refs),
    startedAtMs: pick(it, ['first_seen_ms']),
    updatedAtMs: pick(it, ['last_seen_ms']),
    count: num(pick(it, ['count'])),
    cooldownUntilMs: pick(it, ['cooldown_until_ms']),
    raw: it,
  }
}

/** ai_fusion_incident_list 返回 {incidents,raw_events,deduplicated,…}。 */
export function normalizeIncidentList(res) {
  return {
    items: listOf(res, ['incidents']).map(normalizeIncident),
    rawEvents: num(pick(res, ['raw_events'])),
    deduplicated: num(pick(res, ['deduplicated'])),
    cooldownMs: num(pick(res, ['cooldown_ms'])),
    availabilityNotes: asArray(pick(res, ['availability_notes'], [])).map(String),
    generatedAtMs: pick(res, ['generated_at_ms']),
    raw: res,
  }
}

/** ai_fusion_overview 真实形状；早报文案只由真实计数派生，不编造。 */
export function normalizeOverview(res) {
  const inc = (res && typeof res === 'object' && res.incidents
    && typeof res.incidents === 'object') ? res.incidents : null
  const top = asArray(inc?.top).map(normalizeIncident)
  const open = num(inc?.open)
  const critical = num(inc?.critical)
  const rawEvents = num(inc?.raw_events_24h)
  const deduplicated = num(inc?.deduplicated_24h)
  const budget = normalizeBudget(pick(res, ['budget']))
  return {
    generatedAtMs: pick(res, ['generated_at_ms']),
    hasData: !!inc,
    headline: !inc ? '' : open > 0
      ? $t('过去 24 小时有 {0} 起未关闭事故，其中严重 {1} 起', [open, critical])
      : $t('过去 24 小时暂无未关闭事故'),
    summary: !inc ? '' : $t(
      '原始事件 {0} 条，去重合并 {1} 条；知识库 {2} 条，已配置模型 {3} 个，工具目录 {4} 个',
      [rawEvents, deduplicated, num(pick(res, ['knowledge_count'])),
        num(pick(res, ['models_configured'])),
        num(pick(res, ['tool_catalog_count']))]),
    incidents: { open, critical, rawEvents24h: rawEvents,
      deduplicated24h: deduplicated, top },
    attention: top,
    runsByStatus: asArray(pick(res, ['runs_by_status'], [])).map((r) => ({
      status: str(pick(r, ['status'], '')), count: num(pick(r, ['count'])),
    })).filter((r) => r.status),
    knowledgeCount: num(pick(res, ['knowledge_count'])),
    modelsConfigured: num(pick(res, ['models_configured'])),
    budget,
    scenes: asArray(pick(res, ['scenes'], [])).map((s) => ({
      scene: str(pick(s, ['scene'], '')), toolCount: num(pick(s, ['tool_count'])),
    })).filter((s) => s.scene),
    toolCatalogCount: num(pick(res, ['tool_catalog_count'])),
    availabilityNotes: asArray(pick(res, ['availability_notes'], [])).map(String),
    stats: !inc ? [] : [
      { key: '未关闭事故', value: open },
      { key: '严重事故', value: critical },
      { key: '24 小时原始事件', value: rawEvents },
      { key: '去重合并', value: deduplicated },
      { key: '知识条目', value: num(pick(res, ['knowledge_count'])) },
      { key: '已配置模型', value: num(pick(res, ['models_configured'])) },
    ],
    raw: res,
  }
}

function payloadDetail(payload) {
  if (!payload || typeof payload !== 'object') return ''
  if (Array.isArray(payload.missing) && payload.missing.length)
    return payload.missing.map(String).join('；')
  const keys = Object.keys(payload)
  return keys.length ? JSON.stringify(payload) : ''
}

/** 后端 RunRecord：scene/asset_ids 在 context 里，summary 是对象。 */
export function normalizeRun(res, i = 0) {
  const incremental = (res && typeof res === 'object'
    && 'incremental_events' in res) ? res.incremental_events : undefined
  const it = (res && typeof res === 'object' && res.run
    && typeof res.run === 'object') ? res.run : (res || {})
  const ctx = (it.context && typeof it.context === 'object') ? it.context : {}
  const summaryObj = (it.summary && typeof it.summary === 'object')
    ? it.summary : null
  const assetIds = asArray(ctx.asset_ids).map(String)
  const events = asArray(it.events)
  return {
    id: str(pick(it, ['id'], `run-${i}`)),
    title: str(pick(it, ['title'], '')),
    scene: str(ctx.scene),
    status: str(pick(it, ['status'], '')),
    assetIds,
    assetId: assetIds[0] || null,
    environment: str(ctx.environment),
    selection: (ctx.selection && typeof ctx.selection === 'object')
      ? ctx.selection : {},
    evidenceRefs: asArray(ctx.evidence_refs).map(String),
    consent: ctx.consent || null,
    context: ctx,
    createdAtMs: pick(it, ['created_at_ms']),
    updatedAtMs: pick(it, ['updated_at_ms']),
    // summary 是 RunSummary 对象，只取其 summary 文本，绝不 String(对象)
    summary: summaryObj ? str(summaryObj.summary)
      : str(typeof it.summary === 'string' ? it.summary : ''),
    summaryInfo: summaryObj ? {
      status: str(summaryObj.status),
      startedAtMs: pick(summaryObj, ['started_at_ms']),
      finishedAtMs: pick(summaryObj, ['finished_at_ms']),
      diagnosisId: str(summaryObj.diagnosis_id),
      proposalId: str(summaryObj.proposal_id),
      evidenceCount: num(summaryObj.evidence_count),
      remainingRisks: asArray(summaryObj.remaining_risks).map(String),
      verifications: asArray(summaryObj.verifications).map((v) => ({
        stepId: str(v?.step_id), status: str(v?.status),
        detail: str(v?.detail),
        evidenceIds: asArray(v?.evidence_ids).map(String),
        checkedAtMs: pick(v, ['checked_at_ms']),
      })),
    } : null,
    steps: events.map((e, j) => ({
      id: str(pick(e, ['seq'], j + 1)),
      seq: num(pick(e, ['seq'], j + 1)),
      kind: str(pick(e, ['kind'], '')),
      title: str(pick(e, ['message'], '')) || str(pick(e, ['kind'], '')),
      status: str(pick(e, ['status'], '')),
      detail: payloadDetail(e?.payload),
      tsMs: pick(e, ['ts_ms']),
    })),
    incrementalEvents: incremental == null ? null
      : asArray(incremental).map((e, j) => ({
        id: str(pick(e, ['seq'], j + 1)), seq: num(pick(e, ['seq'], j + 1)),
        kind: str(pick(e, ['kind'], '')),
        title: str(pick(e, ['message'], '')) || str(pick(e, ['kind'], '')),
        status: str(pick(e, ['status'], '')),
        detail: payloadDetail(e?.payload), tsMs: pick(e, ['ts_ms']),
      })),
    evidence: evidenceList(it.evidence),
    diagnosis: (it.diagnosis && typeof it.diagnosis === 'object')
      ? normalizeDiagnosisBody(it.diagnosis) : null,
    proposal: (it.proposal && typeof it.proposal === 'object')
      ? it.proposal : null,
    nextSeq: num(pick(it, ['next_seq'])),
    raw: it,
  }
}

function normalizeDiagnosisBody(d) {
  return {
    id: str(pick(d, ['id'], '')),
    contextId: str(pick(d, ['context_id'], '')),
    summary: str(pick(d, ['summary'], '')),
    facts: asArray(d?.facts).map((f) => (typeof f === 'string'
      ? { text: f, evidenceIds: [] }
      : { text: str(f?.text), evidenceIds: asArray(f?.evidence_ids).map(String) }))
      .filter((f) => f.text),
    hypotheses: asArray(d?.hypotheses).map((h) => (typeof h === 'string'
      ? { text: h, evidenceIds: [], verification: '' }
      : { text: str(h?.text),
          evidenceIds: asArray(h?.evidence_ids).map(String),
          verification: str(h?.verification) })).filter((h) => h.text),
    recommendations: asArray(d?.recommendations).map((r) => (typeof r === 'string'
      ? { id: '', title: r, rationale: '', evidenceIds: [], risk: '',
          actionKind: '' }
      : { id: str(r?.id), title: str(r?.title), rationale: str(r?.rationale),
          evidenceIds: asArray(r?.evidence_ids).map(String),
          risk: str(r?.risk), actionKind: str(r?.action_kind) }))
      .filter((r) => r.title),
    missingEvidence: asArray(d?.missing_evidence).map(String),
    severity: str(pick(d, ['severity'], '')),
    generatedBy: str(pick(d, ['generated_by'], '')),
    modelId: str(pick(d, ['model_id'], '')),
    createdAtMs: pick(d, ['created_at_ms']),
  }
}

/** ai_fusion_diagnose 返回 {run,diagnosis,evidence,outbound_preview,…}。 */
export function normalizeDiagnosis(res) {
  const body = normalizeDiagnosisBody(
    (res?.diagnosis && typeof res.diagnosis === 'object') ? res.diagnosis : res)
  const run = (res?.run && typeof res.run === 'object')
    ? normalizeRun(res.run) : null
  const preview = (res?.outbound_preview
    && typeof res.outbound_preview === 'object') ? res.outbound_preview : null
  const routing = (res?.routing && typeof res.routing === 'object')
    ? res.routing : null
  const usage = (res?.usage && typeof res.usage === 'object') ? res.usage : null
  const fallbackReason = str(pick(res, ['fallback_reason'], ''))
  return {
    ...body,
    runId: run?.id || null,
    run,
    missing: body.missingEvidence,
    evidence: evidenceList(res?.evidence),
    fallbackReason,
    isFallback: !!fallbackReason || body.generatedBy === 'rule',
    outboundPreview: preview ? {
      text: str(preview.text),
      originalBytes: num(preview.original_bytes),
      sentBytes: num(preview.sent_bytes),
      truncated: !!preview.truncated,
      redactions: asArray(preview.redactions).map((r) => ({
        kind: str(r?.kind), count: num(r?.count) })),
      dataScope: str(preview.data_scope),
      destination: str(preview.destination),
    } : null,
    routing: routing ? {
      tier: str(routing.tier), reason: str(routing.reason),
      maxOutputTokens: num(routing.max_output_tokens),
      timeoutMs: num(routing.timeout_ms), modelId: str(routing.model_id),
    } : null,
    usage: usage ? {
      promptTokens: num(usage.prompt_tokens),
      completionTokens: num(usage.completion_tokens),
      totalTokens: num(usage.total_tokens),
      estimated: !!usage.estimated,
    } : null,
    tools: asArray(res?.tools).map((t) => ({
      name: str(t?.name), description: str(t?.description),
      sideEffect: str(t?.side_effect),
      requiresApproval: !!t?.requires_approval,
      scenes: asArray(t?.scenes).map(String),
    })).filter((t) => t.name),
    proposal: (res?.proposal && typeof res.proposal === 'object')
      ? res.proposal : (run?.proposal || null),
    deduplicated: num(res?.deduplicated),
    // A02 每来源覆盖：total/returned/truncated/error
    coverage: asArray(res?.coverage).map((c) => ({
      source: str(c?.source), total: num(c?.total),
      returned: num(c?.returned), truncated: !!c?.truncated,
      error: str(c?.error),
    })).filter((c) => c.source),
    window: (res?.window && typeof res.window === 'object') ? {
      fromMs: num(res.window.from_ms), toMs: num(res.window.to_ms),
    } : null,
    plan: null,
    raw: res,
  }
}

/** 后端 KnowledgeEntry 正文是 body，不是 content。 */
export function normalizeKnowledge(res) {
  return listOf(res, ['items', 'results', 'entries']).map((it, i) => ({
    id: str(pick(it, ['id'], `kb-${i}`)),
    title: str(pick(it, ['title'], '')),
    body: str(pick(it, ['body'], '')),
    content: str(pick(it, ['body'], '')),
    tags: asArray(pick(it, ['tags'], [])).map(String),
    projectId: str(pick(it, ['project_id'], '')),
    environment: str(pick(it, ['environment'], '')),
    source: str(pick(it, ['source'], '')),
    sourceRef: str(pick(it, ['source_ref'], '')),
    version: num(pick(it, ['version'])),
    verified: !!pick(it, ['verified'], false),
    createdAtMs: pick(it, ['created_at_ms']),
    updatedAtMs: pick(it, ['updated_at_ms']),
    expiresAtMs: pick(it, ['expires_at_ms']),
    raw: it,
  }))
}

/** ai_fusion_model_console：models/routing/budget/usage/outbound_policy。 */
export function normalizeModelConsole(res) {
  const usage = (res?.usage && typeof res.usage === 'object') ? res.usage : {}
  const policy = (res?.outbound_policy
    && typeof res.outbound_policy === 'object') ? res.outbound_policy : null
  const budget = normalizeBudget(pick(res, ['budget']))
  const usageView = {
    todayTokens: num(usage.today_tokens),
    todayCalls: num(usage.today_calls),
    todayByModel: asArray(usage.today_by_model).map((m) => ({
      modelId: str(m?.model_id), tokens: num(m?.tokens),
      calls: num(m?.calls) })),
    last7dTokens: num(usage.last_7d_tokens),
    last7dCalls: num(usage.last_7d_calls),
  }
  const outboundPolicy = policy ? {
    redaction: str(policy.redaction),
    maxBytes: num(policy.max_bytes),
    secretPolicy: str(policy.secret_policy),
    previewCommand: str(policy.preview_command),
  } : null
  return {
    models: listOf(res, ['models']).map((m, i) => ({
      id: str(pick(m, ['id'], `model-${i}`)),
      name: str(pick(m, ['name'], '')) || str(pick(m, ['model'], '')),
      model: str(pick(m, ['model'], '')),
      provider: str(pick(m, ['base_url'], '')),
      hasApiKey: !!pick(m, ['has_api_key'], false),
      stream: !!pick(m, ['stream'], false),
      maxTokens: pick(m, ['max_tokens']),
      contextWindow: pick(m, ['context_window']),
      enabled: null,
    })),
    modelsNote: str(pick(res, ['models_note'], '')),
    routing: asArray(pick(res, ['routing'], [])).map((r) => ({
      taskKind: str(r?.task_kind), complexity: num(r?.complexity),
      evidenceCount: num(r?.evidence_count), tier: str(r?.tier),
      reason: str(r?.reason), maxOutputTokens: num(r?.max_output_tokens),
      timeoutMs: num(r?.timeout_ms), modelId: str(r?.model_id),
    })),
    budget,
    budgetWindow: str(pick(res, ['budget_window'], '')),
    usage: usageView,
    usageRows: [
      { key: '今日 tokens', value: usageView.todayTokens },
      { key: '今日调用', value: usageView.todayCalls },
      { key: '近 7 天 tokens', value: usageView.last7dTokens },
      { key: '近 7 天调用', value: usageView.last7dCalls },
      ...(budget ? [
        { key: '今日预算', value: budget.dailyTokenLimit },
        { key: '今日已用', value: budget.usedToday },
        { key: '今日剩余', value: budget.remainingToday },
        { key: '单次预算', value: budget.perRunTokenLimit },
      ] : []),
    ],
    outboundPolicy,
    dataScope: outboundPolicy ? [
      ...(outboundPolicy.maxBytes
        ? [$t('出站上限 {0} 字节', [outboundPolicy.maxBytes])] : []),
      ...(outboundPolicy.previewCommand
        ? [$t('发送前可经 {0} 预览脱敏结果', [outboundPolicy.previewCommand])]
        : []),
    ] : [],
    privacy: outboundPolicy ? [
      outboundPolicy.redaction, outboundPolicy.secretPolicy,
    ].filter(Boolean) : [],
    toolCatalogCount: num(pick(res, ['tool_catalog_count'])),
    scenes: asArray(pick(res, ['scenes'], [])).map(String),
    raw: res,
  }
}

const RISK_LEVELS = ['low', 'medium', 'high', 'critical']
const SIDE_EFFECTS = ['none', 'read', 'write', 'destructive']

function normalizePlanStep(step, i, context) {
  const s = (typeof step === 'string') ? { title: step }
    : (step && typeof step === 'object') ? step : {}
  const params = (s.params && typeof s.params === 'object' && !Array.isArray(s.params))
    ? s.params
    : (s.args && typeof s.args === 'object' && !Array.isArray(s.args))
      ? s.args : {}
  const verification = (s.verification && typeof s.verification === 'object')
    ? s.verification : {}
  return {
    id: str(s.id) || `step-${i + 1}`,
    order: num(s.order) || i + 1,
    title: str(s.title || s.name || s.action || s.description),
    tool: str(s.tool),
    asset_id: str(s.asset_id ?? s.assetId ?? s.target_id ?? s.target
      ?? context?.asset_ids?.[0] ?? ''),
    resource_id: str(s.resource_id ?? s.resourceId ?? ''),
    params,
    params_hash: str(s.params_hash),
    expected_effect: str(s.expected_effect ?? s.expectedEffect ?? ''),
    risk: RISK_LEVELS.includes(s.risk) ? s.risk : 'low',
    side_effect: SIDE_EFFECTS.includes(s.side_effect) ? s.side_effect : 'read',
    preconditions: asArray(s.preconditions).map(String),
    verification: {
      kind: str(verification.kind) || 'manual',
      description: str(verification.description),
      tool: str(verification.tool),
      params: (verification.params && typeof verification.params === 'object')
        ? verification.params : null,
      expected: str(verification.expected),
      timeout_ms: num(verification.timeout_ms),
    },
    rollback: str(s.rollback),
  }
}

/**
 * 把计划（Proposal 形状 / 通用 {scene,steps} / 步骤数组 / 纯文本逐行）
 * 组装成后端 Proposal 结构。纯文本每行一步，只读、人工验证，不臆造工具。
 */
export function buildProposal(plan, planText = '', context = null) {
  let parsed = plan
  if ((parsed == null || parsed === '') && str(planText).trim()) {
    try { parsed = JSON.parse(planText) } catch { parsed = null }
  }
  let title = ''
  let steps = []
  let meta = {}
  if (Array.isArray(parsed)) {
    steps = parsed
  } else if (parsed && typeof parsed === 'object') {
    meta = parsed
    title = str(parsed.title || parsed.name)
    steps = asArray(parsed.steps || parsed.actions || parsed.tasks)
    if (!steps.length && (parsed.title || parsed.tool)) steps = [parsed]
  }
  if (!steps.length && str(planText).trim()
    && !(parsed && typeof parsed === 'object')) {
    steps = str(planText).split(/\r?\n/).map((l) => l.trim()).filter(Boolean)
    title = steps[0] || ''
  }
  return {
    id: str(meta.id),
    diagnosis_id: str(meta.diagnosis_id ?? meta.diagnosisId ?? ''),
    context_id: str(meta.context_id ?? meta.contextId
      ?? context?.context_id ?? ''),
    title: title || $t('待校验计划'),
    steps: steps.map((s, i) => normalizePlanStep(s, i, context)),
    status: ['draft', 'validated', 'invalidated', 'approved', 'rejected',
      'expired'].includes(meta.status) ? meta.status : 'draft',
    snapshot_revision: str(meta.snapshot_revision ?? meta.snapshotRevision
      ?? context?.snapshot_revision ?? ''),
    created_at_ms: num(meta.created_at_ms) || Date.now(),
    expires_at_ms: num(meta.expires_at_ms),
  }
}

/** ai_fusion_plan_validate 返回 {valid,issues,warnings,requires_approval,…}。 */
export function normalizePlanValidation(res) {
  const issues = asArray(pick(res, ['issues', 'errors'], [])).map(String)
  return {
    valid: pick(res, ['valid'], null),
    errors: issues,
    issues,
    warnings: asArray(pick(res, ['warnings'], [])).map(String),
    requiresApproval: !!pick(res, ['requires_approval'], false),
    maxRisk: str(pick(res, ['max_risk'], '')),
    proposal: (res?.proposal && typeof res.proposal === 'object')
      ? res.proposal : null,
    summary: '',
    raw: res,
  }
}

export const fusionOverview = async () =>
  normalizeOverview(await call('ai_fusion_overview'))
export const fusionIncidentList = async (limit = 50, windowHours = 24) =>
  normalizeIncidentList(await call('ai_fusion_incident_list',
    { limit, windowHours }))
export const fusionIncidents = async (limit = 50) =>
  (await fusionIncidentList(limit)).items
export const fusionDiagnose = async ({ incidentId = null, context = null,
  modelId = null, tierOverride = null } = {}) => {
  const ctx = context ? { ...context,
    evidence_refs: [...asArray(context.evidence_refs)] }
    : buildContext({ scene: 'incident', incidentId })
  if (incidentId != null && String(incidentId) !== ''
    && !ctx.evidence_refs.includes(`incident:${incidentId}`))
    ctx.evidence_refs.push(`incident:${incidentId}`)
  return normalizeDiagnosis(await call('ai_fusion_diagnose',
    { context: ctx, modelId: modelId || null,
      tierOverride: tierOverride || null }))
}
export const fusionRunCreate = async ({ scene = 'incident', title = '',
  assetId = null, asset = null, context = null } = {}) =>
  normalizeRun(await call('ai_fusion_run_create', {
    context: context || buildContext({ scene, asset,
      assetIds: assetId != null ? [assetId] : [] }),
    title: title || null,
  }))
export const fusionRuns = async (limit = 50, status = null) =>
  listOf(await call('ai_fusion_run_list', { status: status || null, limit }),
    ['items', 'runs']).map(normalizeRun)
export const fusionRunGet = async (runId, afterSeq = null) =>
  normalizeRun(await call('ai_fusion_run_get',
    { runId: String(runId), afterSeq: afterSeq ?? null }))
export const fusionKnowledgeSearch = async (query, limit = 30,
  { projectId = null, environment = null } = {}) =>
  normalizeKnowledge(await call('ai_fusion_knowledge_search',
    { query: String(query || ''), projectId, environment, limit }))
export const fusionKnowledgeAdd = async ({ title, body = null, content = null,
  tags = [], assetId = null, projectId = '', environment = '',
  source = 'note', sourceRef = '' } = {}) => {
  const entry = {
    id: '', title: str(title), body: str(body ?? content ?? ''),
    tags: asArray(tags).map(String), project_id: str(projectId),
    environment: str(environment), source: str(source) || 'note',
    source_ref: str(sourceRef) || (assetId != null ? `asset:${assetId}` : ''),
    version: 1, verified: false,
    created_at_ms: 0, updated_at_ms: 0, expires_at_ms: 0,
  }
  return normalizeKnowledge([await call('ai_fusion_knowledge_add', { entry })])[0]
}
export const fusionModelConsole = async () =>
  normalizeModelConsole(await call('ai_fusion_model_console'))
export const fusionPlanValidate = async (plan, planText = '', context = null) => {
  const ctx = context || buildContext({
    scene: str(plan?.scene) || 'incident',
    assetIds: asArray(plan?.asset_ids ?? plan?.assetIds),
    scope: 'propose',
  })
  return normalizePlanValidation(await call('ai_fusion_plan_validate',
    { context: ctx, proposal: buildProposal(plan, planText, ctx) }))
}

export const fusionPlanExecute = async (runId, proposal = null,
  confirmedStepIds = [], approvalNote = '') =>
  call('ai_fusion_plan_execute', { runId: String(runId),
    proposal: proposal || null,
    confirmedStepIds: asArray(confirmedStepIds).map(String),
    approvalNote: approvalNote || null })

// A04 证据跳转定位：类型化源引用经事件+待消费槽传给目标页
// （审计/任务面板），目标页按行 ID 定位高亮，缺失时说明已过期。
export const SOURCE_LOCATE_EVENT = 'lmdesk:locate-source'
let pendingSourceLocate = null
export function requestSourceLocate(sourceRef) {
  if (!sourceRef?.source || !sourceRef?.id) return false
  pendingSourceLocate = { ...sourceRef }
  if (typeof dispatchEvent !== 'undefined'
    && typeof CustomEvent !== 'undefined')
    dispatchEvent(new CustomEvent(SOURCE_LOCATE_EVENT,
      { detail: pendingSourceLocate }))
  return true
}
export function consumeSourceLocate(source) {
  if (!pendingSourceLocate || pendingSourceLocate.source !== source)
    return null
  const ref = pendingSourceLocate
  pendingSourceLocate = null
  return ref
}
export function peekSourceLocate() { return pendingSourceLocate }

export const errText = (e) => String(e?.message || e || '')
export const fmtTime = (ms) => {
  const n = Number(ms)
  if (!n) return '—'
  const d = new Date(n)
  return Number.isNaN(d.getTime()) ? '—'
    : d.toLocaleString(undefined, { hour12: false })
}
