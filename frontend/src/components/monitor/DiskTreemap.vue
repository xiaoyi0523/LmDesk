<template>
  <div ref="wrapEl" class="dt-wrap">
    <canvas ref="canvasEl" class="dt-canvas"
      @mousemove="onMove" @mouseleave="onLeave" @click="onClick" @dblclick="onDbl"></canvas>
    <Transition name="dt-tip">
      <div v-if="tip" class="dt-tip" :style="{ left: tip.x + 'px', top: tip.y + 'px' }">
        <div class="dt-tip-name">{{ tip.item.name }}</div>
        <div class="dt-tip-row"><b>{{ fmtBytes(tip.item.allocated) }}</b>
          <span>{{ tip.pct }}%</span><span class="dt-tip-cat">{{ tip.item.title }}</span></div>
        <div class="dt-tip-sub">{{ tip.item.isOther ? $t('未单独展示的小项合计')
          : tip.item.isDir ? $t('双击下钻') : tip.item.path }}</div>
      </div>
    </Transition>
  </div>
</template>
<script setup>
// 磁盘矩形树图：squarified 布局 + Canvas 动画（入场错峰、下钻缩放、返回收缩、
// 悬停高亮浮层、选中描边）。参考 DaisyDisk/SpaceSniffer/QDirStat 的质感：
// 圆角间隙、分类渐变、标签分级省略。rAF 只在动画期跑，静止零开销。
// 静态矩阵缓存到离屏 Canvas，hover/选中只重绘叠加层，不再每帧全量重绘。
import { ref, watch, onMounted, onUnmounted } from 'vue'
import { fmtBytes } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'
import { buildTreemapItems, entryAnimDuration, entryDelay, insetGeometry,
  ENTRY_BLOCK_MS } from './disk-treemap-utils.js'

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
let anim = null          // {kind:'in'|'zoom'|'back', start, dur, fromRect, oldStatic}
let raf = 0
let lastDepth = props.navDepth
let pendingDrill = null
let layoutVersion = 0    // 布局/数据变化时递增，作静态缓存失效键
let staticCanvas = null  // 离屏缓存：全部色块+渐变+文字的静态画面
let staticKey = ''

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
  // 前 80 项单独画，其余合并「其他」承接占用，面积比例不失真
  const items = buildTreemapItems(props.items, undefined, (count) => ({
    name: $t('其余 {0} 项', [count]),
    title: $t('未单独展示的小项合计'),
  }))
  rects = layout(items, 0, 0, el.clientWidth, el.clientHeight)
  layoutVersion++
  // 布局变了旧 hover 指向的 rect 已失效
  if (hover && !rects.some(r => r.item.path === hover.item.path)) hover = null
}

function roundRect(ctx, x, y, w, h, r) {
  // 小块保护：宽高非正或半径为负时不进 Canvas 绘制
  if (!(w > 0) || !(h > 0)) return false
  r = Math.max(0, Math.min(r, w / 2, h / 2))
  ctx.beginPath()
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
  return true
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
    roundRect(ctx, x, y, w, h, Math.min(7, w / 4, h / 4)); ctx.clip()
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

// 静态层缓存：全部色块/渐变/阴影/文字只画一次到离屏 Canvas，
// hover/选中/缩放动画只贴图 + 重绘叠加层。键含布局版本、尺寸、
// dpr 与总量（占比标签），任一变化才重建。
function ensureStatic(w, h, dpr) {
  const key = [layoutVersion, Math.round(w), Math.round(h), dpr, props.total].join('|')
  if (staticCanvas && staticKey === key) return staticCanvas
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(w * dpr))
  c.height = Math.max(1, Math.round(h * dpr))
  const ctx = c.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  for (const r of rects) drawRect(ctx, r, 0.94, 0)
  staticCanvas = c
  staticKey = key
  return c
}
function blitStatic(ctx, w, h, dpr, alpha = 1) {
  ctx.globalAlpha = alpha
  ctx.drawImage(ensureStatic(w, h, dpr), 0, 0, w, h)
  ctx.globalAlpha = 1
}
// 内缩描边/填充：小块内缩后无面积就跳过，不产生负宽高/负半径
function insetPath(ctx, rect, inset, maxRadius) {
  const g = insetGeometry(rect, inset, maxRadius)
  if (!g) return false
  return roundRect(ctx, g.x, g.y, g.w, g.h, g.r) !== false
}

