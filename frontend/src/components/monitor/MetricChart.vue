<template>
  <div ref="wrap" class="mc-wrap" :style="{height:height+'px'}">
    <canvas ref="cv" @mousemove="onMove" @mouseleave="hover=-1" @click="onClick"></canvas>
    <span v-if="scaleLabel" class="mc-scale">{{ scaleLabel }}</span>
    <div v-if="hover>=0 && tip" class="mc-tip" :style="{left:tipX+'px'}">{{ tip }}</div>
  </div>
</template>
<script setup>
// 自绘面积曲线：多系列、heat 分级主色、网格、悬停十字线、点击回溯。
// 颜色读 CSS 令牌，深浅主题自动适配；stale 时整体淡化。
import { ref, watch, onMounted, onUnmounted, computed } from 'vue'
import { heatColor } from '../../api/monitor.js'

const props = defineProps({
  series: { type: Array, required: true }, // [{data:[n|null], color?, fill?}]
  height: { type: Number, default: 64 },
  max: { type: Number, default: null },    // 固定上限（如百分比 100），null 自动
  heat: { type: Boolean, default: false }, // 主系列按末值 heat 着色
  stale: { type: Boolean, default: false },
  grid: { type: Boolean, default: true },
  format: { type: Function, default: null },
  labels: { type: Array, default: null },  // 每点 x 轴标签（时间）
  scaleLabel: { type: String, default: '' }, // 右上角量程标（100% / 50 MB/s）
  axis: { type: Boolean, default: false },   // Y 轴刻度 + X 轴时间刻度（历史大图）
})
const emit = defineEmits(['pick'])
const wrap = ref(null), cv = ref(null), hover = ref(-1)
let ro = null

const mainColor = computed(() => {
  const s = props.series[0]
  if (!s) return '#3671E8'
  if (s.color) return s.color
  if (props.heat) {
    const data = s.data.filter(v => v !== null && v !== undefined)
    return heatColor(data[data.length - 1] ?? 0)
  }
  return '#3671E8'
})
const tip = computed(() => {
  if (hover.value < 0) return ''
  const parts = props.series.map(s => {
    const v = s.data[hover.value]
    if (v === null || v === undefined) return null
    return (s.label ? s.label + ' ' : '') + (props.format ? props.format(v) : Math.round(v * 10) / 10)
  }).filter(Boolean)
  const t = props.labels?.[hover.value]
  return (t ? t + ' · ' : '') + parts.join(' · ')
})
const tipX = computed(() => {
  const w = wrap.value?.clientWidth || 200
  const n = Math.max(2, props.series[0]?.data.length || 2)
  return Math.max(2, Math.min(w - 130, hover.value / (n - 1) * w + 8))
})

