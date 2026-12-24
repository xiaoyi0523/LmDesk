<template>
  <div ref="wrapEl" class="dt-wrap">
    <canvas ref="canvasEl" class="dt-canvas"
      @mousemove="onMove" @mouseleave="onLeave" @click="onClick" @dblclick="onDbl"></canvas>
    <Transition name="dt-tip">
      <div v-if="tip" class="dt-tip" :style="{ left: tip.x + 'px', top: tip.y + 'px' }">
        <div class="dt-tip-name">{{ tip.item.name }}</div>
        <div class="dt-tip-row"><b>{{ fmtBytes(tip.item.allocated) }}</b>
          <span>{{ tip.pct }}%</span><span class="dt-tip-cat">{{ $t(tip.item.title || '') }}</span></div>
        <div class="dt-tip-sub">{{ tip.item.isDir ? $t('双击下钻') : tip.item.path }}</div>
      </div>
    </Transition>
  </div>
</template>
<script setup>
// 磁盘矩形树图：squarified 布局 + Canvas 动画（入场错峰、下钻缩放、返回收缩、
// 悬停高亮浮层、选中描边）。参考 DaisyDisk/SpaceSniffer/QDirStat 的质感：
// 圆角间隙、分类渐变、标签分级省略。rAF 只在动画期跑，静止零开销。
import { ref, watch, onMounted, onUnmounted } from 'vue'
import { fmtBytes } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  items: { type: Array, default: () => [] },
  total: { type: Number, default: 0 },
  selectedPath: { type: String, default: '' },
  navDepth: { type: Number, default: 0 },
})
const emit = defineEmits(['select', 'drill'])

const wrapEl = ref(null)
const canvasEl = ref(null)
const tip = ref(null)

const PALETTE = {
  '构建产物': ['#8B6FE8', '#6D4FD0'], '日志': ['#E0655F', '#C2433F'],
  '缓存': ['#E8A33D', '#CE7F1B'], '临时/转储': ['#E8C65A', '#D3A92E'],
  '回收站': ['#A8AEB8', '#878E99'], 'Docker': ['#3FA7F5', '#1E7FD6'],
  '大文件/媒体': ['#3DBE7E', '#21945C'], '备份': ['#4D84E8', '#2F5FC4'],
  '系统/数据库（禁删）': ['#C44B4B', '#9C3232'], '其他': ['#93A3B8', '#6E7F99'],
}
const colors = (c) => PALETTE[c] || PALETTE['其他']

let rects = []           // 当前布局 [{item,x,y,w,h}]
let hover = null         // 悬停 rect
let hoverT = 0           // 悬停高亮进度 0..1
let anim = null          // {kind:'in'|'zoom'|'back', start, dur, fromRect, oldRects}
let raf = 0
let lastDepth = props.navDepth
let pendingDrill = null

const ease = (t) => 1 - Math.pow(1 - t, 3)
const clamp01 = (t) => Math.min(1, Math.max(0, t))

// squarified treemap：逐个放入当前行，宽高比变差就换行
function layout(items, x, y, w, h) {
  const total = items.reduce((s, i) => s + i.allocated, 0)
  if (!total || w < 4 || h < 4) return []
  const scale = (w * h) / total
  const nodes = items.map(item => ({ item, area: item.allocated * scale }))
  const out = []
  let [cx, cy, cw, ch] = [x, y, w, h]
  let row = []
  const worst = (r, side) => {
    const sum = r.reduce((s, n) => s + n.area, 0)
    if (!sum || !side) return Infinity
    return Math.max(...r.map(n => Math.max(side * side * n.area / (sum * sum),
      (sum * sum) / (side * side * n.area))))
  }
  const flush = () => {
    const sum = row.reduce((s, n) => s + n.area, 0)
    if (cw >= ch) {
      const rw = sum / ch
      let py = cy
      for (const n of row) { const rh = n.area / rw; out.push({ item: n.item, x: cx, y: py, w: rw, h: rh }); py += rh }
      cx += rw; cw -= rw
    } else {
      const rh = sum / cw
      let px = cx
      for (const n of row) { const rw = n.area / rh; out.push({ item: n.item, x: px, y: cy, w: rw, h: rh }); px += rw }
      cy += rh; ch -= rh
    }
    row = []
  }
  for (const n of nodes) {
    const side = Math.min(cw, ch)
    if (row.length && worst([...row, n], side) > worst(row, side)) flush()
    row.push(n)
  }
  if (row.length) flush()
  return out
}

function relayout() {
  const el = canvasEl.value
  if (!el) return
  const items = props.items.filter(c => c.allocated > 0).slice(0, 80)
  rects = layout(items, 0, 0, el.clientWidth, el.clientHeight)
}