function draw(now) {
  const el = canvasEl.value
  if (!el) return
  const dpr = devicePixelRatio || 1
  const w = el.clientWidth, h = el.clientHeight
  if (w < 4 || h < 4) { raf = 0; return }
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
    if (anim.kind === 'zoom' && anim.oldStatic) {
      // 旧图围绕被点块放大淡出（贴缓存图），新图淡入
      const f = anim.fromRect
      const s = 1 + e * Math.max(w / Math.max(f.w, 1), h / Math.max(f.h, 1)) * 0.55
      ctx.save()
      ctx.translate(f.x + f.w / 2, f.y + f.h / 2)
      ctx.scale(s, s)
      ctx.translate(-(f.x + f.w / 2), -(f.y + f.h / 2))
      ctx.globalAlpha = (1 - e) * 0.9
      ctx.drawImage(anim.oldStatic, 0, 0, w, h)
      ctx.globalAlpha = 1
      ctx.restore()
      blitStatic(ctx, w, h, dpr, e)
    } else if (anim.kind === 'back') {
      // 返回上级：整图从放大态收缩淡入（贴缓存图）
      const s = 1.12 - 0.12 * e
      ctx.save()
      ctx.translate(w / 2, h / 2); ctx.scale(s, s); ctx.translate(-w / 2, -h / 2)
      blitStatic(ctx, w, h, dpr, 0.25 + 0.75 * e)
      ctx.restore()
    } else {
      // 入场：按排名错峰缩放淡入（时长由 entryAnimDuration 保证播完）
      rects.forEach((r, i) => {
        const lt = clamp01((now - anim.start - entryDelay(i)) / ENTRY_BLOCK_MS)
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
      // 动画结束补一帧静态层 + 叠加层，避免停在中间态
      raf = requestAnimationFrame(draw)
      return
    }
  } else {
    // 静止/hover：贴静态缓存，只重绘 hover 块与选中描边
    blitStatic(ctx, w, h, dpr)
    if (hover && hoverT > 0) {
      drawRect(ctx, hover, 1, hoverT * 1.5)
      if (insetPath(ctx, hover, 1.5, 7)) {
        ctx.globalAlpha = hoverT * 0.16
        ctx.fillStyle = '#fff'
        ctx.fill()
        ctx.globalAlpha = 1
      }
    }
    const sel = rects.find(r => r.item.path === props.selectedPath)
    if (sel) {
      if (insetPath(ctx, sel, 2.5, 6)) {
        ctx.strokeStyle = '#fff'; ctx.lineWidth = 2; ctx.stroke()
      }
      if (insetPath(ctx, sel, 4.5, 5)) {
        ctx.strokeStyle = 'rgba(0,0,0,.35)'; ctx.lineWidth = 1; ctx.stroke()
      }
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
    // 下钻缩放已在点击时播完，这里只淡入新层（时长覆盖错峰）
    pendingDrill = null
    startAnim('in', entryAnimDuration(rects.length, 380))
  } else if (depth < lastDepth) {
    startAnim('back', 320)
  } else {
    startAnim('in', entryAnimDuration(rects.length, 560))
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
function onClick(e) {
  const r = rectAt(e)
  // 「其他」是合成聚合块，没有详情可看，不触发选中
  if (r && !r.item.isOther) emit('select', r.item)
}
function onDbl(e) {
  const r = rectAt(e)
  if (!r?.item.isDir) return
  tip.value = null
  pendingDrill = r.item
  // 先播缩放动画再通知父级下钻（父级重扫后 items 变化淡入）；
  // 旧图直接用静态缓存贴图放大，不逐块重绘
  const el = canvasEl.value
  startAnim('zoom', 300, {
    fromRect: r,
    oldStatic: el ? ensureStatic(el.clientWidth, el.clientHeight, devicePixelRatio || 1) : null,
    onDone: () => emit('drill', r.item),
  })
}

let resizeObs = null
onMounted(() => {
  relayout()
  startAnim('in', entryAnimDuration(rects.length, 560))
  resizeObs = new ResizeObserver(() => { relayout(); kick() })
  resizeObs.observe(wrapEl.value)
})
onUnmounted(() => { resizeObs?.disconnect(); if (raf) cancelAnimationFrame(raf) })
</script>
<style scoped>
.dt-wrap{position:relative;flex:1;min-height:0;min-width:0}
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
