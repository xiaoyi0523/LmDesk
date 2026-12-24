// Hash 路由：刷新后保持当前页。
// #/list | #/                  连接列表
// #/conn/<assetId>             某连接标签（库表列表）
// #/conn/<assetId>/data/<table>                      无库名（Mongo/ES 等）
// #/conn/<assetId>/data/<db>/<table>                 MySQL 等
// #/conn/<assetId>/data/<db>/<schema>/<table>        PostgreSQL 等
// #/setting | #/editor         独立页
// #/monitor[/<sourceId>[/<tab>]]  资源监控（含数据源与子页签）
// #/agent                      Agent 左侧面板

export const MONITOR_TABS = ['overview', 'performance', 'processes', 'ports', 'history', 'disk']

export function parseAppHash(hash = location.hash) {
  const raw = String(hash || '').replace(/^#\/?/, '')
  const parts = raw.split('/').filter(Boolean).map((p) => {
    try { return decodeURIComponent(p) } catch { return p }
  })
  const head = parts[0] || ''
  if (head === 'home') return { kind: 'feed' }
  if (!head || head === 'list') return { kind: 'list' }
  if (head === 'setting') return { kind: 'setting', page: parts[1] || null,
    row: parts.slice(2).join('/') || null }
  if (head === 'editor') return { kind: 'editor' }
  if (head === 'monitor') {
    const a = parts[1] || null, b = parts[2] || null
    if (!a) return { kind: 'monitor', sourceId: null, tab: null }
    // #/monitor/overview → 仅子页签
    if (MONITOR_TABS.includes(a) && !b) return { kind: 'monitor', sourceId: null, tab: a }
    return { kind: 'monitor', sourceId: a, tab: MONITOR_TABS.includes(b) ? b : null }
  }
  if (head === 'agent') return { kind: 'agent' }
  if (head === 'schedule') return { kind: 'schedule', taskId: parts[1] || null }
  if (head === 'conn' && parts[1]) {
    const id = parts[1]
    const rest = parts.slice(2)
    if (rest[0] === 'data' && rest.length >= 2) {
      if (rest.length === 2) return { kind: 'conn', id, view: 'data', db: null, schema: null, table: rest[1] }
      if (rest.length === 3) return { kind: 'conn', id, view: 'data', db: rest[1], schema: null, table: rest[2] }
      return { kind: 'conn', id, view: 'data', db: rest[1], schema: rest[2], table: rest[3] }
    }
    return { kind: 'conn', id }
  }
  return { kind: 'list' }
}

export function hashList() { return '#/list' }
export function hashHome() { return '#/home' }
/** @param {string|number} assetId
 *  @param {{ view?: string, db?: string|null, schema?: string|null, table?: string }|null} [detail] */
export function hashConn(assetId, detail) {
  let h = `#/conn/${encodeURIComponent(String(assetId))}`
  if (detail?.view === 'data' && detail.table) {
    h += '/data'
    if (detail.db) h += `/${encodeURIComponent(String(detail.db))}`
    if (detail.db && detail.schema) h += `/${encodeURIComponent(String(detail.schema))}`
    h += `/${encodeURIComponent(String(detail.table))}`
  }
  return h
}
export function hashSetting(page, row) {
  let h = '#/setting'
  if (page) h += `/${encodeURIComponent(String(page))}`
  if (page && row) h += `/${encodeURIComponent(String(row))}`
  return h
}
export function hashEditor() { return '#/editor' }
export function hashMonitor(sourceId, tab) {
  let h = '#/monitor'
  if (sourceId) h += `/${encodeURIComponent(String(sourceId))}`
  if (sourceId && tab && MONITOR_TABS.includes(tab)) h += `/${encodeURIComponent(tab)}`
  else if (!sourceId && tab && MONITOR_TABS.includes(tab)) h += `/${encodeURIComponent(tab)}`
  return h
}
export function hashAgent() { return '#/agent' }
export function hashSchedule(taskId) {
  return taskId ? `#/schedule/${encodeURIComponent(String(taskId))}` : '#/schedule'
}

/** 写入 hash；已相同则跳过（避免多余 hashchange） */
export function setAppHash(hash) {
  const h = hash.startsWith('#') ? hash : `#${hash}`
  if (location.hash === h) return
  location.hash = h
}
