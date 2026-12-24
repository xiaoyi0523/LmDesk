// App 连接筛选/健康/收藏/标签（自 App.vue 拆分，逻辑逐字搬移）
import { ref, computed } from 'vue'
import { inTauriEnv, assetUpdate, invoke } from './api/tauri.js'
import { friendlyError } from './utils/errors.js'
import { TAG_COLORS, setPendingFill, fmtTime } from './api/tools.js'
import { healthState, healthRecord, healthStatusOf, healthDotOf, checkAssetHealth, checkAllHealth } from './api/health.js'
import { appSettings, setAppSetting } from './api/app-settings.js'
import { t as $t } from './locales/index.js'
import { ENV_VALUES, assetEnv } from './utils/db-features.js'
import { isBuiltinAsset, persistBuiltinFavorite } from './builtin-assets.js'
import { dispatchSceneIntent } from './app-intent.js'
import { connFailureActions } from './scene-actions2.js'

export function useAppFilters({ groups, category, dbKindTypes, consoleTypes, keyword, collapsed, showEmptyGroups, typeKind, showToast, loadRealAssets, openAsset }){
const anyCollapsed = computed(()=> filteredGroups.value.some(g=>collapsed[g.name]))
const onlyFavorite = ref(false); const activeTag = ref(''); const envFilter = ref('')
const sortMode = ref('favorite') // favorite 收藏优先 / name 名称 / type 类型
const sortLabel = computed(()=>({favorite:$t('收藏优先'),name:$t('名称'),type:$t('类型')})[sortMode.value])
function cycleSort(){
  sortMode.value = sortMode.value==='favorite'?'name':sortMode.value==='name'?'type':'favorite'
  showToast($t('排序方式：')+sortLabel.value)
}
const density = computed(()=>appSettings['appearance/界面/连接列表密度']||'comfortable')
function toggleDensity(){
  const next = density.value==='compact'?'comfortable':density.value==='comfortable'?'loose':'compact'
  setAppSetting('appearance/界面/连接列表密度',next)
  showToast($t('视图：')+$t({compact:'紧凑',comfortable:'舒适',loose:'宽松'}[next]))
}
// 健康状态筛选：全部 / 在线 / 离线 / 未知（检测中按上次记录归类）
const healthFilter = ref('all')
const healthFilters = [{key:'all',label:$t('全部')},{key:'online',label:$t('在线')},{key:'offline',label:$t('离线')},{key:'unknown',label:$t('未知')}]
const healthCounts = computed(()=>{
  const c = {all:0,online:0,offline:0,unknown:0}
  for(const a of groups.value.flatMap(g=>g.assets)){ c.all++; c[healthStatusOf(a.id)]++ }
  return c
})
const healthLabels = {online:$t('在线'),offline:$t('离线'),checking:$t('检测中'),unknown:$t('未知')}
function healthLabel(id){ return healthLabels[healthDotOf(id)] }
const healthTip = ref(null)
function showHealthTip(asset,e){
  const rec = healthRecord(asset.id)
  const lines = [`${$t(asset.name)} · ${healthLabel(asset.id)}${rec?.simulated||!inTauriEnv()?$t('（浏览器模拟）'):''}`]
  if(rec){
    if(rec.latency_ms!=null) lines.push($t('延迟：{0} ms', [rec.latency_ms]))
    if(rec.checked_at) lines.push($t('最近检测：{0}', [fmtTime(rec.checked_at)]))
    lines.push($t('最近成功：{0}', [rec.last_success_at?fmtTime(rec.last_success_at):$t('从未成功')]))
    if(rec.status==='offline' && rec.error) lines.push($t('失败原因：{0}', [rec.error]))
  }else lines.push($t('尚未检测，打开连接或一键检测全部后显示'))
  const r = e.currentTarget.getBoundingClientRect()
  healthTip.value = { x:r.right+9, y:Math.min(Math.max(r.top+r.height/2,56),innerHeight-56), text:lines.join('\n') }
}
async function checkAllAssets(){
  if(healthState.checkingAll) return
  try{
    const s = await checkAllHealth(groups.value.flatMap(g=>g.assets))
    if(s) showToast($t('检测完成：在线 {0} · 离线 {1}{2}', [s.online, s.offline, inTauriEnv()?'':$t('（浏览器模拟）')]))
  }catch(e){ showToast($t('检测全部失败：')+friendlyError(e)) }
}
async function checkOneAsset(asset){
  // 阶段 2 连接失败排查链：检测离线时 toast 带「排查」动作，
  // 打开连接后错误横幅承接查看隧道/终端排查/问 AI/编辑四按钮
  const failToast = (error) => showToast(
    $t('「{0}」离线：{1}', [asset.name, error || $t('检测失败')]),
    { label: $t('排查'), fn: () => {
        const probe = connFailureActions({ asset, error })
          .find(a => a.key === 'terminal-probe')
        if (probe && !probe.disabled) dispatchSceneIntent(probe.intent)
        else openAsset(asset)
      } })
  try{
    const rec = await checkAssetHealth(asset)
    if(rec && rec.status !== 'online') failToast(rec.error)
    else if(rec) showToast(`「${$t(asset.name)}」${$t('在线')}${rec.latency_ms!=null?' · '+rec.latency_ms+' ms':''}${inTauriEnv()?'':$t('（浏览器模拟）')}`)
    else showToast($t('该连接不在连接库中，无法检测'))
  }catch(e){ failToast(friendlyError(e)) }
}
const envFilters = computed(()=>{
  const counts = new Map()
  for(const a of groups.value.flatMap(g=>g.assets)){
    const e = assetEnv(a); if(e) counts.set(e,(counts.get(e)||0)+1)
  }
  return ENV_VALUES.filter(v=>counts.has(v)).map(v=>({v,label:$t(v),count:counts.get(v)}))
    .concat([...counts.keys()].filter(v=>!ENV_VALUES.includes(v)).map(v=>({v,label:$t(v),count:counts.get(v)})))
})
const allTags = computed(()=>{
  const map = new Map()
  for(const a of groups.value.flatMap(g=>g.assets)) for(const t of a.tags||[]){
    const e = map.get(t.name) || {name:t.name,color:t.color,count:0}; e.count++; map.set(t.name,e)
  }
  return [...map.values()].sort((x,y)=>y.count-x.count)
})
const allFlatAssets = computed(()=> groups.value.flatMap(g=>g.assets.map(a=>({
  id:a.id,name:a.name,kind:a.raw?.kind||typeKind[a.type],type:a.type,host:a.host,port:a.port,
  group:a.group,favorite:!!a.favorite,tags:a.tags||[],raw:a.raw||{id:String(a.id),name:a.name,
    kind:typeKind[a.type]||'mysql',host:a.host,port:a.port,username:a.user||'',database:'',
    favorite:!!a.favorite,tags:a.tags||[]}}))))
const filteredGroups = computed(()=> groups.value.map(g=>({...g,assets:g.assets
  .filter(a=>(category.value==='all'
      || (category.value==='favorite'&&a.favorite)
      || (category.value==='db'&&dbKindTypes.includes(a.type))
      || (category.value==='console'&&consoleTypes.includes(a.type))
      || (category.value==='docker'&&a.type==='Docker'))
    && (!keyword.value||a.name.toLowerCase().includes(keyword.value.toLowerCase())||(a.host||'').toLowerCase().includes(keyword.value.toLowerCase()))
    && (!onlyFavorite.value||a.favorite)
    && (healthFilter.value==='all'||healthStatusOf(a.id)===healthFilter.value)
    && (!activeTag.value||(a.tags||[]).some(t=>t.name===activeTag.value))
    && (!envFilter.value||assetEnv(a)===envFilter.value))
  // 收藏置顶（后端已排序，前端筛选/分组后仍保持组内收藏在前）
  .sort((x,y)=> sortMode.value==='name' ? x.name.localeCompare(y.name,'zh')
    : sortMode.value==='type' ? (x.type||'').localeCompare(y.type||'') || x.name.localeCompare(y.name,'zh')
    : (y.favorite?1:0)-(x.favorite?1:0) || x.name.localeCompare(y.name,'zh'))})).filter(g=>g.assets.length||(showEmptyGroups.value&&!keyword.value)))
const tunnelOpen = ref(false); const queryHistoryOpen = ref(false); const syncAsset = ref(null); const scanOpen = ref(false)
function onScanImported(){ if(inTauriEnv()) loadRealAssets(keyword.value||null) }
async function toggleFavorite(asset){
  const next = !asset.favorite
  asset.favorite = next
  try{
    if(isBuiltinAsset(asset)) persistBuiltinFavorite(asset)
    else if(asset.raw){ await assetUpdate({...asset.raw,favorite:next}); asset.raw.favorite = next }
    showToast(next?$t('已收藏「{0}」', [asset.name]):$t('已取消收藏「{0}」', [asset.name]))
  }catch(e){ asset.favorite = !next; showToast($t('收藏切换失败：')+friendlyError(e)) }
}
const tagEditAsset = ref(null); const tagDraft = ref([]); const newTagName = ref('')
const newTagColor = ref(TAG_COLORS[0]); const tagErr = ref(''); const tagSaving = ref(false)
const tagSuggestions = computed(()=> allTags.value.filter(t=>!tagDraft.value.some(d=>d.name===t.name)))
function openTagEditor(asset){
  tagEditAsset.value = asset
  tagDraft.value = (asset.tags||[]).map(t=>({...t}))
  newTagName.value = ''; tagErr.value = ''
}
function addTagDraft(){
  const name = newTagName.value.trim()
  if(!name) return
  if(tagDraft.value.some(t=>t.name===name)){ tagErr.value=$t('标签已存在'); return }
  tagDraft.value.push({name,color:newTagColor.value}); newTagName.value=''; tagErr.value=''
}
async function saveTags(){
  const asset = tagEditAsset.value; if(!asset || tagSaving.value) return
  tagSaving.value = true; tagErr.value = ''
  try{
    if(asset.raw){ await assetUpdate({...asset.raw,tags:tagDraft.value}); asset.raw.tags = tagDraft.value }
    asset.tags = tagDraft.value.map(t=>({...t}))
    tagEditAsset.value = null; showToast($t('「{0}」标签已保存', [asset.name]))
  }catch(e){ tagErr.value = $t('保存失败：')+friendlyError(e) }
  finally{ tagSaving.value = false }
}
/* 标签全局管理（审计四-32）：改名合并/删除走后端，完成后刷新连接列表 */
async function renameTagGlobal(tag){
  const next = prompt($t('将标签「{0}」改名为（已有同名标签将合并）：', [tag.name]), tag.name)?.trim()
  if(!next || next===tag.name) return
  try{
    if(inTauriEnv()){
      const n = await invoke('tag_rename', { old: tag.name, new: next })
      showToast($t('标签已改名，影响 {0} 个连接', [n]))
      await loadRealAssets(keyword.value||null)
    } else showToast($t('浏览器预览不执行全局改名'))
    tagDraft.value = tagDraft.value.map(t=>t.name===tag.name?{...t,name:next}:t)
  }catch(e){ tagErr.value = $t('改名失败：')+friendlyError(e) }
}
async function deleteTagGlobal(tag){
  if(!confirm($t('从全部 {0} 个连接中删除标签「{1}」？', [tag.count, tag.name]))) return
  try{
    if(inTauriEnv()){
      const n = await invoke('tag_delete', { name: tag.name })
      showToast($t('标签已删除，影响 {0} 个连接', [n]))
      await loadRealAssets(keyword.value||null)
    } else showToast($t('浏览器预览不执行全局删除'))
    tagDraft.value = tagDraft.value.filter(t=>t.name!==tag.name)
  }catch(e){ tagErr.value = $t('删除失败：')+friendlyError(e) }
}
function onHistoryFill(sqlText, runIt, record){
  const asset = groups.value.flatMap(g=>g.assets).find(a=>String(a.id)===String(record?.asset_id) || a.name===record?.asset_name)
  if(!asset){ showToast($t('原连接已不存在，无法填回编辑器')); return }
  queryHistoryOpen.value = false
  setPendingFill({assetId:asset.raw?.id ?? asset.id, assetName:asset.name, sql:sqlText, run:!!runIt})
  openAsset(asset)
  dispatchEvent(new CustomEvent('lmdesk:fill-sql',{detail:{assetId:asset.raw?.id ?? asset.id,assetName:asset.name,sql:sqlText,run:!!runIt}}))
  showToast(runIt?$t('已填回查询编辑器并执行'):$t('已填回查询编辑器'))
}
// 连接树虚拟滚动：拍平为行（分组行 30px / 连接行 28px，固定行高），只渲染可视区 ± 缓冲
return { anyCollapsed, onlyFavorite, activeTag, envFilter, sortMode, sortLabel, cycleSort, density, toggleDensity, healthFilter, healthFilters, healthCounts, healthLabel, healthTip, showHealthTip, checkAllAssets, checkOneAsset, envFilters, allTags, allFlatAssets, filteredGroups, tunnelOpen, queryHistoryOpen, syncAsset, scanOpen, onScanImported, toggleFavorite, tagEditAsset, tagDraft, newTagName, newTagColor, tagErr, tagSaving, tagSuggestions, openTagEditor, addTagDraft, saveTags, onHistoryFill, renameTagGlobal, deleteTagGlobal }
}
