<template>
  <div class="pr">
    <TopStrip :sample="sample" :entry="entry" />
    <div class="mon-card pr-card">
      <div class="pr-tools">
        <span class="pr-title"><v-icon size="15">mdi-format-list-bulleted-square</v-icon>{{ $t('进程') }}
          <span class="mon-sub">{{ $t('共 {0} 个', [rows.length]) }}</span></span>
        <div class="mon-search"><v-icon size="14">mdi-magnify</v-icon>
          <input ref="searchEl" v-model="keyword" :placeholder="$t('搜索进程名 / PID / 用户…')"><kbd>Ctrl+F</kbd></div>
        <div class="mon-seg">
          <button :class="{on:view==='list'}" @click="view='list'"><v-icon size="13">mdi-format-list-bulleted</v-icon>{{ $t('列表') }}</button>
          <button :class="{on:view==='tree'}" @click="view='tree'"><v-icon size="13">mdi-file-tree</v-icon>{{ $t('进程树') }}</button>
        </div>
        <label class="pr-check" :title="$t('暂停排序时行位置固定，数值继续更新')">
          <input type="checkbox" v-model="freezeOrder">{{ $t('固定排序') }}</label>
        <span style="flex:1"></span>
        <span v-if="checked.size" class="mon-sub">{{ $t('已选 {0} 个', [checked.size]) }}</span>
        <label class="pr-check" :title="$t('强制结束（SIGKILL），默认先温和结束')">
          <input type="checkbox" v-model="forceKill">{{ $t('强制') }}</label>
        <button v-if="source.kind === 'docker'" class="lm-btn"
          :disabled="!selContainer" :title="selContainer ? $t('打开容器详情') : $t('先选中一个容器行')"
          @click="openContainer()">
          <v-icon size="14">mdi-docker</v-icon>{{ $t('打开容器详情') }}</button>
        <button class="lm-btn pr-kill" :disabled="!checked.size || killing" @click="killChecked">
          <v-icon size="14">mdi-close-circle-outline</v-icon>{{ killing ? $t('结束中…') : $t('结束进程') }}</button>
      </div>
      <div v-if="killErr" class="mon-note pr-err"><v-icon size="14">mdi-alert-circle-outline</v-icon><span>{{ killErr }}</span></div>
      <div class="pr-scroll">
        <CanvasGrid :columns="gridCols" :rows="rows" selectable :row-height="32"
          :header-height="52" :sort-key="sortKey" :sort-dir="sortDir"
          :selected-indexes="selectedIndexes" :empty-text="emptyText"
          @sort="onSort" @selection="onSelection" @row-click="onRowClick" @cell-click="onCellClick"
          @row-contextmenu="onRowCtx" @row-dblclick="onRowDbl" />
      </div>
    </div>
  </div>
