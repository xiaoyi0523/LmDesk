// App 左侧 rail 与数据库面板树（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, nextTick } from 'vue'
import { getBindings, formatComboKeys } from './utils/hotkeys.js'
import { t as $t } from './locales/index.js'
import { hashAgent, hashConn, hashHome, hashList, hashMonitor, hashSchedule, parseAppHash, setAppHash } from './app-route.js'
import { normalizeDbState } from './tree-rows.js'

export function useAppRail({ activeTab, tabs, groups, menu, submenu, openAsset, openAssetMenu, onSchedule }){
const rail = [
  {key:'home',icon:'mdi-home-outline',title:$t('智能动态首页')},
  {key:'ai',icon:'mdi-creation-outline',title:'Agent（Ctrl+Shift+A）'},
  {key:'tree',icon:'mdi-folder-outline',title:$t('显示/隐藏连接树（Ctrl+Shift+B）')},
  {key:'all',icon:'mdi-format-list-bulleted-square',title:$t('显示全部')},
  {key:'favorite',icon:'mdi-star-outline',title:$t('收藏')},
  {key:'console',icon:'mdi-console',title:$t('终端')},
  {key:'db',icon:'mdi-database-outline',title:$t('数据库')},
  {key:'docker',icon:'mdi-docker',title:'Docker'},
  {key:'quick',icon:'mdi-comment-flash-outline',title:$t('快捷命令')},
  {key:'monitor',icon:'mdi-pulse',title:$t('资源监控')},
  {key:'schedule',icon:'mdi-clock-outline',title:$t('自动化')},
]
const railActive = ref('all')
function railTitle(r){
  const b=getBindings()
  if(r.key==='ai') return 'Agent'+(b.toggleAgent?'（'+formatComboKeys(b.toggleAgent).join('+')+'）':'')
  if(r.key==='tree') return $t('显示/隐藏连接树')+(b.toggleTree?'（'+formatComboKeys(b.toggleTree).join('+')+'）':'')
  return r.title
}
const showAssets = ref(true)
const panelMode = ref('assets') // assets 连接列表 / chat 首页聊天列表 / quick 快捷命令 / monitor 资源监控
const category = ref('all') // all/favorite/console/db/docker：rail 分类过滤
const dbKindTypes = ['MySQL','MariaDB','PostgreSQL','SQLite','Redis','DuckDB','SQLServer','MongoDB','ClickHouse','Elasticsearch','Cassandra','Doris','StarRocks','TDengine']
const consoleTypes = ['SSH','SFTP','FTP','Telnet',$t('串口'),$t('本地终端')]
// 参考实现模型：rail 只切换左侧面板（Agent/连接分类/快捷命令），右侧标签内容区不变；
// 再点当前面板的 rail 收起面板。设置/编辑器/监控等独立页时，点 rail 先回到主页再切面板。
function openAiPanel(){
  panelMode.value='ai'; showAssets.value=true; railActive.value='ai'
  setAppHash(hashAgent())
}
function leaveStandaloneRoute(){
  const h = location.hash.replace(/^#\/?/,'')
  // 资源监控用 #/monitor/... 挂在主页，不作为独立页清掉
  if(h.startsWith('setting')||h.startsWith('editor')){
    setAppHash(hashList())
    return true
  }
  return false
}
function railClick(r){
  const leaving = leaveStandaloneRoute()
  if(r.key==='home'){
    showAssets.value=true; railActive.value='home'
    if(panelMode.value==='ai'||panelMode.value==='monitor'||panelMode.value==='schedule') panelMode.value='assets'
    activeTab.value=null
    setAppHash(hashHome())
    return
  }
  if(r.key==='tree'){
    if(leaving){ showAssets.value=true; return }
    showAssets.value=!showAssets.value; return
  }
  const target = r.key==='ai' ? 'ai' : r.key==='quick' ? 'quick' : r.key==='monitor' ? 'monitor' : r.key==='schedule' ? 'schedule' : 'assets'
  const same = !leaving && showAssets.value && panelMode.value===target && (target!=='assets' || category.value===r.key)
  if(same){ showAssets.value=false; return }
  showAssets.value=true; railActive.value=r.key; panelMode.value=target
  if(target==='assets') category.value=r.key
  if(r.key==='schedule'){ if(onSchedule) onSchedule(); else setAppHash(hashSchedule()) }
  else if(r.key==='ai') setAppHash(hashAgent())
  else if(r.key==='monitor'){
    const mon = activeTab.value?.asset?.type === '资源监控' || activeTab.value?.asset?.type === 'Resource Monitor'
      || String(activeTab.value?.assetId || '').startsWith('monitor:')
    if (mon) {
      const sid = activeTab.value.asset.monitorSource?.id || String(activeTab.value.assetId).replace(/^monitor:/, '')
      const p = parseAppHash()
      const keep = (p.kind === 'monitor' && p.tab) ? p.tab : 'overview'
      setAppHash(hashMonitor(sid, keep))
    } else setAppHash(hashMonitor())
  }
  else if(activeTab.value) setAppHash(hashConn(activeTab.value.assetId, activeTab.value.connDetail))
  else setAppHash(hashList())
}
function railOn(r){
  if(r.key==='home') return !activeTab.value && railActive.value==='home'
  if(r.key==='tree') return showAssets.value
  if(!showAssets.value) return false
  if(r.key==='ai') return panelMode.value==='ai' || panelMode.value==='chat'
  if(r.key==='quick') return panelMode.value==='quick'
  if(r.key==='monitor') return panelMode.value==='monitor'
  if(r.key==='schedule') return panelMode.value==='schedule'
  return panelMode.value==='assets' && category.value===r.key
}
// ---- 数据库面板树（参考实现：连接展开库、库展开分类，右侧内容由标签决定） ----
const dbTrees = ref({}) // assetId -> {dbs,db,cats,cat,expanded,expandedDbs,breadcrumb}
const breadcrumb = computed(()=> activeTab.value ? (dbTrees.value[activeTab.value.assetId]?.breadcrumb||[]) : [])
const sshTab = computed(()=> activeTab.value && dbTrees.value[activeTab.value.assetId]?.ssh ? activeTab.value : null)
/** 数据库 / Docker 等本身可展开；或已有库列表 / treeRows。SSH 等终端不显示箭头 */
function assetTreeExpandable(asset){
  if(!asset) return false
  if(asset.type==='Docker' || dbKindTypes.includes(asset.type)) return true
  const tree=dbTrees.value[asset.id]
  if(!tree) return false
  if(Array.isArray(tree.treeRows) && tree.treeRows.length) return true
  if(Array.isArray(tree.dbs) && tree.dbs.length) return true
  return false
}
function sshAction(action){ if(sshTab.value) dispatchEvent(new CustomEvent('lmdesk:ssh-action',{detail:{assetId:sshTab.value.assetId,action}})) }
function onDbState(e){
  const d=e.detail; if(!d?.assetId) return
  const prev=dbTrees.value[d.assetId]||{}
  // db-state 适配层收口：treeRows 为准，未报字段落默认值不残留
  const merged=normalizeDbState(d, prev)
  dbTrees.value={...dbTrees.value,[d.assetId]:merged}
  // 已展开但还没有该库分类的库（刷新清缓存/首次展开）：让视图按库
  // 后台加载回填 catsByDb，不切换右侧面板、不串用当前库的表。
  if(d.catsByDb) for(const db of merged.expandedDbs||[]){
    if(!Object.prototype.hasOwnProperty.call(d.catsByDb,db))
      dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:{assetId:d.assetId,db,action:'loadDbTables'}}))
  }
  const t=tabs.value.find(x=>x.assetId===d.assetId)
  if(t){
    t.label=d.tabLabel||null
    t.hidden=!!d.tabHidden
    t.connDetail = d.connDetail || null
  }
}
function dbNav(assetId,payload){
  // treeRows 合成行展开箭头：面板本地切换展开态，不转发给视图
  // （视图 onDbNav 会误当切库）；展开库时按需后台加载该库表。
  if(typeof payload?.toggle==='string'){
    if(payload.toggle.startsWith('db:')){
      toggleDbExpand({assetId,db:payload.toggle.slice(3)}); return
    }
    if(payload.toggle.startsWith('cat:')){
      const rest=payload.toggle.slice(4)
      const i=rest.indexOf(':')
      toggleCatExpand({assetId,db:rest.slice(0,i),cat:{label:rest.slice(i+1)}})
      return
    }
  }
  const a=groups.value.flatMap(g=>g.assets).find(x=>x.id===assetId)
  const switched = !!(a && activeTab.value?.assetId!==assetId)
  if(switched) openAsset(a)
  const tree=dbTrees.value[assetId]
  if(tree){
    let next={...tree}
    let changed=false
    if(payload.db && !next.expandedDbs?.includes(payload.db)){
      next={...next,expandedDbs:[...(next.expandedDbs||[]),payload.db]}; changed=true
    }
    // 点分类时一并展开，左侧显示下属表/视图
    if(payload.db && payload.cat && !payload.toggle){
      const catKey=payload.db+':'+payload.cat
      const set=new Set(next.expandedCats||[])
      if(!set.has(catKey)){ set.add(catKey); next={...next,expandedCats:[...set]}; changed=true }
    }
    if(changed) dbTrees.value={...dbTrees.value,[assetId]:next}
  }
  const detail = { assetId, ...payload }
  const fire = () => dispatchEvent(new CustomEvent('lmdesk:db-nav', { detail }))
  // 刚切到新连接时视图可能还在异步挂载，延后一帧再派发，避免监听器未就绪导致「点了没反应」
  if (switched) nextTick(() => requestAnimationFrame(fire))
  else fire()
}
function assetMore(e,asset){
  const tree=dbTrees.value[asset.id]
  if(tree?.moreAction){ dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:{assetId:asset.id,action:tree.moreAction,x:e.clientX,y:e.clientY}})); return }
  openAssetMenu(e,asset)
}
function toggleAssetExpand(asset){
  if(!assetTreeExpandable(asset)) return
  const tree=dbTrees.value[asset.id]
  // 尚未打开过：先打开以加载树，视图 emit 后默认展开
  if(!tree){ openAsset(asset); return }
  dbTrees.value={...dbTrees.value,[asset.id]:{...tree,expanded:!tree.expanded}}
}
/** 点击连接名：打开连接；可展开时与箭头一样切换展开（已选中再点则收起，切过来时若收起则展开） */
function onAssetRowClick(asset){
  const tree=dbTrees.value[asset.id]
  const can=assetTreeExpandable(asset)
  const same=activeTab.value?.assetId===asset.id
  openAsset(asset)
  if(!can) return
  if(!tree) return // 首次打开，等 emit 默认展开
  if(same) toggleAssetExpand(asset)
  else if(!tree.expanded) dbTrees.value={...dbTrees.value,[asset.id]:{...tree,expanded:true}}
}
function clearAssetTree(assetId){
  if(assetId==null || !dbTrees.value[assetId]) return
  const next={...dbTrees.value}
  delete next[assetId]
  dbTrees.value=next
}
function refreshTreeRows(assetId){
  const tree=dbTrees.value[assetId]; if(!tree?.dbs?.length) return
  // MySQL 合成 treeRows 随展开态刷新（原生 treeRows 视图不走此路）
  dbTrees.value={...dbTrees.value,
    [assetId]:normalizeDbState({...tree,treeRows:undefined},tree)}
}
function toggleDbExpand(row){
  const tree=dbTrees.value[row.assetId]; if(!tree) return
  const set=new Set(tree.expandedDbs||[])
  const opening=!set.has(row.db)
  opening?set.add(row.db):set.delete(row.db)
  dbTrees.value={...dbTrees.value,[row.assetId]:{...tree,expandedDbs:[...set]}}
  refreshTreeRows(row.assetId)
  // 展开即按库后台加载该库表列表（不切换右侧面板）；视图回填
  // catsByDb 后该库下只显示自己的表。直派事件避免 dbNav 切标签。
  if(opening && tree.catsByDb && !Object.prototype.hasOwnProperty.call(tree.catsByDb,row.db))
    dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:{assetId:row.assetId,db:row.db,action:'loadDbTables'}}))
}
function toggleCatExpand(row){
  const tree=dbTrees.value[row.assetId]; if(!tree) return
  const catKey=row.db+':'+row.cat.label
  const set=new Set(tree.expandedCats||[])
  const opening=!set.has(catKey)
  opening?set.add(catKey):set.delete(catKey)
  dbTrees.value={...dbTrees.value,[row.assetId]:{...tree,expandedCats:[...set]}}
  refreshTreeRows(row.assetId)
  // 当前库展开时顺带加载该分类（序列/过程等需拉取）；非当前库的
  // 对象已按库加载，只展开查看，不切换右侧面板。
  if(opening && row.db===tree.db) dbNav(row.assetId,{db:row.db,cat:row.cat.label})
}
function openDbMenu(e,row){
  // 参考实现补丁站实测：库节点右键为通用编辑菜单（操作/复制/粘贴/搜索/剪切/全选）
  menu.value={x:Math.min(e.clientX,innerWidth-220),y:Math.min(e.clientY,innerHeight-260),asset:null,group:null,dbRow:row,items:[
    {label:$t('操作'),disabled:true},{sep:true},
    {label:$t('复制'),icon:'mdi-content-copy',action:'dbCopyName'},
    {label:$t('粘贴'),icon:'mdi-content-paste',action:'dbPaste',disabled:true},
    {label:$t('搜索'),icon:'mdi-magnify',action:'dbSearch'},
    {label:$t('剪切'),icon:'mdi-content-cut',action:'dbCut',disabled:true},
    {label:$t('全选'),icon:'mdi-select-all',action:'dbSelectAll'},
  ]}; submenu.value=null
}
function openCatMenu(e,row){
  menu.value={x:Math.min(e.clientX,innerWidth-240),y:Math.min(e.clientY,innerHeight-420),asset:null,group:null,catRow:row,items:[
    {label:$t('操作'),disabled:true},{sep:true},
    {label:$t('新建表'),icon:'mdi-table-plus',hotkey:'@newQuery',action:'catNewTable'},
    {label:$t('新建查询'),icon:'mdi-console-line',hotkey:'@newQuery',action:'catNewQuery'},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'catNewDir'},
    {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'catRefresh'},
    {label:$t('数据传输'),icon:'mdi-table-sync',action:'catTransfer'},
    {label:$t('同步'),icon:'mdi-sync',action:'catSync'},
    {label:$t('SQL执行日志'),icon:'mdi-text-box-outline',action:'catSqlLog'},
    {label:$t('删除'),icon:'mdi-delete-outline',action:'catDelete'},
    {label:$t('导出'),icon:'mdi-export',action:'catExport'},
    {label:$t('导入'),icon:'mdi-import',action:'catImport'},
  ]}; submenu.value=null
}
function openTnodeMenu(e,row){
  // 视图自带菜单的树节点（如 Docker 容器/镜像）：菜单项由视图在 treeRows 里给出，
  // 点击经 db-nav 回到视图执行，与该视图列表右键同一套动作
  if(!row?.menuItems?.length) return
  menu.value={x:Math.min(e.clientX,innerWidth-280),y:Math.min(e.clientY,innerHeight-560),
    asset:null,group:null,tnodeRow:row,items:row.menuItems}; submenu.value=null
}
function listTabClick(){
  if(activeTab.value?.hidden) return
  if(activeTab.value && dbTrees.value[activeTab.value.assetId]?.backToList){
    dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:{assetId:activeTab.value.assetId,action:'backToList'}})); return
  }
  activeTab.value=null
  setAppHash(hashList())
}
return { rail, railActive, railTitle, showAssets, panelMode, category, dbKindTypes, consoleTypes, openAiPanel, railClick, railOn, dbTrees, assetTreeExpandable, breadcrumb, sshTab, sshAction, onDbState, dbNav, assetMore, toggleAssetExpand, onAssetRowClick, clearAssetTree, toggleDbExpand, toggleCatExpand, openDbMenu, openCatMenu, openTnodeMenu, listTabClick }
}
