<template>
  <Teleport to="body">
    <Transition name="lm-pop" @after-leave="onAfterLeave"><div v-if="open" class="gs-overlay" @mousedown.self="close">
      <div class="gs-dialog">
        <div class="gs-input-row">
          <input ref="inputEl" v-model="keyword" class="gs-input" @keydown="onKey">
          <v-icon size="14" color="var(--muted)">mdi-menu-down</v-icon>
        </div>
        <div class="gs-filters">
          <button v-for="f in filters" :key="f.key" class="gs-filter" :class="{on:filter===f.key}"
                  @click="filter=f.key">{{ f.label }}<span class="gs-count">{{ filterCount(f.key) }}</span></button>
          <span class="gs-total">{{ $t('共 {0} 条', [visibleTotal]) }}</span>
        </div>
        <div v-if="keyword.trim() && searchStatus" class="gs-status">{{ searchStatus }}</div>
        <div class="gs-list" ref="listEl" @scroll.passive="onListScroll">
          <template v-for="g in groupedVisible" :key="g.key">
            <div class="gs-group">
              <span>{{ g.title }}</span>
              <button v-if="g.key==='recent' && recentEntries.length" class="gs-clear" @click="clearRecent">{{ $t('清除最近使用') }}</button>
            </div>
            <div v-for="item in g.items" :key="item.id" class="gs-item" :class="{sel:selectedId===item.id}"
                 :data-gs-id="item.id"
                 @mouseenter="selectedId=item.id" @click="pick(item)">
              <v-icon size="24" :color="typeColor[item.type]||'#888'">{{ typeIcon[item.type]||item.icon||'mdi-database' }}</v-icon>
              <div class="gs-item-main">
                <div class="gs-item-name"><template v-for="(part, pi) in highlightParts(item.name)" :key="pi"><mark v-if="part.mark">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template></div>
                <div class="gs-item-sub mono">{{ item.host||item.subtitle }}</div>
              </div>
              <div class="right-area">
                <span class="datetime">{{ item.time }}</span>
                <span class="asset-path">{{ item.path }}</span>
              </div>
            </div>
          </template>
          <div v-if="keyword.trim() && !visibleTotal && !searchingTables" class="gs-empty">{{ $t('没有找到「{0}」相关的连接或表', [keyword]) }}</div>
          <div v-else-if="!keyword.trim() && !recentEntries.length" class="gs-empty">{{ $t('输入关键词搜索连接、表、视图、集合、索引与 Redis 键名') }}</div>
          <div v-else-if="renderedCount < visibleTotal" class="gs-empty">{{ $t('已显示 {0} / {1} 条，继续滚动加载', [renderedCount, visibleTotal]) }}</div>
        </div>
      </div>
    </div></Transition>
  </Teleport>
</template>
<script setup>
import { ref, computed, watch, onMounted, nextTick } from 'vue'
import { assetGroups, tables, typeIcon, typeColor } from '../../mock/data.js'
import { inTauriEnv, assetList, globalSearch } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const emit = defineEmits(['close','select'])
const open = ref(props.preview)
const keyword = ref('')
const filter = ref('all')
const filters = [{key:'all',label:$t('全部')},{key:'asset',label:$t('连接')},{key:'table',label:$t('表/对象')},{key:'recent',label:$t('最近使用')}]
const listEl = ref(null)
const renderLimit = ref(60)
const inputEl = ref(null)
const picked = ref('')

/* 真环境：连接来自 asset_list（关键词走服务端搜索），选中 emit 带 asset 对象供 App 打开对应视图；
   表/视图/库名走后端 global_search 对全部已保存数据库连接真搜（并发/超时/上限在后端），
   选中带 db/schema/table 供 App 打开连接并定位到表；浏览器保留全套模拟。 */
const kindType = {mysql:'MySQL',postgres:'PostgreSQL',sqlite:'SQLite',redis:'Redis',duckdb:'DuckDB',sql_server:'SQLServer',mongo:'MongoDB',ssh:'SSH',docker:'Docker',ftp:'SFTP',telnet:'Telnet',serial:$t('串口'),clickhouse:'ClickHouse',elasticsearch:'Elasticsearch',cassandra:'Cassandra',doris:'Doris',starrocks:'StarRocks',tdengine:'TDengine'}
const realItems = ref(null)
/* 全量连接（不随关键词过滤）：表命中按 asset_id 回查所属连接的完整凭据，
   否则搜表名时所属连接名不匹配关键词会被过滤掉，打开表时缺 host/密码连不上 */
