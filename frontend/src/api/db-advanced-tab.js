// 数据库高级功能独立标签页通道：查询页把元数据快照与回调登记为 payload，
// App 侧 opener 负责真正开标签；标签页组件按 payloadId 取回。
// payload 不进 localStorage（回调不可序列化），刷新后标签不恢复。
const payloads = new Map()
let opener = null

export function setDbAdvancedTabOpener(fn) { opener = fn }

export function advancedTabId(assetId) {
  return `db-advanced:${assetId ?? 'unknown'}`
}

/** 登记 payload 并请 App 开/激活标签；无 opener（预览路由）返回 false。 */
export function openDbAdvancedTab(payload) {
  const tabId = advancedTabId(payload?.asset?.id ?? payload?.asset?.name)
  payloads.set(tabId, { ...payload, tabId })
  if (!opener) return false
  opener(payloads.get(tabId))
  return true
}

export function getDbAdvancedPayload(tabId) {
  return payloads.get(tabId) || null
}

export function clearDbAdvancedPayload(tabId) {
  payloads.delete(tabId)
}
