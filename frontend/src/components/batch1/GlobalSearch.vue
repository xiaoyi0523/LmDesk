<template>
  <Teleport to="body">
    <Transition name="lm-pop" @after-leave="onAfterLeave"><div v-if="open" class="gs-overlay" @mousedown.self="close">
      <div class="gs-dialog" role="dialog" aria-modal="true" @keydown.esc="close" :aria-label="$t('全局搜索')">
        <div class="gs-input-row">
          <v-icon size="20" class="gs-search-icon">mdi-magnify</v-icon>
          <input ref="inputEl" v-model="keyword" class="gs-input"
                 :placeholder="$t('搜索连接、表、容器、任务、文件…')" @keydown="onKey">
          <button v-if="keyword" class="gs-clear-input" :title="$t('清除')" @mousedown.prevent="clearKeyword">
            <v-icon size="16">mdi-close-circle</v-icon>
          </button>
          <kbd class="gs-esc">Esc</kbd>
        </div>
        <div class="gs-filters" role="tablist">
          <button v-for="f in filters" :key="f.key" class="gs-filter" :class="{on:filter===f.key}"
                  role="tab" :aria-selected="filter===f.key"
                  @mousedown.prevent @click="filter=f.key">
            <span class="gs-filter-label">{{ $t(f.label || '') }}</span>
            <span class="gs-count">{{ filterCount(f.key) }}</span>
          </button>
        </div>
        <div class="gs-scopes">
          <button v-for="sc in SEARCH_SCOPES" :key="sc.key" class="gs-scope"
            :class="{on:parsed.scopes.some(x=>x.key===sc.key)}"
            :title="$t('只搜{0}', [$t(sc.label)])"
            @mousedown.prevent @click="toggleScope(sc.key)">{{ sc.key }}:</button>
          <span class="gs-scope-hint">{{ $t('可组合，如 db:orders ssh:prod') }}</span>
        </div>
        <div class="gs-facets">
          <select v-model="facetConn" class="lm-input gs-facet" :title="$t('连接')">
            <option value="">{{ $t('全部连接') }}</option>
            <option v-for="o in facetOptions.conn" :key="o" :value="o">{{ o }}</option>
          </select>
          <select v-model="facetEnv" class="lm-input gs-facet" :title="$t('环境')">
            <option value="">{{ $t('全部环境') }}</option>
            <option v-for="o in facetOptions.env" :key="o" :value="o">{{ o }}</option>
          </select>
          <select v-model="facetProject" class="lm-input gs-facet" :title="$t('项目/分组')">
            <option value="">{{ $t('全部项目') }}</option>
            <option v-for="o in facetOptions.project" :key="o" :value="o">{{ o }}</option>
          </select>
          <select v-model="facetType" class="lm-input gs-facet" :title="$t('对象类型')">
            <option value="">{{ $t('全部类型') }}</option>
            <option v-for="o in facetOptions.type" :key="o" :value="o">{{ o }}</option>
          </select>
        </div>
        <div v-if="keyword.trim() && searchStatus" class="gs-status">{{ searchStatus }}</div>
        <div class="gs-list" ref="listEl" @scroll.passive="onListScroll">
          <template v-for="g in groupedVisible" :key="g.key">
            <div class="gs-group">
              <span>{{ $t(g.title || '') }}</span>
              <button v-if="g.key==='recent' && recentEntries.length" class="gs-clear" @click="clearRecent">{{ $t('清除最近使用') }}</button>
            </div>
            <div v-for="item in g.items" :key="item.id" class="gs-item" :class="{sel:selectedId===item.id}"
                 :data-gs-id="item.id"
                 @mouseenter="selectedId=item.id" @click="pick(item)">
              <span class="gs-item-icon">
                <v-icon size="20" :color="typeColor[item.type]||'var(--muted)'">{{ typeIcon[item.type]||item.icon||'mdi-database' }}</v-icon>
              </span>
              <div class="gs-item-main">
                <div class="gs-item-name"><template v-for="(part, pi) in highlightParts(item.name)" :key="pi"><mark v-if="part.mark">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template></div>
                <div class="gs-item-sub mono">{{ item.host||item.subtitle }}</div>
              </div>
              <div class="gs-item-right">
                <button class="gs-next-btn" :title="$t('现在什么状态')"
                  @click.stop="aiStatus(item)">{{ $t('现在什么状态') }}</button>
                <span v-if="metaText(item)" class="gs-meta" :title="metaText(item)">{{ metaText(item) }}</span>
                <span class="gs-next">
                  <button v-for="a in itemActions(item)" :key="a.key"
                    class="gs-next-btn gs-act" :title="$t(a.label)"
                    @click.stop="doAction(item, a)"><v-icon size="13">{{ a.icon }}</v-icon></button>
                </span>
                <span v-if="nextSteps(item).length" class="gs-next">
                  <button v-for="a in nextSteps(item)" :key="a.key"
                    class="gs-next-btn" :title="$t(a.label || '')"
                    @click.stop="goNext(item, a)">{{ $t(a.label || '') }}</button>
                </span>
              </div>
            </div>
          </template>
          <div v-if="keyword.trim() && !visibleTotal && !searchingTables" class="gs-empty">
            <v-icon size="28">mdi-magnify-close</v-icon>
            <span>{{ $t('没有找到「{0}」相关的连接或表', [keyword]) }}</span>
          </div>
          <div v-else-if="!keyword.trim() && !recentEntries.length" class="gs-empty">
            <v-icon size="28">mdi-magnify</v-icon>
            <span>{{ $t('输入关键词搜索连接、表、视图、集合、索引与 Redis 键名') }}</span>
          </div>
          <div v-else-if="renderedCount < visibleTotal" class="gs-more">{{ $t('已显示 {0} / {1} 条，继续滚动加载', [renderedCount, visibleTotal]) }}</div>
        </div>
        <div class="gs-footer">
          <span class="gs-hints">
            <kbd>↑</kbd><kbd>↓</kbd>{{ $t('选择') }}
            <kbd>Enter</kbd>{{ $t('打开') }}
            <kbd>Tab</kbd>{{ $t('切换分类') }}
            <kbd>Esc</kbd>{{ $t('关闭') }}
          </span>
          <span class="gs-total">{{ $t('共 {0} 条', [visibleTotal]) }}</span>
        </div>
      </div>
    </div></Transition>
  </Teleport>
