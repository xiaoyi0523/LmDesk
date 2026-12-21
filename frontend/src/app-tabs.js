// App 快捷命令与标签页（自 App.vue 拆分，逻辑逐字搬移）
import { ref, reactive, computed, watch, nextTick } from 'vue'
import { viewByType } from './mock/data.js'
import { asyncComponent } from './registry.js'
import { inTauriEnv, recentRecord } from './api/tauri.js'
import { settingBool } from './api/app-settings.js'
import { checkAssetHealth } from './api/health.js'
import { t as $t } from './locales/index.js'
import { hashConn, hashList, setAppHash } from './app-route.js'

export function useAppTabs({ keyword, menu, submenu, panelMode, showAssets, railActive, showToast, tabs, activeTab, groups }){
const quickCmds = ref(JSON.parse(localStorage.getItem('lmdesk-quick-commands')||'[]'))
const filteredQuickCmds = computed(()=> quickCmds.value.filter(q=>!keyword.value||q.name.includes(keyword.value)||q.command.includes(keyword.value)))
const quickCmdFormOpen = ref(false)
const quickCmdForm = reactive({id:'',name:'',command:''})
const quickNameInput = ref(null)
function openQuickCmdForm(q){ Object.assign(quickCmdForm,q?{...q}:{id:'',name:'',command:''}); quickCmdFormOpen.value=true; nextTick(()=>quickNameInput.value?.focus()) }
function saveQuickCmd(){
  if(quickCmdForm.id){ const q=quickCmds.value.find(x=>x.id===quickCmdForm.id); if(q) Object.assign(q,{name:quickCmdForm.name.trim(),command:quickCmdForm.command.trim()}) }
  else quickCmds.value.push({id:'qc-'+Date.now(),name:quickCmdForm.name.trim(),command:quickCmdForm.command.trim()})
  localStorage.setItem('lmdesk-quick-commands',JSON.stringify(quickCmds.value))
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
  if(!t){ t={assetId:asset.id,asset}; tabs.value.push(t) }
  activeTab.value=t; t.flash=false
  if(!opts.skipHash) setAppHash(hashConn(asset.id))
  persistTabs()
  // 最近打开记录（真连接，fire-and-forget 不阻塞打开）
  if(asset.raw?.id && inTauriEnv()) recentRecord(asset.raw.id).catch(()=>{})
  // 打开时自动检测该连接（不阻塞打开；10 秒内刚检测过则跳过，防连点重复探活）
  checkAssetHealth(asset,{minIntervalMs:10000}).catch(()=>{})
}
function activateTab(t){
  t.flash=false; activeTab.value=t
  setAppHash(hashConn(t.assetId))
}
function middleCloseTab(t){ if(settingBool('general/标签/中键关闭标签') || settingBool('general/基本/中键关闭标签')) closeTab(t) }
function closeTab(t){
  const terminalTypes=['SSH','SFTP','FTP','Telnet',$t('串口'),$t('本地终端')]
  if(settingBool('general/标签/关闭前确认') && terminalTypes.includes(t.asset.type)
     && !confirm($t('确定关闭「{0}」标签吗？终端会话将断开。', [t.asset.name]))) return
  tabs.value=tabs.value.filter(x=>x!==t)
  if(activeTab.value===t){
    const next=tabs.value[tabs.value.length-1]||null
    activeTab.value=next
    setAppHash(next ? hashConn(next.assetId) : hashList())
  }
  persistTabs()
}
function persistTabs(){
  try{ localStorage.setItem('lmdesk-open-tabs',JSON.stringify({ids:tabs.value.map(t=>t.assetId),active:activeTab.value?.assetId||null})) }catch{}
}
let tabsRestored=false
function restoreTabs(){
  // 地址栏 #/conn/… 始终优先；「恢复上次标签」只负责把多标签重新打开
  try{
    const saved=JSON.parse(localStorage.getItem('lmdesk-open-tabs')||'null')
    if(saved?.ids?.length && settingBool('general/标签/恢复上次标签') && !tabsRestored){
      const flat=groups.value.flatMap(g=>g.assets)
      for(const id of saved.ids){ const a=flat.find(x=>String(x.id)===String(id)); if(a && !tabs.value.some(t=>t.assetId===a.id)) tabs.value.push({assetId:a.id,asset:a}) }
      if(tabs.value.length) tabsRestored=true
    }
  }catch{}
}
watch([tabs,activeTab],persistTabs,{deep:false})
const activeView = computed(()=>{
  if(!activeTab.value) return null
  const n = viewByType[activeTab.value.asset.type]
  return asyncComponent(n)
})
// 首页快捷键提示跟随用户绑定实时更新
return { quickCmds, filteredQuickCmds, quickCmdFormOpen, quickCmdForm, quickNameInput, openQuickCmdForm, saveQuickCmd, copyQuickCmd, openQuickCmdMenu, openAsset, activateTab, middleCloseTab, closeTab, persistTabs, restoreTabs, activeView }
}
