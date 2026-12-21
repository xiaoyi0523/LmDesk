<template>
  <Teleport to="body">
    <Transition name="lm-pop" @after-leave="onAfterLeave"><div v-if="open" class="gs-overlay" @mousedown.self="close">
      <div class="gs-dialog">
        <div class="gs-input-row">
          <input ref="inputEl" v-model="keyword" class="gs-input" @keydown="onKey">
          <v-icon size="14" color="var(--muted)">mdi-menu-down</v-icon>
        </div>
        <div v-if="keyword.trim() && searchStatus" class="gs-status">{{ searchStatus }}</div>
        <div v-if="keyword.trim()" class="gs-list">
          <div v-for="item in results" :key="item.id" class="gs-item" :class="{sel:selectedId===item.id}"
               @mouseenter="selectedId=item.id" @click="pick(item)">
            <v-icon size="24" :color="typeColor[item.type]||'#888'">{{ typeIcon[item.type]||item.icon||'mdi-database' }}</v-icon>
            <div class="gs-item-main">
              <div class="gs-item-name" v-html="highlight(item.name)"></div>
              <div class="gs-item-sub mono">{{ item.host||item.subtitle }}</div>
            </div>
            <div class="right-area">
              <span class="datetime">{{ item.time }}</span>
              <span class="asset-path">{{ item.path }}</span>
            </div>
          </div>
          <div v-if="!results.length && !searchingTables" class="gs-empty">{{ $t('没有找到「{0}」相关的连接或表', [keyword]) }}</div>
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
const filters = [{key:'all',label:$t('全部')},{key:'asset',label:$t('连接')},{key:'table',label:$t('表')},{key:'recent',label:$t('最近使用')}]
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
const objKindLabel = {database:$t('数据库'),table:$t('表'),view:$t('视图'),collection:$t('集合'),index:$t('索引')}
const objKindIcon = {database:'mdi-database',table:'mdi-table',view:'mdi-eye-outline',collection:'mdi-folder-outline',index:'mdi-format-list-bulleted'}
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
    tableSearchNote.value = [
      res?.truncated ? $t('结果过多已截断，请输入更精确的关键词') : '',
      errCount ? $t('{0} 个连接搜索失败（不可达或超时）', [errCount]) : '',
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
const recentItems = computed(()=>{
  if(realItems.value)
    return [...realItems.value].sort((x,y)=>y._ts-x._ts).slice(0,4)
      .map((a,i)=>({...a,id:'r'+i+'-'+a.id,kind:'recent'}))
  if(inTauriEnv()) return []
  return mockAssetItems.slice(0,4).map((a,i)=>({...a,id:'r'+i,kind:'recent',time:[$t('今天 12:40'),$t('今天 11:15'),$t('昨天 23:02'),$t('昨天 20:47')][i]}))
})
const all = computed(()=> [...recentItems.value, ...assetItems.value, ...tableItems.value])
let searchTimer=null
watch(keyword,kw=>{
  if(!inTauriEnv() || !realItems.value) return
  clearTimeout(searchTimer)
  searchTimer=setTimeout(()=>loadReal(kw.trim()||null),250)
  clearTimeout(tableTimer)
  const q = kw.trim()
  if(!q){ tableSeq++; realTableItems.value=[]; searchingTables.value=false; tableSearchNote.value=''; return }
  tableTimer=setTimeout(()=>loadTables(q),300)
})

const results = computed(()=>{
  const kw = keyword.value.trim().toLowerCase()
  if(!kw) return []
  return all.value.filter(it=> it.kind!=='recent' &&
    (it.name.toLowerCase().includes(kw) || it.subtitle.toLowerCase().includes(kw) || it.path.toLowerCase().includes(kw))
  ).slice(0,50)
})
const grouped = computed(()=>{
  const titles = {recent:$t('最近使用'),asset:$t('连接'),table:$t('数据表')}
  return ['recent','asset','table']
    .map(k=>({title:titles[k], items:results.value.filter(r=>r.kind===k)}))
    .filter(g=>g.items.length)
})
const selectedId = ref(null)
function highlight(name){
  const kw = keyword.value.trim()
  const esc = name.replace(/</g,'&lt;')
  if(!kw) return esc
  const i = esc.toLowerCase().indexOf(kw.toLowerCase())
  if(i<0) return esc
  return esc.slice(0,i)+'<mark>'+esc.slice(i,i+kw.length)+'</mark>'+esc.slice(i+kw.length)
}
function onKey(e){
  const list = results.value
  const idx = list.findIndex(i=>i.id===selectedId.value)
  if (e.key==='ArrowDown'){ e.preventDefault(); selectedId.value = list[Math.min(idx+1,list.length-1)]?.id }
  else if (e.key==='ArrowUp'){ e.preventDefault(); selectedId.value = list[Math.max(idx-1,0)]?.id }
  else if (e.key==='Enter'){ const it = list[idx]||list[0]; if(it) pick(it) }
  else if (e.key==='Escape') close()
}
let pendingSelect=null
function pick(item){ picked.value=item.name; pendingSelect=item; open.value=false }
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
