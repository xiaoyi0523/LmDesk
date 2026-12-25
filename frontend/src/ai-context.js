// 类型化 AI 上下文（ContextEnvelope v1）：场景问 AI 不再只传一段文本，
// 而是保留真实 asset_id、选中对象、时间范围、证据快照与权限范围。
// 旧入口 {text, scene, assetName, at} 仍可读（normalize 兼容迁移，
// asset_id 缺失时如实为空、绝不按名称猜连接）。权限恒为只读/预填：
// payload 里任何 allow_write=true 都不采信，写操作仍走既有审批链。
import { t as $t } from './locales/index.js'

export const AI_ASK_KEY = 'lmdesk-ai-ask'
export const AI_CONTEXT_VERSION = 1
export const AI_ASK_TTL_MS = 5 * 60 * 1000

const SELECTION_KEYS = ['db', 'schema', 'table', 'query_id', 'shell_id',
  'path', 'scan_id', 'container_id', 'task_id', 'run_id', 'incident_id',
  'redis_db', 'obj_kind']
const str = (v, max = 512) => v == null ? '' : String(v).slice(0, max)
const numOrNull = (v) => {
  const n = Number(v)
  return v != null && v !== '' && Number.isFinite(n) ? n : null
}

/** 证据快照归一：封顶条数与单条长度，只留可跳转的引用字段。 */
export function normalizeEvidence(list) {
  if (!Array.isArray(list)) return []
  return list.slice(0, 20).map((e, i) => ({
    id: str(e?.id || `evidence-${i + 1}`, 128),
    kind: str(e?.kind || 'note', 64),
    ts_ms: numOrNull(e?.ts_ms ?? e?.tsMs),
    title: str(e?.title || e?.label || '', 300),
    detail: str(e?.detail || e?.evidence || '', 500),
    source_ref: str(e?.source_ref ?? e?.sourceRef ?? '', 256),
  })).filter((e) => e.title || e.detail || e.source_ref)
}

export function normalizeSelection(sel) {
  const out = {}
  if (!sel || typeof sel !== 'object') return out
  // 兼容 camelCase 旧字段（taskId/containerId/queryId/shellId/scanId）
  const alias = { taskId: 'task_id', runId: 'run_id', queryId: 'query_id',
    shellId: 'shell_id', scanId: 'scan_id', containerId: 'container_id',
    incidentId: 'incident_id' }
  for (const [k, v] of Object.entries(sel)) {
    const key = alias[k] || k
    if (SELECTION_KEYS.includes(key) && v != null && String(v) !== '')
      out[key] = str(v, 512)
  }
  return out
}

export function normalizeTimeRange(range) {
  if (!range || typeof range !== 'object') return null
  const from = numOrNull(range.from_ms ?? range.fromMs ?? range.from)
  const to = numOrNull(range.to_ms ?? range.toMs ?? range.to)
  if (from == null && to == null) return null
  // 起止颠倒时交换，不生成负窗口误导模型
  return from != null && to != null && from > to
    ? { from_ms: to, to_ms: from } : { from_ms: from, to_ms: to }
}

/** 快照修订号：由目标+选中+证据内容确定性派生，内容变则号变，
 *  落点可据此判断上下文是否已过期（不冒充后端资源版本）。 */
export function contextRevision(ctx) {
  const seed = JSON.stringify([ctx.asset_id, ctx.selection,
    ctx.time_range, ctx.evidence.map((e) => [e.id, e.ts_ms, e.title, e.detail])])
  let hash = 0xcbf29ce484222325n
  for (const byte of new TextEncoder().encode(seed)) {
    hash ^= BigInt(byte)
    hash = (hash * 0x100000001b3n) & 0xffffffffffffffffn
  }
  return hash.toString(16).padStart(16, '0')
}

let seq = 0
/** 构造并校验上下文信封；input 可为新形状或旧 {text,scene,assetName}。 */
export function buildAiContext(input = {}) {
  const raw = input?.context && typeof input.context === 'object'
    ? { ...input.context, ...input, context: undefined } : input
  const asset = raw.asset && typeof raw.asset === 'object' ? raw.asset : null
  const ctx = {
    version: AI_CONTEXT_VERSION,
    context_id: str(raw.context_id || raw.contextId
      || `ctx-${Date.now().toString(36)}-${(++seq).toString(36)}`, 128),
    scene: str(raw.scene || 'general', 64),
    text: str(raw.text || raw.question || '', 8000),
    // 融合中心 ContextEnvelope 用 asset_ids 数组，取首个为目标连接
    asset_id: str(raw.asset_id ?? raw.assetId
      ?? (Array.isArray(raw.asset_ids) ? raw.asset_ids[0] : null)
      ?? asset?.raw?.id ?? asset?.id ?? '', 128),
    asset_name: str(raw.asset_name ?? raw.assetName ?? asset?.name ?? '', 256),
    asset_kind: str(raw.asset_kind ?? raw.assetKind
      ?? asset?.raw?.kind ?? asset?.type ?? asset?.kind ?? '', 64),
    environment: str(raw.environment ?? raw.env
      ?? asset?.raw?.extra?.config?.env ?? asset?.extra?.config?.env ?? '', 64),
    selection: normalizeSelection(raw.selection || raw.target),
    time_range: normalizeTimeRange(raw.time_range || raw.timeRange),
    evidence: normalizeEvidence(raw.evidence
      || (Array.isArray(raw.evidence_refs)
        ? raw.evidence_refs.map((r) => ({ id: String(r), title: String(r) }))
        : [])),
    // 权限：只认 read_only / prefill 两档，allow_write 恒 false
    consent: {
      scope: raw.consent?.scope === 'read_only' ? 'read_only' : 'prefill',
      allow_write: false,
    },
    at: numOrNull(raw.at) || Date.now(),
  }
  ctx.snapshot_revision = contextRevision(ctx)
  return ctx
}

