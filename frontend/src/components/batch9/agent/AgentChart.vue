<template>
  <!-- 图表独立卡（参考实现实测）：浅灰卡 + 标题/副标题 + 白色绘图区，
       图例居中、浅蓝柱/折线、网格线与轴名；过程折叠时仍可见。 -->
  <div class="chart-card">
    <div v-if="block.title" class="chart-title">{{ block.title }}</div>
    <div v-if="block.subtitle" class="chart-subtitle">{{ block.subtitle }}</div>
    <div class="chart-plot">
      <div v-if="legend.length" class="chart-legend">
        <span v-for="(s, i) in legend" :key="i" class="legend-item">
          <span class="legend-dot" :style="{ borderColor: color(i), background: color(i, .25) }"></span>{{ s }}
        </span>
      </div>
      <svg v-if="hasData" class="chart-svg" :viewBox="`0 0 ${W} ${H}`" preserveAspectRatio="none" role="img"
           :aria-label="block.title || $t('图表')">
        <g v-for="(tick, i) in ticks" :key="i">
          <line :x1="PAD_L" :x2="W - PAD_R" :y1="y(tick)" :y2="y(tick)" class="grid-line" />
          <text :x="PAD_L - 6" :y="y(tick) + 3" class="axis-text" text-anchor="end">{{ fmtNum(tick) }}</text>
        </g>
        <text v-if="block.yName" :x="12" :y="H / 2" class="axis-text" text-anchor="middle"
              :transform="`rotate(-90 12 ${H / 2})`">{{ block.yName }}</text>
        <template v-if="block.chartType === 'line'">
          <polyline v-for="(s, si) in block.series" :key="si" :points="linePoints(s.data)"
                    fill="none" :stroke="color(si)" stroke-width="2" />
          <circle v-for="(p, i) in lineDots" :key="'d' + i" :cx="p.x" :cy="p.y" r="3"
                  :fill="color(p.si)" />
        </template>
        <template v-else>
          <rect v-for="(bar, i) in bars" :key="i" :x="bar.x" :y="bar.y" :width="bar.w" :height="bar.h"
                rx="3" :fill="color(bar.si, .28)" :stroke="color(bar.si)" stroke-width="1">
            <title>{{ bar.label }}: {{ fmtNum(bar.value) }}</title>
          </rect>
        </template>
        <text v-for="(label, i) in block.labels" :key="'x' + i" :x="xCenter(i)" :y="H - PAD_B + 16"
              class="axis-text" text-anchor="middle">{{ label }}</text>
        <text v-if="block.xName" :x="W / 2" :y="H - 2" class="axis-text" text-anchor="middle">{{ block.xName }}</text>
      </svg>
      <div v-else class="chart-empty">{{ $t('暂无图表数据') }}</div>
    </div>
  </div>
</template>
<script setup>
import { computed } from 'vue'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ block: { type: Object, required: true } })
const W = 520, H = 230, PAD_L = 48, PAD_R = 14, PAD_T = 12, PAD_B = 34
const PALETTE = ['#3671E8', '#4CAF50', '#FFA000', '#D84315', '#7E57C2', '#26A69A']
const color = (i, alpha) => {
  const hex = PALETTE[i % PALETTE.length]
  if (alpha === undefined) return hex
  const n = parseInt(hex.slice(1), 16)
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${alpha})`
}
const legend = computed(() => props.block.series.map(s => s.name).filter(Boolean))
const hasData = computed(() => props.block.series.some(s => s.data.length))
// 刻度取整步长（参考实现 0/10/…/70），不用等分小数
const tickStep = computed(() => {
  const m = Math.max(0, ...props.block.series.flatMap(s => s.data))
  if (m <= 0) return 1
  const raw = m / 7
  const pow = Math.pow(10, Math.floor(Math.log10(raw)))
  const step = [1, 2, 2.5, 5, 10].map(k => k * pow).find(k => k >= raw) || 10 * pow
  return step
})
const maxVal = computed(() => {
  const m = Math.max(0, ...props.block.series.flatMap(s => s.data))
  return Math.max(tickStep.value, Math.ceil(m / tickStep.value) * tickStep.value)
})
const ticks = computed(() => {
  const n = Math.round(maxVal.value / tickStep.value)
  return Array.from({ length: n + 1 }, (_, i) => Math.round(tickStep.value * i * 100) / 100)
})
const y = (v) => PAD_T + (H - PAD_T - PAD_B) * (1 - v / maxVal.value)
const slotW = computed(() => (W - PAD_L - PAD_R) / Math.max(1, props.block.labels.length
  || Math.max(0, ...props.block.series.map(s => s.data.length))))
const xCenter = (i) => PAD_L + slotW.value * (i + .5)
const bars = computed(() => {
  const out = [], nSeries = Math.max(1, props.block.series.length)
  const bw = Math.min(44, slotW.value * .55 / nSeries)
  props.block.series.forEach((s, si) => s.data.forEach((v, i) => {
    const x = xCenter(i) - bw * nSeries / 2 + bw * si
    out.push({ x, y: y(Math.max(0, v)), w: bw, h: Math.max(0, y(0) - y(Math.max(0, v))),
      si, value: v, label: props.block.labels[i] || '' })
  }))
  return out
})
const linePoints = (data) => data.map((v, i) => `${xCenter(i)},${y(v)}`).join(' ')
const lineDots = computed(() => props.block.series.flatMap((s, si) =>
  s.data.map((v, i) => ({ x: xCenter(i), y: y(v), si }))))
const fmtNum = (v) => Number.isInteger(v) ? String(v) : String(Math.round(v * 100) / 100)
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
.legend-dot{width:11px;height:11px;border-radius:50%;border:1.5px solid}
.chart-svg{width:100%;height:230px;display:block}
.grid-line{stroke:var(--border-soft);stroke-width:1}
.axis-text{font-size:10.5px;fill:var(--muted)}
.chart-empty{padding:36px 0;text-align:center;font-size:12px;color:var(--muted)}
</style>
