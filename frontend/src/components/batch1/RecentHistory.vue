<template>
  <Teleport to="body">
    <Transition name="lm-pop" @after-leave="onAfterLeave"><div v-if="open" class="rh-overlay" @mousedown.self="close">
      <div class="rh-dialog">
        <div class="rh-input-row">
          <v-icon size="20" color="var(--muted)">mdi-history</v-icon>
          <input ref="inputEl" v-model="keyword" class="rh-input" :placeholder="$t('最近历史标签…')" @keydown="onKey">
          <span class="rh-keys"><kbd class="key">⌘</kbd><kbd class="key">E</kbd></span>
        </div>
        <div class="rh-list">
          <template v-for="group in grouped" :key="group.title">
            <div class="rh-group-title">{{ $t(group.title || '') }}</div>
            <div v-for="item in group.items" :key="item.id" class="rh-item" :class="{sel:selectedId===item.id}"
                 @mouseenter="selectedId=item.id" @click="pick(item)">
              <v-icon size="25" :color="typeColor[item.asset.type]||'#888'">{{ typeIcon[item.asset.type]||'mdi-database' }}</v-icon>
              <div class="rh-item-main">
                <div class="rh-item-name">{{ item.asset.name }}</div>
                <div class="muted rh-item-sub">{{ item.asset.type }} · {{ item.asset.host }}{{ item.asset.port?':'+item.asset.port:'' }}</div>
              </div>
              <div class="right-area">
                <span class="datetime">{{ item.time }}</span>
                <button class="rh-del" :title="$t('从历史中移除')" @click.stop="remove(item)"><v-icon size="14">mdi-close</v-icon></button>
              </div>
            </div>
          </template>
          <div v-if="!filtered.length" class="rh-empty">
            <v-icon size="34" color="var(--muted)">mdi-history</v-icon>
            <div>{{ keyword?$t('没有匹配的历史标签'):$t('暂无最近历史') }}</div>
          </div>
        </div>
        <div class="rh-foot">
          <span><kbd class="key">↑</kbd><kbd class="key">↓</kbd> {{ $t('选择') }}</span>
          <span><kbd class="key">Enter</kbd> {{ $t('打开') }}</span>
          <span><kbd class="key">Esc</kbd> {{ $t('关闭') }}</span>
          <span class="spacer"></span>
          <button class="lm-btn ghost" @click="clearAll">{{ $t('清空历史') }}</button>
          <span v-if="picked" class="picked">{{ $t('已打开：{0}', [picked]) }}</span>
        </div>
      </div>
    </div></Transition>
  </Teleport>
</template>
<script setup>
import { ref, computed, onMounted, nextTick } from 'vue'
import { assetGroups, typeIcon, typeColor } from '../../mock/data.js'
import { inTauriEnv, recentList, recentRemove, recentClear } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const emit = defineEmits(['close','select'])
const open = ref(props.preview)
const keyword = ref('')
const inputEl = ref(null)
const picked = ref('')
const flat = assetGroups.flatMap(g=>g.assets)
const seed = [
  [0,$t('今天'),'12:40'],[3,$t('今天'),'11:15'],[2,$t('今天'),'10:02'],[4,$t('昨天'),'23:02'],
  [5,$t('昨天'),'20:47'],[1,$t('昨天'),'18:30'],[7,$t('更早'),'12-18 22:14'],[10,$t('更早'),'12-17 21:40'],
]
const items = ref(inTauriEnv() ? [] : seed.map(([i,day,time],n)=>({ id:n, asset:flat[i], day, time })))
const kindType = {mysql:'MySQL',postgres:'PostgreSQL',sqlite:'SQLite',redis:'Redis',duckdb:'DuckDB',sql_server:'SQLServer',mongo:'MongoDB',ssh:'SSH',docker:'Docker',ftp:'SFTP',telnet:'Telnet',serial:$t('串口'),clickhouse:'ClickHouse',elasticsearch:'Elasticsearch',cassandra:'Cassandra',doris:'Doris',starrocks:'StarRocks',tdengine:'TDengine'}
function dayTime(ms){
  const d = new Date(ms); const now = new Date()
  const sameDay = (a,b)=>a.getFullYear()===b.getFullYear()&&a.getMonth()===b.getMonth()&&a.getDate()===b.getDate()
  const yesterday = new Date(now); yesterday.setDate(now.getDate()-1)
  const hh = String(d.getHours()).padStart(2,'0'), mm = String(d.getMinutes()).padStart(2,'0')
  if(sameDay(d,now)) return {day:$t('今天'), time:hh+':'+mm}
  if(sameDay(d,yesterday)) return {day:$t('昨天'), time:hh+':'+mm}
  return {day:$t('更早'), time:String(d.getMonth()+1).padStart(2,'0')+'-'+String(d.getDate()).padStart(2,'0')+' '+hh+':'+mm}
}
async function loadReal(){
  try{
    const rows = await recentList(50)
    if(!Array.isArray(rows)) return
    items.value = rows.map(r=>{
      const a = r.asset || {}
      const {day,time} = dayTime(r.opened_at)
      return { id:a.id, day, time, openCount:r.open_count,
        asset:{ id:a.id, name:a.name, type:kindType[a.kind]||a.kind, host:a.host||'', port:a.port||0 } }
    })
    selectedId.value = items.value[0]?.id
  }catch{ items.value = [] }
}
const filtered = computed(()=> items.value.filter(it=>
  !keyword.value || it.asset.name.includes(keyword.value) || it.asset.host.includes(keyword.value)))