function draw() {
  const el = cv.value, box = wrap.value
  if (!el || !box) return
  const w = box.clientWidth, h = props.height
  if (!w) return
  const padL = props.axis ? 38 : 0, padB = props.axis ? 18 : 0
  const plotW = w - padL, plotH = h - padB
  const dpr = Math.min(2, devicePixelRatio || 1)
  if (el.width !== w * dpr || el.height !== h * dpr) { el.width = w * dpr; el.height = h * dpr }
  el.style.width = w + 'px'; el.style.height = h + 'px'
  const ctx = el.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, w, h)
  const dark = document.documentElement.dataset.theme === 'dark'
  ctx.globalAlpha = props.stale ? 0.45 : 1
  if (props.grid) {
    ctx.strokeStyle = dark ? 'rgba(255,255,255,.07)' : 'rgba(0,0,0,.06)'
    ctx.lineWidth = 1
    for (let i = 1; i <= 3; i++) {
      const y = Math.round(plotH * i / 4) + 0.5
      ctx.beginPath(); ctx.moveTo(padL, y); ctx.lineTo(w, y); ctx.stroke()
    }
    if (props.axis) { // 基线
      ctx.beginPath(); ctx.moveTo(padL, plotH - 0.5); ctx.lineTo(w, plotH - 0.5); ctx.stroke()
    }
  }
  let vmax = props.max
  if (!vmax) {
    vmax = 0
    for (const s of props.series) for (const v of s.data) if (v > vmax) vmax = v
    vmax = vmax * 1.15 || 1
  }
  props.series.forEach((s, si) => {
    const data = s.data, n = data.length
    if (n < 2) return
    const color = si === 0 ? mainColor.value : (s.color || '#26A69A')
    const x = i => padL + i / (n - 1) * (plotW - 2) + 1
    const y = v => plotH - 3 - Math.max(0, Math.min(1, v / vmax)) * (plotH - 8)
    // 面积填充（仅主系列或显式 fill）
    if (si === 0 || s.fill) {
      ctx.beginPath()
      let started = false
      data.forEach((v, i) => {
        if (v === null || v === undefined) return
        if (!started) { ctx.moveTo(x(i), plotH - 2); ctx.lineTo(x(i), y(v)); started = true }
        else ctx.lineTo(x(i), y(v))
      })
      if (started) {
        ctx.lineTo(x(n - 1), plotH - 2); ctx.closePath()
        const grad = ctx.createLinearGradient(0, 0, 0, h)
        grad.addColorStop(0, color + '1f'); grad.addColorStop(1, color + '05')
        ctx.fillStyle = grad; ctx.fill()
      }
    }
    ctx.beginPath()
    let pen = false
    data.forEach((v, i) => {
      if (v === null || v === undefined) { pen = false; return }
      if (!pen) { ctx.moveTo(x(i), y(v)); pen = true } else ctx.lineTo(x(i), y(v))
    })
    ctx.strokeStyle = color; ctx.lineWidth = si === 0 ? 1.5 : 1.2
    ctx.lineJoin = 'round'; ctx.stroke()
    // 末点
    const last = [...data].reverse().find(v => v !== null && v !== undefined)
    if (last !== undefined && si === 0) {
      ctx.beginPath(); ctx.arc(x(n - 1), y(last), 2.6, 0, Math.PI * 2)
      ctx.fillStyle = color; ctx.fill()
      ctx.strokeStyle = dark ? '#1A1B1D' : '#fff'; ctx.lineWidth = 1.2; ctx.stroke()
    }
  })
  if (hover.value >= 0) {
    const n = Math.max(2, props.series[0]?.data.length || 2)
    const hoverX = padL + hover.value / (n - 1) * (plotW - 2) + 1
    ctx.strokeStyle = dark ? 'rgba(255,255,255,.35)' : 'rgba(0,0,0,.3)'
    ctx.setLineDash([3, 3])
    ctx.beginPath(); ctx.moveTo(hoverX, 2); ctx.lineTo(hoverX, plotH - 2); ctx.stroke()
    // 十字游标：各系列交点圆点
    props.series.forEach((s, si) => {
      const v = s.data[hover.value]
      if (v === null || v === undefined) return
      const yy = plotH - 3 - Math.max(0, Math.min(1, v / vmax)) * (plotH - 8)
      ctx.beginPath(); ctx.arc(hoverX, yy, 3, 0, Math.PI * 2)
      ctx.fillStyle = si === 0 ? mainColor.value : (s.color || '#2ea36b'); ctx.fill()
      ctx.strokeStyle = dark ? '#1A1B1D' : '#fff'; ctx.lineWidth = 1.2; ctx.stroke()
    })
    ctx.setLineDash([])
  }
  if (props.axis) {
    ctx.fillStyle = dark ? 'rgba(255,255,255,.45)' : 'rgba(0,0,0,.45)'
    ctx.font = '10px sans-serif'
    ctx.textAlign = 'right'
    for (let i = 0; i <= 4; i++) {
      const v = vmax * i / 4
      const yy = plotH - 3 - (i / 4) * (plotH - 8)
      ctx.fillText(props.format ? props.format(v) : String(Math.round(v)), padL - 5, yy + 3)
    }
    if (props.labels?.length) {
      ctx.textAlign = 'center'
      const n = props.labels.length
      for (let i = 0; i < 5; i++) {
        const idx = Math.round(i * (n - 1) / 4)
        const xx = padL + idx / Math.max(1, n - 1) * (plotW - 2)
        ctx.fillText(props.labels[idx] || '', Math.max(padL + 22, Math.min(w - 22, xx)), h - 4)
      }
    }
  }
  ctx.globalAlpha = 1
}
function indexAt(e) {
  const rect = cv.value.getBoundingClientRect()
  const n = props.series[0]?.data.length || 0
  if (n < 2) return -1
  const padL = props.axis ? 38 : 0
  return Math.max(0, Math.min(n - 1, Math.round((e.clientX - rect.left - padL) / Math.max(1, rect.width - padL) * (n - 1))))
}
function onMove(e) { hover.value = indexAt(e); schedule() }
function onClick(e) { const i = indexAt(e); if (i >= 0) emit('pick', i) }
let raf = 0
function schedule() { // rAF 节流：高频采样/悬停合并到一帧绘制
  if (raf) return
  raf = requestAnimationFrame(() => { raf = 0; draw() })
}
watch(() => [props.series, props.stale, props.height], schedule, { deep: true })
let mo = null
onMounted(() => {
  draw()
  ro = new ResizeObserver(schedule)
  if (wrap.value) ro.observe(wrap.value)
  mo = new MutationObserver(schedule)
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
})
onUnmounted(() => { ro?.disconnect(); mo?.disconnect(); if (raf) cancelAnimationFrame(raf) })
</script>
<style scoped>
.mc-wrap{position:relative;width:100%}
.mc-wrap canvas{display:block}
.mc-scale{position:absolute;top:1px;right:2px;font-size:11px;color:var(--muted);pointer-events:none;font-variant-numeric:tabular-nums}
.mc-tip{position:absolute;top:2px;pointer-events:none;background:var(--text);color:var(--bg);
  font-size:10.5px;padding:2px 7px;border-radius:4px;white-space:nowrap;z-index:2;opacity:.92}
</style>
