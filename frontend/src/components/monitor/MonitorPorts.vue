<template>
  <div class="po">
    <div class="po-stats">
      <div v-for="c in statCards" :key="c.label" class="po-stat mon-card">
        <span class="po-stat-h"><span class="mon-mkdot" :style="{background:c.color}"></span>{{ $t(c.label || '') }}</span>
        <b>{{ c.value }}</b>
      </div>
    </div>
    <div class="mon-card po-card">
      <div class="po-tools">
        <div class="mon-search"><v-icon size="14">mdi-magnify</v-icon>
          <input ref="searchEl" v-model="keyword" :placeholder="$t('按端口 / 进程 / 地址搜索…')"><kbd>Ctrl+F</kbd></div>
        <div class="mon-seg">
          <button v-for="f in filters" :key="f.key" :class="{on:filter===f.key}" @click="filter=f.key">
            {{ $t(f.label || '') }}<span class="po-cnt">{{ f.count }}</span></button>
        </div>
        <span style="flex:1"></span>
        <span class="mon-sub">{{ $t('显示 {0} / {1} 条', [rows.length, all.length]) }}</span>
      </div>
      <div class="po-scroll">
        <CanvasGrid :columns="gridCols" :rows="rows" :row-height="38" stripe-mode="none" :header-height="34"
          :sort-key="sortKey" :sort-dir="sortDir" :empty-text="emptyText"
          @sort="onSort" @cell-click="onCellClick" />
      </div>
      <div v-if="err" class="mon-note po-err"><v-icon size="14">mdi-alert-circle-outline</v-icon><span>{{ err }}</span></div>
    </div>
  </div>
