// 长按拖到 AI 输入框：左侧连接树（连接/数据库/数据表/Redis 库/
// Docker 容器·镜像·卷·网络/终端等）长按起拖，落进聊天输入框后
// 变成带类型化上下文的引用 chip，用户只需补一句要 AI 干什么。
// 载荷只带真实标识（asset_id + selection），不带连接凭证；
// 写操作仍走既有审批链，拖拽本身不授权任何执行。
import { t as $t } from '../locales/index.js'

export const AI_DROP_EVENT = 'lmdesk:ai-drop'
export const AI_DRAG_LONG_PRESS_MS = 320

const TERMINAL_TYPES = ['SSH', 'SSH隧道', 'Telnet', '串口', '本地终端', 'Serial', 'Local terminal']

/** 连接本身的引用类别（按类型分，终端/Redis/Docker 与数据库分开说清）。 */
export function assetRefKind(asset) {
  const type = asset?.type || asset?.kind || ''
  if (TERMINAL_TYPES.includes(type)) return 'terminal'
  if (type === 'Redis' || type === 'redis') return 'redis'
  if (type === 'Docker' || type === 'docker') return 'docker'
  if (type === 'SFTP' || type === 'FTP') return 'files'
  return 'connection'
}

const KIND_LABEL = {
  connection: '连接', terminal: '终端', redis: 'Redis', docker: 'Docker',
  files: '文件连接', database: '数据库', schema: '模式', category: '分类',
  table: '数据表', view: '视图', collection: '集合', index: '索引',
  query: '查询', routine: '存储过程/函数', 'redis-db': 'Redis 库',
  container: '容器', image: '镜像', volume: '数据卷', network: '网络',
}
export const dragKindLabel = (kind) => $t(KIND_LABEL[kind] || '连接')

/**
 * 连接树行 -> 拖拽载荷。row 为 tree-rows 的行（asset/db/cat/obj/tnode），
 * asset 为所属连接，icon/color 由调用方按行或类型给出。
 * 分组行、加载行返回 null（不可拖）。
 */
export function dragPayloadFromRow(row, asset, { icon = '', color = '' } = {}) {
  if (!row || !asset?.id || row.kind === 'group') return null
  const base = {
    asset_id: String(asset.raw?.id ?? asset.id),
    asset_name: asset.name || '',
    asset_type: asset.type || asset.kind || '',
    icon: icon || row.icon || 'mdi-database',
    color: color || row.color || '',
    selection: {},
    detail: '',
  }
  const nav = row.nav || {}
  if (row.kind === 'asset') {
    const kind = assetRefKind(asset)
    return { ...base, kind, label: asset.name || '',
      sub: kind === 'redis' || kind === 'docker' ? '' : (asset.type || '') }
  }
  if (row.kind === 'db') {
    return { ...base, kind: 'database', label: row.db,
      sub: asset.name || '', selection: { db: row.db } }
  }
  if (row.kind === 'cat') {
    const cat = row.cat?.label || row.catLabel || ''
    return { ...base, kind: 'category', label: cat,
      sub: [row.db, asset.name].filter(Boolean).join(' · '),
      selection: { db: row.db }, detail: cat }
  }
  if (row.kind === 'obj') {
    const kind = row.objKind || 'table'
    return { ...base, kind, label: row.name,
      sub: [row.db, asset.name].filter(Boolean).join(' · '),
      selection: { db: row.db, table: row.name, obj_kind: kind } }
  }
  if (row.kind === 'tnode') {
    if (!row.label || String(row.key || '').startsWith('loading:')) return null
    const sub = asset.name || ''
    if (nav.dockerContainer != null)
      return { ...base, kind: 'container', label: row.label, sub,
        selection: { container_id: String(nav.dockerContainer) } }
    if (nav.dockerImage != null)
      return { ...base, kind: 'image', label: row.label, sub,
        selection: { path: String(nav.dockerImage), obj_kind: 'image' } }
    if (nav.dockerVolume != null)
      return { ...base, kind: 'volume', label: row.label, sub,
        selection: { path: String(nav.dockerVolume), obj_kind: 'volume' } }
    if (nav.dockerNetwork != null)
      return { ...base, kind: 'network', label: row.label, sub,
        selection: { path: String(nav.dockerNetwork), obj_kind: 'network' } }
    if (nav.redisDb != null)
      return { ...base, kind: 'redis-db', label: row.label, sub,
        selection: { db: 'db' + nav.redisDb, redis_db: String(nav.redisDb) } }
    if (nav.table) {
      const kind = nav.objKind || row.objKind || 'table'
      return { ...base, kind, label: nav.table,
        sub: [nav.db, nav.schema, asset.name].filter(Boolean).join(' · '),
        selection: { db: nav.db, schema: nav.schema, table: nav.table, obj_kind: kind } }
    }
    if (nav.cat)
      return { ...base, kind: 'category', label: nav.cat,
        sub: [nav.db, nav.schema, asset.name].filter(Boolean).join(' · '),
        selection: { db: nav.db, schema: nav.schema }, detail: nav.cat }
    if (nav.schema)
      return { ...base, kind: 'schema', label: nav.schema,
        sub: [nav.db, asset.name].filter(Boolean).join(' · '),
        selection: { db: nav.db, schema: nav.schema } }
    if (nav.db)
      return { ...base, kind: 'database', label: nav.db, sub,
        selection: { db: nav.db } }
    if (nav.dockerCat)
      return { ...base, kind: 'category', label: row.label, sub, detail: row.label }
    return { ...base, kind: assetRefKind(asset), label: row.label, sub }
  }
  return null
}