const grouped = computed(()=> [$t('今天'),$t('昨天'),$t('更早')]
  .map(d=>({title:d, items:filtered.value.filter(i=>i.day===d)}))
  .filter(g=>g.items.length))
const selectedId = ref(0)
function onKey(e){
  const list = filtered.value
  const idx = list.findIndex(i=>i.id===selectedId.value)
  if (e.key==='ArrowDown'){ e.preventDefault(); selectedId.value = list[Math.min(idx+1,list.length-1)]?.id }
  else if (e.key==='ArrowUp'){ e.preventDefault(); selectedId.value = list[Math.max(idx-1,0)]?.id }
  else if (e.key==='Enter'){ const it=list[idx]||list[0]; if(it) pick(it) }
  else if (e.key==='Escape') close()
}
let pendingSelect=null
function pick(item){ picked.value=item.asset.name; pendingSelect=item.asset; open.value=false }
function onAfterLeave(){ if(pendingSelect){ emit('select',pendingSelect); pendingSelect=null } else emit('close') }
function remove(item){
  items.value = items.value.filter(i=>i!==item)
  if(inTauriEnv()) recentRemove(item.id).catch(()=>{})
}
function clearAll(){
  items.value = []
  if(inTauriEnv()) recentClear().catch(()=>{})
}
function close(){ open.value=false }
onMounted(()=>{ nextTick(()=>inputEl.value?.focus()); if(inTauriEnv()) loadReal() })
</script>
<style scoped>
.rh-overlay{position:fixed;inset:0;background:rgba(0,0,0,.32);z-index:2000}
html[data-theme="dark"] .rh-overlay{background:rgba(0,0,0,.18)}
.rh-dialog{position:absolute;top:60px;left:0;right:0;margin:0 auto;width:min(560px,94vw);
  background:var(--surface);color:var(--text);border-radius:12px;box-shadow:var(--shadow);overflow:hidden}
.rh-input-row{display:flex;align-items:center;gap:10px;padding:14px 16px;border-bottom:1px solid var(--border-soft)}
.rh-input{flex:1;border:none;outline:none;background:transparent;font-size:16px;color:var(--text)}
.rh-keys{display:flex;gap:4px}
.rh-list{max-height:54vh;overflow:auto;padding:4px 8px 10px}
.rh-group-title{font-size:11.5px;color:var(--muted);padding:10px 10px 4px}
.rh-item{display:flex;align-items:center;gap:12px;margin-left:2px;padding:6px 10px;border-bottom:1px solid var(--border-soft);border-radius:6px;cursor:pointer}
.rh-item:last-child{border-bottom:none}
.rh-item.sel{background:var(--primary-soft)}
.rh-item-main{flex:1;min-width:0}
.rh-item-name{font-size:13.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.rh-item-sub{font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.right-area{display:flex;flex-direction:column;align-items:flex-end;height:34px;flex:none}
.datetime{font-size:12px;color:var(--muted)}
.rh-del{padding:2px;border-radius:4px;color:var(--muted);opacity:0}
.rh-item:hover .rh-del{opacity:1}
.rh-del:hover{background:var(--hover);color:var(--danger)}
.rh-empty{display:flex;flex-direction:column;align-items:center;gap:8px;padding:38px 0;color:var(--muted)}
.rh-foot{display:flex;align-items:center;gap:16px;padding:8px 16px;border-top:1px solid var(--border-soft);font-size:12px;color:var(--muted)}
.rh-foot .key{margin-right:3px}
.spacer{flex:1}
.picked{color:var(--success)}
</style>