</template>
<script setup>
import { ref, computed, watch, onMounted, onUnmounted, nextTick } from 'vue'
import { assetGroups, tables, typeIcon, typeColor } from '../../mock/data.js'
import { inTauriEnv, assetList, globalSearch, globalSearchCancel, dockerContainers } from '../../api/tauri.js'
import { scheduleList } from '../../api/schedule.js'
import { transferTasks } from '../../api/transfers.js'
import { searchNextSteps } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { storage } from '../../utils/storage.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { transferFileEntries } from './global-search-files.js'
import { SEARCH_SCOPES, parseSearchQuery, matchSearchQuery,
  searchItemActions } from './global-search-query.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const emit = defineEmits(['close','select'])
const open = ref(props.preview)
const keyword = ref('')
const filter = ref('all')
const filters = [{key:'all',label:$t('全部')},{key:'asset',label:$t('连接')},{key:'table',label:$t('表/对象')},{key:'more',label:$t('容器/任务/文件')},{key:'recent',label:$t('最近使用')}]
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
    env:a.env || group, project:group,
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
  }catch(e){ if(seq!==loadSeq) return
    console.warn('GlobalSearch: 连接库未解锁或读取失败，桌面端空状态', e); realItems.value=[] }
}
const mockAssetItems = assetGroups.flatMap(g=>g.assets.map(a=>({
  id:'a'+a.id, kind:'asset', name:a.name, type:a.type,
  env:a.env || g.name, project:g.name,
  subtitle:`${a.type} · ${a.host}${a.port?':'+a.port:''}${a.remark?' · '+a.remark:''}`, host:a.host,
  path:'/'+g.name, time:'',
  asset:{...a,group:g.name},
})))
// mock 表结果与真结果同字段（table/db/objKind/asset）：searchNextSteps
// 靠 table 出打开数据/设计/ER 图，靠 asset.id 定位所属连接。
// 桌面端 assetGroups 为空（真数据路径不用 mock），取不到就 asset=null。
const mockOrderGroup = assetGroups[0]
const mockOrderAsset = mockOrderGroup?.assets?.[0]
  ? { ...mockOrderGroup.assets[0], group: mockOrderGroup.name } : null