/** 同一对象重复拖入只留一份 chip。 */
export function dragRefKey(p) {
  const s = p?.selection || {}
  return [p?.asset_id, p?.kind, s.db, s.schema, s.table, s.container_id,
    s.redis_db, s.path, p?.label].filter(Boolean).join('|')
}

// 输入框未挂载时（在连接标签页里拖）先排队，App 切回首页后由
// LLMWindow 挂载时取走，不丢引用。
// 引用 chip 跨页保留：切到连接标签页再回首页不丢（内存态，重启不恢复）
let savedRefs = []
export const loadDropRefs = () => savedRefs
export const saveDropRefs = (refs) => { savedRefs = refs }
const queued = []
export function queueAiDrop(payload) { if (payload) queued.push(payload) }
export function takeQueuedAiDrops() { return queued.splice(0, queued.length) }
export const hasQueuedAiDrops = () => queued.length > 0

/**
 * 长按拖拽控制器（pointer 事件，桌面 WebView 通用）：
 * 按住 320ms 起拖（此前移动超 8px 视为滚动/点选，取消），
 * 幽灵 chip 跟随指针，悬停 [data-ai-drop] 高亮，松开落入派发
 * AI_DROP_EVENT；落空走 onMiss（App 决定是否切首页排队）。
 * 起拖后吞掉随后的 click，避免拖完又把行点开。
 */
export function startAiDrag(event, payload, { onMiss = null } = {}) {
  if (!payload || event.button !== 0 || typeof document === 'undefined') return
  const startX = event.clientX, startY = event.clientY
  let armed = false, ghost = null, hot = null, done = false

  const setHot = (el) => {
    if (hot === el) return
    hot?.classList.remove('ai-drop-hot')
    hot = el
    hot?.classList.add('ai-drop-hot')
  }
  const moveGhost = (x, y) => {
    if (ghost) ghost.style.transform = `translate(${x + 14}px, ${y + 14}px)`
  }
  const cleanup = () => {
    done = true
    clearTimeout(timer)
    ghost?.remove(); ghost = null
    setHot(null)
    document.body.classList.remove('ai-dragging')
    window.removeEventListener('pointermove', onMove, true)
    window.removeEventListener('pointerup', onUp, true)
    window.removeEventListener('pointercancel', onCancel, true)
    window.removeEventListener('keydown', onKey, true)
  }
  const suppressClick = () => {
    const eat = (e) => { e.preventDefault(); e.stopPropagation() }
    window.addEventListener('click', eat, { capture: true, once: true })
    setTimeout(() => window.removeEventListener('click', eat, true), 350)
  }
  const arm = () => {
    armed = true
    ghost = document.createElement('div')
    ghost.className = 'ai-drag-ghost'
    const ico = document.createElement('span')
    ico.className = 'mdi ' + (payload.icon || 'mdi-database')
    if (payload.color) ico.style.color = payload.color
    const text = document.createElement('span')
    text.className = 'ai-drag-ghost-text'
    const main = document.createElement('span')
    main.textContent = payload.label || payload.asset_name
    const sub = document.createElement('span')
    sub.className = 'ai-drag-ghost-sub'
    sub.textContent = [dragKindLabel(payload.kind), payload.sub].filter(Boolean).join(' · ')
    text.append(main, sub)
    ghost.append(ico, text)
    document.body.appendChild(ghost)
    document.body.classList.add('ai-dragging')
    moveGhost(startX, startY)
  }
  const timer = setTimeout(arm, AI_DRAG_LONG_PRESS_MS)
  function onMove(e) {
    if (done) return
    if (!armed) {
      if (Math.hypot(e.clientX - startX, e.clientY - startY) > 8) cleanup()
      return
    }
    e.preventDefault()
    moveGhost(e.clientX, e.clientY)
    const el = document.elementFromPoint(e.clientX, e.clientY)
    setHot(el?.closest?.('[data-ai-drop]') || null)
  }
  function onUp(e) {
    if (done) return
    const wasArmed = armed, target = hot
    cleanup()
    if (!wasArmed) return
    suppressClick()
    if (target) target.dispatchEvent(new CustomEvent(AI_DROP_EVENT,
      { detail: payload, bubbles: true }))
    else onMiss?.(payload, e.clientX, e.clientY)
  }
  function onCancel() { if (!done) { const was = armed; cleanup(); if (was) suppressClick() } }
  function onKey(e) { if (e.key === 'Escape') onCancel() }
  window.addEventListener('pointermove', onMove, true)
  window.addEventListener('pointerup', onUp, true)
  window.addEventListener('pointercancel', onCancel, true)
  window.addEventListener('keydown', onKey, true)
}