</template>
<script setup>
// 连接与端口页：监听/已建立/UDP 筛选、按端口查进程、结束占用进程。
import { ref, computed, watch, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'
import { killProcess, metricColor } from '../../api/monitor.js'
import CanvasGrid from '../shared/CanvasGrid.vue'
import { refreshSource } from '../../api/monitor-store.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
const keyword = ref(''), searchEl = ref(null), filter = ref('all'), sortKey = ref('localPort'), sortDir = ref(1), err = ref('')
const all = computed(() => props.sample?.ports || [])
const filters = computed(() => [
  { key: 'all', label: $t('全部'), count: all.value.length },
  { key: 'listen', label: $t('监听'), count: all.value.filter(p => p.state === 'LISTEN').length },
  { key: 'established', label: $t('已建立'), count: all.value.filter(p => p.state === 'ESTABLISHED').length },
  { key: 'udp', label: 'UDP', count: all.value.filter(p => p.proto === 'udp').length },
])
const statCards = computed(() => [
  { color: metricColor('net'), label: $t('全部连接'), value: all.value.length },
  { color: metricColor('cpu'), label: $t('监听端口'), value: all.value.filter(p => p.state === 'LISTEN').length },
  { color: metricColor('mem'), label: $t('已建立'), value: all.value.filter(p => p.state === 'ESTABLISHED').length },
  { color: metricColor('disk'), label: $t('等待关闭'), value: all.value.filter(p => p.state === 'TIME_WAIT').length },
  { color: metricColor('gpu'), label: $t('占用进程'),
    value: new Set(all.value.map(p => p.pid).filter(Boolean)).size },
])
const isV6 = (p) => p.v6 || String(p.localAddr || '').includes(':') || String(p.remoteAddr || '').includes(':')
const gridCols = computed(() => [
  { key: 'process', title: $t('进程'), width: 180, format: p => p.process || '—' },
  { key: 'pid', title: 'PID', width: 80, align: 'right', mono: true,
    format: p => p.pid ?? '—' },
  { key: 'proto', title: $t('协议'), width: 90,
    format: p => p.proto.toUpperCase() + (isV6(p) ? ' v6' : '') },
  { key: 'localAddr', title: $t('本地地址'), width: 170, mono: true,
    format: p => p.localAddr || '*' },
  { key: 'localPort', title: $t('本地端口'), width: 96, align: 'right', mono: true, bold: true,
    format: p => p.localPort ?? '—' },
  { key: 'remoteAddr', title: $t('远程地址'), width: 170, mono: true,
    format: p => p.remoteAddr || '—' },
  { key: 'remotePort', title: $t('远程端口'), width: 96, align: 'right', mono: true, bold: true,
    format: p => p.remotePort ?? '—' },
  { key: 'state', title: $t('状态'), width: 130, sortable: false, format: (p) => ({
      text: $t(stateLabel(p.state)),
      icons: [{ name: 'mdi-circle', size: 8,
        color: stateCls(p.state) === 'ok' ? '#2ea36b'
          : stateCls(p.state) === 'warn' ? '#d98a1f' : '#999' }] }) },
  { key: '_ai', title: '', width: 36, sortable: false, format: () => ({ text: '',
      icons: [{ name: 'mdi-creation-outline', size: 15, hoverOnly: true, color: 'var(--muted)' }] }) },
  { key: '_act', title: '', width: 44, sortable: false, format: (p) => p.pid
      ? { text: '', icons: [{ name: 'mdi-close-circle-outline', size: 16, hoverOnly: true, color: '#d9534f' }] }
      : '' },
])
const emptyText = computed(() => all.value.length
  ? $t('没有匹配当前筛选的连接') : $t('暂无连接数据（后端未返回端口列表，或当前源不支持）'))
function onSort({ key, dir }) { sortKey.value = key; sortDir.value = dir }
function onCellClick(row, _i, _e, colIndex) {
  const key = gridCols.value[colIndex]?.key
  if (key === '_act' && row.pid) killHolder(row)
  else if (key === '_ai' && row) runAiAction('monitor.port',
    { title: $t('端口诊断'), objectName: `${row.localAddr || '*'}:${row.localPort}`,
      port: row, evidence: [{ label: $t('状态'), value: $t(stateLabel(row.state)) }] })
}
const rows = computed(() => {
  const kw = keyword.value.trim().toLowerCase()
  let list = all.value.filter(p => {
    if (filter.value === 'listen' && p.state !== 'LISTEN') return false
    if (filter.value === 'established' && p.state !== 'ESTABLISHED') return false
    if (filter.value === 'udp' && p.proto !== 'udp') return false
    if (!kw) return true
    return String(p.localPort).includes(kw) || p.process.toLowerCase().includes(kw)
      || p.localAddr.includes(kw) || p.remoteAddr.includes(kw) || String(p.pid).includes(kw)
  })
  const k = sortKey.value
  return [...list].sort((a, b) => {
    const va = a[k], vb = b[k]
    const r = typeof va === 'string' || typeof vb === 'string'
      ? String(va ?? '').localeCompare(String(vb ?? '')) : (va ?? 0) - (vb ?? 0)
    return r * sortDir.value
  })
})
const stateLabel = (st) => ({
  LISTEN: '监听', ESTABLISHED: '已建立', TIME_WAIT: '等待关闭',
  CLOSE_WAIT: '等待关闭', SYN_SENT: '连接中', SYN_RECV: '连接中',
  FIN_WAIT1: '等待关闭', FIN_WAIT2: '等待关闭', LAST_ACK: '等待关闭',
  CLOSING: '等待关闭', CLOSED: '已关闭', '': '未知',
}[String(st || '').toUpperCase()] || st || '未知')
const stateCls = (s) => s === 'LISTEN' ? 'ok' : s === 'ESTABLISHED' ? '' : s === 'TIME_WAIT' ? 'warn' : ''
async function killHolder(p) {
  if (!confirm($t('确定结束占用端口 {0} 的进程 {1}（PID {2}）吗？', [p.localPort, p.process || '—', p.pid]))) return
  err.value = ''
  try {
    await killProcess(props.source, p.pid)
    refreshSource(props.source, { force: true })
  } catch (e) { err.value = $t('结束进程失败：{0}', [String(e?.message || e)]) }
}
watch(() => props.source.id, () => { keyword.value = ''; filter.value = 'all' })
function onKey(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') { e.preventDefault(); searchEl.value?.focus() }
}
// KeepAlive 保活时隐藏页不抢快捷键：激活才监听，停用/卸载摘掉
onMounted(() => window.addEventListener('keydown', onKey))
onActivated(() => window.addEventListener('keydown', onKey))
onDeactivated(() => window.removeEventListener('keydown', onKey))
onUnmounted(() => window.removeEventListener('keydown', onKey))
</script>
<style scoped>
.po{display:flex;flex-direction:column;gap:14px}
.po-stats{display:grid;grid-template-columns:repeat(5,1fr);gap:14px}
@media (max-width:900px){.po-stats{grid-template-columns:repeat(3,1fr)}}
.po-stat{display:flex;flex-direction:column;gap:4px;padding:14px 16px}
.po-stat-h{display:inline-flex;align-items:center;gap:6px;font-size:12px;color:var(--muted);font-weight:600}
.po-stat b{font-size:28px;font-weight:300;line-height:1.15;font-variant-numeric:tabular-nums}
.po-v6{margin-left:4px;font-size:10px;padding:0 4px;border-radius:3px;
  background:var(--surface-2);border:1px solid var(--border-soft);color:var(--muted)}
.po-scroll tbody tr .po-act .lm-btn{opacity:0;transition:opacity .15s}
.po-scroll tbody tr:hover .po-act .lm-btn{opacity:1}
.po-card{padding:0;overflow:hidden;border-radius:12px}
.po-tools{display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding:12px 16px;border-bottom:1px solid var(--border-soft)}
.po-title{display:flex;align-items:center;gap:6px;font-weight:650;font-size:12.5px}
.po-cnt{opacity:.65;font-size:10.5px;margin-left:2px}
.po-scroll{height:calc(100vh - 380px);min-height:240px}
.po-proc{max-width:200px;overflow:hidden;text-overflow:ellipsis;font-weight:550}
.po-act{width:40px;text-align:right}
.po-act .lm-btn{height:24px;min-width:0;padding:0 5px;color:var(--muted)}
.po-act .lm-btn:hover{color:var(--danger)}
.po-err{margin:9px 12px}
</style>
