// 场景意图协议（阶段 0 地基）：跨模块跳转统一成 SceneIntent，
// 替代散落的 detail 袋子。旧事件（db-nav/fill-sql/ssh-action）保留兼容，
// 新链路一律发意图，由路由器按目标状态选三通道：
//   1. 已挂载：lmdesk:intent 事件 + 回执 ack（防多视图重复消费）；
//   2. 未挂载：pending 写统一 key lmdesk-pending-intent（60 秒过期、
//      按 assetId+kind 匹配、取走即删），同时打开目标标签/面板，
//      视图挂载后 takePendingIntent 取走；
//   3. hash 同步：能表达成 hash 的意图同步写 hash（库表/监控/任务），
//      命令/SQL/草稿等敏感 payload 绝不进 hash，只走 pending。
// mode 三级：prefill 只填不执行（默认）/ execute 只读直达 /
// confirm-execute 写或危险动作须统一确认。AI 发出的意图永远不能是
// execute（AI 不自授权），路由器强制降为 prefill。
import { t as $t } from './locales/index.js'
import { hashConn, hashMonitor, hashSchedule, hashAgent, hashSetting } from './app-route.js'
import { normalizeTrace } from './api/trace-chain.js'
import { buildAiContext } from './ai-context.js'

export const INTENT_KINDS = [
  'open-conn', 'open-table', 'open-query', 'open-designer', 'open-er',
  'open-terminal', 'open-files', 'open-monitor', 'open-automation-draft',
  'open-run', 'retry-run', 'ask-ai', 'open-tunnel', 'open-transfer',
  'open-settings', 'edit-conn', 'open-ai-fusion',
]
export const INTENT_MODES = ['prefill', 'execute', 'confirm-execute']
export const PENDING_INTENT_KEY = 'lmdesk-pending-intent'
export const PENDING_DRAFT_KEY = 'lmdesk-pending-draft'
export const INTENT_TTL_MS = 60000

let seq = 0
const genId = () => `intent-${Date.now().toString(36)}-${(++seq).toString(36)}-${
  Math.random().toString(36).slice(2, 8)}`

const isAiSource = (source) => ['ai', 'agent', 'llm'].includes(
  String(source?.module || '').toLowerCase())

/** 构造并校验意图；非法 kind/mode 抛错，不静默生成假意图。 */
export function createIntent(input = {}) {
  const kind = input.kind
  if (!INTENT_KINDS.includes(kind)) throw new Error($t("未知意图 kind：{0}", [kind]))
  let mode = input.mode || 'prefill'
  if (!INTENT_MODES.includes(mode)) throw new Error($t("未知意图 mode：{0}", [mode]))
  const source = {
    module: String(input.source?.module || 'unknown'),
    label: String(input.source?.label || ''),
    // 来源返回信息：落点可据此一键回来源（hash 或标签 id），不关来源标签
    returnHash: input.source?.returnHash || null,
    returnAssetId: input.source?.returnAssetId ?? null,
    // 可追溯来源引用（incident/run/asset/revision）：随意图全链路传递，
    // 落点据此点回原始记录；只存 id 类字段，不进 hash。
    trace: normalizeTrace(input.source?.trace ?? input.payload?.trace),
  }
  if (isAiSource(source) && mode === 'execute') mode = 'prefill'
  const target = { ...(input.target || {}) }
  if (target.assetId != null) target.assetId = String(target.assetId)
  const intent = {
    id: input.id || genId(),
    kind, source, target,
    payload: { ...(input.payload || {}) },
    mode,
    createdAt: Number(input.createdAt) || Date.now(),
  }
  // ask-ai 携带类型化上下文信封（asset_id/选中/时间/证据/权限），
  // 与 payload.text 并存兼容旧消费方；信封不进 hash。
  if (kind === 'ask-ai' || input.payload?.context || input.context) {
    intent.context = buildAiContext({
      ...(input.context || {}), ...(input.payload?.context || {}),
      text: input.payload?.text || input.payload?.question
        || input.context?.text || '',
      scene: input.payload?.scene || source.module,
      asset_id: target.assetId || input.context?.asset_id
        || input.context?.asset_ids?.[0]
        || input.payload?.context?.asset_ids?.[0] || '',
      selection: { db: target.db, schema: target.schema, table: target.table,
        task_id: target.taskId, run_id: target.runId,
        container_id: target.containerId, scan_id: target.scanId,
        shell_id: target.shellId, path: target.path,
        ...(input.context?.selection || {}),
        ...(input.payload?.context?.selection || {}) },
      time_range: input.payload?.timeRange || input.context?.time_range,
      evidence: input.payload?.evidence || input.context?.evidence,
    })
  }
  return intent
}

