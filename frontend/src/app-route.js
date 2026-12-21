// Hash 路由：刷新后保持当前页。
// #/list | #/                  连接列表
// #/conn/<assetId>             某连接标签
// #/setting | #/editor | #/monitor  独立页
// #/agent                      Agent 左侧面板

export function parseAppHash(hash = location.hash) {
  const raw = String(hash || '').replace(/^#\/?/, '')
  const parts = raw.split('/').filter(Boolean).map((p) => {
    try { return decodeURIComponent(p) } catch { return p }
  })
  const head = parts[0] || ''
  if (!head || head === 'list' || head === 'home') return { kind: 'list' }
  if (head === 'setting' || head.startsWith('setting')) return { kind: 'setting' }
  if (head === 'editor') return { kind: 'editor' }
  if (head === 'monitor') return { kind: 'monitor' }
  if (head === 'agent') return { kind: 'agent' }
  if (head === 'conn' && parts[1]) return { kind: 'conn', id: parts[1] }
  return { kind: 'list' }
}

export function hashList() { return '#/list' }
export function hashConn(assetId) { return `#/conn/${encodeURIComponent(String(assetId))}` }
export function hashSetting() { return '#/setting' }
export function hashEditor() { return '#/editor' }
export function hashMonitor() { return '#/monitor' }
export function hashAgent() { return '#/agent' }

/** 写入 hash；已相同则跳过（避免多余 hashchange） */
export function setAppHash(hash) {
  const h = hash.startsWith('#') ? hash : `#${hash}`
  if (location.hash === h) return
  location.hash = h
}
