<template>
  <div ref="wrap" class="cw" :style="{height:height+'px'}" :title="tip">
    <canvas ref="cv" @mousemove="onMove" @mouseleave="tip=''"></canvas>
  </div>
</template>
<script setup>
// 每核墙 Canvas 绘制：紧凑格 40px、heat 底色、核号+P/E 标+百分比。
// HiDPI + rAF 节流，高频采样不触发 DOM 重排。
import { ref, watch, onMounted, onUnmounted } from 'vue'
import { fmtPct } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ cores: { type: Array, default: () => [] } })
const wrap = ref(null), cv = ref(null), tip = ref('')
const CELL_H = 40, GAP = 6, MIN_W = 76
const cols = ref(4)
const height = ref(CELL_H)
let ro = null, mo = null, raf = 0

function layout() {
  const w = wrap.value?.clientWidth || 0
  if (!w) return 0
  cols.value = Math.max(1, Math.floor((w + GAP) / (MIN_W + GAP)))
  const rows = Math.ceil(props.cores.length / cols.value) || 1
  height.value = rows * CELL_H + (rows - 1) * GAP
  return w
}
function heatBg(v, dark) {
  if (v == null || v < 1) return dark ? 'rgba(255,255,255,.05)' : '#f4f5f7'
  if (v < 5) return dark ? 'rgba(217,138,31,.14)' : '#fdf3e3'
  if (v < 15) return dark ? 'rgba(217,138,31,.24)' : '#fbe7c8'
  return dark ? 'rgba(217,138,31,.38)' : '#f7d9a8'
}
function draw() {
  const el = cv.value, w = layout()
  if (!el || !w) return
  const h = height.value
  const dpr = Math.min(2, devicePixelRatio || 1)
  if (el.width !== w * dpr || el.height !== h * dpr) { el.width = w * dpr; el.height = h * dpr }
  el.style.width = w + 'px'; el.style.height = h + 'px'
  const ctx = el.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, w, h)
  const dark = document.documentElement.dataset.theme === 'dark'
  const cw = (w - (cols.value - 1) * GAP) / cols.value
  ctx.textBaseline = 'middle'
  props.cores.forEach((c, i) => {
    const x = (i % cols.value) * (cw + GAP), y = Math.floor(i / cols.value) * (CELL_H + GAP)
    ctx.fillStyle = heatBg(c.usage, dark)
    ctx.beginPath(); ctx.roundRect(x, y, cw, CELL_H, 5); ctx.fill()
    ctx.fillStyle = dark ? 'rgba(255,255,255,.55)' : 'rgba(0,0,0,.5)'
    ctx.font = '11px sans-serif'; ctx.textAlign = 'left'
    ctx.fillText(String(i), x + 9, y + CELL_H / 2)
    if (c.kind) {
      const kw = ctx.measureText(String(i)).width
      ctx.fillStyle = dark ? 'rgba(90,163,221,.25)' : 'rgba(47,127,196,.14)'
      ctx.beginPath(); ctx.roundRect(x + 13 + kw, y + CELL_H / 2 - 8, 16, 16, 3); ctx.fill()
      ctx.fillStyle = dark ? '#5aa3dd' : '#2f7fc4'
      ctx.textAlign = 'center'
      ctx.fillText(c.kind, x + 21 + kw, y + CELL_H / 2)
    }
    ctx.fillStyle = dark ? '#eee' : '#111'
    ctx.font = '650 13px sans-serif'; ctx.textAlign = 'right'
    ctx.fillText(fmtPct(c.usage), x + cw - 9, y + CELL_H / 2)
  })
}
function schedule() {
  if (raf) return
  raf = requestAnimationFrame(() => { raf = 0; draw() })
}
function onMove(e) {
  const r = cv.value.getBoundingClientRect()
  const w = r.width, cw = (w - (cols.value - 1) * GAP) / cols.value
  const ci = Math.floor((e.clientX - r.left) / (cw + GAP))
  const ri = Math.floor((e.clientY - r.top) / (CELL_H + GAP))
  const i = ri * cols.value + ci
  const c = props.cores[i]
  tip.value = c ? $t('核心 {0}：{1}', [i, fmtPct(c.usage)]) : ''
}
watch(() => props.cores, schedule, { deep: true })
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
.cw{position:relative;width:100%}
.cw canvas{display:block}
</style>
