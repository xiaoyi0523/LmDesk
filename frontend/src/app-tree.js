// App 连接树虚拟滚动（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue'
import { viewByType } from './mock/data.js'
import { prefetchComponent } from './registry.js'
import { inTauriEnv } from './api/tauri.js'
import { t as $t } from './locales/index.js'
import { objPinsVersion, isObjPinned, toggleObjPin, sortObjsByPin } from './app-obj-pins.js'
import { createFlatRowsCache, treeWindowRange, treeWindowRangeRows } from './tree-rows.js'

export function useAppTree({ density, filteredGroups, navMode, collapsed, dbTrees, healthTip, healthLabel, keyword, realGroups, loadRealAssets, groups }){
const ROW_H = computed(()=> density.value==='loose' ? { group:40, asset:40 } : density.value==='comfortable' ? { group:34, asset:34 } : { group:30, asset:30 })
const treeEl = ref(null); const treeScrollTop = ref(0); const treeViewportH = ref(600)
/* P08 分段 memo flatten：健康/pin/单连接树更新不全树重算（见 tree-rows.js） */
const buildFlatRowsCached = createFlatRowsCache()
const flatRows = computed(()=> buildFlatRowsCached({
  filteredGroups: filteredGroups.value, navMode: navMode.value, collapsed,
  dbTrees: dbTrees.value, rowH: ROW_H.value,
  sortObjs: sortObjsByPin, isPinned: isObjPinned, pinsVersion: objPinsVersion.value,
}))
const uniformRowH = computed(()=> ROW_H.value.group===ROW_H.value.asset ? ROW_H.value.asset : 0)
const treeTotalH = computed(()=> uniformRowH.value
  ? flatRows.value.length*uniformRowH.value
  : flatRows.value.reduce((n,r)=>n+r.h,0))
/* P08 窗口 O(1)：行高一致直接 floor 定位；不一致走前缀和二分兜底 */
const treeWindow = computed(()=>{
  const rows=flatRows.value
  const { start, end, offsetY } = uniformRowH.value
    ? treeWindowRange({ count: rows.length, rowH: uniformRowH.value,
        scrollTop: treeScrollTop.value, viewportH: treeViewportH.value })
    : treeWindowRangeRows(rows, treeScrollTop.value, treeViewportH.value)
  return { rows: rows.slice(start,end), offsetY }
})
const visibleRows = computed(()=> treeWindow.value.rows)
const treeOffsetY = computed(()=> treeWindow.value.offsetY)
function syncTreeViewport(){
  const el = treeEl.value
  if(!el) return
  treeViewportH.value = el.clientHeight || 600
  treeScrollTop.value = el.scrollTop
}
let treeRaf=false
function onTreeScroll(e){
  healthTip.value=null
  const el = e.target
  if(treeRaf) return
  treeRaf=true
  requestAnimationFrame(()=>{
    treeRaf=false
    treeScrollTop.value = el.scrollTop
    treeViewportH.value = el.clientHeight || 600
  })
}
watch(filteredGroups,(next,prev)=>{
  const sameShape = prev && prev.length===next.length && next.every((g,i)=>
    g.name===prev[i].name && g.assets.length===prev[i].assets.length &&
    g.assets.every((a,j)=>a.id===prev[i].assets[j].id))
  if(sameShape) return // 健康状态等外壳更新：不回顶、不打断深滚动
  treeScrollTop.value=0; nextTick(()=>{ if(treeEl.value){ treeEl.value.scrollTop=0; syncTreeViewport() } })
})
let treeRo = null
watch(treeEl, (el, prev) => {
  if(treeRo){ treeRo.disconnect(); treeRo = null }
  if(prev && prev !== el){ /* 面板切换卸掉旧节点 */ }
  if(!el) return
  syncTreeViewport()
  if(typeof ResizeObserver !== 'undefined'){
    treeRo = new ResizeObserver(() => syncTreeViewport())
    treeRo.observe(el)
  }
})
onMounted(() => nextTick(syncTreeViewport))
onUnmounted(() => { if(treeRo){ treeRo.disconnect(); treeRo = null } })
function rowTitle(a){
  const parts=[$t(a.name)]
  if(a.host) parts.push(a.host+(a.port?':'+a.port:''))
  if(a.tags?.length) parts.push($t('标签：')+a.tags.map(t=>$t(t.name)).join($t('、')))
  parts.push($t('状态：')+healthLabel(a.id)+(a.ping?' · '+a.ping+'ms':''))
  return parts.join('\n')
}
function prefetchView(asset){
  prefetchComponent(viewByType[asset.type])
}
let searchTimer=null
watch(keyword,kw=>{
  if(!inTauriEnv() || !realGroups.value) return
  clearTimeout(searchTimer)
  searchTimer=setTimeout(()=>loadRealAssets(kw.trim()||null),250)
})
// 与按钮标题一致：有收起的就全部展开，全展开才全部收缩；导航模式下先退出导航，否则点了看不见变化
function toggleAllGroups(){
  const wasNav=navMode.value
  navMode.value=false
  const visible=filteredGroups.value.length?filteredGroups.value:groups.value
  const expand=wasNav||visible.some(g=>collapsed[g.name])
  groups.value.forEach(g=>collapsed[g.name]=!expand)
}
function pinTreeObj(row){
  if(!row?.assetId||!row?.name) return
  toggleObjPin(row.assetId, row.db, row.cat, row.name)
  dispatchEvent(new CustomEvent('lmdesk:obj-pin',{detail:{assetId:row.assetId,db:row.db,cat:row.cat,name:row.name,pinned:isObjPinned(row.assetId,row.db,row.cat,row.name)}}))
}
return { ROW_H, treeEl, treeScrollTop, treeViewportH, flatRows, treeTotalH, treeWindow, visibleRows, treeOffsetY, onTreeScroll, rowTitle, prefetchView, toggleAllGroups, pinTreeObj }
}
