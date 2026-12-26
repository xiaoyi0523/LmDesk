// App 快捷命令与标签页（自 App.vue 拆分，逻辑逐字搬移）
import { ref, reactive, computed, watch, nextTick } from 'vue'
import { viewByType } from './mock/data.js'
import { asyncComponent } from './registry.js'
import { inTauriEnv, recentRecord } from './api/tauri.js'
import { settingBool } from './api/app-settings.js'
import { checkAssetHealth } from './api/health.js'
import { t as $t } from './locales/index.js'
import { hashConn, hashList, hashMonitor, parseAppHash, setAppHash } from './app-route.js'
import { clearDbAdvancedPayload } from './api/db-advanced-tab.js'
import { clearAiFusionPayload } from './api/ai-fusion-tab.js'
import { stampTabInstance, releaseTabInstance, tabInstanceKey } from './tab-instances.js'
import { validateQuickCmd, loadQuickCmds, saveQuickCmds } from './quick-commands.js'

// 独立标签页（非连接）：不写 hash、不持久化，关闭回落来源标签
const SPECIAL_KINDS = new Set(['db-advanced', 'ai-fusion'])

function isMonitorAsset(asset) {
  return asset?.type === '资源监控' || asset?.type === 'Resource Monitor' || String(asset?.id || '').startsWith('monitor:')
}
function hashForAsset(asset, tabOrDetail) {
  if (isMonitorAsset(asset)) {
    const sid = asset.monitorSource?.id || String(asset.id).replace(/^monitor:/, '')
    const tab = typeof tabOrDetail === 'string' ? tabOrDetail : 'overview'
    return hashMonitor(sid, tab || 'overview')
  }
  const detail = tabOrDetail && typeof tabOrDetail === 'object' ? tabOrDetail : null
  return hashConn(asset.id, detail)
}

