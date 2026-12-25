<template>
  <div class="hi">
    <div class="mon-card">
      <div class="hi-tools">
        <div class="mon-seg">
          <button v-for="r in ranges" :key="r.hours" :class="{on:hours===r.hours}"
                  @click="hours=r.hours">{{ $t(r.label || '') }}</button>
        </div>
        <div class="hi-metrics">
          <button v-for="m in metricDefs" :key="m.key" class="hi-tag" :class="{off:!shown[m.key]}"
                  @click="shown[m.key]=!shown[m.key]">
            <i :style="{background:m.color}"></i>{{ $t(m.label || '') }} <b>{{ m.current }}</b></button>
        </div>
        <span style="flex:1"></span>
        <button v-if="viewRange" class="lm-btn ghost" @click="aiRange">
          <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('时间段诊断') }}</button>
        <button class="lm-icon-btn" :class="{on:showRetention}" :title="$t('历史保留天数（0=永久保留）')"
                @click="showRetention=!showRetention"><v-icon size="16">mdi-cog-outline</v-icon></button>
        <span v-if="loading" class="mon-sub">{{ $t('加载历史…') }}</span>
        <span v-else-if="note" class="mon-chip warn">{{ note }}</span>
      </div>
      <MetricChart :series="pctSeries" :height="220" :max="100" :labels="viewLabels" axis
                   :format="v=>fmtPct(v)" @pick="pick" />
      <div class="hi-brush" :title="$t('拖动下方缩略图刷选时间段，点击曲线任意时刻查看当时最忙进程')" @pointerdown="brushStart" @pointermove="brushMove" @pointerup="brushEnd">
        <MetricChart :series="brushSeries" :height="36" :max="100" :grid="false" />
        <div class="hi-brush-sel" :style="brushStyle"></div>
      </div>
      <div v-if="showRetention" class="hi-tools hi-retention">
        <label class="mon-sub">{{ $t('历史保留天数（0=永久保留）') }}
          <input v-model.number="retentionDays" type="number" min="0" max="3650"
            class="lm-input narrow" style="width:80px"></label>
        <button class="lm-btn" @click="saveRetention">{{ $t('保存') }}</button>
        <button class="lm-btn" @click="previewPrune">{{ $t('预计清理量') }}</button>
        <button class="lm-btn" @click="doPrune">{{ $t('立即清理过期') }}</button>
        <span v-if="retentionNote" class="mon-sub">{{ retentionNote }}</span>
        <span v-if="retentionDays === 0" class="mon-chip warn">{{ $t('永久保留会持续占用磁盘') }}</span>
      </div>
      <div class="hi-axis mon-sub"><span>{{ labels[0] || '' }}</span><span>{{ labels[labels.length-1] || '' }}</span></div>
      <div class="hi-stats">
        <div v-for="m in statRows" :key="m.key" class="hi-stat">
          <span class="hi-stat-lb"><i :style="{background:m.color}"></i>{{ $t(m.label || '') }}</span>
          <span class="hi-stat-nums">
            <span><small>{{ $t('平均') }}</small><b>{{ m.avg }}</b></span>
            <span><small>{{ $t('峰值') }}</small><b :class="'mon-heat'+heat(m.maxRaw)">{{ m.max }}</b></span>
            <span><small>P95</small><b>{{ m.p95 }}</b></span>
          </span>
        </div>
      </div>
      <div class="hi-rate-h"></div>
      <MetricChart :series="rateSeries" :height="110" :labels="viewLabels" axis
                   :format="v=>fmtRate(v)" @pick="pick" />
      <div class="mon-legend" style="margin-top:8px">
        <span v-for="sr in rateSeries" :key="sr.label"><i class="mon-mkdot" :style="{background:sr.color}"></i>{{ $t(sr.label || '') }}</span>
      </div>
    </div>
    <div class="hi-cols">
      <div class="mon-card">
        <div class="mon-sec">{{ picked ? $t('{0} 时刻最忙进程', [fmtTime(picked.ts)]) : $t('时刻详情') }}</div>
        <template v-if="picked">
          <div class="hi-moment mon-legend">
            <span>CPU <b :class="'mon-heat'+heat(picked.cpu)">{{ fmtPct(picked.cpu,1) }}</b></span>
            <span>{{ $t('内存') }} <b :class="'mon-heat'+heat(picked.mem)">{{ fmtPct(picked.mem,1) }}</b></span>
            <span v-if="picked.gpu!=null">GPU <b>{{ fmtPct(picked.gpu,1) }}</b></span>
            <span>↓ <b>{{ fmtRate(picked.netRx) }}</b></span>
            <span>↑ <b>{{ fmtRate(picked.netTx) }}</b></span>
          </div>
          <table class="mon-table">
            <thead><tr><th>{{ $t('进程') }}</th><th class="num">PID</th><th class="num">CPU</th><th class="num">{{ $t('内存') }}</th></tr></thead>
            <tbody>
              <tr v-for="p in picked.top" :key="p.pid">
                <td>{{ p.name }}</td><td class="num mon-mono">{{ p.pid }}</td>
                <td class="num"><span class="mon-cell-heat" :class="heatCellClass(p.cpu)">{{ fmtPct(p.cpu,1) }}</span></td>
                <td class="num">{{ fmtBytes(p.memBytes) }}</td>
              </tr>
              <tr v-if="!picked.top.length"><td colspan="4" class="mon-empty">{{ $t('该时刻未记录进程汇总') }}</td></tr>
            </tbody>
          </table>
        </template>
        <div v-else class="mon-empty">{{ $t('点击上方曲线任意位置，这里列出当时占用最高的进程') }}</div>
      </div>
      <div class="mon-card">
        <div class="mon-sec">{{ $t('高占用事件') }}
          <span class="sp"></span><span class="mon-sub">{{ $t('{0} 条', [events.length]) }}</span></div>
        <div class="hi-events">
          <button v-for="(e,i) in events" :key="i" class="hi-event" @click="jumpTo(e.ts)">
            <span class="mon-chip" :class="e.level==='critical'?'bad':'warn'">
              {{ e.level==='critical' ? $t('严重') : $t('偏高') }}</span>
            <span class="hi-event-msg">{{ $t(e.message || '') || $t('持续高占用') }}</span>
            <span class="mon-sub">{{ fmtTime(e.ts) }}</span>
          </button>
          <div v-if="!events.length" class="mon-empty">{{ $t('该时间范围内没有持续高占用事件') }}</div>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 历史回溯：时间范围、指标开关、点击时刻看最忙进程、高占用事件。
