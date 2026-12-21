<template>
  <LmDialog v-model="open" :title="$t('连接回收站')" :width="560" :preview="preview" @close="emit('close')">
    <div class="head-row">
      <span class="muted">{{ $t('删除的连接先进入回收站，恢复后回到连接列表；彻底删除不可恢复。') }}</span>
      <span v-if="!realEnv" class="lm-tag">{{ $t('浏览器模拟数据') }}</span>
    </div>
    <div v-if="err" class="msg err"><v-icon size="16">mdi-alert-circle-outline</v-icon>{{ err }}
      <button class="lm-btn" @click="load">{{ $t('重试') }}</button></div>
    <div v-if="msg" class="msg ok"><v-icon size="16">mdi-check-circle</v-icon>{{ msg }}</div>
    <div v-if="loading" class="empty"><v-icon size="18" class="spin">mdi-loading</v-icon>{{ $t('正在加载回收站…') }}</div>
    <div v-else-if="!items.length" class="empty">
      <v-icon size="30">mdi-delete-outline</v-icon>
      <div>{{ $t('回收站是空的') }}</div>
    </div>
    <div v-else class="list">
      <div class="row head"><span class="c-name">{{ $t('名称') }}</span><span class="c-kind">{{ $t('类型') }}</span>
        <span class="c-host">{{ $t('主机') }}</span><span class="c-time">{{ $t('删除时间') }}</span><span class="c-act"></span></div>
      <div v-for="a in items" :key="a.id" class="row">
        <span class="c-name" :title="a.name">{{ a.name }}</span>
        <span class="c-kind">{{ kindLabel[a.kind] || a.kind || '—' }}</span>
        <span class="c-host mono" :title="hostText(a)">{{ hostText(a) }}</span>
        <span class="c-time">{{ fmtTime(a.deleted_at) }}</span>
        <span class="c-act">
          <template v-if="confirmPurgeId===a.id">
            <button class="lm-btn danger" :disabled="busyId===a.id" @click="purge(a)">{{ $t('确认彻底删除') }}</button>
            <button class="lm-btn" :disabled="busyId===a.id" @click="confirmPurgeId=null">{{ $t('取消') }}</button>
          </template>
          <template v-else>
            <button class="lm-btn" :disabled="!!busyId" @click="restore(a)">
              <v-icon size="14">mdi-restore</v-icon>{{ $t('恢复') }}</button>
            <button class="lm-btn" :disabled="!!busyId" @click="confirmPurgeId=a.id">
              <v-icon size="14">mdi-delete-forever-outline</v-icon>{{ $t('彻底删除') }}</button>
          </template>
        </span>
      </div>
    </div>
    <div v-if="confirmEmpty" class="msg err">
      <v-icon size="16">mdi-alert-circle-outline</v-icon> {{ $t('确定清空回收站吗？其中 {0} 个连接将被彻底删除，不可恢复。', [items.length]) }} </div>
    <template #footer>
      <template v-if="confirmEmpty">
        <button class="lm-btn" :disabled="emptying" @click="confirmEmpty=false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" :disabled="emptying" @click="emptyTrash">
          <v-icon size="15" :class="{spin:emptying}">{{ emptying?'mdi-loading':'mdi-delete-forever' }}</v-icon>{{ $t('确认清空') }}</button>
      </template>
      <template v-else>
        <button class="lm-btn danger footer-left" :disabled="!items.length||!!busyId" @click="confirmEmpty=true">
          <v-icon size="15">mdi-delete-sweep-outline</v-icon>{{ $t('清空回收站') }}</button>
        <button class="lm-btn" @click="close">{{ $t('关闭') }}</button>
      </template>
    </template>
  </LmDialog>
