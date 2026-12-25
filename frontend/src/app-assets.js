// App 连接加载/解锁/配置编辑器（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed } from 'vue'
import { inTauriEnv, assetList, unlockStore, tryAutoUnlock, storeStatus, storeReset, assetCreate, assetUpdate, assetDelete } from './api/tauri.js'
import { friendlyError } from './utils/errors.js'
import { loadBindings } from './utils/hotkeys.js'
import { initHealth } from './api/health.js'
import { loadAppSettings } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { isBuiltinAsset } from './builtin-assets.js'

export function useAppAssets({ groups, tabs, activeTab, realGroups, mockGroups, keyword, showToast, loadAppearanceSettings, restoreTabs }){
const kindType = {mysql:'MySQL',postgres:'PostgreSQL',sqlite:'SQLite',redis:'Redis',duckdb:'DuckDB',sql_server:'SQLServer',mongo:'MongoDB',ssh:'SSH',docker:'Docker',ftp:'SFTP',telnet:'Telnet',serial:$t('串口'),local_terminal:$t('本地终端'),clickhouse:'ClickHouse',elasticsearch:'Elasticsearch',cassandra:'Cassandra',doris:'Doris',starrocks:'StarRocks',tdengine:'TDengine'}
let loadSeq = 0
let autoUnlockTried = false
const assetsLoading = ref(false)
// 连接库未解锁时先试钥匙串自动解锁（记住解锁），成功就不再弹密码框；
// 只试一次，失败/没记住才弹解锁框让用户输。
async function tryRememberedUnlock(){
  if(autoUnlockTried) return false
  autoUnlockTried = true
  try{
    if(!await tryAutoUnlock()) return false
    await afterUnlock()
    return true
  }catch{ return false }
}
async function loadRealAssets(search){
  if(!inTauriEnv()) return
  const seq = ++loadSeq; assetsLoading.value = true
  try{
    const list = await assetList(search || null)
    if(seq!==loadSeq) return
    if(!Array.isArray(list)){
      if(await tryRememberedUnlock()) return
      realGroups.value=[]; await refreshVaultStatus(); unlockOpen.value=true; return
    }
    const byGroup = {}
    for(const a of list){
      const g = a.group || '未分组'
      ;(byGroup[g] ||= []).push({id:a.id,name:a.name,type:kindType[a.kind]||a.kind,host:a.host||'',port:a.port||0,user:a.username||'',ping:0,group:g,favorite:!!a.favorite,tags:a.tags||[],raw:a})
    }
    realGroups.value = Object.entries(byGroup).map(([name,assets])=>({name,assets}))
    // 同步已打开标签的连接信息（改名/改类型后）
    const flat = realGroups.value.flatMap(g=>g.assets)
    for(const t of tabs.value){ const f = flat.find(a=>a.id===t.assetId); if(f) t.asset = f }
  }catch(e){
    if(seq!==loadSeq) return
    if(await tryRememberedUnlock()) return
    console.warn('连接库未解锁或读取失败，桌面端显示空状态', e)
    realGroups.value=[]; await refreshVaultStatus(); unlockOpen.value=true
  }finally{ if(seq===loadSeq) assetsLoading.value=false }
}

const unlockOpen = ref(false); const masterPassword = ref(''); const unlockErr = ref(''); const unlockBusy = ref(false)
const vaultExists = ref(false)
// 记住解锁：勾选后主密码存系统钥匙串，下次启动自动解锁；勾选状态记本地，
// 上次取消过就保持取消，默认勾选。
const rememberUnlock = ref((()=>{ try{ return localStorage.getItem('lmdesk-remember-unlock')!=='0' }catch{ return true } })())
async function refreshVaultStatus(){
  if(!inTauriEnv()){ vaultExists.value=false; return }
  try{ vaultExists.value=!!(await storeStatus())?.exists }catch{ vaultExists.value=false }
}
async function afterUnlock(){
  unlockOpen.value=false; masterPassword.value=''; vaultExists.value=true
  loadBindings(); loadAppearanceSettings(); await loadAppSettings(); await loadRealAssets(); restoreTabs()
  initHealth(()=>groups.value.flatMap(g=>g.assets)).catch(()=>{})
}
async function doUnlock(){
  if(unlockBusy.value) return
  if(!masterPassword.value){ unlockErr.value=$t('请输入主密码'); return }
  unlockErr.value=''; unlockBusy.value=true
  try{
    const warning = await unlockStore(masterPassword.value, rememberUnlock.value)
    try{ localStorage.setItem('lmdesk-remember-unlock', rememberUnlock.value?'1':'0') }catch{}
    await afterUnlock()
    if(warning) showToast?.(warning)
  }
  catch(e){ unlockErr.value=friendlyError(e,$t('解锁失败')); await refreshVaultStatus() }
  finally{ unlockBusy.value=false }
}
async function resetVault(){
  if(unlockBusy.value) return
  if(!confirm($t('将删除本机加密连接库（连接、设置等），且无法恢复。确定重置？'))) return
  unlockBusy.value=true; unlockErr.value=''
  try{
    await storeReset()
    vaultExists.value=false; masterPassword.value=''
    unlockErr.value=''
    showToast?.($t('连接库已重置，请设置新的主密码'))
  }catch(e){ unlockErr.value=friendlyError(e,$t('重置失败')) }
  finally{ unlockBusy.value=false }
}
// ---- 配置编辑器（参考实现多页签形态，见 shared/AssetConfigEditor.vue） ----
const typeKind = Object.fromEntries(Object.entries(kindType).map(([k,v])=>[v,k]))
typeKind['MariaDB']='mysql'; typeKind['SFTP']='ftp'
const editorState = ref(null) // {kind,typeLabel,initial,group,mockAsset}
const sshAssetOptions = computed(()=> groups.value.flatMap(g=>g.assets)
  .filter(a=>a.type==='SSH').map(a=>({id:a.id,name:a.name,host:a.host,port:a.port,username:a.user,raw:a.raw||null})))
function openAssetForm(asset, presetKind, presetGroup, presetLabel){
  if(isBuiltinAsset(asset)){ showToast($t('内置本地终端不可{0}', [$t('编辑')])); return }
  if(asset?.raw){
    editorState.value={kind:asset.raw.kind,typeLabel:kindType[asset.raw.kind]||asset.type,
      initial:asset.raw,group:asset.raw.group||'',mockAsset:null}
  }else if(asset){
    const kind=typeKind[asset.type]||'mysql'
    editorState.value={kind,typeLabel:asset.type,group:asset.group||'',mockAsset:asset,
      initial:{id:'',name:asset.name,kind,group:asset.group||'',host:asset.host||'',port:asset.port||0,
        username:asset.user||'',password:'',database:'',extra:asset.extra||{}}}
  }else{
    const kind=presetKind||'mysql'
    editorState.value={kind,typeLabel:presetLabel||kindType[kind]||kind,initial:null,group:presetGroup||'',mockAsset:null}
  }
}
async function saveFromEditor(payload, done){
  const st=editorState.value; if(!st) return
  if(!inTauriEnv()){
    const type=st.typeLabel||kindType[payload.kind]||payload.kind
    if(st.mockAsset) Object.assign(st.mockAsset,{name:payload.name,type,host:payload.host,port:payload.port||0,user:payload.username,extra:payload.extra})
    else{
      const gname=payload.group?.trim()||'未分组'
      let g=mockGroups.value.find(x=>x.name===gname)
      if(!g){ g={name:gname,assets:[]}; mockGroups.value.push(g) }
      g.assets.push({id:'mock-'+Date.now(),name:payload.name,type,host:payload.host,port:payload.port||0,
        user:payload.username,ping:0,group:gname,favorite:false,tags:[],extra:payload.extra})
    }
    done?.(true); showToast($t('已保存（浏览器模拟，未写入连接库）')); return
  }
  const raw=st.initial
  const body={id:payload.id||'',name:payload.name,kind:payload.kind,
    group:payload.group?.trim()||null,host:payload.host||null,port:payload.port||null,
    username:payload.username||null,password:payload.password||null,database:payload.database||null,
    favorite:raw?.favorite||false,tags:raw?.tags||[],extra:payload.extra||{},
    created_at:raw?.created_at||0,updated_at:0,last_connected_at:raw?.last_connected_at??null}
  try{
    if(payload.id) await assetUpdate(body); else await assetCreate(body)
    done?.(true); await loadRealAssets(keyword.value||null); showToast($t('已保存'))
  }catch(e){ done?.(false); showToast($t('保存失败：')+friendlyError(e)) }
}
async function deleteAsset(asset){
  if(isBuiltinAsset(asset)) return // 内置本地终端不可删除
  if(asset?.raw){
    await assetDelete(asset.raw.id, asset.raw)
    tabs.value = tabs.value.filter(t=>t.assetId!==asset.id)
    if(activeTab.value?.assetId===asset.id) activeTab.value = tabs.value[tabs.value.length-1]||null
    await loadRealAssets(keyword.value||null)
  }else if(asset){
    for(const g of mockGroups.value) g.assets = g.assets.filter(a=>a.id!==asset.id)
    mockGroups.value = mockGroups.value.filter(g=>g.assets.length)
    tabs.value = tabs.value.filter(t=>t.assetId!==asset.id)
    if(activeTab.value?.assetId===asset.id) activeTab.value = tabs.value[tabs.value.length-1]||null
  }
}
return { kindType, assetsLoading, loadRealAssets, unlockOpen, masterPassword, unlockErr, unlockBusy, vaultExists, rememberUnlock, doUnlock, resetVault, typeKind, editorState, sshAssetOptions, openAssetForm, saveFromEditor, deleteAsset }
}