// 后端历史未就绪时回退内存环形缓冲并明确标注，不假装有落盘历史。
import { ref, reactive, computed, watch, onMounted } from 'vue'
import MetricChart from './MetricChart.vue'
import { fetchHistory, fmtBytes, fmtRate, fmtPct, fmtTime, heatLevel, heatCellClass, metricColor, historyConfig, historyPrune, historyPrunePreview, historyStats } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
const ranges = computed(() => [
  { hours: 1, label: $t('1 小时') }, { hours: 6, label: $t('6 小时') },
  { hours: 24, label: $t('24 小时') }, { hours: 168, label: $t('7 天') },
  { hours: 720, label: $t('30 天') },
])
const hours = ref(24), loading = ref(false), note = ref('')
const retentionDays = ref(7), retentionNote = ref(''), showRetention = ref(false)
onMounted(async () => {
  const cfg = await historyConfig().catch(() => null)
  if (cfg?.retention_days != null) retentionDays.value = cfg.retention_days
  const stats = await historyStats().catch(() => null)
  if (stats) retentionNote.value = $t('历史 {0} 条 · {1}', [stats.rows ?? stats.count ?? 0,
    fmtBytes(stats.bytes ?? stats.db_bytes ?? 0)])
})
async function saveRetention() {
  if (retentionDays.value < 0) { retentionNote.value = $t('保留天数不能为负数'); return }
  try {
    const cfg = await historyConfig(retentionDays.value)
    retentionNote.value = cfg.retention_days === 0
      ? $t('已设为永久保留') : $t('已保存保留 {0} 天', [cfg.retention_days])
  } catch (e) { retentionNote.value = String(e?.message || e) }
}
async function previewPrune() {
  try {
    const n = await historyPrunePreview(retentionDays.value)
    retentionNote.value = $t('预计删除 {0} 条过期历史', [n])
  } catch (e) { retentionNote.value = String(e?.message || e) }
}
async function doPrune() {
  try {
    const n = await historyPrune(retentionDays.value)
    retentionNote.value = $t('已清理 {0} 条过期历史', [n])
  } catch (e) { retentionNote.value = String(e?.message || e) }
}
const points = ref([]), events = ref([]), pickedIdx = ref(-1)
const shown = reactive({ cpu: true, mem: true, gpu: true })
const metricDefs = computed(() => [
  { key: 'cpu', label: 'CPU', color: metricColor('cpu'), current: fmtPct(props.sample?.cpu.usage) },
  { key: 'mem', label: $t('内存'), color: metricColor('mem'), current: fmtPct(props.sample?.mem.usage) },
  { key: 'gpu', label: 'GPU', color: metricColor('gpu'),
    current: props.sample?.gpu.devices[0] ? fmtPct(props.sample.gpu.devices[0].usage) : '—' },
])
// 刷选时间段（缩略图拖动），viewPoints 为当前窗口
const viewRange = ref(null) // [startIdx, endIdx] 含端点，null 全量
const viewPoints = computed(() => viewRange.value
  ? points.value.slice(viewRange.value[0], viewRange.value[1] + 1) : points.value)
