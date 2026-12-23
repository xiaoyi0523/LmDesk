// App 路由与全局事件生命周期（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { asyncComponent } from './registry.js'
import { inTauriEnv, onEvent } from './api/tauri.js'
import { initHealth } from './api/health.js'
import { appSettings, loadAppSettings, setAppSetting, settingBool } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { parseAppHash, hashHome, hashList, setAppHash } from './app-route.js'
import { syncSources, selectSource, monitorState } from './api/monitor-store.js'
import { setPendingDbNav } from './api/tools.js'
import { startScheduleTicker, stopScheduleTicker } from './api/write-guard.js'
import { taskReconcile } from './api/safety-tasks.js'
import { markClaimed, markReleasedByName } from './api/cli-claim.js'
import { invoke } from './api/tauri.js'

export function useAppLifecycle({ openAiPanel, loadRealAssets, restoreTabs, groups, panelMode, showAssets, closeMenus, openDialog, showToast, tabs, activeTab, closeAskTrayOk, closeAskChoice, closeAskRemember, closeAskOpen, installHotkeys, uninstallHotkeys, onDbState, openAsset, loadAppearanceSettings, openMonitor, railActive, restorePin, syncEmptyGroups, feedOpen }){
const route = ref('home')
const routeCompName = computed(()=>({setting:'Setting',editor:'Editor'})[route.value])
const aiPanelComp = computed(()=> asyncComponent('LLMWindow'))
const routeComponent = computed(()=> asyncComponent(routeCompName.value))
function findAssetById(id){
  return groups.value.flatMap(g=>g.assets).find(a=>String(a.id)===String(id))
}
function restoreMonitorRoute(p){
  route.value = 'home'
  panelMode.value = 'monitor'
  showAssets.value = true
  if (railActive) railActive.value = 'monitor'
  const flat = groups.value.flatMap(g => g.assets)
  syncSources(flat)
  const sid = p.sourceId || monitorState.selectedId || 'local'
  const src = monitorState.sources.find(s => s.id === sid) || monitorState.sources[0]
  if (!src) return
  selectSource(src.id)
  const tabKey = p.tab || 'overview'
  const aid = 'monitor:' + src.id
  // 已打开同一监控标签：只靠 hash 切子页，避免重复 open 打断 KeepAlive
  if (activeTab.value?.assetId === aid) return
  if (typeof openMonitor === 'function') openMonitor(src, tabKey)
  else openAsset({ id: aid, name: src.name + ' · 监控', type: '资源监控',
    host: src.host || '', monitorSource: src }, { monitorTab: tabKey })
}
/** 按地址栏 hash 切到对应页；conn 打开时 skipHash 避免回写循环 */
function syncRoute(){
  const p = parseAppHash()
  if(p.kind==='setting'){ route.value='setting'; return }
  if(p.kind==='editor'){ route.value='editor'; return }
  if(p.kind==='monitor'){ restoreMonitorRoute(p); return }
  route.value='home'
  if(p.kind==='feed'){ activeTab.value=null; if(feedOpen) feedOpen.value=true; return }
  if(p.kind==='agent'){ openAiPanel(); return }
  if(p.kind==='conn' && p.id){
    // 兼容旧链接 #/conn/monitor:<sourceId>
    if (String(p.id).startsWith('monitor:')) {
      restoreMonitorRoute({ sourceId: String(p.id).slice('monitor:'.length), tab: 'overview' })
      return
    }
    const a = findAssetById(p.id)
    if(!a) return
    const already = activeTab.value?.assetId === a.id
    if (!already) openAsset(a, { skipHash: true })
    // 表数据详情：#/conn/<id>/data/<db>[/<schema>]/<table>
    if (p.view === 'data' && p.table) {
      const cur = activeTab.value?.connDetail
      const same = cur?.view === 'data' && cur?.table === p.table
        && (cur?.db || null) === (p.db || null)
        && (cur?.schema || null) === (p.schema || null)
      if (same) return
      const nav = { assetId: a.id, db: p.db || null, schema: p.schema || null, table: p.table }
      setPendingDbNav(nav)
      setTimeout(() => dispatchEvent(new CustomEvent('lmdesk:db-nav', { detail: nav })), 60)
    }
    return
  }
  // list / 空 hash：回到连接列表（保留已打开标签，只取消激活）
  activeTab.value=null
  if(feedOpen) feedOpen.value=false
}
onMounted(async ()=>{
  syncRoute()
  await loadRealAssets()
  syncEmptyGroups?.()
  await loadAppSettings()
  restorePin?.()
  restoreTabs()
  // 资源加载后再应用一次 hash（刷新 #/conn/… 时首轮可能还找不到连接）
  syncRoute()
  // 空地址归一到 #/list，刷新后路径稳定可读
  if(!location.hash || location.hash==='#' || location.hash==='#/')
    setAppHash(appSettings['general/基本/启动打开']==='list' || !settingBool('general/基本/智能动态首页') ? hashList() : hashHome())
  addEventListener('wheel',onWheelZoom,{passive:false})
  addEventListener('lmdesk:tab-activity',onTabActivity)
  // 健康检查：加载历史状态显示 + 按设置间隔启动定时巡检（未解锁时失败静默，解锁后重试）
  initHealth(()=>groups.value.flatMap(g=>g.assets)).catch(()=>{})
  loadAppearanceSettings()
  addEventListener('hashchange',syncRoute); addEventListener('click',closeMenus)
  addEventListener('lmdesk:open-dialog',onOpenDialogEvent); addEventListener('lmdesk:toast',onToastEvent); addEventListener('lmdesk:db-state',onDbState); addEventListener('lmdesk:open-quick-panel',()=>{ panelMode.value='quick'; showAssets.value=true })
  if(inTauriEnv()) onEvent('close-behavior-ask',(trayOk)=>{ closeAskTrayOk.value = trayOk!==false; closeAskChoice.value = closeAskTrayOk.value?'tray':'quit'; closeAskRemember.value=false; closeAskOpen.value=true }).then(off=>{ offCloseAsk = off }).catch(()=>{})
  // CLI 请求打开连接（lmdesk open/claim，后端轮询请求文件后 emit cli-open）
  if(inTauriEnv()) onEvent('cli-open',onCliOpen).then(off=>{ offCliOpen = off }).catch(()=>{})
  if(inTauriEnv()) onEvent('cli-release',(p)=>{ markReleasedByName(p?.name); showToast($t('CLI 已释放连接「{0}」', [p?.name||''])) }).catch(()=>{})
  if(inTauriEnv()) onEvent('cli-send',(p)=>{
    // 转发给对应终端组件（按 assetId 过滤写入输入）
    dispatchEvent(new CustomEvent('lmdesk:cli-send', { detail: p }))
  }).catch(()=>{})
  startAutoUpdateCheck()
  notifyNewCrashLogs()
  installHotkeys()
  // TASK03/04：启动先核对未完成任务（写入结果未知禁止直接重试），
  // 再启动进程内定时调度 tick（应用退出后不执行，见任务中心说明）
  taskReconcile().then(rows=>{
    const unknown=(rows||[]).filter(t=>t.status==='unknown').length
    if(unknown) showToast($t('有 {0} 个写入任务结果未知，请到任务中心核对后再决定是否重试',[unknown]))
  }).catch(()=>{})
  startScheduleTicker()
})
let offCloseAsk = null
let offCliOpen = null
onUnmounted(()=>{ removeEventListener('wheel',onWheelZoom); removeEventListener('lmdesk:tab-activity',onTabActivity); removeEventListener('hashchange',syncRoute); removeEventListener('click',closeMenus); removeEventListener('lmdesk:open-dialog',onOpenDialogEvent); removeEventListener('lmdesk:toast',onToastEvent); removeEventListener('lmdesk:db-state',onDbState); offCloseAsk?.(); offCliOpen?.(); uninstallHotkeys(); stopScheduleTicker() })
async function onCliOpen(payload){
  // C10: 指定 id 时绝不回退到同名连接，避免打开错误目标
  const findAsset = () => {
    const flat = groups.value.flatMap(g=>g.assets)
    if(payload?.id != null && String(payload.id) !== ''){
      return flat.find(a=>String(a.id)===String(payload.id)) || null
    }
    if(payload?.name) return flat.find(a=>a.name===payload.name) || null
    return null
  }
  let asset = findAsset()
  if(!asset && inTauriEnv()){ await loadRealAssets(); asset = findAsset() }
  if(!asset){
    showToast($t('CLI 请求打开「{0}」，但连接列表里没找到（连接库未解锁？）', [payload?.name||payload?.id||'']))
    return
  }
  openAsset(asset)
  if(payload?.claim) markClaimed(asset, payload?.pid)
  showToast(payload?.claim ? $t('CLI 已认领连接「{0}」', [asset.name]) : $t('CLI 打开连接「{0}」', [asset.name]))
}
function onOpenDialogEvent(e){ if(e.detail==='LLMWindow'){ openAiPanel(); return } if(e.detail) openDialog(e.detail) }
function onToastEvent(e){ if(e.detail) showToast(String(e.detail)) }
function onTabActivity(e){
  if(!settingBool('general/标签/标签闪烁提醒')) return
  const t=tabs.value.find(x=>String(x.assetId)===String(e.detail?.assetId))
  if(t && activeTab.value!==t) t.flash=true
}
function onWheelZoom(e){
  if(!settingBool('general/基本/滚轮缩放') || !(e.ctrlKey||e.metaKey)) return
  e.preventDefault()
  const steps=['80%','90%','100%','110%','125%']
  let i=steps.indexOf(appSettings['appearance/界面/整体缩放']); if(i<0)i=2
  i=Math.min(steps.length-1,Math.max(0,i+(e.deltaY<0?1:-1)))
  setAppSetting('appearance/界面/整体缩放',steps[i]); showToast($t('整体缩放 ')+steps[i])
}
// 自动检查更新（审计四-14）：启动后延迟查 + 按间隔周期查，非打扰提示
let autoUpdateTimer = null
async function autoCheckOnce(){
  if(!inTauriEnv() || !settingBool('general/基本/自动检查更新')) return
  try{
    const channel = appSettings['general/基本/更新通道'] || 'stable'
    const info = await invoke('check_update', { channel })
    if(info?.available) showToast($t('发现新版本 v{0}（{1} 通道），可在设置「关于与更新」中安装', [info.latest_version, channel]))
  }catch{}
}
function startAutoUpdateCheck(){
  setTimeout(autoCheckOnce, 15000)
  const hours = Math.max(1, Number(appSettings['general/基本/更新检查间隔（小时）']) || 24)
  clearInterval(autoUpdateTimer)
  autoUpdateTimer = setInterval(autoCheckOnce, hours * 3600000)
}
// 重启后新崩溃日志提示（审计四-28）
async function notifyNewCrashLogs(){
  if(!inTauriEnv()) return
  try{
    const rows = await invoke('crash_log_list')
    const list = Array.isArray(rows) ? rows : rows?.logs || []
    const latest = list.map(r=>r.modified || r.modified_at || r.mtime || 0).reduce((a,b)=>Math.max(a,b),0)
    const seen = Number(localStorage.getItem('lmdesk-crash-seen') || 0)
    if(latest > seen && seen > 0) showToast($t('检测到新的崩溃日志，可在设置「关于与更新」中查看与导出'))
    if(latest) localStorage.setItem('lmdesk-crash-seen', String(latest))
  }catch{}
}
return { route, routeCompName, aiPanelComp, routeComponent }
}