/** 读取任意来源的上下文（旧文本形状自动迁移）；无有效内容返回 null。 */
export function normalizeAiContext(raw) {
  if (!raw || typeof raw !== 'object') return null
  const ctx = buildAiContext(raw)
  if (!ctx.text && !ctx.asset_id && !ctx.evidence.length
    && !Object.keys(ctx.selection).length) return null
  return ctx
}

/** 意图 -> 上下文：target 的 assetId/db/table/taskId/containerId 等
 *  选中对象与 payload.context/evidence/timeRange 一并保留。 */
export function contextFromIntent(intent, asset = null) {
  const t = intent?.target || {}
  const p = intent?.payload || {}
  return buildAiContext({
    ...(p.context || {}),
    text: p.text || p.question || p.context?.text || '',
    scene: p.scene || intent?.source?.module || 'intent',
    asset_id: t.assetId || p.context?.asset_id || p.context?.asset_ids?.[0] || '',
    asset,
    asset_name: asset?.name || p.context?.asset_name || '',
    selection: { ...(p.context?.selection || {}), db: t.db, schema: t.schema,
      table: t.table, task_id: t.taskId, run_id: t.runId,
      container_id: t.containerId, scan_id: t.scanId,
      shell_id: t.shellId, path: t.path },
    time_range: p.timeRange || p.context?.time_range,
    evidence: p.evidence || p.context?.evidence,
    consent: p.context?.consent,
  })
}

const defaultStorage = () => {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}

/** 写预填信封（兼容旧 key，旧读者仍能读到 text/scene/assetName/at）。 */
export function storeAiAsk(ctx, { storage = defaultStorage() } = {}) {
  const env = buildAiContext(ctx)
  try {
    storage?.setItem(AI_ASK_KEY, JSON.stringify({
      ...env, assetName: env.asset_name }))
    return env
  } catch { return env }
}

/** 取走预填信封（取走即删）；过期或损坏返回 null，不静默用旧上下文。 */
export function takeAiAsk({ storage = defaultStorage(), now = Date.now() } = {}) {
  try {
    const raw = storage?.getItem(AI_ASK_KEY)
    if (!raw) return null
    storage.removeItem(AI_ASK_KEY)
    const ctx = normalizeAiContext(JSON.parse(raw))
    if (!ctx || now - ctx.at > AI_ASK_TTL_MS) return null
    return ctx
  } catch { return null }
}

/** 给模型的结构化上下文摘要：事实字段原样列出，权限边界明示。 */
export function aiContextSummary(ctx) {
  if (!ctx) return ''
  const lines = [$t('场景上下文（类型化信封 v{0}，修订 {1}）：',
    [ctx.version, ctx.snapshot_revision])]
  if (ctx.asset_id || ctx.asset_name)
    lines.push($t('目标连接：{0}（asset_id={1}，类型 {2}{3}）',
      [ctx.asset_name || $t('未命名'), ctx.asset_id || $t('未知'),
        ctx.asset_kind || $t('未知'),
        ctx.environment ? $t('，环境 {0}', [ctx.environment]) : '']))
  const sel = Object.entries(ctx.selection || {})
  if (sel.length)
    lines.push($t('选中对象：{0}', [sel.map(([k, v]) => `${k}=${v}`).join('，')]))
  if (ctx.time_range)
    lines.push($t('时间范围：{0} ~ {1}', [
      ctx.time_range.from_ms ? new Date(ctx.time_range.from_ms).toISOString() : $t('不限'),
      ctx.time_range.to_ms ? new Date(ctx.time_range.to_ms).toISOString() : $t('不限')]))
  for (const e of ctx.evidence || [])
    lines.push($t('证据 [{0}] {1}：{2}{3}', [e.id, e.kind,
      e.title || e.detail, e.source_ref ? `（source_ref=${e.source_ref}）` : '']))
  lines.push(ctx.consent?.scope === 'read_only'
    ? $t('权限范围：只读诊断；不要执行或声称已执行任何写操作。')
    : $t('权限范围：仅预填/建议；写操作须经应用内审批，不要直接执行。'))
  return lines.join('\n')
}
