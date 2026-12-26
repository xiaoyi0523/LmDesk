<template>
  <!-- 图表独立卡（参考实现实测）：浅灰卡 + 标题/副标题 + 白色绘图区，
       图例居中、浅蓝柱/折线、网格线与轴名；过程折叠时仍可见。
       A09：pie 真实现扇形+图例+百分比；无效/空数值标示不伪造 0；
       未知类型明示不支持，不静默变柱状图。 -->
  <div class="chart-card">
    <div v-if="block?.title" class="chart-title">{{ $t(titleText) }}</div>
    <div v-if="block?.subtitle" class="chart-subtitle">{{ subtitleText }}</div>
    <div class="chart-plot">
      <div v-if="unsupported" class="chart-empty">{{ $t('不支持的图表类型：{0}', [block?.chartType]) }}</div>
      <template v-else-if="isPie">
        <div v-if="pieSlices.length" class="pie-wrap">
          <svg class="pie-svg" viewBox="0 0 200 200" role="img" :aria-label="block?.title || $t('饼图')">
            <circle v-if="pieSlices.length === 1" cx="100" cy="100" r="88" :fill="color(pieSlices[0].i, .75)">
              <title>{{ pieSlices[0].label }}: {{ fmtVal(pieSlices[0].value) }} (100%)</title>
            </circle>
            <path v-for="s in pieSlices" v-else :key="s.i" :d="s.d" :fill="color(s.i, .75)"
                  stroke="var(--surface)" stroke-width="1.5">
              <title>{{ $t(s.label || '') }}: {{ fmtVal(s.value) }} ({{ s.pct }}%)</title>
            </path>
          </svg>
          <ul class="pie-legend">
            <li v-for="s in pieEntries" :key="s.i" :class="{ invalid: !s.valid }">
              <span class="legend-dot" :style="{ borderColor: color(s.i), background: color(s.i, .25) }"></span>
              <span class="pie-label">{{ s.label || $t('未命名') }}</span>
              <span v-if="s.valid" class="pie-value">{{ fmtVal(s.value) }} · {{ s.pct }}%</span>
              <span v-else class="pie-value">{{ $t('无有效数值') }}</span>
            </li>
          </ul>
        </div>
        <div v-else class="chart-empty">{{ $t('暂无图表数据') }}</div>
      </template>
      <template v-else>
        <div v-if="legend.length" class="chart-legend">
          <span v-for="(s, i) in legend" :key="i" class="legend-item">
            <span class="legend-dot" :style="{ borderColor: color(i), background: color(i, .25) }"></span>{{ s }}
          </span>
        </div>
        <!-- 长标签（如 Redis key）竖柱必重叠：改横向条形，标签左列截断、悬停看全名、条尾标数值 -->
        <svg v-if="hasData && horizontal" class="chart-svg hbar" :viewBox="`0 0 ${W} ${hH}`"
             :style="{ height: hH + 'px' }" role="img" :aria-label="block?.title || $t('图表')">
          <line v-if="range.min < 0" :x1="hZeroX" :x2="hZeroX" y1="2"
                :y2="hH - 4" class="zero-line" />
          <g v-for="(row, i) in hRows" :key="i">
            <text :x="H_LABEL_W - 8" :y="row.cy + 3.5" class="axis-text" text-anchor="end">
              {{ truncateLabel(row.label, 26) }}<title>{{ row.label }}</title>
            </text>
            <rect :x="row.x" :y="row.y" :width="row.w" :height="15" rx="3"
                  :fill="color(row.si, .28)" :stroke="color(row.si)" stroke-width="1">
              <title>{{ row.label }}: {{ fmtVal(row.value) }}</title>
            </rect>
            <text :x="row.labelX" :y="row.cy + 3.5" class="axis-text hbar-value"
                  :text-anchor="row.labelAnchor">
              {{ fmtVal(row.value) }}
            </text>
          </g>
        </svg>
        <svg v-else-if="hasData" class="chart-svg" :viewBox="`0 0 ${W} ${vH}`" :style="{ height: vH + 'px' }"
             preserveAspectRatio="none" role="img"
             :aria-label="block?.title || $t('图表')">
          <g v-for="(tick, i) in ticks" :key="i">
            <line :x1="PAD_L" :x2="W - PAD_R" :y1="y(tick)" :y2="y(tick)" class="grid-line" />
            <text :x="PAD_L - 6" :y="y(tick) + 3" class="axis-text" text-anchor="end">{{ fmtVal(tick) }}</text>
          </g>
          <line v-if="range.min < 0" :x1="PAD_L" :x2="W - PAD_R"
                :y1="y(0)" :y2="y(0)" class="zero-line" />
          <text v-if="yNameText" :x="12" :y="H / 2" class="axis-text" text-anchor="middle"
                :transform="`rotate(-90 12 ${H / 2})`">{{ yNameText }}</text>
          <template v-if="block?.chartType === 'line'">
            <polyline v-for="(seg, si) in lineSegments" :key="si" :points="seg.points"
                      fill="none" :stroke="color(seg.series)" stroke-width="2" />
            <circle v-for="(p, i) in lineDots" :key="'d' + i" :cx="p.x" :cy="p.y" r="3"
                    :fill="color(p.si)" />
          </template>
          <template v-else>
            <rect v-for="(bar, i) in bars" :key="i" :x="bar.x" :y="bar.y" :width="bar.w" :height="bar.h"
                  rx="3" :fill="color(bar.si, .28)" :stroke="color(bar.si)" stroke-width="1">
              <title>{{ $t(bar.label || '') }}: {{ fmtVal(bar.value) }}</title>
            </rect>
          </template>
          <text v-for="(label, i) in labels" :key="'x' + i" :x="xCenter(i)" :y="H - PAD_B + 16"
                class="axis-text" :text-anchor="rotateLabels ? 'end' : 'middle'"
                :transform="rotateLabels ? `rotate(-30 ${xCenter(i)} ${H - PAD_B + 16})` : undefined">
            {{ truncateLabel(label, rotateLabels ? 16 : labelChars) }}<title>{{ label }}</title>
          </text>
          <text v-if="block?.xName" :x="W / 2" :y="vH - 2" class="axis-text" text-anchor="middle">{{ legendLabel(block?.xName) }}</text>
        </svg>
        <div v-else class="chart-empty">{{ $t('暂无图表数据') }}</div>
      </template>
    </div>
  </div>