const allRealItems = ref(null)
function toItem(a){
  const type = kindType[a.kind]||a.kind, group = a.group||'未分组'
  return { id:'a'+a.id, kind:'asset', name:a.name, type,
    subtitle:`${type} · ${a.host||''}${a.port?':'+a.port:''}`, host:a.host||'',
    path:group==='未分组'?'/':'/'+group,
    time:a.last_connected_at ? new Date(a.last_connected_at*1000).toLocaleDateString() : '',
    asset:{id:a.id,name:a.name,type,host:a.host||'',port:a.port||0,user:a.username||'',ping:0,group,raw:a},
    _ts:a.last_connected_at||a.updated_at||0 }
}
let loadSeq = 0
async function loadReal(search){
  if(!inTauriEnv()) return
  const seq = ++loadSeq
  try{
    const list = await assetList(search||null)
    if(seq!==loadSeq || !Array.isArray(list)) return
    realItems.value = list.map(toItem)
    if(!search) allRealItems.value = realItems.value
  }catch(e){ console.warn('GlobalSearch: 连接库未解锁或读取失败，桌面端空状态', e); realItems.value=[] }
}
const mockAssetItems = assetGroups.flatMap(g=>g.assets.map(a=>({
  id:'a'+a.id, kind:'asset', name:a.name, type:a.type,
  subtitle:`${a.type} · ${a.host}${a.port?':'+a.port:''}${a.remark?' · '+a.remark:''}`, host:a.host,
  path:'/'+g.name, time:'',
  asset:{...a,group:g.name},
})))
const mockTableItems = tables.map((t,i)=>({
  id:'t'+i, kind:'table', name:t.name, type:'MySQL', icon:'mdi-table',
  subtitle:$t('{0} · {1} 行 · {2}', [t.comment, t.rows.toLocaleString(), t.data]),
  host:'order_db', path:$t('/生产环境/订单库 MySQL'), time:t.updated,
}))
/* 真环境表结果：防抖 300ms 调 global_search，序号防竞态（慢响应不覆盖新关键词） */
const realTableItems = ref([])
const searchingTables = ref(false)
const tableSearchNote = ref('')
let tableSeq = 0, tableTimer = null
const objKindLabel = {database:$t('数据库'),table:$t('表'),view:$t('视图'),collection:$t('集合'),index:$t('索引'),key:$t('键')}
const objKindIcon = {database:'mdi-database',table:'mdi-table',view:'mdi-eye-outline',collection:'mdi-folder-outline',index:'mdi-format-list-bulleted',key:'mdi-key-outline'}
async function loadTables(kw){
  if(!inTauriEnv() || !realItems.value) return
  const seq = ++tableSeq
  if(!kw){ realTableItems.value=[]; searchingTables.value=false; tableSearchNote.value=''; return }
  searchingTables.value = true
  try{
    const res = await globalSearch(kw, 50)
    if(seq!==tableSeq) return
    const byId = new Map((allRealItems.value||realItems.value||[]).map(a=>[String(a.asset.id), a]))
    realTableItems.value = (res?.hits||[]).map(h=>{
      const owner = byId.get(String(h.asset_id))
      const type = kindType[h.asset_kind]||h.asset_kind
      const where = [h.database, h.schema].filter(Boolean).join('.')
      return { id:`t-${h.asset_id}-${h.kind}-${where}-${h.name}`,
        kind: h.kind==='database' ? 'database' : 'table', objKind:h.kind,
        name:h.name, type, icon:objKindIcon[h.kind]||'mdi-table',
        subtitle:`${h.asset_name}${where?' · '+where:''} · ${objKindLabel[h.kind]||h.kind}`,
        host:where||h.asset_name, path:'/'+h.asset_name, time:'',
        db:h.database||null, schema:h.schema||null,
        table:h.kind==='database' ? null : h.name,
        asset: owner?.asset || {id:h.asset_id,name:h.asset_name,type,host:'',port:0,user:'',ping:0,group:'未分组',raw:{id:h.asset_id,name:h.asset_name,kind:h.asset_kind}} }
    })
    const errCount = res?.errors?.length||0
    const skipped = res?.skipped||[]
    tableSearchNote.value = [
      res?.truncated ? $t('结果过多已截断，请输入更精确的关键词') : '',
      errCount ? $t('{0} 个连接搜索失败（不可达或超时）', [errCount]) : '',
      skipped.length ? $t('跳过 {0} 个不支持搜索的连接：{1}', [skipped.length, skipped.map(x=>x.asset_name).join('、')]) : '',
    ].filter(Boolean).join('；')
  }catch(e){
    if(seq!==tableSeq) return
    realTableItems.value = []
    tableSearchNote.value = $t('表搜索失败：')+(e?.message||e)
  }finally{ if(seq===tableSeq) searchingTables.value=false }
}
const searchStatus = computed(()=> searchingTables.value ? $t('正在搜索各连接的表/视图/库名…')
  : tableSearchNote.value)
