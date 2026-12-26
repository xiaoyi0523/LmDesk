// App 目录/快捷选择/批量创建/菜单动作/快捷键（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, nextTick } from 'vue'
import { asyncComponent } from './registry.js'
import { inTauriEnv, assetCreate, settingSet, invoke } from './api/tauri.js'
import { friendlyError } from './utils/errors.js'
import { installGlobalHotkeys, onHotkey, onBindingsChange } from './utils/hotkeys.js'
import { setPendingDbNav } from './api/tools.js'
import { setAppSetting } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { isBuiltinAsset } from './builtin-assets.js'
import { dispatchSceneIntent } from './app-intent.js'
import { crossModuleMenuItems } from './scene-actions2.js'
import { monitorSourceIdForAsset, connBackupDraftIntent,
  connectionInfoText } from './scene-actions.js'
import { hashList, hashConn, setAppHash } from './app-route.js'
import { saveQuickCmds } from './quick-commands.js'
import { storage } from './utils/storage.js'

export function useAppActions({ groups, emptyGroups, showEmptyGroups, showToast, openAsset, keyword, loadRealAssets, mockGroups, kindType, menu, closeMenus, searching, showAssets, panelMode, openCreateMenu, openAiPanel, applyThemeSetting, activeTab, tabs, tunnelOpen, queryHistoryOpen, syncAsset, scanOpen, allFlatAssets, confirmBox, deleteAsset, clipboard, copyAsset, pasteClipboard, checkOneAsset, checkAllAssets, toggleFavorite, openTagEditor, openQuickCmdForm, copyQuickCmd, quickCmds, openAssetForm, typeKind, healthFilter, envFilters, envFilter, allTags, activeTag, onlyFavorite, toggleDensity, cycleSort, unlockOpen, dialogComp, searchComp, historyComp, rail, railClick, closeTab, bindingsVersion, dbNav, newWindow, winControl, checkUpdate, feedbackOpen, cleanInvalidData, togglePin }){
const dirDialogOpen=ref(false); const dirName=ref(''); const dirNameInput=ref(null)
function openDirDialog(){ dirName.value=''; dirDialogOpen.value=true; nextTick(()=>dirNameInput.value?.focus()) }
function createDirectory(){
  const name=dirName.value.trim(); if(!name) return
  if(groups.value.some(g=>g.name===name)){ showToast($t('目录已存在')); return }
  emptyGroups.value=[...emptyGroups.value,name]
  // 空分组入连接库（审计四-32）；未解锁时暂存 localStorage，启动同步时迁移
  storage.write('lmdesk-empty-groups',emptyGroups.value,{validate:Array.isArray})
  if(inTauriEnv()) invoke('empty_groups_set',{groups:emptyGroups.value})
    .then(()=>storage.remove('lmdesk-empty-groups')).catch(()=>{})
  if(showEmptyGroups) showEmptyGroups.value=true // 新建空目录立刻可见
  dirDialogOpen.value=false; showToast($t('目录「{0}」已创建，右键目录可新建连接', [name]))
}
// 添加快捷连接选择器（参考实现请选择资产：搜索+多选+已选择 N 个/确定；确定打开所选连接）
const quickPickOpen=ref(false); const quickPickKw=ref(''); const quickPickSel=ref([])
const quickPickList=computed(()=> groups.value.flatMap(g=>g.assets)
  .filter(a=>!quickPickKw.value||a.name.toLowerCase().includes(quickPickKw.value.toLowerCase())))
function toggleQuickPick(id){
  quickPickSel.value=quickPickSel.value.includes(id)?quickPickSel.value.filter(x=>x!==id):[...quickPickSel.value,id]
}
function confirmQuickPick(){
  const list=groups.value.flatMap(g=>g.assets).filter(a=>quickPickSel.value.includes(a.id))
  quickPickOpen.value=false; quickPickSel.value=[]
  list.forEach(a=>openAsset(a))
  if(list.length) showToast($t('已打开 {0} 个连接', [list.length]))
}
// 批量导入（参考实现右键更多两项）
const batchDialog=ref(null); const batchText=ref(''); const batchErr=ref(''); const batchBusy=ref(false)
function openBatch(kind){
  batchText.value=''; batchErr.value=''
  batchDialog.value=kind==='ssh'
    ? {kind,title:$t('通过文本批量导入SSH'),hint:$t('每行一个：名称 主机 端口 用户 密码（空格分隔，端口/用户/密码可省，默认 22/root）'),ph:'web1 192.168.1.10 22 root mypass\nweb2 192.168.1.11'}
    : {kind,title:$t('批量创建 Docker 连接'),hint:$t('每行一个：名称 socket路径或主机（主机可带 :端口）'),ph:$t('本机Docker /var/run/docker.sock\n远端Docker 192.168.1.20:2375')}
}
async function doBatchCreate(){
  if(batchBusy.value) return
  const lines=batchText.value.split('\n').map(l=>l.trim()).filter(Boolean)
  const items=[]
  for(const line of lines){
    const parts=line.split(/\s+/)
    if(batchDialog.value.kind==='ssh'){
      if(parts.length<2){ batchErr.value=$t('格式不对：{0}', [line]); return }
      items.push({name:parts[0],kind:'ssh',host:parts[1],port:Number(parts[2])||22,username:parts[3]||'root',password:parts[4]||''})
    }else{
      if(parts.length<2){ batchErr.value=$t('格式不对：{0}', [line]); return }
      const target=parts[1]
      if(target.startsWith('/')) items.push({name:parts[0],kind:'docker',host:target,port:0,username:'',password:''})
      else{ const [h,pt]=target.split(':'); items.push({name:parts[0],kind:'docker',host:h,port:Number(pt)||2375,username:'',password:''}) }
    }
  }
  batchBusy.value=true
  try{
    if(inTauriEnv()){
      for(const it of items) await assetCreate({id:'',name:it.name,kind:it.kind,group:null,host:it.host,port:it.port||null,
        username:it.username||null,password:it.password||null,database:null,favorite:false,tags:[],extra:{},
        created_at:0,updated_at:0,last_connected_at:null})
      await loadRealAssets(keyword.value||null)
    }else{
      let g=mockGroups.value.find(x=>x.name==='未分组')
      if(!g){ g={name:'未分组',assets:[]}; mockGroups.value.push(g) }
      for(const it of items) g.assets.push({id:'mock-'+Date.now()+'-'+Math.random(),name:it.name,
        type:kindType[it.kind],host:it.host,port:it.port,user:it.username,ping:0,group:'未分组',favorite:false,tags:[]})
    }
    showToast($t('已创建 {0} 个连接{1}', [items.length, inTauriEnv()?'':$t('（浏览器模拟）')]))
    batchDialog.value=null
  }catch(e){ batchErr.value=$t('创建失败：')+friendlyError(e) }
  finally{ batchBusy.value=false }
}
function menuClick(m){
  if(menu.value?.tnodeRow){
    const row=menu.value.tnodeRow; menu.value=null
    if(m.action && !m.disabled) dbNav(row.assetId,{...(row.nav||{}),action:'tnodeMenu:'+m.action})
    return
  }
  if(menu.value?.dbRow || menu.value?.catRow){
    const row=menu.value.dbRow||menu.value.catRow; menu.value=null
    if(m.action==='dbCopyName'){ navigator.clipboard?.writeText(row.db).catch(()=>{}); showToast($t('已复制库名 ')+row.db) }
    else if(m.action==='dbSearch'){ searching.value=true }
    else if(m.action==='dbSelectAll'){ dbNav(row.assetId,{db:row.db}) }
    else if(m.action?.startsWith('cat')) dbNav(row.assetId,{db:row.db,cat:row.cat?.label,action:m.action})
    return
  }
  if(m.submenu||m.disabled) return
  const asset = menu.value?.asset, group = menu.value?.group, quickCmd = menu.value?.quickCmd
  closeMenus()
  switch(m.action){
    case 'newGroup': openDirDialog(); break
    case 'groupRename': {
      if(!group) break
      const next = prompt($t('将目录「{0}」改名为：', [group]), group)?.trim()
      if(!next || next===group) break
      if(groups.value.some(g=>g.name===next)){ showToast($t('目录已存在')); break }
      ;(async()=>{
        try{
          if(inTauriEnv()){
            const n = await invoke('group_rename',{old:group,new:next})
            emptyGroups.value = emptyGroups.value.map(g=>g===group?next:g)
            showToast($t('目录已改名，影响 {0} 个连接', [n]))
            await loadRealAssets(keyword.value||null)
          } else {
            emptyGroups.value = emptyGroups.value.map(g=>g===group?next:g)
            for(const g of mockGroups.value) if(g.name===group){ g.name=next; g.assets.forEach(a=>a.group=next) }
            showToast($t('目录已改名（浏览器模拟）'))
          }
        }catch(e){ showToast($t('目录改名失败：')+friendlyError(e)) }
      })()
      break
    }
    case 'groupDelete': {
      if(!group) break
      if(!confirm($t('删除目录「{0}」？其中连接将移回未分组，连接本身不删除', [group]))) break
      ;(async()=>{
        try{
          if(inTauriEnv()){
            const n = await invoke('group_delete',{name:group})
            emptyGroups.value = emptyGroups.value.filter(g=>g!==group)
            showToast($t('目录已删除，{0} 个连接移回未分组', [n]))
            await loadRealAssets(keyword.value||null)
          } else {
            emptyGroups.value = emptyGroups.value.filter(g=>g!==group)
            const mg = mockGroups.value.find(g=>g.name===group)
            if(mg){ mg.name='未分组'; mg.assets.forEach(a=>a.group='未分组') }
            showToast($t('目录已删除（浏览器模拟）'))
          }
        }catch(e){ showToast($t('目录删除失败：')+friendlyError(e)) }
      })()
      break
    }
    case 'quickPick': quickPickKw.value=''; quickPickSel.value=[]; quickPickOpen.value=true; break
    case 'localScan': scanOpen.value=true; break
    case 'newAsset': showAssets.value=true; panelMode.value='assets'; openCreateMenu(null); break
    case 'recent': historyComp.value=asyncComponent('RecentHistory') || asyncComponent('GlobalSearch'); break
    case 'quickSearch': searchComp.value=asyncComponent('GlobalSearch'); break
    case 'reload': location.reload(); break
    case 'newWindow': newWindow(); break
    case 'closeWindow': winControl('close'); break
    case 'checkUpdate': checkUpdate(); break
    case 'themeSystem': applyThemeSetting('system'); if(inTauriEnv()) settingSet('theme','system').catch(()=>{}); break
    case 'themeLight': applyThemeSetting('light'); if(inTauriEnv()) settingSet('theme','light').catch(()=>{}); break
    case 'themeDark': applyThemeSetting('dark'); if(inTauriEnv()) settingSet('theme','dark').catch(()=>{}); break
    case 'goHomeTab': activeTab.value=null; setAppHash(hashList()); break
    case 'aiWindow': openAiPanel(); break
    case 'tunnels': tunnelOpen.value=true; break
    case 'queryHistory': queryHistoryOpen.value=true; break
    case 'importAssets': openDialog('AssetImportDialog'); break
    case 'exportAssets': openDialog('AssetExportDialog'); break
    case 'assetTrash': openDialog('AssetTrashDialog'); break
    case 'settings': setAppHash('#/setting'); break
    case 'about': openDialog('AboutDialog'); break
    case 'open': if(asset) openAsset(asset); break
    case 'healthCheck': if(asset) checkOneAsset(asset); break
    case 'healthCheckAll': checkAllAssets(); break
    case 'edit': if(asset) openAssetForm(asset); break
    case 'favorite': if(asset) toggleFavorite(asset); break
    case 'tags': if(asset) openTagEditor(asset); break
    case 'sync': if(asset) syncAsset.value = allFlatAssets.value.find(a=>String(a.id)===String(asset.id)) || asset; break
    case 'delete':
      if(asset) confirmBox.value={title:$t('删除连接'),msg:$t('确定删除「{0}」吗？此操作不可恢复。', [asset.name]),
        ok:async()=>{ try{ await deleteAsset(asset); showToast($t('已删除')) }catch(e){ showToast($t('删除失败：')+friendlyError(e)) } }}
      break
    case 'copy': if(asset){ clipboard.value={asset,mode:'copy'}; copyAsset(asset).catch(e=>showToast($t('复制失败：')+friendlyError(e))) } break
    case 'cut': if(asset){ clipboard.value={asset,mode:'cut'}; showToast($t('已剪切「{0}」，在目标目录右键粘贴', [asset.name])) } break
    case 'paste': if(clipboard.value) pasteClipboard(group); break
    case 'clone': if(asset) copyAsset(asset).catch(e=>showToast($t('克隆失败：')+friendlyError(e))) ; break
    case 'openMonitor': {
      const sid = asset && monitorSourceIdForAsset(asset)
      if(sid) dispatchSceneIntent({ kind:'open-monitor', mode:'execute',
        source:{ module:'conn-menu', label:$t('连接右键') },
        target:{ assetId:asset.id, monitorSourceId:sid, monitorTab:'overview' },
        payload:{} })
      else showToast($t('该连接类型没有监控数据源'))
      break }
    case 'connBackupTask':
      if(asset) dispatchSceneIntent(connBackupDraftIntent(asset)); break
    case 'copyConnInfo':
      if(asset) navigator.clipboard?.writeText(connectionInfoText(asset))
        .then(()=>showToast($t('已复制连接信息（密码未复制）')))
        .catch(()=>showToast($t('复制失败')))
      break
    case 'viewTunnel':
      if(asset) dispatchSceneIntent({ kind:'open-tunnel', mode:'execute',
        source:{ module:'conn-menu', label:$t('连接右键') },
        target:{ assetId:asset.id }, payload:{} })
      break
    case 'copyHost': if(asset?.host) navigator.clipboard?.writeText(asset.host+(asset.port?':'+asset.port:'')).then(()=>showToast($t('已复制 Host'))).catch(()=>showToast(asset.host)) ; break
    case 'dbAccounts': case 'dbCreate': case 'dbImport': case 'dbExport':
      if(asset){ openAsset(asset); const act={dbAccounts:'accounts',dbCreate:'createDb',dbImport:'importDb',dbExport:'exportDb'}[m.action]
        setTimeout(()=>dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:{assetId:asset.id,action:act}})),350) } break
    case 'newQuickCmd': openQuickCmdForm(); break
    default:
      if (m.action?.startsWith('scene:') && asset) {
        const found = crossModuleMenuItems('connection', { asset })
          .find(a => a.key === m.action.slice(6))
        if (found && !found.disabled && found.intent)
          dispatchSceneIntent(found.intent)
        else if (found?.reason) showToast($t(found.reason))
      }
      else if(m.action?.startsWith('newType:')) openTypeEditor(m.action.slice(8),group)
      else if(m.action?.startsWith('tab:')) activeTab.value=tabs.value[Number(m.action.slice(4))]||null
      break
    case 'copyQuickCmd': if(quickCmd) copyQuickCmd(quickCmd); break
    case 'editQuickCmd': if(quickCmd) openQuickCmdForm(quickCmd); break
    case 'deleteQuickCmd':
      if(quickCmd){ quickCmds.value=quickCmds.value.filter(q=>q.id!==quickCmd.id); saveQuickCmds(null,quickCmds.value); showToast($t('已删除快捷命令')) } break
    case 'refresh':
      if(inTauriEnv()) loadRealAssets(keyword.value||null).then(()=>showToast($t('已刷新连接列表')))
      else showToast($t('已刷新（浏览器模拟数据）'))
      break
  }
}
function submenuClick(s){
  const group = menu.value?.group
  const curAsset = menu.value?.asset
  closeMenus()
  if(s===$t('设置')){ setAppHash('#/setting'); return }
  if(s==='简体中文 (当前)'||s==='English (Current)') return
  if(s==='简体中文'||s==='English'){ setAppSetting('general/基本/语言', s==='English' ? 'en-US' : 'zh-CN'); return }
  if(s===$t('检测更新')){ checkUpdate(); return }
  if(s===$t('问题反馈')){ feedbackOpen.value=true; return }
  if(s===$t('常见问题')||s===$t('更新日志')){ showToast(s+$t('页面尚未接入（开发版）')); return }
  if(s===$t('清理无效数据')){ cleanInvalidData(); return }
  if(s===$t('关于')){ openDialog('AboutDialog'); return }
  const cur = curAsset
  if(isBuiltinAsset(cur) && [$t('检测连接'),$t('编辑标签'),$t('数据同步'),$t('复制'),$t('剪切')].includes(s)){
    showToast($t('内置本地终端不可{0}', [s])); return
  }
  if(s===$t('打开连接')){ if(cur) openAsset(cur); return }
  if(s===$t('检测连接')){ if(cur) checkOneAsset(cur); return }
  if(s===$t('收藏')||s===$t('取消收藏')){ if(cur) toggleFavorite(cur); return }
  if(s===$t('编辑标签')){ if(cur) openTagEditor(cur); return }
  if(s===$t('数据同步')){ if(cur) syncAsset.value = allFlatAssets.value.find(a=>String(a.id)===String(cur.id)) || cur; return }
  if(s===$t('复制')){ if(cur){ clipboard.value={asset:cur,mode:'copy'}; showToast($t('已复制「{0}」，在目标目录右键粘贴', [cur.name])) } return }
  if(s===$t('剪切')){ if(cur){ clipboard.value={asset:cur,mode:'cut'}; showToast($t('已剪切「{0}」，在目标目录右键粘贴', [cur.name])) } return }
  if(s===$t('扫描本机服务')){ scanOpen.value=true; return }
  if(s===$t('一键检测全部')){ checkAllAssets(); return }
  if(s===$t('只看收藏')){ onlyFavorite.value=!onlyFavorite.value; showToast(onlyFavorite.value?$t('只看收藏'):$t('显示全部连接')); return }
  if(s===$t('健康筛选')){ healthFilter.value = healthFilter.value==='all'?'online':healthFilter.value==='online'?'offline':'all'; showToast($t('健康筛选：')+({all:$t('全部'),online:$t('在线'),offline:$t('离线')})[healthFilter.value]); return }
  if(s===$t('环境筛选')){
    const envs=envFilters.value
    if(!envs.length){ showToast($t('暂无已标记环境的连接')); return }
    const i=envs.findIndex(e=>e.v===envFilter.value)
    envFilter.value = i+1<envs.length ? envs[i+1].v : ''
    showToast(envFilter.value?$t('环境筛选：')+envFilter.value:$t('环境筛选：全部')); return }
  if(s===$t('标签筛选')){
    const tags=allTags.value
    if(!tags.length){ showToast($t('暂无标签')); return }
    const i=tags.findIndex(t=>t.name===activeTag.value)
    activeTag.value = i+1<tags.length ? tags[i+1].name : ''
    showToast(activeTag.value?$t('标签筛选：')+activeTag.value:$t('标签筛选：全部')); return }
  if(s===$t('视图密度')){ toggleDensity(); return }
  if(s===$t('排序方式')){ cycleSort(); return }
  if(s===$t('解锁连接库')){ unlockOpen.value=true; return }
  if(s===$t('导入')||s===$t('导入连接')){ openDialog('AssetImportDialog'); return }
  if(s===$t('通过文本批量导入SSH')){ openBatch('ssh'); return }
  if(s===$t('批量创建 Docker 连接')){ openBatch('docker'); return }
  if(s===$t('导出')||s===$t('导出连接')){ openDialog('AssetExportDialog'); return }
  if(s===$t('连接回收站')){ openDialog('AssetTrashDialog'); return }
  openTypeEditor(s,group)
}
function openTypeEditor(typeLabel,group){
  if(typeLabel===$t('SSH隧道')){ tunnelOpen.value=true; return }
  const kind=typeKind[typeLabel]||'mysql'
  openAssetForm(null,kind,group||'',typeLabel)
}
function onDialogClose(){ dialogComp.value=null; if(inTauriEnv()) loadRealAssets(keyword.value||null) }
function onSearchSelect(item){
  searchComp.value=null
  if(item?.kind==='recent' && !item.asset){
    showToast($t('该最近记录的连接已不存在')); return
  }
  if(item?.asset) openAsset(item.asset)
  else if(item?.name){
    const a = groups.value.flatMap(g=>g.assets).find(x=>x.name===item.name)
    if(a) openAsset(a)
  }
  // 表/视图/库名命中：打开连接后定位到库/schema/表。视图可能尚未挂载，
  // 先存 pending（挂载+连上元数据后取走），已挂载则事件直达（视图处理时清 pending）。
  if(item?.asset && (item.table || item.db)){
    const nav = { assetId:item.asset.id, db:item.db||null, schema:item.schema||null,
      table:item.table||null, objKind:item.objKind||null }
    setPendingDbNav(nav)
    setTimeout(()=>dispatchEvent(new CustomEvent('lmdesk:db-nav',{detail:nav})),60)
  }
}
function openDialog(name){ if(name==='LLMWindow'){ openAiPanel(); return } const c = asyncComponent(name); if(c) dialogComp.value=c }
function onHistorySelect(asset){
  historyComp.value=null
  if(asset?.name){
    const a = groups.value.flatMap(g=>g.assets).find(x=>x.id===asset.id || x.name===asset.name)
    if(a) openAsset(a)
  }
}
// 自定义快捷键：全局分发在 utils/hotkeys.js，App 只处理基础动作；
// 编辑器/终端/数据库/Docker 动作经 CustomEvent('lmdesk:hotkey') 给各视图。
let hotkeyCleanups = []
function syncActiveTabHash(){
  if(activeTab.value?.assetId!=null) setAppHash(hashConn(activeTab.value.assetId, activeTab.value.connDetail))
  else setAppHash(hashList())
}
function cycleTab(dir){
  if(!tabs.value.length) return
  const i = tabs.value.indexOf(activeTab.value)
  activeTab.value = i<0
    ? tabs.value[dir>0?0:tabs.value.length-1]
    : tabs.value[(i+dir+tabs.value.length)%tabs.value.length]
  syncActiveTabHash()
}
function installHotkeys(){
  hotkeyCleanups = [
    installGlobalHotkeys(),
    onBindingsChange(()=>bindingsVersion.value++),
    onHotkey('globalSearch',()=>{ searchComp.value=asyncComponent('GlobalSearch') }),
    onHotkey('recentHistory',()=>{ historyComp.value=asyncComponent('RecentHistory') || asyncComponent('GlobalSearch') }),
    onHotkey('goHome',()=>{ activeTab.value=null; setAppHash(hashList()) }),
    onHotkey('switchList',()=>{ activeTab.value=null; setAppHash(hashList()) }),
    onHotkey('closeTab',()=>{ if(activeTab.value) closeTab(activeTab.value) }),
    onHotkey('nextTab',()=>cycleTab(1)),
    onHotkey('prevTab',()=>cycleTab(-1)),
    onHotkey('newConnection',()=>openAssetForm()),
    onHotkey('switchTab1',()=>{ if(tabs.value[0]){ activeTab.value=tabs.value[0]; syncActiveTabHash() } }),
    onHotkey('switchTab2',()=>{ if(tabs.value[1]){ activeTab.value=tabs.value[1]; syncActiveTabHash() } }),
    onHotkey('toggleAgent',()=>railClick(rail.find(r=>r.key==='ai'))),
    onHotkey('toggleTree',()=>{ showAssets.value=!showAssets.value }),
    onHotkey('togglePin',()=>{ togglePin?.() }),
  ]
}
function uninstallHotkeys(){ hotkeyCleanups.forEach(fn=>{ try{ fn() }catch{} }); hotkeyCleanups=[] }
return { dirDialogOpen, dirName, dirNameInput, openDirDialog, createDirectory, quickPickOpen, quickPickKw, quickPickSel, quickPickList, toggleQuickPick, confirmQuickPick, batchDialog, batchText, batchErr, batchBusy, openBatch, doBatchCreate, menuClick, submenuClick, openTypeEditor, onDialogClose, onSearchSelect, openDialog, onHistorySelect, installHotkeys, uninstallHotkeys }
}