</template>
<script setup>
import { computed } from 'vue'
import { t as $t } from '../../../locales/index.js'
import {
  isByteChart, fmtChartValue, legendLabel, needsHorizontal, truncateLabel,
  chartLabels, chartSeries, chartRange,
} from './agent-chart-format.js'

const props = defineProps({ block: { type: Object, default: () => ({}) } })
// series/labels 一律走安全归一化：缺失/非数组收成空，显示「暂无图表数据」不崩页
const series = computed(() => chartSeries(props.block))
const labels = computed(() => chartLabels(props.block))
const W = 520, H = 230, PAD_L = 48, PAD_R = 14, PAD_T = 12, PAD_B = 34
const PALETTE = ['#3671E8', '#4CAF50', '#FFA000', '#D84315', '#7E57C2', '#26A69A']
const color = (i, alpha) => {
  const hex = PALETTE[i % PALETTE.length]
  if (alpha === undefined) return hex
  const n = parseInt(hex.slice(1), 16)
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${alpha})`
}
const byteMode = computed(() => isByteChart(props.block))
const fmtVal = (v) => fmtChartValue(v, byteMode.value)
const isPie = computed(() => props.block?.chartType === 'pie')
const unsupported = computed(() => !['bar', 'line', 'pie'].includes(props.block?.chartType || 'bar'))
const legend = computed(() => series.value.map(s => legendLabel(s.name)).filter(Boolean))
const yNameText = computed(() => legendLabel(props.block?.yName || ''))
const zhBytes = (s) => String(s || '').replace(/\bbytes?\b/gi, '字节')
const titleText = computed(() => zhBytes(props.block?.title))
const subtitleText = computed(() => zhBytes(props.block?.subtitle))
// 长标签柱状图改横向；折线长标签旋转 -30° 并截断，悬停看全名
const horizontal = computed(() => (props.block?.chartType || 'bar') === 'bar'
  && needsHorizontal(labels.value))
const rotateLabels = computed(() => !horizontal.value
  && labels.value.some(l => String(l || '').length > 8))
const vH = computed(() => H + (rotateLabels.value ? 34 : 0))
// 无效/空数值在 normalizeChart 已保留为 null，这里一律跳过不画 0
const finiteValues = computed(() => series.value.flatMap(s => s.data)
  .filter(v => typeof v === 'number' && Number.isFinite(v)))
const hasData = computed(() => finiteValues.value.length > 0)
// 刻度取整步长（参考实现 0/10/…/70），不用等分小数；
// 范围恒含 0，负数时 min 为负、零线落在图内（chartRange 纯函数）
const range = computed(() => chartRange(finiteValues.value))
const ticks = computed(() => range.value.ticks)
const y = (v) => PAD_T + (H - PAD_T - PAD_B)
  * (1 - (v - range.value.min) / (range.value.max - range.value.min))
const slotW = computed(() => (W - PAD_L - PAD_R) / Math.max(1, labels.value.length
  || Math.max(0, ...series.value.map(s => s.data.length))))
const xCenter = (i) => PAD_L + slotW.value * (i + .5)
const bars = computed(() => {
  const out = [], nSeries = Math.max(1, series.value.length)
  const bw = Math.min(44, slotW.value * .55 / nSeries)
  series.value.forEach((s, si) => s.data.forEach((v, i) => {
    if (typeof v !== 'number' || !Number.isFinite(v)) return
    const x = xCenter(i) - bw * nSeries / 2 + bw * si
    // 负柱从零线向下画，正柱从零线向上画
    out.push({ x, y: Math.min(y(0), y(v)), w: bw, h: Math.abs(y(0) - y(v)),
      si, value: v, label: labels.value[i] || '' })
  }))
  return out
})
const labelChars = computed(() => Math.max(4, Math.floor(slotW.value / 7)))
/* 横向条形：多系列按标签分组逐行展开，无效值跳过不画 0 */
const H_LABEL_W = 190, H_ROW = 25
const hTrackW = W - H_LABEL_W - 74
// 横向零线位置：纯正数时贴标签列右侧（旧布局），含负数时按范围右移
const hZeroX = computed(() => H_LABEL_W
  + hTrackW * (0 - range.value.min) / (range.value.max - range.value.min))
const hRows = computed(() => {
  const out = []
  const span = range.value.max - range.value.min
  labels.value.forEach((label, i) => {
    series.value.forEach((s, si) => {
      const v = s.data[i]
      if (typeof v !== 'number' || !Number.isFinite(v)) return
      const row = out.length
      const w = Math.max(2, hTrackW * Math.abs(v) / span)
      const x = v >= 0 ? hZeroX.value : hZeroX.value - w
      // 负值标签放条左端外侧；贴近标签列时改放条内，避免压住行标签
      const labelOutside = v < 0 && x - 6 >= H_LABEL_W + 34
      out.push({ label: String(label || ''), si, value: v, x, w,
        y: 6 + row * H_ROW, cy: 6 + row * H_ROW + 7.5,
        labelX: v >= 0 ? x + w + 6 : labelOutside ? x - 6 : x + 4,
        labelAnchor: labelOutside ? 'end' : 'start' })
    })
  })
  return out
})
const hH = computed(() => Math.max(60, 12 + hRows.value.length * H_ROW))
// 折线遇 null 断开成段，不连到伪造的 0
const lineSegments = computed(() => {
  const out = []
  series.value.forEach((s, si) => {
    let seg = []
    const flush = () => { if (seg.length > 1) out.push({ series: si, points: seg.join(' ') }); seg = [] }
    s.data.forEach((v, i) => {
      if (typeof v === 'number' && Number.isFinite(v)) seg.push(`${xCenter(i)},${y(v)}`)
      else flush()
    })
    flush()
  })
  return out
})
const lineDots = computed(() => series.value.flatMap((s, si) =>
  s.data.map((v, i) => ({ v, x: xCenter(i), y: typeof v === 'number' ? y(v) : 0, si }))
    .filter(p => typeof p.v === 'number' && Number.isFinite(p.v))))
/* 饼图：第一组 series + labels；负数/null/非有限标「无有效数值」不入扇形，
   真 0 保留图例 0% 但无扇形。 */
const pieEntries = computed(() => {
  const data = series.value[0]?.data || []
  const total = data.reduce((sum, v) =>
    sum + (typeof v === 'number' && Number.isFinite(v) && v > 0 ? v : 0), 0)
  return data.map((v, i) => {
    const valid = typeof v === 'number' && Number.isFinite(v) && v >= 0
    return { i, label: labels.value[i] || '', value: valid ? v : null, valid,
      pct: valid && total > 0 ? Math.round(v / total * 1000) / 10 : 0 }
  })
})
const pieSlices = computed(() => {
  const entries = pieEntries.value.filter(e => e.valid && e.value > 0)
  const total = entries.reduce((sum, e) => sum + e.value, 0)
  if (!total) return []
  const cx = 100, cy = 100, r = 88
  let angle = -Math.PI / 2
  return entries.map((e) => {
    const sweep = e.value / total * Math.PI * 2
    const x1 = cx + r * Math.cos(angle), y1 = cy + r * Math.sin(angle)
    angle += sweep
    const x2 = cx + r * Math.cos(angle), y2 = cy + r * Math.sin(angle)
    const large = sweep > Math.PI ? 1 : 0
    return { ...e, d: `M ${cx} ${cy} L ${x1.toFixed(2)} ${y1.toFixed(2)} `
      + `A ${r} ${r} 0 ${large} 1 ${x2.toFixed(2)} ${y2.toFixed(2)} Z` }
  })
})
</script>
<style scoped>
.chart-card{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px;
  padding:12px 14px;margin:10px 0}
.chart-title{font-size:13px;font-weight:600;color:var(--text)}
.chart-subtitle{font-size:11px;color:var(--muted);margin-top:2px}
.chart-plot{background:var(--surface);border:1px solid var(--border-soft);border-radius:6px;
  margin-top:10px;padding:8px 10px 4px}
.chart-legend{display:flex;justify-content:center;gap:16px;flex-wrap:wrap;padding:2px 0 4px}
.legend-item{display:inline-flex;align-items:center;gap:6px;font-size:11.5px;color:var(--text-2)}
.legend-dot{width:11px;height:11px;border-radius:50%;border:1.5px solid;flex:none}
.chart-svg{width:100%;height:230px;display:block}
.chart-svg.hbar{height:auto}
.hbar-value{fill:var(--text-2)}
.grid-line{stroke:var(--border-soft);stroke-width:1}
.zero-line{stroke:var(--muted);stroke-width:1}
.axis-text{font-size:10.5px;fill:var(--muted)}
.chart-empty{padding:36px 0;text-align:center;font-size:12px;color:var(--muted)}
.pie-wrap{display:flex;align-items:center;gap:20px;padding:8px 6px 12px;flex-wrap:wrap}
.pie-svg{width:200px;height:200px;flex:none}
.pie-legend{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:7px;min-width:160px}
.pie-legend li{display:flex;align-items:center;gap:7px;font-size:12px;color:var(--text-2)}
.pie-legend li.invalid{color:var(--muted)}
.pie-label{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pie-value{font-family:var(--mono);font-size:11.5px;color:var(--muted)}
</style>
