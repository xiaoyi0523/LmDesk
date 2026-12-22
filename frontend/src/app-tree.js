// App 连接树虚拟滚动（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue'
import { viewByType } from './mock/data.js'
import { prefetchComponent } from './registry.js'
import { inTauriEnv } from './api/tauri.js'
import { t as $t } from './locales/index.js'
import { objPinsVersion, isObjPinned, toggleObjPin, sortObjsByPin } from './app-obj-pins.js'

export function useAppTree({ density, filteredGroups, navMode, collapsed, dbTrees, healthTip, healthLabel, keyword, realGroups, loadRealAssets, groups }){
const ROW_H = computed(()=> density.value==='loose' ? { group:40, asset:40 } : density.value==='comfortable' ? { group:34, asset:34 } : { group:30, asset:30 })
const treeEl = ref(null); const treeScrollTop = ref(0); const treeViewportH = ref(600)
const flatRows = computed(()=>{
  const rows=[]
  for(const g of filteredGroups.value){
    rows.push({kind:'group',key:'g:'+g.name,name:g.name,count:g.assets.length,h:ROW_H.value.group})
    if(!navMode.value && !collapsed[g.name]) for(const asset of g.assets){
      rows.push({kind:'asset',key:'a:'+asset.id,asset,h:ROW_H.value.asset})
      const tree=dbTrees.value[asset.id]
      const canExpand = !!(tree && ((tree.treeRows&&tree.treeRows.length) || (tree.dbs&&tree.dbs.length)))
      if(canExpand && tree?.expanded && tree.treeRows) for(const n of tree.treeRows)
        rows.push({kind:'tnode',key:'tn:'+asset.id+':'+n.key,assetId:asset.id,h:ROW_H.value.asset,...n})
      else if(canExpand && tree?.expanded) for(const db of tree.dbs||[]){
        const dbExpanded=(tree.expandedDbs||[]).includes(db)
        rows.push({kind:'db',key:'db:'+asset.id+':'+db,assetId:asset.id,db,current:tree.db===db,catCurrent:tree.db===db&&!!tree.cat,expanded:dbExpanded,h:ROW_H.value.asset})
        if(dbExpanded) for(const cat of tree.cats||[]){
          const catKey=db+':'+cat.label
          const catExpanded=(tree.expandedCats||[]).includes(catKey)
          // 选中互斥：打开具体表时只高亮 obj，分类列表态才高亮 cat
          rows.push({kind:'cat',key:'cat:'+asset.id+':'+db+':'+cat.label,assetId:asset.id,db,cat,current:tree.db===db&&tree.cat===cat.label&&!tree.table,expanded:catExpanded,expandable:!!cat.expandable||!!(cat.objects&&cat.objects.length),h:ROW_H.value.asset})
          if(catExpanded){
            void objPinsVersion.value
            for(const obj of sortObjsByPin(cat.objects||[], asset.id, db, cat.label))
              rows.push({kind:'obj',key:'obj:'+asset.id+':'+db+':'+cat.label+':'+obj.name,assetId:asset.id,db,cat:cat.label,name:obj.name,icon:obj.icon||'mdi-table',color:obj.color||'#3E9B8F',objKind:obj.objKind||'table',current:tree.db===db&&tree.table===obj.name,pinned:isObjPinned(asset.id,db,cat.label,obj.name),h:ROW_H.value.asset})
          }
        }
      }
    }
  }
  return rows
})
const treeTotalH = computed(()=> flatRows.value.reduce((n,r)=>n+r.h,0))
const treeWindow = computed(()=>{
  const rows=flatRows.value, top=treeScrollTop.value, bottom=top+treeViewportH.value, buf=240
  let y=0, start=0, end=rows.length
  for(let i=0;i<rows.length;i++){ if(y+rows[i].h>=top-buf){ start=i; break } y+=rows[i].h }
  let acc=y
  for(let i=start;i<rows.length;i++){ acc+=rows[i].h; if(acc>bottom+buf){ end=i+1; break } }
  return { rows: rows.slice(start,end), offsetY: y }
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
watch(filteredGroups,()=>{ treeScrollTop.value=0; nextTick(()=>{ if(treeEl.value){ treeEl.value.scrollTop=0; syncTreeViewport() } }) })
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
