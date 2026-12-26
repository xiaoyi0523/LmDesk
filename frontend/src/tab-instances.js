// 标签实例代次（纯逻辑，无 Vue 依赖，可直接 node --test）。
// 每个打开的标签在创建时领一个全局递增代次 inst，KeepAlive 的
// key = assetId + 代次：同一标签在首页/列表/自动化/其它路由间
// 切换时 key 不变，实例保留；关闭时释放代次，重新打开同一连接
// 领新代次、key 不同，不复用已关闭实例的状态（终端会话、编辑器
// 草稿等）。App.vue 里每个标签各有独立 KeepAlive 容器，标签从
// tabs 移除即卸载容器、真销毁缓存实例，代次是第二重保险。
let seq = 0

/** 给新建标签盖代次（已有代次不重盖，切换/激活不换实例） */
export function stampTabInstance(tab) {
  if (tab && tab.inst == null) tab.inst = ++seq
  return tab
}
/** 关闭标签时释放代次；同一对象被重新打开时会领新代次 */
export function releaseTabInstance(tab) {
  if (tab) tab.inst = null
  return tab
}
export function tabInstanceKey(tab) {
  return `tab:${tab?.assetId}:${tab?.inst ?? 0}`
}
