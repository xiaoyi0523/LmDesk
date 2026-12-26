// 标签生命周期统一层：缓存（打开标签持久化）、关闭（回落选择）、
// 恢复（按资产列表重开）。整合 app-tabs.js 原有逻辑，App.vue 经
// useAppTabs 调用本层；特殊标签（数据库高级/AI 融合）不持久化，
// 关闭时回落来源标签。
import { watch } from 'vue'
import { storage } from '../utils/storage.js'

export const OPEN_TABS_KEY = 'lmdesk-open-tabs'
export const SPECIAL_TAB_KINDS = new Set(['db-advanced', 'ai-fusion'])

const isSavedTabs = (v) => !!v && typeof v === 'object' && Array.isArray(v.ids)

/** 持久化形态：{ ids: [assetId], active: assetId|null }（特殊标签除外）。 */
export function serializeTabs(tabs, activeTab) {
  return {
    ids: (tabs || []).filter((t) => !SPECIAL_TAB_KINDS.has(t.kind))
      .map((t) => t.assetId),
    active: SPECIAL_TAB_KINDS.has(activeTab?.kind)
      ? activeTab.returnAssetId
      : activeTab?.assetId || null,
  }
}
/** 关闭后回落：来源标签优先，其次最后一个标签，没有则 null。 */
export function nextTabAfterClose(tabs, closed) {
  const rest = (tabs || []).filter((t) => t !== closed)
  const returnId = SPECIAL_TAB_KINDS.has(closed?.kind)
    ? closed.returnAssetId : null
  return rest.find((t) => t.assetId === returnId)
    || rest[rest.length - 1] || null
}
/** 恢复计划：保存的 id 按序映射到现存资产，跳过已打开与不存在的。 */
export function planTabRestore(saved, assets, openTabs) {
  if (!isSavedTabs(saved)) return []
  const open = new Set((openTabs || []).map((t) => String(t.assetId)))
  const plan = []
  for (const id of saved.ids) {
    const asset = (assets || []).find((a) => String(a.id) === String(id))
    if (asset && !open.has(String(asset.id))) {
      plan.push(asset)
      open.add(String(asset.id))
    }
  }
  return plan
}

/**
 * opts: { tabs, activeTab, store? }（tabs/activeTab 为 ref）
 * 返回 { persistTabs, restoreTabs(assets, makeTab, enabled), closeTabState }
 * closeTabState(tab)：只做状态层移除与回落，副作用（确认/清树/路由）
 * 由调用方在前后处理。
 */
export function useTabLifecycle(opts = {}) {
  const { tabs, activeTab } = opts
  const store = opts.store || storage
  let restored = false

  function persistTabs() {
    store.write(OPEN_TABS_KEY, serializeTabs(tabs.value, activeTab.value),
      { validate: isSavedTabs })
  }
  function restoreTabs(assets, makeTab, enabled = true) {
    if (!enabled || restored) return []
    const saved = store.read(OPEN_TABS_KEY, null, { validate: isSavedTabs })
    const plan = planTabRestore(saved, assets, tabs.value)
    for (const asset of plan) tabs.value.push(makeTab(asset))
    if (tabs.value.length) restored = true
    return plan
  }
  function closeTabState(tab) {
    const next = activeTab.value === tab
      ? nextTabAfterClose(tabs.value, tab) : activeTab.value
    tabs.value = tabs.value.filter((t) => t !== tab)
    if (activeTab.value === tab) activeTab.value = next
    persistTabs()
    return next
  }
  if (tabs && activeTab) watch([tabs, activeTab], persistTabs, { deep: false })
  return { persistTabs, restoreTabs, closeTabState }
}