const viewLabels = computed(() => viewPoints.value.map(p => fmtTime(p.ts)))
// 原位 AI：刷选时间段诊断，事件按段内时间过滤
function aiRange() {
  const pts = viewPoints.value; if (!pts.length) return
  const [a, b] = [pts[0].ts, pts[pts.length - 1].ts]
  runAiAction('monitor.range', { title: $t('时间段诊断'),
    objectName: `${fmtTime(a)} ~ ${fmtTime(b)}`, points: pts,
    events: events.value.filter(e => e.ts >= a && e.ts <= b),
    evidence: [{ label: $t('采样点'), value: pts.length }] })
}
const brushSeries = computed(() => [{ data: points.value.map(p => p.cpu), color: metricColor('cpu') }])
const brushStyle = computed(() => {
  const n = points.value.length
  if (!viewRange.value || n < 2) return { left: '0%', width: '100%' }
  return { left: (viewRange.value[0] / (n - 1) * 100) + '%',
    width: (Math.max(1, viewRange.value[1] - viewRange.value[0]) / (n - 1) * 100) + '%' }
})
let brushFrom = null
function brushIdx(e) {
  const r = e.currentTarget.getBoundingClientRect()
  const n = points.value.length
  return Math.max(0, Math.min(n - 1, Math.round((e.clientX - r.left) / r.width * (n - 1))))
}
function brushStart(e) { brushFrom = brushIdx(e); e.currentTarget.setPointerCapture?.(e.pointerId) }
function brushMove(e) {
  if (brushFrom === null) return
  const i = brushIdx(e)
  viewRange.value = [Math.min(brushFrom, i), Math.max(brushFrom, i)]
}
function brushEnd(e) {
  if (brushFrom === null) return
  const i = brushIdx(e)
  viewRange.value = Math.abs(i - brushFrom) < 2 ? null
    : [Math.min(brushFrom, i), Math.max(brushFrom, i)]
  brushFrom = null
}
const heat = (v, w, c) => Math.max(0, heatLevel(v, w, c))
const labels = computed(() => points.value.map(p => fmtTime(p.ts)))
const pctSeries = computed(() => metricDefs.value
  .filter(m => shown[m.key])
  .map(m => ({ data: viewPoints.value.map(p => p[m.key]), color: m.color, label: m.label, fill: m.key === 'cpu' })))
