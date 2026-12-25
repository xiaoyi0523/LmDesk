// AI 融合中心独立标签页通道：App 把连接列表取数与回调登记为 payload，
// App 侧 opener 负责真正开标签；标签页组件按 payloadId 取回。
// payload 不进 localStorage（回调不可序列化），刷新后标签不恢复。
const payloads = new Map()
let opener = null

export const AI_FUSION_TAB_ID = 'ai-fusion'

export function setAiFusionTabOpener(fn) { opener = fn }

/** 登记 payload 并请 App 开/激活标签；无 opener（预览路由）返回 false。 */
export function openAiFusionTab(payload) {
  payloads.set(AI_FUSION_TAB_ID, { ...payload, tabId: AI_FUSION_TAB_ID })
  if (!opener) return false
  opener(payloads.get(AI_FUSION_TAB_ID))
  return true
}

export function getAiFusionPayload(tabId) {
  return payloads.get(tabId) || null
}

export function clearAiFusionPayload(tabId) {
  payloads.delete(tabId)
}