</template>
<script setup>
// 进程页：顶部五曲线 + 进程表（搜索/排序/列表与树/多选结束/固定排序）。
import { ref, computed, watch, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'
import TopStrip from './TopStrip.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import { fmtBytes, fmtRate, fmtPct, heatCellClass, killProcess } from '../../api/monitor.js'
import { refreshSource } from '../../api/monitor-store.js'
import { takePendingIntent, markIntentConsumed, dispatchSceneIntent } from '../../app-intent.js'
import { monitorContainerIntent } from '../../scene-actions2.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
const keyword = ref(''), view = ref('list'), freezeOrder = ref(false), searchEl = ref(null)
const collapsed = ref(new Set())
const sumDiskRead = computed(() => (props.sample?.processes || []).reduce((a, p) => a + (p.diskReadBps || 0), 0))
const sumDiskWrite = computed(() => (props.sample?.processes || []).reduce((a, p) => a + (p.diskWriteBps || 0), 0))
function onKey(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') { e.preventDefault(); searchEl.value?.focus() }
}
// KeepAlive 保活时隐藏页不抢快捷键：激活才监听，停用/卸载摘掉
onMounted(() => window.addEventListener('keydown', onKey))
onActivated(() => window.addEventListener('keydown', onKey))
onDeactivated(() => window.removeEventListener('keydown', onKey))
onUnmounted(() => window.removeEventListener('keydown', onKey))
const sortKey = ref('cpu'), sortDir = ref(-1)
const checked = ref(new Set()), killing = ref(false), killErr = ref(''), forceKill = ref(false)
const HEAT_BG = ['transparent', '#fdf3e3', '#fbe7c8', '#f7d9a8']
const heatBg = (v) => HEAT_BG[['h0','h1','h2','h3'].indexOf(heatCellClass(v))]
const numCell = (text, pct) => ({ text: pct ? text : '0', align: 'right',
  bg: heatBg(pct), muted: !pct, bold: pct >= 15 })
const gridCols = computed(() => [
  { key: 'name', title: $t('名称'), width: 280, format: (p) => ({
      text: p.name + (p.threads ? ` · ${$t('{0} 线程', [p.threads])}` : ''),
      indent: view.value === 'tree' ? p.depth * 16 : 0,
      icons: [...(view.value === 'tree' && p.hasKids
        ? [{ name: collapsed.value.has(p.pid) ? 'mdi-chevron-right' : 'mdi-chevron-down', size: 13 }]
        : view.value === 'tree' ? [{ name: 'mdi-circle-small', size: 13, color: 'transparent' }] : []),
        { name: 'mdi-application-outline', size: 15 }] }) },
  { key: 'pid', title: 'PID', width: 80, align: 'right', mono: true },
  { key: 'user', title: $t('用户'), width: 110, format: p => p.user || '—' },
  { key: 'cpu', title: 'CPU', sub: fmtPct(props.sample?.cpu.usage), width: 96,
    format: p => numCell(fmtPct(p.cpu, 1), p.cpu) },
  { key: 'memBytes', title: $t('内存'), sub: fmtBytes(props.sample?.mem.used), width: 110,
    format: p => numCell(fmtBytes(p.memBytes), p.memPct) },
  { key: 'memPct', title: $t('内存占比'), sub: fmtPct(props.sample?.mem.usage), width: 96,
    format: p => numCell(fmtPct(p.memPct, 1), p.memPct) },
  { key: 'diskReadBps', title: $t('磁盘读'), sub: fmtRate(sumDiskRead.value), width: 110,
    format: p => ({ text: p.diskReadBps ? fmtRate(p.diskReadBps) : '0', align: 'right', muted: !p.diskReadBps }) },
  { key: 'diskWriteBps', title: $t('磁盘写'), sub: fmtRate(sumDiskWrite.value), width: 110,
    format: p => ({ text: p.diskWriteBps ? fmtRate(p.diskWriteBps) : '0', align: 'right', muted: !p.diskWriteBps }) },
  { key: '_ai', title: '', width: 36, sortable: false, format: () => ({ text: '',
      icons: [{ name: 'mdi-creation-outline', size: 15, hoverOnly: true, color: 'var(--muted)' }] }) },
  { key: 'status', title: $t('状态'), width: 110, sortable: false, format: (p) => ({
      text: $t(statusLabel(p.status)),
      icons: [{ name: 'mdi-circle', size: 8,
        color: statusCls(p.status) === 'ok' ? '#2ea36b'
          : statusCls(p.status) === 'bad' ? '#d9534f' : '#999' }] }) },
])
const emptyText = computed(() => keyword.value
  ? $t('没有匹配「{0}」的进程', [keyword.value]) : $t('暂无进程数据（后端未返回进程列表）'))
const selectedIndexes = computed(() =>
  rows.value.map((p, i) => checked.value.has(p.pid) ? i : -1).filter(i => i >= 0))
function onSort({ key, dir }) { sortKey.value = key; sortDir.value = dir }
function onSelection(indexes) {
  checked.value = new Set([...indexes].map(i => rows.value[i]?.pid).filter(v => v != null))
}
// 原位 AI：进程行诊断只读，结束进程走现有确认
function onCellClick(row, _i, _e, colIndex) {
  if (gridCols.value[colIndex]?.key !== '_ai' || !row) return
  runAiAction('monitor.process', { title: $t('进程诊断'),
    objectName: `${row.name} (${row.pid})`, process: row,
    evidence: [{ label: 'CPU', value: fmtPct(row.cpu, 1) }] })
}
function onRowClick(row) {
  selRow.value = row
  if (view.value !== 'tree' || !row?.hasKids) return
  const next = new Set(collapsed.value)
  if (next.has(row.pid)) next.delete(row.pid)
  else next.add(row.pid)
  collapsed.value = next
}
const filtered = computed(() => {
  const kw = keyword.value.trim().toLowerCase()
  const all = props.sample?.processes || []
  if (!kw) return all
  return all.filter(p => p.name.toLowerCase().includes(kw)
    || String(p.pid).includes(kw) || (p.user || '').toLowerCase().includes(kw)
    || (p.cmd || '').toLowerCase().includes(kw))
})
// 固定排序：冻结 pid 顺序，数值仍随采样更新（Argus 手法）
const frozenOrder = ref([])
watch(freezeOrder, (on) => { frozenOrder.value = on ? rows.value.map(p => p.pid) : [] })
watch(view, (v) => { if (v === 'list') collapsed.value = new Set() })
const rows = computed(() => {
  let list = [...filtered.value]
  if (view.value === 'tree') {
    const byPid = new Map(list.map(p => [p.pid, { ...p, depth: 0, hasKids: false, kids: [] }]))
    const roots = []
    for (const p of byPid.values()) {
      const parent = p.ppid != null && p.ppid !== p.pid ? byPid.get(p.ppid) : null
      if (parent) { parent.hasKids = true; parent.kids.push(p) }
      else roots.push(p)
    }
    const cmp = (a, b) => compare(a, b)
    const out = []
    const walk = (nodes, depth) => {
      for (const p of [...nodes].sort(cmp)) {
        out.push({ ...p, depth, kids: undefined })
        if (p.kids?.length && !collapsed.value.has(p.pid)) walk(p.kids, depth + 1)
      }
    }
    walk(roots, 0)
    return out
  }
  if (freezeOrder.value && frozenOrder.value.length) {
    const idx = new Map(frozenOrder.value.map((pid, i) => [pid, i]))
    list.sort((a, b) => (idx.get(a.pid) ?? 1e9) - (idx.get(b.pid) ?? 1e9))
    return list.map(p => ({ ...p, depth: 0, hasKids: false }))
  }
  list.sort(compare)
  return list.map(p => ({ ...p, depth: 0, hasKids: false }))
})
function compare(a, b) {
  const k = sortKey.value
  const va = a[k], vb = b[k]
  const r = typeof va === 'string' ? String(va).localeCompare(String(vb)) : (va ?? 0) - (vb ?? 0)
  return r * sortDir.value
}
const statusLabel = (s) => ({
  running: '运行中', sleeping: '休眠', idle: '空闲', zombie: '僵尸',
  stopped: '已停止', disk: '磁盘等待', '': '未知',
}[String(s).toLowerCase()] || s)
const statusCls = (s) => String(s).toLowerCase() === 'running' ? 'ok'
  : String(s).toLowerCase() === 'zombie' ? 'bad' : ''
function startSecsOf(pid) {
  const p = (props.sample?.processes || []).find((x) => x.pid === pid)
  return p?.startSecs ?? p?.start_secs ?? null
}
async function killChecked() {
  const pids = [...checked.value]
  const names = (props.sample?.processes || []).filter(p => pids.includes(p.pid))
    .map(p => `${p.name} (${p.pid})`).join('、')
  if (!confirm($t('确定结束以下进程吗？未保存的数据可能丢失。\n{0}', [names]))) return
  killing.value = true; killErr.value = ''
  const failed = []
  for (const pid of pids) {
    try { await killProcess(props.source, pid, { force: forceKill.value, expectedStartSecs: startSecsOf(pid) }) } catch (e) { failed.push(pid + ': ' + (e?.message || e)) }
  }
  killing.value = false
  if (failed.length) killErr.value = $t('部分进程结束失败：{0}', [failed.join('；')])
  checked.value = new Set()
  refreshSource(props.source, { force: true })
}
watch(() => props.source.id, () => { checked.value = new Set(); keyword.value = '' })
// 场景链：告警「看进程」open-monitor 高亮 pid（已挂载事件/pending）
function highlightPid(pid) {
  if (pid == null || pid === '') return
  // Docker 源高亮的是容器名（pid=0），按名称过滤定位
  keyword.value = String(pid)
  if (Number.isFinite(Number(pid))) checked.value = new Set([Number(pid)])
}
// 阶段 2 监控 Docker 源打开容器详情（选中/右键/双击）
const selRow = ref(null)
const selContainer = computed(() => selRow.value?.containerId
  ? selRow.value : null)
function openContainer(row = selContainer.value) {
  if (!row?.containerId) return
  dispatchSceneIntent(monitorContainerIntent({
    asset: props.source.asset, container: { id: row.containerId, name: row.name } }))
}
function onRowCtx(row) { selRow.value = row; if (row?.containerId) openContainer(row) }
function onRowDbl(row) { selRow.value = row; if (row?.containerId) openContainer(row) }
function onIntent(e) {
  const intent = e.detail?.intent
  if (intent?.kind !== 'open-monitor') return
  if (intent.target?.monitorSourceId
      && intent.target.monitorSourceId !== props.source.id) return
  highlightPid(intent.payload?.highlight)
  e.detail.ack?.()
}
onMounted(() => {
  addEventListener('lmdesk:intent', onIntent)
  const pending = takePendingIntent({ kinds: ['open-monitor'] })
  if (pending && markIntentConsumed(pending.id)
      && (!pending.target?.monitorSourceId
        || pending.target.monitorSourceId === props.source.id))
    highlightPid(pending.payload?.highlight)
})
onUnmounted(() => removeEventListener('lmdesk:intent', onIntent))
</script>
<style scoped>
.pr{display:flex;flex-direction:column;gap:10px}
.pr-card{padding:0;overflow:hidden}
.pr-tools{display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding:9px 12px;
  border-bottom:1px solid var(--border-soft)}
.pr-title{display:flex;align-items:center;gap:6px;font-weight:650;font-size:12.5px}
.pr-check{display:inline-flex;align-items:center;gap:4px;font-size:12px;color:var(--muted);cursor:pointer}
.pr-err{margin:9px 12px 0}
.pr-scroll{height:calc(100vh - 430px);min-height:220px}
.pr-cb{width:32px;text-align:center}
.pr-name{max-width:340px;overflow:hidden;text-overflow:ellipsis}
.pr-name-t{font-weight:550}
.pr-tree-ic{color:var(--muted);vertical-align:-2px}
tr.sel{background:var(--primary-soft)}
.pr-kill{background:var(--surface-2);color:var(--danger);border:1px solid var(--border-soft)}
.pr-kill:disabled{color:var(--muted)}
.pr-sum th{height:24px;font-size:11px;color:var(--text-2);font-weight:650;background:var(--surface)}
.pr-ic{display:inline-flex;align-items:center;justify-content:center;width:18px;height:18px;
  border-radius:4px;background:var(--surface-2);border:1px solid var(--border-soft);
  font-size:10px;font-weight:650;color:var(--muted);margin-right:6px;vertical-align:-4px}
</style>