function roundRect(ctx, x, y, w, h, r) {
  r = Math.min(r, w / 2, h / 2)
  ctx.beginPath()
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
}

function truncate(ctx, text, maxW) {
  if (ctx.measureText(text).width <= maxW) return text
  let s = text
  while (s.length > 1 && ctx.measureText(s + '…').width > maxW) s = s.slice(0, -1)
  return s + '…'
}

function drawRect(ctx, r, alpha, grow) {
  const gap = 1.5
  const x = r.x + gap - grow, y = r.y + gap - grow
  const w = r.w - gap * 2 + grow * 2, h = r.h - gap * 2 + grow * 2
  if (w < 2 || h < 2) return
  const [c1, c2] = colors(r.item.category)
  const g = ctx.createLinearGradient(x, y, x, y + h)
  g.addColorStop(0, c1); g.addColorStop(1, c2)
  ctx.globalAlpha = alpha
  roundRect(ctx, x, y, w, h, Math.min(7, w / 4, h / 4))
  ctx.fillStyle = g
  ctx.fill()
  ctx.strokeStyle = 'rgba(255,255,255,.28)'
  ctx.lineWidth = 1
  ctx.stroke()
  // 标签：名称+大小，空间不够逐级省略
  if (w > 52 && h > 30) {
    ctx.save()
    roundRect(ctx, x, y, w, h, 7); ctx.clip()
    ctx.shadowColor = 'rgba(0,0,0,.35)'; ctx.shadowBlur = 3; ctx.shadowOffsetY = 1
    ctx.fillStyle = '#fff'
    ctx.font = `600 ${w > 150 ? 13 : 12}px sans-serif`
    ctx.fillText(truncate(ctx, r.item.name, w - 16), x + 9, y + 19)
    if (h > 46) {
      ctx.font = '11px sans-serif'
      ctx.globalAlpha = alpha * 0.88
      const pct = props.total ? ` · ${(r.item.allocated / props.total * 100).toFixed(1)}%` : ''
      ctx.fillText(fmtBytes(r.item.allocated) + pct, x + 9, y + 36)
      ctx.globalAlpha = alpha
    }
    ctx.restore()
  }
  ctx.globalAlpha = 1
}

function draw(now) {
  const el = canvasEl.value
  if (!el) return
  const dpr = devicePixelRatio || 1
  const w = el.clientWidth, h = el.clientHeight
  if (el.width !== Math.round(w * dpr) || el.height !== Math.round(h * dpr)) {
    el.width = w * dpr; el.height = h * dpr
  }
  const ctx = el.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, w, h)

  let animating = false
  if (anim) {
    const t = clamp01((now - anim.start) / anim.dur)
    const e = ease(t)
    if (anim.kind === 'zoom' && anim.oldRects) {
      // 旧图围绕被点块放大淡出，新图淡入
      const f = anim.fromRect
      const s = 1 + e * Math.max(w / Math.max(f.w, 1), h / Math.max(f.h, 1)) * 0.55
      ctx.save()
      ctx.translate(f.x + f.w / 2, f.y + f.h / 2)
      ctx.scale(s, s)
      ctx.translate(-(f.x + f.w / 2), -(f.y + f.h / 2))
      for (const r of anim.oldRects) drawRect(ctx, r, (1 - e) * 0.9, 0)
      ctx.restore()
      for (const r of rects) drawRect(ctx, r, e, 0)
    } else if (anim.kind === 'back') {
      // 返回上级：整图从放大态收缩淡入
      const s = 1.12 - 0.12 * e
      ctx.save()
      ctx.translate(w / 2, h / 2); ctx.scale(s, s); ctx.translate(-w / 2, -h / 2)
      for (const r of rects) drawRect(ctx, r, 0.25 + 0.75 * e, 0)
      ctx.restore()
    } else {
      // 入场：按排名错峰缩放淡入
      rects.forEach((r, i) => {
        const lt = clamp01((now - anim.start - Math.min(i, 24) * 16) / 340)
        const le = ease(lt)
        const shrink = (1 - le) * Math.min(r.w, r.h) * 0.06
        drawRect(ctx, { ...r, x: r.x + shrink, y: r.y + shrink, w: r.w - shrink * 2, h: r.h - shrink * 2 }, le, 0)
      })
    }
    if (t < 1) animating = true
    else {
      const done = anim.onDone
      anim = null
      if (done) done()
    }
  } else {
    for (const r of rects) {
      const isHover = hover && r.item.path === hover.item.path
      drawRect(ctx, r, isHover ? 1 : 0.94, isHover ? hoverT * 1.5 : 0)
      if (isHover && hoverT > 0) {
        ctx.globalAlpha = hoverT * 0.16
        ctx.fillStyle = '#fff'
        roundRect(ctx, r.x + 1.5, r.y + 1.5, r.w - 3, r.h - 3, 7)
        ctx.fill()
        ctx.globalAlpha = 1
      }
    }
    // 选中描边
    const sel = rects.find(r => r.item.path === props.selectedPath)
    if (sel) {
      ctx.strokeStyle = '#fff'; ctx.lineWidth = 2
      roundRect(ctx, sel.x + 2.5, sel.y + 2.5, sel.w - 5, sel.h - 5, 6)
      ctx.stroke()
      ctx.strokeStyle = 'rgba(0,0,0,.35)'; ctx.lineWidth = 1
      roundRect(ctx, sel.x + 4.5, sel.y + 4.5, sel.w - 9, sel.h - 9, 5)
      ctx.stroke()
    }
    if (hover && hoverT < 1) { hoverT = Math.min(1, hoverT + 0.14); animating = true }
    if (!hover && hoverT > 0) { hoverT = Math.max(0, hoverT - 0.14); animating = true }
  }
  if (animating) raf = requestAnimationFrame(draw)
  else raf = 0
}
function kick() { if (!raf) raf = requestAnimationFrame(draw) }

