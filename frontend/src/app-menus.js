// App 右键/顶栏菜单（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed, nextTick } from 'vue'
import { dbTypes, connTypes, remoteTypes, typeIcon } from './mock/data.js'
import { inTauriEnv, assetCreate, assetUpdate } from './api/tauri.js'
import { friendlyError } from './utils/errors.js'
import { getBindings, formatComboKeys, actionById } from './utils/hotkeys.js'
import { DB_KINDS } from './api/tools.js'
import { appSettings, setAppSetting } from './api/app-settings.js'
import { transferTasks } from './api/transfers.js'
import { isBuiltinAsset } from './builtin-assets.js'
import { monitorSourceIdForAsset } from './scene-actions.js'
import { crossModuleMenuItems } from './scene-actions2.js'
import { t as $t } from './locales/index.js'

export function useAppMenus({ menu, submenu, showToast, confirmBox, activeTab, tabs, flatRows, treeEl, collapsed, keyword, loadRealAssets, mockGroups, typeKind, navMode, category, onlyFavorite, activeTag, envFilter, healthFilter }){
const bindingsVersion = ref(0)
const shortcuts = computed(()=>{
  void bindingsVersion.value
  const b = getBindings()
  return ['globalSearch','recentHistory','goHome','closeTab','switchList','switchTab1','switchTab2']
    .filter(id=>b[id])
    .map(id=>({label:actionById[id].label,keys:formatComboKeys(b[id])}))
})
function menuHotkey(h){ void bindingsVersion.value; return h?.startsWith('@') ? formatComboKeys(getBindings()[h.slice(1)]||'').join('+') : h }
function closeMenus(){ menu.value=null; submenu.value=null }
const clipboard = ref(null) // {asset, mode:'copy'|'cut'}
function assetMenuItems(asset, group){
  const isDb = asset && DB_KINDS.includes(asset.raw?.kind||typeKind[asset.type])
  const more = [$t('导入'),$t('导出'),$t('通过文本批量导入SSH'),$t('批量创建 Docker 连接'),'—',$t('连接回收站'),$t('扫描本机服务'),$t('一键检测全部'),$t('只看收藏'),$t('健康筛选'),$t('环境筛选'),$t('标签筛选'),$t('视图密度'),$t('排序方式'),$t('解锁连接库'),$t('设置')]
  if(!asset) return [
    {label:$t('操作'),disabled:true},{sep:true},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newGroup'},
    {label:$t('新建连接'),icon:'mdi-link-variant-plus',submenu:connTypes},
    {label:$t('新建数据库连接'),icon:'mdi-database-plus-outline',submenu:dbTypes},
    {label:$t('删除目录'),icon:'mdi-delete-outline',action:'groupDelete',disabled:!group||group==='未分组'},
    {label:$t('重命名目录'),icon:'mdi-pencil-outline',action:'groupRename',disabled:!group||group==='未分组'},
    {label:$t('复制'),icon:'mdi-content-copy',disabled:true},
    {label:$t('剪切'),icon:'mdi-content-cut',disabled:true},
    {label:clipboard.value?$t('粘贴「{0}」', [clipboard.value.asset.name]):$t('粘贴'),icon:'mdi-content-paste',action:'paste',disabled:!clipboard.value},
    {label:$t('刷新'),icon:'mdi-refresh',action:'refresh'},
    {label:$t('更多'),icon:'mdi-chevron-down',submenu:more},
  ]
  const builtin = isBuiltinAsset(asset) // 内置本地终端不可编辑/克隆/重命名/删除
  return [
    {label:$t('操作'),disabled:true},{sep:true},
    {label:$t('刷新'),icon:'mdi-refresh',action:'refresh'},
    {label:$t('编辑'),icon:'mdi-pencil-outline',action:'edit',disabled:builtin},
    {label:$t('克隆'),icon:'mdi-content-copy',action:'clone',disabled:builtin},
    {label:$t('复制 Host'),icon:'mdi-content-copy',action:'copyHost',disabled:!asset.host},
    {sep:true},
    // 阶段 2 连接右键跨模块：建备份任务/问 AI/打开监控/查看隧道/
    // 经隧道打开（不适用禁用说明），复制连接信息不带密码
    ...crossModuleMenuItems('connection', { asset }).map(a => ({
      label: $t(a.label), icon: a.icon, action: 'scene:' + a.key,
      disabled: a.disabled || (builtin && a.key !== 'ask-ai'),
      reason: builtin && a.key !== 'ask-ai'
        ? '内置本地终端不支持此操作' : a.reason })),
    {label:$t('复制连接信息'),icon:'mdi-clipboard-text-outline',action:'copyConnInfo'},
    {sep:true},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newGroup'},
    {label:$t('新建连接'),icon:'mdi-link-variant-plus',submenu:connTypes},
    {label:$t('新建数据库连接'),icon:'mdi-database-plus-outline',submenu:dbTypes},
    {label:$t('重命名'),icon:'mdi-pencil-outline',action:'edit',disabled:builtin},
    {label:$t('删除'),icon:'mdi-delete-outline',action:'delete',disabled:builtin},
    ...(isDb?[{sep:true},
      {label:$t('账号管理'),icon:'mdi-account-cog-outline',action:'dbAccounts'},
      {label:$t('新建数据库'),icon:'mdi-database-plus-outline',action:'dbCreate'},
      {label:$t('导入数据库'),icon:'mdi-database-import-outline',action:'dbImport'},
      {label:$t('导出数据库'),icon:'mdi-database-export-outline',action:'dbExport'}]:[]),
    {label:$t('更多'),icon:'mdi-chevron-down',submenu:[$t('打开连接'),$t('检测连接'),asset.favorite?$t('取消收藏'):$t('收藏'),$t('编辑标签'),$t('数据同步'),$t('复制'),$t('剪切'),...more]},
  ]
}
function openAssetMenu(e,asset,group){ menu.value={x:Math.min(e.clientX,innerWidth-220),y:Math.min(e.clientY,innerHeight-420),items:assetMenuItems(asset,group),asset,group:group||asset?.group||null}; submenu.value=null }
async function copyAsset(asset,targetGroup){
  const name = asset.name+$t(' 副本')
  if(asset.raw){
    await assetCreate({...asset.raw,id:'',name,group:targetGroup||asset.raw.group,created_at:0,updated_at:0,last_connected_at:null})
    await loadRealAssets(keyword.value||null)
  }else{
    const gname = targetGroup||asset.group||'未分组'
    let g = mockGroups.value.find(x=>x.name===gname)
    if(!g){ g={name:gname,assets:[]}; mockGroups.value.push(g) }
    g.assets.push({...asset,id:'mock-'+Date.now(),name,group:gname})
  }
  showToast($t('已复制为「{0}」', [name]))
}
async function pasteClipboard(targetGroup){
  const {asset,mode} = clipboard.value
  const gname = targetGroup || asset.group || '未分组'
  try{
    if(mode==='copy'){ await copyAsset(asset,gname) }
    else if(asset.raw){
      if((asset.raw.group||'未分组')===gname){ showToast($t('已在该目录，无需移动')); return }
      await assetUpdate({...asset.raw,group:gname==='未分组'?null:gname,updated_at:0})
      await loadRealAssets(keyword.value||null); showToast($t('已移动到「{0}」', [gname]))
    }else{
      for(const g of mockGroups.value) g.assets = g.assets.filter(a=>a.id!==asset.id)
      let g = mockGroups.value.find(x=>x.name===gname)
      if(!g){ g={name:gname,assets:[]}; mockGroups.value.push(g) }
      asset.group = gname; g.assets.push(asset)
      mockGroups.value = mockGroups.value.filter(x=>x.assets.length)
      showToast($t('已移动到「{0}」', [gname]))
    }
    clipboard.value = null
  }catch(e){ showToast($t('粘贴失败：')+friendlyError(e)) }
}
function locateCurrent(){
  const asset = activeTab.value?.asset
  if(!asset){ showToast($t('还没有打开的连接，先点一个连接再定位')); return }
  // 真定位：清掉挡住它的导航模式/分类/筛选/搜索，展开所在目录，再滚动过去
  if(navMode) navMode.value=false
  if(category) category.value='all'
  if(keyword) keyword.value=''
  if(onlyFavorite) onlyFavorite.value=false
  if(activeTag) activeTag.value=''
  if(envFilter) envFilter.value=''
  if(healthFilter) healthFilter.value='all'
  if(asset.group) collapsed[asset.group]=false
  nextTick(()=>{
    const i = flatRows.value.findIndex(r=>r.kind==='asset' && r.asset.id===asset.id)
    if(i<0){ showToast($t('当前连接不在列表中，刷新后再定位')); return }
    const y = flatRows.value.slice(0,i).reduce((n,r)=>n+r.h,0)
    if(treeEl.value) treeEl.value.scrollTop = Math.max(0,y-60)
    showToast($t('已定位到「')+asset.name+'」')
  })
}
async function checkUpdate(){
  // 真接 updater 插件（GitHub Releases latest.json，签名校验后安装）；
  // 设置页「关于与更新」有完整进度与更新日志，这里走快捷确认流程。
  if(!inTauriEnv()){ showToast($t('检查更新：浏览器预览不检查，桌面版按 GitHub Releases 拉取')); return }
  showToast($t('正在检查更新…'))
  try{
    const { checkForUpdate, downloadAndInstall, closeUpdate, relaunchApp } = await import('./api/updater.js')
    const r=await checkForUpdate()
    if(r.status!=='available'){ showToast($t('已是最新版本')); return }
    const u=r.update
    if(!confirm($t('发现新版本 v{0}（当前 v{1}）', [u.version, u.currentVersion])
      +(u.notes?'\n\n'+u.notes.slice(0,800):'')+'\n\n'+$t('现在下载并安装吗？'))){
      await closeUpdate(u); return
    }
    let lastPct=-1
    await downloadAndInstall(u,(p)=>{
      if(p.percent!=null && p.percent!==lastPct && p.percent%10===0){
        lastPct=p.percent; showToast($t('正在下载更新… {0}%', [p.percent]))
      }
    })
    if(confirm($t('新版本已安装，立即重启生效吗？'))) await relaunchApp()
    else showToast($t('新版本已安装，重启后生效'))
  }catch(e){ showToast($t('检查更新失败：')+friendlyError(e)) }
}
const pinned = ref(false)
// 置顶持久化（审计四-26）：启动/窗口重建后恢复，按钮状态与窗口一致
async function restorePin(){
  pinned.value = !!appSettings['general/基本/窗口置顶']
  if(!inTauriEnv() || !pinned.value) return
  try{
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().setAlwaysOnTop(true)
  }catch{}
}
async function togglePin(){
  const next = !pinned.value
  if(!inTauriEnv()){ pinned.value=next; setAppSetting('general/基本/窗口置顶',next); showToast(pinned.value?$t('已置顶（浏览器模拟）'):$t('已取消置顶（浏览器模拟）')); return }
  try{
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().setAlwaysOnTop(next)
    pinned.value = next
    setAppSetting('general/基本/窗口置顶',next)
    showToast(pinned.value?$t('窗口已置顶'):$t('已取消置顶'))
  }catch(e){ showToast($t('置顶失败：')+friendlyError(e)) }
}
function clampMenuPos(x, y, w, h=0){
  const pad = 8
  return {
    x: Math.max(pad, Math.min(x, innerWidth - w - pad)),
    y: Math.max(pad, h ? Math.min(y, Math.max(pad, innerHeight - h - pad)) : y),
  }
}
function openTopMenu(e){
  // 再次点击同一入口关闭（按钮 @click.stop，全局 click 关不掉）
  if(menu.value?.kind==='top'){ closeMenus(); return }
  const r = e.currentTarget.getBoundingClientRect()
  // 菜单宽210、项高27；升级专业版按去会员决定不加回；LmDesk 自有项收在分隔线后
  // 窗口按钮隐藏后触发钮更靠右：按按钮右对齐并钳到视口内，避免被窗口右缘裁切
  const width = 210
  const approxH = 438
  const pos = clampMenuPos(r.right - width, r.bottom + 3, width, approxH)
  menu.value = { kind:'top', origin:'top right', x:pos.x, y:pos.y, width, asset:null, group:null, items:[
    {label:$t('新窗口'),icon:'mdi-open-in-new',action:'newWindow'},
    {label:$t('最近项目'),icon:'mdi-history',action:'recent',hotkey:'@recentHistory'},
    {label:$t('语言'),icon:'mdi-translate',submenu:appSettings['general/基本/语言']==='en-US'?['简体中文','English (Current)']:['简体中文 (当前)','English']},
    {label:$t('设置'),icon:'mdi-cog-outline',action:'settings'},
    {label:$t('快速搜索'),icon:'mdi-magnify',action:'quickSearch',hotkey:'@globalSearch'},
    {label:$t('重载'),icon:'mdi-refresh',action:'reload'},
    {label:$t('关闭窗口'),icon:'mdi-window-close',action:'closeWindow',hotkey:'Alt+F4'},
    {sep:true},
    {label:$t('新建连接'),icon:'mdi-plus',action:'newAsset'},
    {label:$t('扫描本机服务'),icon:'mdi-radar',action:'localScan'},
    {label:$t('AI 助手'),icon:'mdi-creation-outline',action:'aiWindow'},
    {label:$t('SSH 隧道管理'),icon:'mdi-transit-connection-variant',action:'tunnels'},
    {label:$t('查询历史'),icon:'mdi-history',action:'queryHistory'},
    {label:$t('导入连接'),icon:'mdi-import',action:'importAssets'},
    {label:$t('导出连接'),icon:'mdi-export',action:'exportAssets'},
    {label:$t('连接回收站'),icon:'mdi-delete-outline',action:'assetTrash'},
  ]}
  submenu.value=null
}
async function newWindow(){
  if(!inTauriEnv()){ window.open(location.href,'_blank'); return }
  try{
    const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow')
    const w = new WebviewWindow('win-'+Date.now(), { url:'/', title:'LmDesk', width:1280, height:800 })
    w.once('tauri://error', e=>showToast($t('新窗口打开失败：')+friendlyError(e?.payload||e)))
  }catch(e){ showToast($t('新窗口打开失败：')+friendlyError(e)) }
}
const feedbackOpen = ref(false); const feedbackEmail = ref(''); const feedbackText = ref('')
function submitFeedback(){
  if(!feedbackEmail.value.trim()||!feedbackText.value.trim()){ showToast($t('联系邮箱和问题内容都要填')); return }
  try{
    const k='lmdesk-feedback'; const list=JSON.parse(localStorage.getItem(k)||'[]')
    list.unshift({email:feedbackEmail.value.trim(),text:feedbackText.value.trim(),at:Date.now()})
    localStorage.setItem(k,JSON.stringify(list.slice(0,50)))
  }catch{}
  feedbackOpen.value=false; feedbackText.value=''
  showToast($t('已记录反馈（开发版未联网发送，正式版将提交到服务端）'))
}
function cleanInvalidData(){
  try{
    for(const k of Object.keys(localStorage))
      if(k.startsWith('lmdesk-cache')||k.startsWith('lmdesk-tmp'))localStorage.removeItem(k)
    sessionStorage.clear()
  }catch{}
  confirmBox.value={title:$t('清除成功'),msg:$t('请选择是否重载页面'),plain:true,ok:()=>location.reload()}
}
function openThemeMenu(e){
  if(menu.value?.kind==='theme'){ closeMenus(); return }
  const r = e.currentTarget.getBoundingClientRect()
  const width = 190
  const pos = clampMenuPos(r.right - width, r.bottom + 4, width)
  menu.value = { kind:'theme', origin:'top right', x:pos.x, y:pos.y, width, asset:null, group:null, items:[
    {label:$t('主题'),disabled:true},{sep:true},
    {label:$t('跟随系统'),icon:'mdi-theme-light-dark',action:'themeSystem'},
    {label:$t('亮色'),icon:'mdi-weather-sunny',action:'themeLight'},
    {label:$t('暗色'),icon:'mdi-weather-night',action:'themeDark'},
  ]}
  submenu.value=null
}
function openQuickAddMenu(e){
  if(menu.value?.kind==='quickAdd'){ closeMenus(); return }
  const r = e.currentTarget.getBoundingClientRect()
  const width = 165
  const approxH = 71
  const pos = clampMenuPos(r.left + 16, r.top - approxH - 4, width, approxH)
  menu.value = { kind:'quickAdd', origin:'bottom left', x:pos.x, y:pos.y, width, asset:null, group:null, items:[
    {label:$t('添加快捷连接'),icon:'mdi-format-list-bulleted',action:'quickPick'},
    {label:$t('添加快捷命令'),icon:'mdi-console-line',action:'newQuickCmd'},
  ]}
  submenu.value=null
}
function openRecentViews(e){
  const r = e.currentTarget.getBoundingClientRect()
  menu.value = { x:r.left-40, y:r.bottom+6, asset:null, group:null, items:[
    {label:$t('最近视图'),disabled:true},{sep:true},
    {label:$t('首页'),icon:'mdi-home-outline',action:'goHomeTab'},
    ...tabs.value.map((t,i)=>({label:$t(t.asset.name),icon:typeIcon[t.asset.type]||'mdi-database',action:'tab:'+i})),
  ]}
  submenu.value=null
}
const transferActive = computed(()=>transferTasks.filter(t=>t.status==='running'||t.status==='queued').length)
async function winControl(kind){
  if(!inTauriEnv()){ showToast($t('浏览器预览无窗口控制，桌面版可用')); return }
  try{
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    const w = getCurrentWindow()
    if(kind==='minimize') await w.minimize()
    else if(kind==='maximize') await w.toggleMaximize()
    else await w.close()
  }catch(err){ showToast($t('窗口操作失败：')+friendlyError(err)) }
}
const noIconSub = ['简体中文 (当前)','简体中文','English','English (Current)',$t('检测更新'),$t('问题反馈'),$t('常见问题'),$t('更新日志'),$t('清理无效数据'),$t('关于')]
function submenuIcon(s){
  return typeIcon[s] || ({[$t('导入')]:'mdi-import',[$t('导出')]:'mdi-export',[$t('通过文本批量导入SSH')]:'mdi-console',
    [$t('批量创建 Docker 连接')]:'mdi-docker',[$t('目录')]:'mdi-folder-plus-outline',[$t('远程连接')]:'mdi-console',[$t('数据库')]:'mdi-database-outline'})[s] || 'mdi-database'
}
function openSubmenu(m,e){
  const r=e.currentTarget.getBoundingClientRect()
  const w=menu.value?.width||200, h=m.submenu.length*28+12
  let x=r.right-4
  if(menu.value?.submenuSide==='left' || x+w>innerWidth) x=Math.max(4,r.left-w+4)
  submenu.value={x,y:Math.max(4,Math.min(r.top,innerHeight-h-8)),width:menu.value?.width||200,items:m.submenu}
}
// 面板「创建连接」菜单（参考实现：目录/本地终端/Docker/远程连接›/数据库›，子菜单向左展开）
function openCreateMenu(e){
  if(menu.value?.kind==='create'){ closeMenus(); return }
  const r=e?.currentTarget?.getBoundingClientRect()
  menu.value={kind:'create',x:r?Math.max(8,r.right-96):183,y:r?r.bottom+4:79,width:165,asset:null,group:null,submenuSide:'left',items:[
    {label:$t('目录'),icon:'mdi-folder-plus-outline',action:'newGroup'},
    {label:$t('本地终端'),icon:'mdi-console',action:'newType:本地终端'},
    {label:'Docker',icon:'mdi-docker',action:'newType:Docker'},
    {label:$t('远程连接'),icon:'mdi-console',submenu:remoteTypes},
    {label:$t('数据库'),icon:'mdi-database-outline',submenu:dbTypes},
  ]}; submenu.value=null
}
// 目录弹窗（参考实现请输入目录名称；后端无空目录实体，空目录存本地、连接保存进该分组后合并）
return { bindingsVersion, shortcuts, menuHotkey, closeMenus, clipboard, assetMenuItems, openAssetMenu, copyAsset, pasteClipboard, locateCurrent, checkUpdate, pinned, togglePin, restorePin, openTopMenu, newWindow, feedbackOpen, feedbackEmail, feedbackText, submitFeedback, cleanInvalidData, openThemeMenu, openQuickAddMenu, openRecentViews, transferActive, winControl, noIconSub, submenuIcon, openSubmenu, openCreateMenu }
}