const mockTableItems = tables.map((t,i)=>({
  id:'t'+i, kind:'table', objKind:'table', name:t.name, table:t.name,
  db:'order_db', schema:null, asset:mockOrderAsset,
  type:'MySQL', icon:'mdi-table',
  subtitle:$t('{0} · {1} 行 · {2}', [t.comment, t.rows.toLocaleString(), t.data]),
  host:'order_db', path:$t('/生产环境/订单库 MySQL'), time:t.updated,
}))
/* 真环境表结果：防抖 300ms 调 global_search，序号防竞态（慢响应不覆盖新关键词） */
const realTableItems = ref([])
const searchingTables = ref(false)
const tableSearchNote = ref('')
let tableSeq = 0, tableTimer = null
/* P10 当前在飞的后端搜索 request_id：新输入先取消旧的再发新的，
   后端停止旧 fanout（不再建新连接），不靠序号丢弃硬扛 15 秒 */
let tableRequestId = null
function cancelTableSearch(){
  if(tableRequestId){ globalSearchCancel(tableRequestId); tableRequestId = null }
}
const objKindLabel = {database:$t('数据库'),table:$t('表'),view:$t('视图'),collection:$t('集合'),index:$t('索引'),key:$t('键')}
const objKindIcon = {database:'mdi-database',table:'mdi-table',view:'mdi-eye-outline',collection:'mdi-folder-outline',index:'mdi-format-list-bulleted',key:'mdi-key-outline'}
async function loadTables(kw){
  if(!inTauriEnv() || !realItems.value) return
  const seq = ++tableSeq
  if(!kw){ realTableItems.value=[]; searchingTables.value=false; tableSearchNote.value=''; return }
  searchingTables.value = true
  cancelTableSearch()
  const requestId = `gs-${Date.now()}-${seq}`
  tableRequestId = requestId
  try{
    const res = await globalSearch(kw, 50, requestId)
    if(tableRequestId === requestId) tableRequestId = null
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
/* 阶段 2 搜索补源：容器（各 Docker 连接并发查，限量失败静默）/
   自动化任务 / 传输文件路径，与表搜索同防抖 */
const extraItems = ref([])
let extraSeq = 0
async function loadExtra(kw){
  const seq = ++extraSeq
  if(!kw){ extraItems.value=[]; return }
  const items = []
  try{
    const tasks = await scheduleList().catch(()=>[])
    for(const t of (Array.isArray(tasks)?tasks:[]))
      if((t.name||'').toLowerCase().includes(kw.toLowerCase()))
        items.push({ id:'task-'+t.id, kind:'task', taskId:t.id, name:t.name,
          type:'', icon:'mdi-clock-outline', subtitle:$t('自动化任务'),
          host:'', path:$t('/自动化'), time:'' })
  }catch{}
  // 去重按连接 ID + 方向 + 路径；Windows 反斜杠路径目录解析见
  // global-search-files.js（同路径不同连接/方向是不同文件，不合并）
  for(const f of transferFileEntries(transferTasks, kw)){
    items.push({ id:`file-${f.assetId ?? ''}-${f.side}-${f.path}`, kind:'file',
      name:f.name, type:'', icon:'mdi-file-outline',
      subtitle:f.path, host:f.dir, path:f.dir, time:'',
      filePath:f.dir, side:f.side,
      asset: f.side==='remote' && f.assetId
        ? { id:f.assetId, name:f.assetName||'', type:'SSH', raw:{ id:f.assetId } }
        : null })
  }
  if(inTauriEnv()){
    const dockers = (allRealItems.value||realItems.value||[])
      .filter(a=>a.asset?.raw?.kind==='docker').slice(0,5)
    const lists = await Promise.all(dockers.map(a=>
      dockerContainers(a.asset.raw).then(cs=>({a,cs})).catch(()=>null)))
    if(seq!==extraSeq) return
    for(const hit of lists){
      if(!hit) continue
      for(const c of (Array.isArray(hit.cs)?hit.cs:[]).slice(0,50)){
        const name = c.name || c.id || ''
        if(!name.toLowerCase().includes(kw.toLowerCase())) continue
        items.push({ id:'cont-'+hit.a.asset.id+'-'+(c.id||name),
          kind:'container', containerId:c.id||name, name, type:'Docker',
          icon:'mdi-docker', subtitle:`${hit.a.name} · ${c.image||''} · ${c.state||''}`,
          host:hit.a.host||'', path:'/'+hit.a.name, time:'',
          asset:hit.a.asset })
      }
    }
  }
  if(seq===extraSeq) extraItems.value = items.slice(0,60)
}
const tableItems = computed(()=> realItems.value ? realTableItems.value : (inTauriEnv() ? [] : mockTableItems))
const assetItems = computed(()=> realItems.value || (inTauriEnv() ? [] : mockAssetItems))
/* 最近使用真实落地（审计四-15）：打开即记录连接/表/入口，持久化可清除 */
const RECENT_KEY = 'lmdesk-gs-recent'
// 只存 id + 定位字段，绝不存整 asset/raw（凭据明文进 localStorage
// 是上下文安全隐患）；打开时按 assetId 回查当前连接清单。
const sanitizeRecent = (e) => e && e.assetId != null ? {
  assetId: e.assetId, name: e.name || '', type: e.type || '',
  subtitle: e.subtitle || '', host: e.host || '', path: e.path || '',
  db: e.db || null, schema: e.schema || null, table: e.table || null,
  objKind: e.objKind || null, at: e.at || 0,
} : null
const recentEntries = ref(loadRecent())
function loadRecent(){
  const v = storage.read(RECENT_KEY, [], { validate: Array.isArray })
  const clean = v.map(sanitizeRecent).filter(Boolean)
  // 存量旧记录含整 asset/raw：清洗后回写，不留明文
  if(JSON.stringify(clean) !== JSON.stringify(v))
    storage.write(RECENT_KEY, clean, { validate: Array.isArray })
  return clean
}
function recordRecent(item){
  if(!item?.asset) return
  const entry = sanitizeRecent({ assetId:item.asset.id, name:item.name,
    type:item.type, subtitle:item.subtitle||'', host:item.host||'',
    path:item.path||'', db:item.db||null, schema:item.schema||null,
    table:item.table||null, objKind:item.objKind||null, at:Date.now() })
  recentEntries.value = [entry, ...recentEntries.value.filter(e=>
    !(String(e.assetId)===String(entry.assetId) && e.table===entry.table && e.db===entry.db))].slice(0,30)
  storage.write(RECENT_KEY, recentEntries.value, { validate: Array.isArray })
}
function clearRecent(){
  recentEntries.value = []
  storage.remove(RECENT_KEY)
}
const recentItems = computed(()=> recentEntries.value.map((e,i)=>{
  // 按 id 回查当前连接（真环境全量清单 / 浏览器模拟清单）；
  // 连接已删则 asset 为空，点选时由 App 如实提示不存在。
  const pool = allRealItems.value || realItems.value
    || (inTauriEnv() ? [] : mockAssetItems)
  const owner = pool.find(a=>String(a.asset.id)===String(e.assetId))
  return {
    id:'r'+i+'-'+e.assetId+'-'+(e.table||''), kind:'recent', name:e.name, type:e.type,
    subtitle:e.subtitle, host:e.host, path:e.path, db:e.db, schema:e.schema, table:e.table,
    objKind:e.objKind, asset:owner?.asset || null, assetId:e.assetId,
    time:new Date(e.at).toLocaleString(),
  }
}))
let searchTimer=null
watch(keyword,kw=>{
  renderLimit.value = 60
  cancelTableSearch()
  if(!inTauriEnv() || !realItems.value) return
  clearTimeout(searchTimer)
  searchTimer=setTimeout(()=>loadReal(parseSearchQuery(kw).plain||null),250)
  clearTimeout(tableTimer)
  const q = parseSearchQuery(kw).plain
  if(!q){ tableSeq++; extraSeq++; cancelTableSearch(); extraItems.value=[]; realTableItems.value=[]; searchingTables.value=false; tableSearchNote.value=''; return }
  tableTimer=setTimeout(()=>{ loadTables(q); loadExtra(q) },300)
})
watch(filter, ()=>{ renderLimit.value = 60 })

const parsed = computed(() => parseSearchQuery(keyword.value))
const facetConn = ref(''), facetEnv = ref('')
const facetProject = ref(''), facetType = ref('')
function toggleScope(key){
  const has = parsed.value.scopes.some(x => x.key === key)
  const rest = keyword.value.replace(new RegExp('\\b' + key + ':\\S*', 'i'), '').trim()
  keyword.value = has ? rest : (key + ': ' + rest).trim()
  nextTick(()=>inputEl.value?.focus())
}
const allItemsForFacets = computed(() => [...assetItems.value,
  ...tableItems.value, ...extraItems.value])
const facetOptions = computed(() => {
  const uniq = (fn) => [...new Set(allItemsForFacets.value.map(fn)
    .filter(Boolean))].sort()
  return { conn: uniq(i => i.asset?.name || (i.kind==='asset' ? i.name : '')),
    env: uniq(i => i.env || i.asset?.env || i.asset?.group),
    project: uniq(i => i.project || i.asset?.group),
    type: uniq(i => i.type || i.objKind) }
})
function matchFacets(it){
  if(facetConn.value && (it.asset?.name || it.name) !== facetConn.value) return false
  if(facetEnv.value && (it.env || it.asset?.env || it.asset?.group) !== facetEnv.value) return false
  if(facetProject.value && (it.project || it.asset?.group) !== facetProject.value) return false
  if(facetType.value && (it.type || it.objKind) !== facetType.value) return false
  return true
}
const itemActions = (item) => searchItemActions(item)
async function doAction(item, a){
  const copy = async (text, msg) => {
    try { await navigator.clipboard.writeText(text)
      dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))
    } catch { dispatchEvent(new CustomEvent('lmdesk:toast', { detail: text })) }
  }
  if(a.key==='open'){ pick(item); return }
  if(a.key==='copy-name') return copy(item.name, $t('已复制名称'))
  if(a.key==='copy-path') return copy(item.subtitle || item.filePath || '',
    $t('已复制路径'))
  if(a.key==='copy-host') return copy(item.host, $t('已复制地址'))
  if(a.key==='locate' && item.asset){
    recordRecent(item); pendingSelect = { ...item, kind:'asset',
      name:item.asset.name, table:null, db:null }
    cleanupSearch(); open.value=false; return }
  if(a.key==='history' && item.taskId){
    dispatchSceneIntent({ kind:'open-run', mode:'execute',
      source:{ module:'global-search', label:$t('查看历史') },
      target:{ taskId:item.taskId }, payload:{} })
    cleanupSearch(); open.value=false }
}
const matchedAssets = computed(()=> assetItems.value
  .filter(it=>matchSearchQuery(it, parsed.value) && matchFacets(it)))