function startAnim(kind, dur, extra = {}) {
  anim = { kind, start: performance.now(), dur, ...extra }
  kick()
}

watch(() => props.items, () => {
  const depth = props.navDepth
  relayout()
  if (pendingDrill) {
    // 下钻缩放已在点击时播完，这里只淡入新层
    pendingDrill = null
    startAnim('in', 380)
  } else if (depth < lastDepth) {
    startAnim('back', 320)
  } else {
    startAnim('in', 560)
  }
  lastDepth = depth
})
watch(() => props.selectedPath, kick)

function rectAt(e) {
  const box = canvasEl.value.getBoundingClientRect()
  const x = e.clientX - box.left, y = e.clientY - box.top
  return rects.find(r => x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
}
function onMove(e) {
  const r = rectAt(e)
  if (r?.item.path !== hover?.item.path) { hover = r || null; if (hover) hoverT = Math.max(hoverT, 0.3); kick() }
  canvasEl.value.style.cursor = r?.item.isDir ? 'pointer' : 'default'
  if (!r) { tip.value = null; return }
  const box = wrapEl.value.getBoundingClientRect()
  const x = e.clientX - box.left, y = e.clientY - box.top
  tip.value = {
    item: r.item,
    pct: props.total ? (r.item.allocated / props.total * 100).toFixed(1) : '0',
    x: Math.min(x + 14, box.width - 190),
    y: Math.max(4, y - 64),
  }
}
function onLeave() { hover = null; tip.value = null; kick() }
function onClick(e) { const r = rectAt(e); if (r) emit('select', r.item) }
function onDbl(e) {
  const r = rectAt(e)
  if (!r?.item.isDir) return
  tip.value = null
  pendingDrill = r.item
  // 先播缩放动画再通知父级下钻（父级重扫后 items 变化淡入）
  startAnim('zoom', 300, {
    fromRect: r, oldRects: rects,
    onDone: () => emit('drill', r.item),
  })
}

let resizeObs = null
onMounted(() => {
  relayout()
  startAnim('in', 560)
  resizeObs = new ResizeObserver(() => { relayout(); kick() })
  resizeObs.observe(wrapEl.value)
})
onUnmounted(() => { resizeObs?.disconnect(); if (raf) cancelAnimationFrame(raf) })
</script>
<style scoped>
.dt-wrap{position:relative;flex:1;min-height:360px}
.dt-canvas{position:absolute;inset:0;width:100%;height:100%;border-radius:8px}
.dt-tip{position:absolute;z-index:5;pointer-events:none;min-width:150px;max-width:230px;
  background:var(--surface);border:1px solid var(--border-soft);border-radius:10px;
  padding:9px 11px;box-shadow:0 10px 28px rgba(0,0,0,.18)}
.dt-tip-name{font-size:13px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.dt-tip-row{display:flex;align-items:baseline;gap:7px;font-size:12px;margin-top:3px}
.dt-tip-cat{color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.dt-tip-sub{font-size:11px;color:var(--muted);margin-top:3px;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.dt-tip-enter-active,.dt-tip-leave-active{transition:opacity .14s var(--ease),transform .14s var(--ease)}
.dt-tip-enter-from,.dt-tip-leave-to{opacity:0;transform:translateY(3px)}
</style>