</template>
<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, onMounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { inTauriEnv, assetTrashList, assetRestore, assetPurge, assetEmptyTrash } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:Object, preview:Boolean })
const emit = defineEmits(['close','changed'])
const realEnv = inTauriEnv()
const open = ref(true)
const items = ref([]); const loading = ref(false)
const err = ref(''); const msg = ref('')
const busyId = ref(null); const confirmPurgeId = ref(null)
const confirmEmpty = ref(false); const emptying = ref(false)
const kindLabel = {mysql:'MySQL',postgres:'PostgreSQL',sqlite:'SQLite',redis:'Redis',duckdb:'DuckDB',sql_server:'SQLServer',mongo:'MongoDB',ssh:'SSH',docker:'Docker',ftp:'SFTP',telnet:'Telnet',serial:$t('串口'),clickhouse:'ClickHouse',elasticsearch:'Elasticsearch',cassandra:'Cassandra',doris:'Doris',starrocks:'StarRocks',tdengine:'TDengine'}
function hostText(a){ return a.host ? (a.port ? `${a.host}:${a.port}` : a.host) : '—' }
function fmtTime(sec){
  if(!sec) return '—'
  const ms = sec > 1e11 ? sec : sec * 1000 // 后端 deleted_at 为 Unix 秒
  return new Date(ms).toLocaleString('zh-CN',{hour12:false})
}
function mockItems(){
  const now = Math.floor(Date.now()/1000)
  return [
    {id:'mock-trash-1',name:$t('旧生产库（模拟）'),kind:'mysql',host:'127.0.0.1',port:3306,deleted_at:now-3600},
    {id:'mock-trash-2',name:$t('测试 Redis（模拟）'),kind:'redis',host:'127.0.0.1',port:6379,deleted_at:now-86400},
    {id:'mock-trash-3',name:$t('已下线服务器（模拟）'),kind:'ssh',host:'192.168.1.10',port:22,deleted_at:now-86400*3},
  ]
}
async function load(){
  err.value=''
  if(!realEnv){ items.value = mockItems(); return }
  loading.value = true
  try{
    const list = await assetTrashList()
    items.value = Array.isArray(list) ? list : []
  }catch(e){ err.value = $t('加载回收站失败：')+friendlyError(e) }
  finally{ loading.value = false }
}
onMounted(load)
function close(){ open.value=false } // 退场后 LmDialog @close 转发
async function afterChange(text){
  msg.value = text; err.value=''; confirmPurgeId.value=null
  emit('changed')
  await load()
}
async function restore(a){
  if(!realEnv){
    items.value = items.value.filter(x=>x.id!==a.id)
    msg.value = $t('已恢复「{0}」（浏览器模拟，未写入连接库）', [a.name]); emit('changed'); return
  }
  busyId.value = a.id
  try{ await assetRestore(a.id); await afterChange($t('已恢复「{0}」到连接列表', [a.name])) }
  catch(e){ err.value = $t('恢复失败：')+friendlyError(e) }
  finally{ busyId.value = null }
}
async function purge(a){
  if(!realEnv){
    items.value = items.value.filter(x=>x.id!==a.id); confirmPurgeId.value=null
    msg.value = $t('已彻底删除「{0}」（浏览器模拟，未写入连接库）', [a.name]); emit('changed'); return
  }
  busyId.value = a.id
  try{ await assetPurge(a.id, a); await afterChange($t('已彻底删除「{0}」', [a.name])) }
  catch(e){ err.value = $t('彻底删除失败：')+friendlyError(e) }
  finally{ busyId.value = null }
}
async function emptyTrash(){
  if(!realEnv){
    const n = items.value.length
    items.value = []; confirmEmpty.value=false
    msg.value = $t('已清空回收站，共 {0} 个连接（浏览器模拟，未写入连接库）', [n]); emit('changed'); return
  }
  emptying.value = true
  try{
    const n = await assetEmptyTrash(items.value.length)
    confirmEmpty.value = false
    await afterChange($t('已清空回收站，共彻底删除 {0} 个连接', [n ?? 0]))
  }catch(e){ err.value = $t('清空回收站失败：')+friendlyError(e) }
  finally{ emptying.value = false }
}
</script>
<style scoped>
.head-row{display:flex;align-items:center;gap:8px;margin-bottom:12px;font-size:12.5px}
.head-row .lm-tag{margin-left:auto;flex:none}
.list{border:1px solid var(--border-soft);border-radius:8px;overflow:hidden}
.row{display:flex;align-items:center;gap:10px;padding:8px 12px;font-size:12.5px;border-bottom:1px solid var(--border-soft)}
.row:last-child{border-bottom:none}
.row.head{background:var(--surface-2);color:var(--muted);font-weight:550;padding:6px 12px}
.c-name{flex:1.4;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:550}
.row.head .c-name{font-weight:550}
.c-kind{flex:.8;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--muted)}
.c-host{flex:1.2;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--muted)}
.c-time{flex:1.2;white-space:nowrap;color:var(--muted)}
.c-act{flex:none;display:flex;gap:6px;justify-content:flex-end;min-width:150px}
.empty{display:flex;flex-direction:column;align-items:center;gap:8px;padding:36px 0;color:var(--muted);font-size:13px}
.msg{display:flex;align-items:center;gap:7px;border-radius:6px;padding:8px 10px;font-size:12.5px;margin-bottom:12px}
.msg.ok{color:var(--success);background:rgba(46,158,91,.1)}
.msg.err{color:var(--danger);background:rgba(214,69,69,.09)}
.msg .lm-btn{margin-left:auto}
.footer-left{margin-right:auto}
.lm-btn:disabled{opacity:.45;cursor:not-allowed}
.spin{animation:sp 1s linear infinite}@keyframes sp{to{transform:rotate(360deg)}}
</style>