const rateSeries = computed(() => [
  { data: viewPoints.value.map(p => p.netRx), color: metricColor('net'), label: $t('下载') },
  { data: viewPoints.value.map(p => p.netTx), color: metricColor('net') + '99', label: $t('上传') },
  { data: viewPoints.value.map(p => p.diskRead), color: metricColor('disk'), label: $t('磁盘读') },
  { data: viewPoints.value.map(p => p.diskWrite), color: metricColor('disk') + '99', label: $t('磁盘写') },
])
const picked = computed(() => points.value[pickedIdx.value] || null)
function pick(i) { pickedIdx.value = (viewRange.value ? viewRange.value[0] : 0) + i }
function jumpTo(ts) {
  let best = -1, diff = Infinity
  points.value.forEach((p, i) => { const d = Math.abs(p.ts - ts); if (d < diff) { diff = d; best = i } })
  pickedIdx.value = best
}
const statRows = computed(() => metricDefs.value.map(m => {
  const vals = points.value.map(p => p[m.key]).filter(v => v !== null && v !== undefined)
  if (!vals.length) return { ...m, avg: '—', max: '—', p95: '—', maxRaw: null }
  const sorted = [...vals].sort((a, b) => a - b)
  return {
    ...m,
    avg: fmtPct(vals.reduce((a, b) => a + b, 0) / vals.length, 1),
    max: fmtPct(sorted[sorted.length - 1], 1), maxRaw: sorted[sorted.length - 1],
    p95: fmtPct(sorted[Math.floor(sorted.length * 0.95)], 1),
  }
}))
function ringFallback() {
  const ser = props.entry?.series
  if (!ser?.cpu.length) return { points: [], events: [] }
  const now = Date.now(), n = ser.cpu.length
  const top = [...(props.sample?.processes || [])].sort((a, b) => b.cpu - a.cpu).slice(0, 5)
  return {
    points: ser.cpu.map((cpu, i) => ({
      ts: now - (n - i) * 1000, cpu, mem: ser.mem[i], gpu: ser.gpu[i],
      netRx: ser.netRx[i], netTx: ser.netTx[i],
      diskRead: ser.diskRead[i], diskWrite: ser.diskWrite[i], top,
    })),
    events: [],
  }
}
async function load() {
  loading.value = true; note.value = ''; pickedIdx.value = -1; viewRange.value = null
  try {
    const h = await fetchHistory(props.source, hours.value)
    if (h.points.length) { points.value = h.points; events.value = h.events }
    else throw new Error('empty')
  } catch {
    const fb = ringFallback()
    points.value = fb.points; events.value = fb.events
    note.value = $t('历史落盘未就绪，显示内存缓冲')
  } finally {
    loading.value = false
    if (points.value.length) pickedIdx.value = points.value.length - 1
  }
}
watch([() => props.source.id, hours], load)
onMounted(load)
</script>
<style scoped>
.hi{display:flex;flex-direction:column;gap:14px}
.hi-tools{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin-bottom:14px}
.hi-retention{margin:12px 0 0;padding:12px 14px;background:var(--surface-2);border-radius:10px}
.hi-metrics{display:flex;gap:6px;flex-wrap:wrap}
.hi-tag{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 11px;border-radius:100px;
  border:1px solid var(--border-soft);background:var(--surface-2);font-size:12px;color:var(--muted)}
.hi-tag i{width:8px;height:8px;border-radius:50%;display:inline-block}
.hi-tag b{color:var(--text);font-variant-numeric:tabular-nums}
.hi-tag.off{opacity:.45}
.hi-brush{position:relative;margin-top:8px;cursor:crosshair;touch-action:none}
.hi-brush-sel{position:absolute;top:0;bottom:0;border:1px solid var(--primary);border-radius:6px;
  background:color-mix(in srgb,var(--primary) 10%,transparent);pointer-events:none}
.hi-axis{display:flex;justify-content:space-between;margin-top:6px}
.hi-stats{display:grid;grid-template-columns:repeat(3,1fr);gap:14px;margin-top:16px}
@media (max-width:760px){.hi-stats{grid-template-columns:1fr}}
.hi-stat{display:flex;flex-direction:column;gap:8px;padding:14px 16px;
  background:var(--surface-2);border-radius:10px}
.hi-stat-lb{display:inline-flex;align-items:center;gap:6px;font-size:12px;color:var(--muted);font-weight:600}
.hi-stat-lb i{width:8px;height:8px;border-radius:50%;display:inline-block}
.hi-stat-nums{display:flex;gap:22px}
.hi-stat-nums span{display:flex;flex-direction:column;gap:1px}
.hi-stat-nums small{font-size:11px;color:var(--muted)}
.hi-stat-nums b{font-size:18px;font-weight:550;font-variant-numeric:tabular-nums}
.hi-rate-h{margin-top:18px;padding-top:14px;border-top:1px solid var(--border-soft)}
.hi-cols{display:grid;grid-template-columns:1.25fr 1fr;gap:14px;align-items:stretch}
@media (max-width:900px){.hi-cols{grid-template-columns:1fr}}
.hi-moment{padding-bottom:12px;margin-bottom:6px}
.hi-moment b{color:var(--text)}
.hi-events{display:flex;flex-direction:column;max-height:320px;overflow:auto}
.hi-event{display:flex;align-items:center;gap:9px;text-align:left;min-height:38px;padding:0 8px;
  border-bottom:1px solid var(--border-soft);border-radius:6px}
.hi-event:hover{background:var(--hover)}
.hi-event-msg{flex:1;font-size:12.5px}
</style>