export function useAppTabs({ keyword, menu, submenu, panelMode, showAssets, railActive, showToast, tabs, activeTab, groups, clearAssetTree }){
// 存储损坏时备份原始数据并以空列表初始化，不抛异常（quick-commands.js）
const quickCmds = ref(loadQuickCmds(localStorage))
const filteredQuickCmds = computed(()=> quickCmds.value.filter(q=>!keyword.value||q.name.includes(keyword.value)||q.command.includes(keyword.value)))
const quickCmdFormOpen = ref(false)
const quickCmdForm = reactive({id:'',name:'',command:''})
const quickNameInput = ref(null)
function openQuickCmdForm(q){ Object.assign(quickCmdForm,q?{...q}:{id:'',name:'',command:''}); quickCmdFormOpen.value=true; nextTick(()=>quickNameInput.value?.focus()) }
function saveQuickCmd(){
  // 保存函数内统一校验：按钮 disabled 之外，Enter 保存同样拦空名称/空命令
  const v = validateQuickCmd(quickCmdForm)
  if(!v.ok){ showToast($t(v.reason==='empty-command' ? '命令不能为空' : '名称不能为空')); return }
  if(quickCmdForm.id){ const q=quickCmds.value.find(x=>x.id===quickCmdForm.id); if(q) Object.assign(q,{name:v.name,command:v.command}) }
  else quickCmds.value.push({id:'qc-'+Date.now(),name:v.name,command:v.command})
  saveQuickCmds(localStorage, quickCmds.value)
  quickCmdFormOpen.value=false; panelMode.value='quick'; showAssets.value=true; railActive.value='quick'
  showToast($t('快捷命令已保存'))
}
async function copyQuickCmd(q){
  try{ await navigator.clipboard.writeText(q.command); showToast($t('已复制命令，在终端粘贴执行')) }
  catch{ showToast(q.command) }
}
function openQuickCmdMenu(e,q){
  menu.value={x:Math.min(e.clientX,innerWidth-220),y:Math.min(e.clientY,innerHeight-200),asset:null,group:null,quickCmd:q,items:[
    {label:$t('操作'),disabled:true},{sep:true},
    {label:$t('创建快捷命令'),icon:'mdi-comment-plus-outline',action:'newQuickCmd'},
    {label:$t('复制命令'),icon:'mdi-content-copy',action:'copyQuickCmd',disabled:!q},
    {label:$t('编辑'),icon:'mdi-pencil-outline',action:'editQuickCmd',disabled:!q},
    {label:$t('删除'),icon:'mdi-delete-outline',action:'deleteQuickCmd',disabled:!q},
  ]}; submenu.value=null
}
function openAsset(asset, opts = {}){
  let t = tabs.value.find(x=>x.assetId===asset.id)
  if(!t){ t=stampTabInstance({assetId:asset.id,asset,connDetail:null}); tabs.value.push(t) }
  else if (asset.monitorSource) t.asset = { ...t.asset, ...asset }
  activeTab.value=t; t.flash=false
  if(!opts.skipHash) {
    if (isMonitorAsset(asset)) setAppHash(hashForAsset(asset, opts.monitorTab))
    else setAppHash(hashForAsset(asset, opts.connDetail || t.connDetail))
  }
  persistTabs()
  // 最近打开记录（真连接，fire-and-forget 不阻塞打开）
  if(asset.raw?.id && inTauriEnv()) recentRecord(asset.raw.id).catch(()=>{})
  // 打开时自动检测该连接（不阻塞打开；10 秒内刚检测过则跳过，防连点重复探活）
  if (!isMonitorAsset(asset)) checkAssetHealth(asset,{minIntervalMs:10000}).catch(()=>{})
}
function activateTab(t){
  t.flash=false; activeTab.value=t
  if (SPECIAL_KINDS.has(t.kind)) return
  if (isMonitorAsset(t.asset)) {
    panelMode.value = 'monitor'
    showAssets.value = true
    railActive.value = 'monitor'
    const p = parseAppHash()
    const sid = t.asset.monitorSource?.id || String(t.assetId).replace(/^monitor:/, '')
    const keepTab = (p.kind === 'monitor' && p.sourceId === sid && p.tab) ? p.tab : 'overview'
    setAppHash(hashForAsset(t.asset, keepTab))
  } else {
    setAppHash(hashForAsset(t.asset, t.connDetail))
  }
}
function openAdvancedTab(payload){
  let t = tabs.value.find(x=>x.assetId===payload.tabId)
  const label = `${payload.asset?.name || $t('当前连接')} · ${$t('数据库高级功能')}`
  if(!t){
    t=stampTabInstance({assetId:payload.tabId, kind:'db-advanced', label,
       asset:{id:payload.tabId, name:label, type:'数据库高级功能'},
       returnAssetId: activeTab.value?.assetId || null})
    tabs.value.push(t)
  } else {
    t.label=label; t.asset={...t.asset, name:label}
    if(activeTab.value && activeTab.value!==t) t.returnAssetId=activeTab.value.assetId
  }
  activeTab.value=t; t.flash=false
}
function openFusionTab(payload){
  let t = tabs.value.find(x=>x.assetId===payload.tabId)
  const label = $t('AI 融合中心')
  if(!t){
    t=stampTabInstance({assetId:payload.tabId, kind:'ai-fusion', label,
       asset:{id:payload.tabId, name:label, type:'AI 融合中心'},
       returnAssetId: activeTab.value?.assetId || null})
    tabs.value.push(t)
  } else if(activeTab.value && activeTab.value!==t) t.returnAssetId=activeTab.value.assetId
  activeTab.value=t; t.flash=false
}
function goBackFromAdvanced(t){
  const back = tabs.value.find(x=>x.assetId===t?.returnAssetId)
  if(back) activateTab(back)
  else { activeTab.value=null; setAppHash(hashList()) }
}
function middleCloseTab(t){ if(settingBool('general/标签/中键关闭标签') || settingBool('general/基本/中键关闭标签')) closeTab(t) }
function closeTab(t){
  const terminalTypes=['SSH','SFTP','FTP','Telnet',$t('串口'),$t('本地终端')]
  if(settingBool('general/标签/关闭前确认') && terminalTypes.includes(t.asset.type)
     && !confirm($t('确定关闭「{0}」标签吗？终端会话将断开。', [t.asset.name]))) return
  const closedId=t.assetId
  const returnId=SPECIAL_KINDS.has(t.kind) ? t.returnAssetId : null
  if(t.kind==='db-advanced') clearDbAdvancedPayload(closedId)
  if(t.kind==='ai-fusion') clearAiFusionPayload(closedId)
  tabs.value=tabs.value.filter(x=>x!==t)
  releaseTabInstance(t) // 释放实例代次，重开领新代次不复用已关闭实例
  // 关闭标签后收起并清除左侧树，避免展开箭头残留
  if(!tabs.value.some(x=>x.assetId===closedId)) clearAssetTree?.(closedId)
  if(activeTab.value===t){
    const next=tabs.value.find(x=>x.assetId===returnId)
      || tabs.value[tabs.value.length-1]||null
    activeTab.value=next
    if(next && !SPECIAL_KINDS.has(next.kind)) setAppHash(hashForAsset(next.asset, next.connDetail))
    else if(!next) setAppHash(hashList())
  }
  persistTabs()
}
function persistTabs(){
  try{ localStorage.setItem('lmdesk-open-tabs',JSON.stringify({ids:tabs.value.filter(t=>!SPECIAL_KINDS.has(t.kind)).map(t=>t.assetId),active:SPECIAL_KINDS.has(activeTab.value?.kind)?activeTab.value.returnAssetId:activeTab.value?.assetId||null})) }catch{}
}
let tabsRestored=false
function restoreTabs(){
  // 地址栏 #/conn/… 始终优先；「恢复上次标签」只负责把多标签重新打开
  try{
    const saved=JSON.parse(localStorage.getItem('lmdesk-open-tabs')||'null')
    if(saved?.ids?.length && settingBool('general/标签/恢复上次标签') && !tabsRestored){
      const flat=groups.value.flatMap(g=>g.assets)
      for(const id of saved.ids){ const a=flat.find(x=>String(x.id)===String(id)); if(a && !tabs.value.some(t=>t.assetId===a.id)) tabs.value.push(stampTabInstance({assetId:a.id,asset:a})) }
      if(tabs.value.length) tabsRestored=true
    }
  }catch{}
}
watch([tabs,activeTab],persistTabs,{deep:false})
// 每标签各渲染自己的视图组件（App.vue 每标签独立 KeepAlive 容器）
function viewForTab(t){
  if(!t) return null
  if(t.kind==='db-advanced') return asyncComponent('DbAdvancedView')
  if(t.kind==='ai-fusion') return asyncComponent('AiFusionView')
  return asyncComponent(viewByType[t.asset.type])
}
const activeView = computed(()=> viewForTab(activeTab.value))
// 首页快捷键提示跟随用户绑定实时更新
return { quickCmds, filteredQuickCmds, quickCmdFormOpen, quickCmdForm, quickNameInput, openQuickCmdForm, saveQuickCmd, copyQuickCmd, openQuickCmdMenu, openAsset, activateTab, openAdvancedTab, openFusionTab, goBackFromAdvanced, middleCloseTab, closeTab, persistTabs, restoreTabs, activeView, viewForTab, tabInstanceKey }
}