export const intentExpired = (intent, now = Date.now()) =>
  !intent || now - Number(intent.createdAt || 0) > INTENT_TTL_MS

/** 意图是否命中某个消费方（kind 在其清单内且 assetId 一致；
 *  意图无 assetId 时只按 kind 匹配，如自动化草稿/问 AI）。 */
export function intentMatches(intent, { assetId = null, kinds = null } = {}) {
  if (!intent) return false
  if (kinds && !kinds.includes(intent.kind)) return false
  const want = intent.target?.assetId
  if (want == null || want === '') return true
  if (assetId == null) return false
  return String(want) === String(assetId)
}

/** 可同步进 hash 的意图 -> hash；敏感 payload（command/sql/draft）
 *  永不进 hash，无安全表达的 kind 返回 null。 */
export function hashForIntent(intent) {
  const t = intent?.target || {}
  switch (intent?.kind) {
    case 'open-conn':
    case 'open-table':
    case 'open-query':
    case 'open-designer':
    case 'open-er':
    case 'open-terminal':
    case 'open-files':
      if (t.assetId == null || t.assetId === '') return null
      return hashConn(t.assetId, t.table
        ? { view: 'data', db: t.db || null, schema: t.schema || null, table: t.table }
        : null)
    case 'open-monitor':
      return hashMonitor(t.monitorSourceId || 'local', t.monitorTab || 'overview')
    case 'open-automation-draft':
    case 'open-run':
    case 'retry-run':
      return hashSchedule(t.taskId || null)
    case 'ask-ai':
      return hashAgent()
    case 'open-settings':
      return hashSetting(t.settingPage, t.settingRow)
    default:
      return null
  }
}

// ---------- pending 通道（统一 key，多条并存不互覆） ----------
const defaultStorage = () => {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}
function readPending(storage) {
  try {
    const raw = storage?.getItem(PENDING_INTENT_KEY)
    const list = raw ? JSON.parse(raw) : []
    return Array.isArray(list) ? list : []
  } catch { return [] }
}
function writePending(storage, list) {
  try {
    if (list.length) storage?.setItem(PENDING_INTENT_KEY, JSON.stringify(list))
    else storage?.removeItem(PENDING_INTENT_KEY)
  } catch { /* 存储不可用时 pending 失效，路由器靠超时提示兜底 */ }
}
/** 写 pending（同 id 覆盖、过期条目顺带清理），返回是否落盘。 */
export function setPendingIntent(intent, { storage = defaultStorage(), now = Date.now() } = {}) {
  if (!storage || !intent) return false
  const list = readPending(storage)
    .filter((i) => i && i.id !== intent.id && !intentExpired(i, now))
  list.push(intent)
  writePending(storage, list.slice(-20))
  return true
}
/** 按 assetId+kind 取走一条 pending（取走即删）；过期条目清理后不返回。 */
export function takePendingIntent(match = {}, { storage = defaultStorage(), now = Date.now() } = {}) {
  if (!storage) return null
  const list = readPending(storage)
  const alive = list.filter((i) => i && !intentExpired(i, now))
  const idx = alive.findIndex((i) => intentMatches(i, match))
  const hit = idx >= 0 ? alive[idx] : null
  const rest = idx >= 0 ? alive.filter((_, i) => i !== idx) : alive
  if (rest.length !== list.length) writePending(storage, rest)
  return hit
}
export function clearPendingIntent(id, { storage = defaultStorage() } = {}) {
  if (!storage) return
  writePending(storage, readPending(storage).filter((i) => i?.id !== id))
}
export function pendingIntents({ storage = defaultStorage(), now = Date.now() } = {}) {
  return readPending(storage).filter((i) => i && !intentExpired(i, now))
}

