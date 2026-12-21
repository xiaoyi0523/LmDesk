// App 路由与全局事件生命周期（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { asyncComponent } from './registry.js'
import { inTauriEnv, onEvent } from './api/tauri.js'
import { initHealth } from './api/health.js'
import { appSettings, loadAppSettings, setAppSetting, settingBool } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { parseAppHash, hashList, setAppHash } from './app-route.js'

export function useAppLifecycle({ openAiPanel, loadRealAssets, restoreTabs, groups, panelMode, showAssets, closeMenus, openDialog, showToast, tabs, activeTab, closeAskTrayOk, closeAskChoice, closeAskRemember, closeAskOpen, installHotkeys, uninstallHotkeys, onDbState, openAsset, loadAppearanceSettings }){
const route = ref('home')
const routeCompName = computed(()=>({setting:'Setting',editor:'Editor',monitor:'MonitorView'})[route.value])
const aiPanelComp = computed(()=> asyncComponent('LLMWindow'))
const routeComponent = computed(()=> asyncComponent(routeCompName.value))
function findAssetById(id){
  return groups.value.flatMap(g=>g.assets).find(a=>String(a.id)===String(id))
}
/** 按地址栏 hash 切到对应页；conn 打开时 skipHash 避免回写循环 */
function syncRoute(){
  const p = parseAppHash()
  if(p.kind==='setting'){ route.value='setting'; return }
  if(p.kind==='editor'){ route.value='editor'; return }
  if(p.kind==='monitor'){ route.value='monitor'; return }
  route.value='home'
  if(p.kind==='agent'){ openAiPanel(); return }
  if(p.kind==='conn' && p.id){
    const a = findAssetById(p.id)
    if(a) openAsset(a, { skipHash: true })
    return
  }
  // list / 空 hash：回到连接列表（保留已打开标签，只取消激活）
  activeTab.value=null
}
onMounted(async ()=>{
  syncRoute()
  await loadRealAssets()
  await loadAppSettings()
  restoreTabs()
  // 资源加载后再应用一次 hash（刷新 #/conn/… 时首轮可能还找不到连接）
  syncRoute()
  // 空地址归一到 #/list，刷新后路径稳定可读
  if(!location.hash || location.hash==='#' || location.hash==='#/') setAppHash(hashList())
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
  installHotkeys()
})
let offCloseAsk = null
let offCliOpen = null
onUnmounted(()=>{ removeEventListener('wheel',onWheelZoom); removeEventListener('lmdesk:tab-activity',onTabActivity); removeEventListener('hashchange',syncRoute); removeEventListener('click',closeMenus); removeEventListener('lmdesk:open-dialog',onOpenDialogEvent); removeEventListener('lmdesk:toast',onToastEvent); removeEventListener('lmdesk:db-state',onDbState); offCloseAsk?.(); offCliOpen?.(); uninstallHotkeys() })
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
return { route, routeCompName, aiPanelComp, routeComponent }
}