const matchedTables = computed(()=> tableItems.value
  .filter(it=>matchSearchQuery(it, parsed.value) && matchFacets(it)))
const matchedExtra = computed(()=> extraItems.value
  .filter(it=>matchSearchQuery(it, parsed.value) && matchFacets(it)))
const matchedRecent = computed(()=> recentItems.value
  .filter(it=>matchSearchQuery(it, parsed.value) && matchFacets(it)))
function filterCount(key){
  if(key==='asset') return matchedAssets.value.length
  if(key==='table') return matchedTables.value.length
  if(key==='recent') return matchedRecent.value.length
  if(key==='more') return matchedExtra.value.length
  return matchedAssets.value.length + matchedTables.value.length + matchedRecent.value.length + matchedExtra.value.length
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
  if(kw && (filter.value==='all' || filter.value==='more'))
    groups.push({key:'more', title:$t('容器 / 任务 / 文件'), items:matchedExtra.value})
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
/* 结果变化时保证有一行选中（键盘上下/回车与选中态始终有落点） */
watch(results, list=>{
  if(!list.some(i=>i.id===selectedId.value)) selectedId.value = list[0]?.id ?? null
})
function highlightParts(name){
  const kw = parsed.value.plain.split(' ')[0] || ''
  if(!kw) return [{ text: name, mark: false }]
  const i = name.toLowerCase().indexOf(kw.toLowerCase())
  if(i<0) return [{ text: name, mark: false }]
  return [
    { text: name.slice(0, i), mark: false },
    { text: name.slice(i, i + kw.length), mark: true },
    { text: name.slice(i + kw.length), mark: false },
  ].filter(part => part.text)
}
const metaText = (item) => [item.path, item.time].filter(Boolean).join(' · ')
function clearKeyword(){ keyword.value=''; nextTick(()=>inputEl.value?.focus()) }
function onKey(e){
  if (e.key==='Tab'){
    e.preventDefault()
    const i = filters.findIndex(f=>f.key===filter.value)
    filter.value = filters[(i + (e.shiftKey?-1:1) + filters.length) % filters.length].key
    return
  }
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
// 原位 AI：搜索结果问状态，答案带索引证据、未探测如实标注
function aiStatus(item){
  runAiAction('search.status', { title: $t('现在什么状态'), objectName: item.name || '',
    item, evidence: [{ label: $t('类型'), value: item.type || item.kind || '—' }] })
}
function nextSteps(item){
  if(item.kind==='asset' || item.kind==='database') return []
  return searchNextSteps({ ...item, path:item.filePath || item.path })
}
function goNext(item, a){
  if(a.intent) dispatchSceneIntent(a.intent)
  cleanupSearch(); open.value=false
}
function pick(item){
  const steps = nextSteps(item)
  if(['container','task','file'].includes(item.kind) && steps.length){
    goNext(item, steps[0]); return
  }
  picked.value=item.name; recordRecent(item); pendingSelect=item
  cleanupSearch(); open.value=false
}
function onAfterLeave(){ if(pendingSelect){ emit('select',pendingSelect); pendingSelect=null } else emit('close') }
/* 关闭弹窗统一清理：防抖计时器清掉（关后不再发请求），后端表搜索
   取消，在途的连接/表/容器请求靠序号失效、回包不再写结果。 */
function cleanupSearch(){
  clearTimeout(searchTimer); searchTimer=null
  clearTimeout(tableTimer); tableTimer=null
  loadSeq++; tableSeq++; extraSeq++
  cancelTableSearch()
  searchingTables.value=false
}
function close(){ cleanupSearch(); open.value=false }
onMounted(()=>{ nextTick(()=>inputEl.value?.focus()); loadReal() })
onUnmounted(cleanupSearch)
</script>
<style scoped>
/* 全局搜索弹窗：命令面板式布局——宽弹窗、分类横排不换行（计数徽标）、
   结果行左图标中标题右操作单行对齐；颜色全走主题令牌，深浅色一致 */
.gs-overlay{position:fixed;inset:0;background:rgba(0,0,0,.32);z-index:2000}
html[data-theme="dark"] .gs-overlay{background:rgba(0,0,0,.5)}
.gs-dialog{position:absolute;top:72px;left:0;right:0;margin:0 auto;width:min(680px,94vw);
  background:var(--surface);color:var(--text);border:1px solid var(--border-soft);
  border-radius:12px;box-shadow:var(--shadow);overflow:hidden}
.gs-input-row{display:flex;align-items:center;gap:10px;height:56px;padding:0 16px}
.gs-search-icon{color:var(--muted);flex:none}
.gs-input{flex:1;min-width:0;border:none;outline:none;background:transparent;font-size:16px;color:var(--text)}
.gs-input::placeholder{color:var(--muted)}
.gs-clear-input{display:inline-flex;align-items:center;justify-content:center;width:24px;height:24px;
  border-radius:50%;color:var(--muted);flex:none}
.gs-clear-input:hover{color:var(--text);background:var(--hover)}
.gs-esc{flex:none;font-family:inherit;font-size:11px;line-height:1;color:var(--muted);
  border:1px solid var(--border);border-bottom-width:2px;border-radius:4px;padding:3px 6px;background:var(--surface-2)}
.gs-filters{display:flex;align-items:center;gap:6px;padding:8px 16px;flex-wrap:nowrap;
  overflow-x:auto;scrollbar-width:none;border-top:1px solid var(--border-soft)}
.gs-filters::-webkit-scrollbar{display:none}
.gs-filter{display:inline-flex;align-items:center;gap:6px;flex:none;white-space:nowrap;height:28px;
  padding:0 6px 0 12px;border:1px solid var(--border-soft);background:transparent;border-radius:999px;
  font-size:12px;color:var(--muted);cursor:pointer;transition:background-color .15s var(--ease),color .15s var(--ease),border-color .15s var(--ease)}
.gs-filter:hover{color:var(--text);background:var(--hover)}
.gs-filter.on{background:var(--primary-soft);border-color:transparent;color:var(--primary);font-weight:600}
.gs-count{display:inline-flex;align-items:center;justify-content:center;min-width:20px;height:18px;
  padding:0 5px;border-radius:999px;background:var(--surface-2);color:var(--muted);
  font-size:11px;font-weight:500;font-variant-numeric:tabular-nums}
.gs-filter.on .gs-count{background:var(--primary);color:#fff}
.gs-scopes{display:flex;align-items:center;gap:4px;padding:6px 16px 0;flex-wrap:wrap}
.gs-scope{height:22px;padding:0 8px;border:1px solid var(--border-soft);
  border-radius:999px;background:transparent;font-size:11px;color:var(--muted);
  font-family:ui-monospace,monospace;cursor:pointer}
.gs-scope:hover{color:var(--text);background:var(--hover)}
.gs-scope.on{background:var(--primary-soft);color:var(--primary);border-color:transparent;font-weight:600}
.gs-scope-hint{font-size:11px;color:var(--muted);margin-left:4px}
.gs-facets{display:flex;gap:6px;padding:8px 16px 0;flex-wrap:wrap}
.gs-facet{height:26px;font-size:12px;width:auto;max-width:150px}
.gs-act{padding:0 6px}
.gs-status{padding:6px 16px;font-size:12px;color:var(--muted);border-top:1px solid var(--border-soft)}
.gs-list{max-height:min(52vh,520px);overflow:auto;border-top:1px solid var(--border-soft);padding:6px}
.gs-group{position:sticky;top:-6px;z-index:1;display:flex;align-items:center;justify-content:space-between;
  padding:8px 10px 4px;font-size:11px;color:var(--muted);font-weight:600;letter-spacing:.04em;background:var(--surface)}
.gs-clear{border:none;background:transparent;color:var(--muted);font-size:12px;cursor:pointer;padding:0}
.gs-clear:hover{color:var(--primary)}
.gs-item{display:flex;align-items:center;gap:12px;min-height:56px;padding:8px 10px;border-radius:8px;
  cursor:pointer;transition:background-color .12s var(--ease)}
.gs-item:hover{background:var(--hover)}
.gs-item.sel{background:var(--primary-soft)}
.gs-item-icon{display:inline-flex;align-items:center;justify-content:center;width:38px;height:38px;flex:none;
  border-radius:9px;background:var(--surface-2);border:1px solid var(--border-soft)}
.gs-item.sel .gs-item-icon{background:var(--surface)}
.gs-item-main{flex:1;min-width:0}
.gs-item-name{font-size:14px;font-weight:500;line-height:1.35;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.gs-item-name :deep(mark){background:rgba(217,147,13,.35);color:inherit;border-radius:2px;padding:0 1px}
.gs-item-sub{font-size:12px;line-height:1.35;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.gs-item-right{display:flex;flex-direction:column;align-items:flex-end;justify-content:center;gap:5px;flex:none;max-width:300px}
.gs-meta{max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;
  font-size:11px;color:var(--muted);font-variant-numeric:tabular-nums}
.gs-next{display:flex;gap:6px;flex-wrap:nowrap;justify-content:flex-end}
.gs-next-btn{flex:none;white-space:nowrap;height:26px;padding:0 11px;border:1px solid var(--border);
  background:var(--surface);border-radius:6px;font-size:12px;color:var(--text-2);cursor:pointer;
  transition:color .15s var(--ease),border-color .15s var(--ease),background-color .15s var(--ease)}
.gs-next-btn:hover{color:var(--primary);border-color:var(--primary);background:var(--primary-soft)}
.gs-empty{display:flex;flex-direction:column;align-items:center;gap:10px;padding:36px 16px;
  color:var(--muted);font-size:13px;text-align:center}
.gs-more{padding:10px 16px;color:var(--muted);font-size:12px;text-align:center}
.gs-footer{display:flex;align-items:center;justify-content:space-between;gap:12px;
  padding:8px 16px;border-top:1px solid var(--border-soft);background:var(--surface-2);
  font-size:11px;color:var(--muted)}
.gs-hints{display:inline-flex;align-items:center;gap:5px;flex-wrap:nowrap;white-space:nowrap;overflow:hidden}
.gs-hints kbd{font-family:inherit;font-size:11px;line-height:1;color:var(--muted);
  border:1px solid var(--border);border-bottom-width:2px;border-radius:4px;padding:2px 5px;background:var(--surface)}
.gs-hints kbd:not(:first-child){margin-left:8px}
.gs-total{flex:none;white-space:nowrap;font-variant-numeric:tabular-nums}
@media (max-width:560px){
  .gs-dialog{top:40px}
  .gs-item-right{max-width:170px}
  .gs-meta{display:none}
  .gs-hints{display:none}
  .gs-footer{justify-content:flex-end}
}
</style>