// ---------- 消费回执去重 ----------
const consumedIds = new Set()
export function markIntentConsumed(id) {
  if (!id) return false
  if (consumedIds.has(id)) return false
  consumedIds.add(id)
  if (consumedIds.size > 200) consumedIds.delete(consumedIds.values().next().value)
  return true
}
export const intentConsumed = (id) => consumedIds.has(id)
/** 仅测试用：清去重集。 */
export function resetIntentConsumed() { consumedIds.clear() }

// ---------- 自动化外部预填草稿通道（pending-draft） ----------
/** 外部草稿一律停用未授权：enabled=false、剥离预授权标记，
 *  保存/启用只能由用户在编辑器里确认。 */
export function sanitizeExternalDraft(draft) {
  if (!draft || typeof draft !== 'object') return null
  const clean = JSON.parse(JSON.stringify(draft))
  clean.enabled = false
  clean.authorized = false
  clean.autoExecute = false
  const spec = clean.payload?.spec
  if (spec && typeof spec === 'object') {
    for (const step of spec.steps || []) {
      if (step?.config && typeof step.config === 'object') {
        delete step.config.preauthorized
        delete step.config.pre_authorized
      }
    }
  }
  return clean
}
export function setPendingDraft(draft, { storage = defaultStorage(), now = Date.now() } = {}) {
  const clean = sanitizeExternalDraft(draft)
  if (!storage || !clean) return false
  try {
    storage.setItem(PENDING_DRAFT_KEY, JSON.stringify({ draft: clean, at: now }))
    return true
  } catch { return false }
}
export function takePendingDraft({ storage = defaultStorage(), now = Date.now() } = {}) {
  if (!storage) return null
  try {
    const raw = storage.getItem(PENDING_DRAFT_KEY)
    if (!raw) return null
    const { draft, at } = JSON.parse(raw)
    storage.removeItem(PENDING_DRAFT_KEY)
    if (!draft || now - Number(at || 0) > INTENT_TTL_MS) return null
    return sanitizeExternalDraft(draft)
  } catch { return null }
}

// ---------- 路由器 ----------
/**
 * deps 注入（便于单测与壳层接线）：
 * - emit(intent): 已挂载通道派发，消费方 ack 后返回 true
 * - openTarget(intent): 打开目标标签/面板（未挂载时）
 * - assetExists(assetId): 目标连接是否存在（undefined=不校验）
 * - setHash(hash): hash 同步
 * - toast(text): 兜底提示
 * - storage / now / setTimer(fn,ms): pending 存储与超时兜底
 */
export function createIntentRouter(deps = {}) {
  const storage = deps.storage !== undefined ? deps.storage : defaultStorage()
  const now = deps.now || (() => Date.now())
  const toast = deps.toast || (() => {})
  const setTimer = deps.setTimer || ((fn, ms) => setTimeout(fn, ms))

  function dispatch(input) {
    let intent
    try { intent = createIntent(input) } catch (e) {
      toast(String(e?.message || e)); return { status: 'invalid', error: e }
    }
    if (intentExpired(intent, now())) {
      toast($t('该跳转已过期，请重新触发'))
      return { status: 'expired', intent }
    }
    if (intentConsumed(intent.id)) return { status: 'duplicate', intent }
    const assetId = intent.target?.assetId
    if (assetId != null && assetId !== '' && deps.assetExists
        && deps.assetExists(assetId) === false) {
      toast($t('目标连接已不存在，已回到连接列表'))
      deps.setHash?.('#/list')
      deps.onMissingTarget?.(intent)
      return { status: 'missing-target', intent }
    }
    // 阶段 3：来源轨迹先于 hash 同步记录（returnHash 是派发前页面，
    // 不是落点）；使用习惯学习 + confirm-execute 落审计钩子由壳层注入。
    recordIntentSource(intent, { storage, now: now() })
    const hash = hashForIntent(intent)
    if (hash) deps.setHash?.(hash)
    deps.onDispatch?.(intent)
    if (intent.mode === 'confirm-execute') deps.onConfirmExecute?.(intent)
    // 通道 1：已挂载事件 + 回执
    if (deps.emit?.(intent)) {
      markIntentConsumed(intent.id)
      clearPendingIntent(intent.id, { storage })
      return { status: 'mounted', intent }
    }
    // 通道 2：pending + 打开目标；打开后同步再试一次已挂载通道
    setPendingIntent(intent, { storage, now: now() })
    deps.openTarget?.(intent)
    if (deps.emit?.(intent)) {
      markIntentConsumed(intent.id)
      clearPendingIntent(intent.id, { storage })
      return { status: 'mounted-after-open', intent }
    }
    // 超时兜底：pending 到期仍无人消费则提示手动入口，不静默失败
    setTimer(() => {
      if (intentConsumed(intent.id)) return
      const still = pendingIntents({ storage, now: now() })
        .some((i) => i.id === intent.id)
      if (!still && !intentExpired(intent, now())) return
      clearPendingIntent(intent.id, { storage })
      toast($t('目标页面加载超时，可从连接列表或自动化中心手动打开'))
      deps.onTimeout?.(intent)
    }, INTENT_TTL_MS)
    return { status: 'pending', intent }
  }

  /** 视图挂载后取 pending 并消费（去重：同 id 只消费一次）。 */
  function consumePending(match, handler) {
    const intent = takePendingIntent(match, { storage, now: now() })
    if (!intent) return null
    if (!markIntentConsumed(intent.id)) return null
    handler?.(intent)
    return intent
  }

  /** 已挂载事件消费辅助：匹配且未消费过才处理，返回是否已回执。 */
  function consumeMounted(intent, match, handler) {
    if (!intentMatches(intent, match)) return false
    if (intentExpired(intent, now())) return false
    if (!markIntentConsumed(intent.id)) return false
    clearPendingIntent(intent.id, { storage })
    handler?.(intent)
    return true
  }

  /** 来源返回：跳回来源 hash（不关当前标签）。 */
  function returnToSource(intent) {
    const back = intent?.source?.returnHash
    if (back) { deps.setHash?.(back); return true }
    return false
  }

  return { dispatch, consumePending, consumeMounted, returnToSource }
}

