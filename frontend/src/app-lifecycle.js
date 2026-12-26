// App 路由与全局事件生命周期（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { asyncComponent } from './registry.js'
import { inTauriEnv, onEvent } from './api/tauri.js'
import { initHealth } from './api/health.js'
import { appSettings, loadAppSettings, setAppSetting, settingBool } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { parseAppHash, hashHome, hashList, hashSetting, setAppHash } from './app-route.js'
import { syncSources, selectSource, monitorState, startResidentAlertSampling, stopResidentAlertSampling } from './api/monitor-store.js'
import { alertMonitorIntent, METRIC_LABEL } from './api/alert-engine.js'
import { setPendingDbNav } from './api/tools.js'
import { startScheduleTicker, stopScheduleTicker } from './api/write-guard.js'
import { taskReconcile } from './api/safety-tasks.js'
import { markClaimed, markReleasedById, syncClaims } from './api/cli-claim.js'
import { invoke } from './api/tauri.js'
import { dispatchSceneIntent } from './app-intent.js'
import { notifySystem } from './api/system-notify.js'
import { transferPanelOpen } from './api/transfers.js'
import { runAiAction } from './components/ai-inline/ai-inline.js'
import { storage } from './utils/storage.js'

export function useAppLifecycle({ openAiPanel, loadRealAssets, restoreTabs, groups, panelMode, showAssets, confirmBox, allFlatAssets, closeMenus, openDialog, showToast, tabs, activeTab, closeAskTrayOk, closeAskChoice, closeAskRemember, closeAskOpen, installHotkeys, uninstallHotkeys, onDbState, openAsset, loadAppearanceSettings, openMonitor, railActive, restorePin, syncEmptyGroups, feedOpen, openSchedule, closeSchedule }){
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
  if(p.kind==='setting'){ route.value='setting'; closeSchedule?.(); return }
  if(p.kind==='editor'){ route.value='editor'; closeSchedule?.(); return }
  if(p.kind==='monitor'){ closeSchedule?.(); restoreMonitorRoute(p); return }
  route.value='home'
  // schedule hash 同步（死链修复）：前进/后退/深链 #/schedule/<taskId>
  // 真打开自动化并定位任务；离开 schedule 时关掉自动化页，
  // 不再与首页互相盖住。
  if(p.kind==='schedule'){ if(feedOpen) feedOpen.value=false; openSchedule?.(p.taskId); return }
  closeSchedule?.()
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
  // CLI 请求（open/claim/release/prefill）：一律按 asset_id 精确匹配，
  // 无名称 fallback（审计 C02）；处理完调 cli_ack 回执（C14），
  // 监听全部注册后才报 cli_frontend_ready，并用 cli_claims() 恢复认领。
  if(inTauriEnv()){
    Promise.all([
      onEvent('cli-open',onCliOpen).then(off=>{ offCliOpen = off }),
      onEvent('cli-release',onCliRelease).then(off=>{ offCliRelease = off }),
      onEvent('cli-send',onCliSend).then(off=>{ offCliSend = off }),
    ]).then(async ()=>{
      try{ syncClaims(await invoke('cli_claims')) }catch{}
      try{ await invoke('cli_frontend_ready') }catch{}
    }).catch(()=>{})
  }
  // 后端事件桥（死链修复）：Tauri 事件名与 window 事件名不一致，
  // 此前 schedule-feed/schedule-toast/task-failed/schedule-remind
  // 前端无监听、默认通知渠道发进虚空。统一桥接成 lmdesk:* window
  // 事件，由 write-guard/HomeFeed 监听处理。
  if(inTauriEnv()){
    for(const name of ['schedule-feed','schedule-toast','task-failed','schedule-remind','backup-finished','system-notify-click'])
      onEvent(name,(p)=>dispatchEvent(
        new CustomEvent('lmdesk:'+name,{ detail:p }))).catch(()=>{})
    // 托盘事故/审批摘要点击跳转（事件 + 窗口重建后 pending 取走）
    const onTrayNav = (target)=>{
      if(target==='approvals'){ if(feedOpen) feedOpen.value=false; openSchedule?.() }
      else { activeTab.value=null; if(feedOpen) feedOpen.value=true; setAppHash(hashHome()) }
    }
    onEvent('tray-navigate',(p)=>onTrayNav(p?.target)).catch(()=>{})
    invoke('tray_take_pending_nav').then((t)=>{ if(t) onTrayNav(t) }).catch(()=>{})
  }
  // 场景链阶段 1：常驻低频采样（与自动化指标触发器同生命周期）
  startResidentAlertSampling(()=>allFlatAssets?.value
    || groups.value.flatMap(g=>g.assets))
  addEventListener('lmdesk:alert',onAlertEvent)
  addEventListener('lmdesk:backup-finished',onBackupFinished)
  addEventListener('lmdesk:transfer-finished',onTransferFinished)
  addEventListener('lmdesk:connection-status',onConnectionStatus)
  addEventListener('lmdesk:system-notify-click',onSystemNotifyClick)
  addEventListener('lmdesk:task-failed',onTaskFailed)
  addEventListener('lmdesk:schedule-toast',onScheduleToast)
  addEventListener('lmdesk:confirm',onConfirmEvent)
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
let offCliRelease = null
let offCliSend = null
onUnmounted(()=>{ stopResidentAlertSampling(); removeEventListener('lmdesk:alert',onAlertEvent); removeEventListener('lmdesk:backup-finished',onBackupFinished); removeEventListener('lmdesk:transfer-finished',onTransferFinished); removeEventListener('lmdesk:connection-status',onConnectionStatus); removeEventListener('lmdesk:system-notify-click',onSystemNotifyClick); removeEventListener('lmdesk:task-failed',onTaskFailed); removeEventListener('lmdesk:schedule-toast',onScheduleToast); removeEventListener('lmdesk:confirm',onConfirmEvent); removeEventListener('wheel',onWheelZoom); removeEventListener('lmdesk:tab-activity',onTabActivity); removeEventListener('hashchange',syncRoute); removeEventListener('click',closeMenus); removeEventListener('lmdesk:open-dialog',onOpenDialogEvent); removeEventListener('lmdesk:toast',onToastEvent); removeEventListener('lmdesk:db-state',onDbState); offCloseAsk?.(); offCliOpen?.(); offCliRelease?.(); offCliSend?.(); uninstallHotkeys(); stopScheduleTicker() })
// 告警通知点击直达监控（带高亮），恢复通知只告知
function onAlertEvent(e){
  const { event, incident } = e.detail || {}
  if(!event || !incident) return
  const label = $t(METRIC_LABEL[event.metric] || event.metric)
  if(event.kind==='recovered'){
    showToast($t('告警已恢复：{0} {1} 回到 {2}%',
      [incident.source_name || $t('本机'), label, Math.round(event.value)]))
    notifySystem({ category:'alert', level:'info',
      title:$t('告警已恢复'), dedupeKey:'alert-recovered:'+incident.id,
      body:$t('{0} {1} 回到 {2}%', [incident.source_name || $t('本机'), label, Math.round(event.value)]),
      target:{ kind:'monitor', sourceId:incident.source_id || 'local' } })
    return
  }
  showToast($t('监控告警：{0} {1} {2}%（阈值 {3}%）',
    [incident.source_name || $t('本机'), label,
     Math.round(event.value), event.threshold]),
    { label:$t('看监控'), fn:()=>dispatchSceneIntent(alertMonitorIntent(incident)) })
  notifySystem({ category:'alert', level:'urgent',
    title:$t('监控告警'), dedupeKey:'alert:'+incident.id,
    body:$t('{0} {1} {2}%（阈值 {3}%）', [incident.source_name || $t('本机'),
      label, Math.round(event.value), event.threshold]),
    target:{ kind:'monitor', sourceId:incident.source_id || 'local',
      tab: incident.metric==='disk' ? 'disk' : 'processes',
      inspector:{ title:'诊断', objectName:incident.source_name || $t('本机'),
        text:$t('{0} {1} {2}%（阈值 {3}%）', [incident.source_name || $t('本机'),
          label, Math.round(event.value), event.threshold]) } } })
  dispatchEvent(new CustomEvent('lmdesk:schedule-feed',{ detail:{ alert:true } }))
}
// 任务失败通知点击直达那次运行日志（open-run），不只打开应用
function onTaskFailed(e){
  const p = e.detail || {}
  const runId = p.id || p.run_id || ''
  const taskId = p.schedule_id || p.task_id || ''
  showToast($t('任务失败：{0}', [p.title || p.error || '']),
    { label:$t('看日志'), fn:()=>dispatchSceneIntent({
      kind:'open-run', mode:'execute',
      source:{ module:'notification', label:$t('失败通知') },
      target:{ taskId, runId }, payload:{} }) })
  notifySystem({ category:'automation', level:'warning',
    title:$t('自动化执行失败'), body:String(p.title || p.error || ''),
    dedupeKey:'task-failed:'+runId,
    target:{ kind:'open-run', taskId, runId,
      inspector:{ title:'失败诊断', objectName:String(p.title || ''),
        text:String(p.error || p.title || '') } } })
}
function onScheduleToast(e){
  const p = e.detail || {}
  const text = [p.title, p.text].filter(Boolean).join('：')
  if(!text) return
  const runId = p.run_id || '', taskId = p.schedule_id || ''
  showToast(text, (runId || taskId) ? { label:$t('看日志'),
    fn:()=>dispatchSceneIntent({ kind:'open-run', mode:'execute',
      source:{ module:'notification', label:$t('自动化通知') },
      target:{ taskId, runId }, payload:{} }) } : undefined)
  if(p.level==='warning' || p.level==='urgent' || p.level==='critical')
    notifySystem({ category:'automation',
      level: p.level==='info' ? 'info' : 'warning',
      title:String(p.title || $t('自动化通知')), body:String(p.text || ''),
      dedupeKey:'schedule-toast:'+(runId || text),
      target:{ kind:'open-run', taskId, runId,
        inspector:{ title:'失败诊断', objectName:String(p.title || ''),
          text:String(p.text || '') } } })
}
function onBackupFinished(e){
  const p = e.detail || {}
  if(p.ok){
    showToast($t('自动备份完成'))
    notifySystem({ category:'backup', level:'info', title:$t('自动备份完成'),
      body:String(p.path || ''), target:{ kind:'setting' } })
  } else {
    showToast($t('自动备份失败：{0}', [p.error || '']))
    notifySystem({ category:'backup', level:'warning', title:$t('自动备份失败'),
      body:String(p.error || ''), target:{ kind:'setting',
        inspector:{ title:'诊断', objectName:$t('自动备份'),
          text:String(p.error || '') } } })
  }
}
function onTransferFinished(e){
  const p = e.detail || {}
  const done = p.status==='done'
  notifySystem({ category:'transfer', level: done ? 'info' : 'warning',
    title: done ? $t('传输完成') : $t('传输失败'),
    body: done ? String(p.name || '') : [p.name, p.error].filter(Boolean).join('：'),
    dedupeKey:'transfer:'+p.id, target:{ kind:'transfers',
      ...(done ? {} : { inspector:{ title:'诊断',
        objectName:String(p.name || ''), text:String(p.error || '') } }) } })
}
function onConnectionStatus(e){
  const p = e.detail || {}
  if(p.status==='offline')
    notifySystem({ category:'connection', level:'warning',
      title:$t('连接断开'), body:[p.name, p.error].filter(Boolean).join('：'),
      dedupeKey:'conn-off:'+p.asset_id, target:{ kind:'home',
        inspector:{ title:'诊断', objectName:String(p.name || ''),
          text:String(p.error || p.name || '') } } })
  else
    notifySystem({ category:'connection', level:'info',
      title:$t('连接已恢复'), body:String(p.name || ''),
      dedupeKey:'conn-on:'+p.asset_id, target:{ kind:'home' } })
}
// 系统通知点击定位：后端 on_action 已 show 主窗口，这里按 target 跳页
function onSystemNotifyClick(e){
  const t = e.detail?.target
  if(!t || typeof t !== 'object') return
  if(t.kind==='open-run')
    dispatchSceneIntent({ kind:'open-run', mode:'execute',
      source:{ module:'system-notification', label:$t('系统通知') },
      target:{ taskId:t.taskId || '', runId:t.runId || '' }, payload:{} })
  else if(t.kind==='open-schedule') openSchedule?.(t.taskId || undefined)
  else if(t.kind==='monitor')
    dispatchSceneIntent({ kind:'open-monitor', mode:'execute',
      source:{ module:'system-notification', label:$t('系统通知') },
      target:{ monitorSourceId:t.sourceId || 'local',
        monitorTab:t.tab || 'overview' }, payload:{} })
  else if(t.kind==='setting') setAppHash(hashSetting('general'))
  else if(t.kind==='transfers') transferPanelOpen.open = true
  else if(t.kind==='home') setAppHash(hashHome())
  // 通知直达悬浮弹窗：与跳转并行，诊断结果原位呈现不进聊天框
  const ins = t.inspector
  if(ins && typeof ins === 'object')
    runAiAction('generic.analyze', { text:String(ins.text || ''),
      title:ins.title || '诊断', objectName:String(ins.objectName || ''),
      selection:String(ins.text || ''),
      evidence:[{ label:$t('通知'), value:String(ins.text || '—') }] })
}
// 统一确认通道（confirm-execute）：各模块发 lmdesk:confirm，壳层弹窗
function onConfirmEvent(e){
  const d = e.detail || {}
  if(confirmBox) confirmBox.value = { title:d.title || $t('确认'),
    msg:d.msg || '', plain:!!d.plain, ok:d.ok || (()=>{}) }
  else if(confirm(d.msg || d.title || '')) d.ok?.()
}
// CLI 回执：request_id 绑定，失败如实 ack ok=false，不假成功（C14）
function cliAck(payload, ok, detail){
  if(!inTauriEnv() || !payload?.request_id) return
  invoke('cli_ack', { requestId: payload.request_id, ok: !!ok, detail: detail || '' }).catch(()=>{})
}
function cliAssetId(payload){
  const id = payload?.asset_id ?? payload?.id
  return id == null || String(id) === '' ? null : String(id)
}
async function findCliAsset(payload){
  const id = cliAssetId(payload)
  if(!id) return null
  const find = () => groups.value.flatMap(g=>g.assets)
    .find(a=>String(a.id)===id) || null
  let asset = find()
  if(!asset && inTauriEnv()){ await loadRealAssets(); asset = find() }
  return asset
}
async function onCliOpen(payload){
  // 只按 asset_id 精确匹配，绝不回退同名连接（C02）
  const asset = await findCliAsset(payload)
  if(!asset){
    showToast($t('CLI 请求打开「{0}」，但连接列表里没找到（连接库未解锁？）', [cliAssetId(payload)||'']))
    cliAck(payload, false, $t('连接不存在或连接库未解锁'))
    return
  }
  openAsset(asset)
  const claimed = !!(payload?.claim || payload?.lease_id)
  if(claimed) markClaimed(asset, payload?.holder_label, payload?.lease_id)
  showToast(claimed ? $t('CLI 已认领连接「{0}」', [asset.name]) : $t('CLI 打开连接「{0}」', [asset.name]))
  cliAck(payload, true, '')
}
function onCliRelease(payload){
  const id = cliAssetId(payload)
  if(!id) return
  markReleasedById(id)
  showToast($t('CLI 已释放连接「{0}」', [payload?.name||id]))
}
async function onCliSend(payload){
  // 外部预填走场景意图通道：只填不回车，不绕过危险确认；
  // 终端真正写入后由 ShellView/SshTerminal 回执 cli_ack，
  // 未就绪退回剪贴板时 ack ok=false，不在此假成功。
  const asset = await findCliAsset(payload)
  if(!asset){
    showToast($t('CLI 请求发送命令，但连接「{0}」不存在', [cliAssetId(payload)||'']))
    cliAck(payload, false, $t('连接不存在或连接库未解锁'))
    return
  }
  if(activeTab.value?.assetId!==asset.id) openAsset(asset)
  dispatchSceneIntent({ kind:'open-terminal',
    mode: 'prefill',
    source:{ module:'cli', label:'CLI' },
    target:{ assetId: asset.id },
    payload:{ command: String(payload?.text||''),
      cliRequestId: payload?.request_id || null } })
}
function onOpenDialogEvent(e){ if(e.detail==='LLMWindow'){ openAiPanel(); return } if(e.detail) openDialog(e.detail) }
function onToastEvent(e){ if(e.detail) showToast($t(String(e.detail))) } // 存储层等无 i18n 依赖模块发中文键，此处翻译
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
    if(info?.available){
      showToast($t('发现新版本 v{0}（{1} 通道），可在设置「关于与更新」中安装', [info.latest_version, channel]))
      notifySystem({ category:'update', level:'info', title:$t('发现新版本'),
        body:$t('v{0}（{1} 通道），可在设置「关于与更新」中安装', [info.latest_version, channel]),
        dedupeKey:'update:'+info.latest_version, target:{ kind:'setting' } })
    }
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
    const seen = Number(storage.readString('lmdesk-crash-seen') || 0)
    if(latest > seen && seen > 0) showToast($t('检测到新的崩溃日志，可在设置「关于与更新」中查看与导出'))
    if(latest) storage.writeString('lmdesk-crash-seen', String(latest))
  }catch{}
}
return { route, routeCompName, aiPanelComp, routeComponent }
}