const tableItems = computed(()=> realItems.value ? realTableItems.value : (inTauriEnv() ? [] : mockTableItems))
const assetItems = computed(()=> realItems.value || (inTauriEnv() ? [] : mockAssetItems))
/* 最近使用真实落地（审计四-15）：打开即记录连接/表/入口，持久化可清除 */
const RECENT_KEY = 'lmdesk-gs-recent'
const recentEntries = ref(loadRecent())
function loadRecent(){
  try{ const v = JSON.parse(localStorage.getItem(RECENT_KEY)||'[]'); return Array.isArray(v)?v:[] }catch{ return [] }
}
function recordRecent(item){
  if(!item?.asset) return
  const entry = { assetId:item.asset.id, name:item.name, type:item.type,
    subtitle:item.subtitle||'', host:item.host||'', path:item.path||'',
    db:item.db||null, schema:item.schema||null, table:item.table||null,
    objKind:item.objKind||null, asset:item.asset, at:Date.now() }
  recentEntries.value = [entry, ...recentEntries.value.filter(e=>
    !(String(e.assetId)===String(entry.assetId) && e.table===entry.table && e.db===entry.db))].slice(0,30)
  try{ localStorage.setItem(RECENT_KEY, JSON.stringify(recentEntries.value)) }catch{}
}
function clearRecent(){
  recentEntries.value = []
  try{ localStorage.removeItem(RECENT_KEY) }catch{}
}
const recentItems = computed(()=> recentEntries.value.map((e,i)=>({
  id:'r'+i+'-'+e.assetId+'-'+(e.table||''), kind:'recent', name:e.name, type:e.type,
  subtitle:e.subtitle, host:e.host, path:e.path, db:e.db, schema:e.schema, table:e.table,
  objKind:e.objKind, asset:e.asset,
  time:new Date(e.at).toLocaleString(),
})))
let searchTimer=null
watch(keyword,kw=>{
  renderLimit.value = 60
  if(!inTauriEnv() || !realItems.value) return
  clearTimeout(searchTimer)
  searchTimer=setTimeout(()=>loadReal(kw.trim()||null),250)
  clearTimeout(tableTimer)
  const q = kw.trim()
  if(!q){ tableSeq++; realTableItems.value=[]; searchingTables.value=false; tableSearchNote.value=''; return }
  tableTimer=setTimeout(()=>loadTables(q),300)
})
watch(filter, ()=>{ renderLimit.value = 60 })