/** 浏览器默认 emit：派发 lmdesk:intent，消费方在 detail.ack() 回执。
 *  detail.intent 为意图本体；ack 可重复调用，只认第一次。 */
export function emitIntentEvent(intent) {
  if (typeof dispatchEvent !== 'function' || typeof CustomEvent !== 'function')
    return false
  let acked = false
  dispatchEvent(new CustomEvent('lmdesk:intent', {
    detail: { intent, ack: () => { acked = true } },
  }))
  return acked
}

// ---------- 来源轨迹（阶段 3 来源返回面包屑） ----------
export const INTENT_SOURCE_KEY = 'lmdesk-intent-source'
/** 记录最近一次意图来源；returnHash 缺省用当前 hash（派发前页面）。 */
export function recordIntentSource(intent, { storage = defaultStorage(),
  now = Date.now(), currentHash = null } = {}) {
  if (!storage || !intent?.source?.label) return null
  const back = intent.source.returnHash || currentHash
    || (typeof location !== 'undefined' ? location.hash : '')
  const entry = { module: intent.source.module,
    label: intent.source.label, kind: intent.kind,
    returnHash: back || '', at: now,
    trace: normalizeTrace(intent.source.trace) }
  try { storage.setItem(INTENT_SOURCE_KEY, JSON.stringify(entry)) }
  catch { return null }
  return entry
}
export function lastIntentSource({ storage = defaultStorage(),
  now = Date.now(), maxAgeMs = 10 * 60 * 1000 } = {}) {
  try {
    const entry = JSON.parse(storage?.getItem(INTENT_SOURCE_KEY) || 'null')
    if (!entry?.label || now - Number(entry.at || 0) > maxAgeMs) return null
    return entry
  } catch { return null }
}
export function clearIntentSource({ storage = defaultStorage() } = {}) {
  try { storage?.removeItem(INTENT_SOURCE_KEY) } catch {}
}

// ---------- 全局路由器（壳层启动时注册，各模块只发意图） ----------
let globalRouter = null
export function registerIntentRouter(router) { globalRouter = router }
export function dispatchSceneIntent(input) {
  if (globalRouter) return globalRouter.dispatch(input)
  // 壳层未注册（浏览器预览/单测）：退化为已挂载事件 + pending，
  // 不静默丢弃意图。
  const intent = createIntent(input)
  if (emitIntentEvent(intent)) {
    markIntentConsumed(intent.id)
    return { status: 'mounted', intent }
  }
  setPendingIntent(intent)
  return { status: 'pending', intent }
}