function matchKw(it, kw){
  return !kw || it.name.toLowerCase().includes(kw)
    || (it.subtitle||'').toLowerCase().includes(kw)
    || (it.path||'').toLowerCase().includes(kw)
}
const matchedAssets = computed(()=>{
  const kw = keyword.value.trim().toLowerCase()
  return assetItems.value.filter(it=>matchKw(it,kw))
})
const matchedTables = computed(()=>{
  const kw = keyword.value.trim().toLowerCase()
  return tableItems.value.filter(it=>matchKw(it,kw))
})
const matchedRecent = computed(()=>{
  const kw = keyword.value.trim().toLowerCase()
  return recentItems.value.filter(it=>matchKw(it,kw))
})
function filterCount(key){
  if(key==='asset') return matchedAssets.value.length
  if(key==='table') return matchedTables.value.length
  if(key==='recent') return matchedRecent.value.length
  return matchedAssets.value.length + matchedTables.value.length + matchedRecent.value.length
}
const groupedAll = computed(()=>{
  const kw = keyword.value.trim()
  const groups = []
  if(filter.value==='all' || filter.value==='recent')
    groups.push({key:'recent', title:$t('最近使用'), items:matchedRecent.value})
  if(kw && (filter.value==='all' || filter.value==='asset'))
    groups.push({key:'asset', title:$t('连接'), items:matchedAssets.value})
  if(kw && (filter.value==='all' || filter.value==='table'))
    groups.push({key:'table', title:$t('数据表与对象'), items:matchedTables.value})
  return groups.filter(g=>g.items.length)
})
const visibleTotal = computed(()=> groupedAll.value.reduce((n,g)=>n+g.items.length,0))
/* 滚动加载全部（不再 slice 50 截断混排）：渲染窗口随滚动扩大 */
const groupedVisible = computed(()=>{
  let left = renderLimit.value
  const out = []
  for(const g of groupedAll.value){
    if(left<=0) break
    out.push({...g, items:g.items.slice(0,left)})
    left -= g.items.length
  }
  return out
})
const renderedCount = computed(()=> groupedVisible.value.reduce((n,g)=>n+g.items.length,0))
const results = computed(()=> groupedVisible.value.flatMap(g=>g.items))
function onListScroll(e){
  const el = e.target
  if(el.scrollTop + el.clientHeight >= el.scrollHeight - 80 && renderedCount.value < visibleTotal.value)
    renderLimit.value += 60
}
const selectedId = ref(null)
function highlightParts(name){
  const kw = keyword.value.trim()
  if(!kw) return [{ text: name, mark: false }]
  const i = name.toLowerCase().indexOf(kw.toLowerCase())
  if(i<0) return [{ text: name, mark: false }]
  return [
    { text: name.slice(0, i), mark: false },
    { text: name.slice(i, i + kw.length), mark: true },
    { text: name.slice(i + kw.length), mark: false },
  ].filter(part => part.text)
}
function onKey(e){
  const list = results.value
  const idx = list.findIndex(i=>i.id===selectedId.value)
  const select = (i)=>{
    selectedId.value = list[Math.max(0,Math.min(i,list.length-1))]?.id
    nextTick(()=> listEl.value?.querySelector(`[data-gs-id="${CSS.escape(selectedId.value||'')}"]`)
      ?.scrollIntoView({block:'nearest'}))
  }
  if (e.key==='ArrowDown'){ e.preventDefault(); select(idx+1) }
  else if (e.key==='ArrowUp'){ e.preventDefault(); select(idx-1) }
  else if (e.key==='PageDown'){ e.preventDefault(); select(idx+10) }
  else if (e.key==='PageUp'){ e.preventDefault(); select(idx-10) }
  else if (e.key==='Home'){ e.preventDefault(); select(0) }
  else if (e.key==='End'){ e.preventDefault(); select(list.length-1) }
  else if (e.key==='Enter'){ const it = list[idx]||list[0]; if(it) pick(it) }
  else if (e.key==='Escape') close()
}
let pendingSelect=null
function pick(item){ picked.value=item.name; recordRecent(item); pendingSelect=item; open.value=false }
function onAfterLeave(){ if(pendingSelect){ emit('select',pendingSelect); pendingSelect=null } else emit('close') }
function close(){ open.value=false }
onMounted(()=>{ nextTick(()=>inputEl.value?.focus()); loadReal() })
</script>
<style scoped>
/* 参考实现实测：宽400 top84 输入行高52 无占位符/筛选/底栏，结果行约64 图标24 名称14 host等宽12 右侧日期+路径 */
.gs-overlay{position:fixed;inset:0;background:rgba(0,0,0,.32);z-index:2000}
.gs-dialog{position:absolute;top:84px;left:0;right:0;margin:0 auto;width:min(400px,94vw);
  background:var(--surface);color:var(--text);border-radius:6px;box-shadow:var(--shadow);overflow:hidden}
.gs-input-row{display:flex;align-items:center;gap:8px;height:52px;padding:0 16px}
.gs-input{flex:1;border:none;outline:none;background:transparent;font-size:16px;color:var(--text)}
.gs-filters{display:flex;align-items:center;gap:6px;padding:6px 16px;border-top:1px solid var(--border-soft)}
.gs-filter{border:1px solid var(--border-soft);background:transparent;border-radius:999px;padding:2px 10px;font-size:12px;color:var(--muted);cursor:pointer}
.gs-filter.on{background:var(--tree-selected);color:var(--text)}
.gs-count{margin-left:5px;opacity:.75}
.gs-total{margin-left:auto;font-size:12px;color:var(--muted)}
.gs-group{display:flex;align-items:center;justify-content:space-between;padding:8px 16px 2px;font-size:12px;color:var(--muted);font-weight:600}
.gs-clear{border:none;background:transparent;color:var(--muted);font-size:12px;cursor:pointer}
.gs-clear:hover{color:var(--primary)}
.gs-status{padding:6px 16px;font-size:12px;color:var(--muted);border-top:1px solid var(--border-soft)}
.gs-list{max-height:52vh;overflow:auto;border-top:1px solid var(--border-soft)}
.gs-item{display:flex;align-items:center;gap:14px;padding:10px 16px;transition:background-color .2s var(--ease);border-bottom:1px solid var(--border-soft);cursor:pointer}
.gs-item:last-child{border-bottom:none}
.gs-item.sel{background:var(--tree-selected)}
.gs-item-main{flex:1;min-width:0}
.gs-item-name{font-size:14px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.gs-item-name :deep(mark){background:rgba(217,147,13,.35);color:inherit;border-radius:2px;padding:0 1px}
.gs-item-sub{font-size:12px;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.right-area{display:flex;flex-direction:column;align-items:flex-end;flex:none;max-width:150px}
.datetime{font-size:12px;color:var(--muted)}
.asset-path{max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px;color:var(--muted)}
.gs-empty{padding:22px 16px;color:var(--muted);font-size:12px;text-align:center}
html[data-theme="dark"] .gs-overlay{background:rgba(0,0,0,.18)}
</style>
