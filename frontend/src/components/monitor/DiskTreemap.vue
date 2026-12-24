<template>
  <div ref="wrapEl" class="dt-wrap">
    <canvas ref="canvasEl" class="dt-canvas"
      @mousemove="onMove" @mouseleave="onLeave" @click="onClick" @dblclick="onDbl"></canvas>
    <Transition name="dt-tip">
      <div v-if="tip" class="dt-tip" :style="{ left: tip.x + 'px', top: tip.y + 'px' }">
        <div class="dt-tip-name">{{ tip.item.name }}</div>
        <div class="dt-tip-row"><b>{{ fmtBytes(tip.item.allocated) }}</b>
          <span>{{ tip.pct }}%</span><span class="dt-tip-cat">{{ $t(tip.item.title || '') }}</span></div>
        <div class="dt-tip-sub">{{ tip.item.isOther ? $t('未单独展示的小项合计')
          : tip.item.isDir ? $t('双击下钻') : tip.item.path }}</div>
      </div>
    </Transition>
  </div>
</template>
<script setup>
// 磁盘矩形树图：squarified 布局 + Canvas 动画（入场错峰、下钻缩放、返回收缩、
// 悬停高亮浮层、选中黑底反白）。现代线性卡片设计：白卡细描边代替彩色色块，
// 大块带线性图标/占比胶囊/进度线，小块逐级省略，最小块灰底，
// 「其余 N 项」虚线描边灰字。颜色全走主题变量，深色主题自动适配。
// rAF 只在动画期跑，静止零开销；静态矩阵缓存到离屏 Canvas，
// hover/选中只重绘叠加层，不再每帧全量重绘。
import { ref, watch, onMounted, onUnmounted } from 'vue'
import { fmtBytes } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'
import { buildTreemapItems, cardTier, entryAnimDuration, entryDelay, insetGeometry,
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

const GAP = 3      // 块间隙一半：相邻卡片间隔 6px
const RADIUS = 6   // 卡片圆角，不要太大（用户确认稿）

// 主题变量读取（与 CanvasGrid 同口径）；主题切换时失效重读
let theme = null
let themeKey = ''
function readTheme() {
  const cs = getComputedStyle(document.documentElement)
  const v = (n, d) => cs.getPropertyValue(n).trim() || d
  theme = {
    surface: v('--surface', '#FFFFFF'), surface2: v('--surface-2', '#F7F7F8'),
    borderSoft: v('--border-soft', '#EEEEEE'), border: v('--border', '#CCCCCC'),
    text: v('--text', '#111111'), text2: v('--text-2', '#333333'),
    muted: v('--muted', '#666666'), hover: v('--hover', 'rgba(0,0,0,.04)'),
  }
  themeKey = Object.values(theme).join('|')
  return theme
}

// 线性图标（24 视图框描边路径，按分类选，目录/文件兜底）
const ICONS = {
  folder: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
  file: 'M6 2h8l4 4v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zM14 2v4h4',
  image: 'M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM8.5 10a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM21 16l-5-5L5 20',
  trash: 'M4 7h16M9 7V4h6v3M6.5 7l1 13a1 1 0 0 0 1 .9h7a1 1 0 0 0 1-.9l1-13M10 11v6M14 11v6',
  layers: 'M12 3l9 5-9 5-9-5zM3 13l9 5 9-5',
  archive: 'M3 4h18v5H3zM5 9v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9M10 13h4',
  database: 'M4 5a8 3 0 0 0 16 0a8 3 0 0 0-16 0M4 5v14a8 3 0 0 0 16 0V5M4 12a8 3 0 0 0 16 0',
  zap: 'M13 2L4.5 13.5H11L10 22l8.5-11.5H12z',
  box: 'M12 3l8 4v10l-8 4-8-4V7zM4 7l8 4 8-4M12 11v10',
  log: 'M6 2h8l4 4v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zM9 12h6M9 16h6',
}
const CATEGORY_ICON = {
  '构建产物': 'box', '日志': 'log', '缓存': 'zap', '临时/转储': 'zap',
  '回收站': 'trash', 'Docker': 'layers', '大文件/媒体': 'image',
  '备份': 'archive', '系统/数据库（禁删）': 'database',
}
const iconPaths = {}
function iconPath(item) {
  const name = CATEGORY_ICON[item.category] || (item.isDir ? 'folder' : 'file')
  if (!iconPaths[name]) iconPaths[name] = new Path2D(ICONS[name])
  return iconPaths[name]
}

let rects = []           // 当前布局 [{item,x,y,w,h}]
let hover = null         // 悬停 rect
let hoverT = 0           // 悬停高亮进度 0..1
let anim = null          // {kind:'in'|'zoom'|'back', start, dur, fromRect, oldStatic}
let raf = 0
let lastDepth = props.navDepth
let pendingDrill = null
let layoutVersion = 0    // 布局/数据变化时递增，作静态缓存失效键
let staticCanvas = null  // 离屏缓存：全部卡片的静态画面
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
  if (maxW <= 0) return ''
  if (ctx.measureText(text).width <= maxW) return text
  let s = text
  while (s.length > 1 && ctx.measureText(s + '…').width > maxW) s = s.slice(0, -1)
  return s + '…'
}

// 单块线性卡片：state 为 ''（静态）/ 'hover' / 'selected'（黑底反白）。
// 信息量按 cardTier 分级，面积仍由布局按占用比例决定。
function drawCard(ctx, r, alpha, grow, state = '', hoverT = 1) {
  const th = theme || readTheme()
  const x = r.x + GAP - grow, y = r.y + GAP - grow
  const w = r.w - GAP * 2 + grow * 2, h = r.h - GAP * 2 + grow * 2
  if (w < 2 || h < 2) return
  const sel = state === 'selected'
  const hov = state === 'hover'
  const other = !!r.item.isOther
  const tier = cardTier(w, h)
  const radius = Math.min(RADIUS, w / 4, h / 4)
  const fg = sel ? th.surface : th.text
  const sub = sel ? th.surface : th.muted
  const pct = props.total ? r.item.allocated / props.total : 0

  ctx.globalAlpha = alpha
  // 卡面：大/中/小白卡细描边，最小块与「其他」灰底，选中黑底
  roundRect(ctx, x, y, w, h, radius)
  ctx.fillStyle = sel ? th.text
    : (other || tier === 'XS' || tier === 'tiny' || tier === 'none')
      ? th.surface2 : th.surface
  ctx.fill()
  if (!sel && tier !== 'XS' && tier !== 'tiny' && tier !== 'none') {
    ctx.strokeStyle = hov ? th.border : th.borderSoft
    ctx.lineWidth = 1
    ctx.stroke()
  } else if (other && !sel) {
    ctx.save()
    ctx.setLineDash([4, 3])
    ctx.strokeStyle = th.border
    ctx.lineWidth = 1
    ctx.stroke()
    ctx.restore()
  }
  if (hov && !sel) {
    roundRect(ctx, x, y, w, h, radius)
    ctx.globalAlpha = alpha * hoverT
    ctx.fillStyle = th.hover
    ctx.fill()
    ctx.globalAlpha = alpha
  }
  if (tier === 'none') { ctx.globalAlpha = 1; return }

  ctx.save()
  roundRect(ctx, x, y, w, h, radius); ctx.clip()
  const name = r.item.name
  const subtitle = r.item.title || r.item.category || ''
  const sizeText = fmtBytes(r.item.allocated)
  const drawProgress = (px, py, pw, ph) => {
    roundRect(ctx, px, py, pw, ph, ph / 2)
    ctx.globalAlpha = alpha * (sel ? 0.25 : 1)
    ctx.fillStyle = sel ? th.surface : th.surface2
    ctx.fill()
    const fw = Math.max(ph, pw * Math.min(1, pct))
    roundRect(ctx, px, py, fw, ph, ph / 2)
    ctx.globalAlpha = alpha
    ctx.fillStyle = fg
    ctx.fill()
  }

  if (tier === 'L') {
    const pad = 14
    // 图标底座 + 线性图标
    roundRect(ctx, x + pad, y + pad, 26, 26, 5)
    ctx.globalAlpha = alpha * (sel ? 0.14 : 1)
    ctx.fillStyle = sel ? th.surface : th.surface2
    ctx.fill()
    ctx.globalAlpha = alpha
    ctx.save()
    ctx.translate(x + pad + 6, y + pad + 6)
    ctx.scale(14 / 24, 14 / 24)
    ctx.strokeStyle = fg
    ctx.lineWidth = 2
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
    ctx.stroke(iconPath(r.item))
    ctx.restore()
    // 占比胶囊
    const pillText = `${(pct * 100).toFixed(1)}%`
    ctx.font = '700 11px sans-serif'
    const pillW = ctx.measureText(pillText).width + 20
    const pillX = x + w - pad - pillW, pillY = y + pad + 3.5
    roundRect(ctx, pillX, pillY, pillW, 19, 9.5)
    ctx.globalAlpha = alpha * (sel ? 0.14 : 1)
    ctx.fillStyle = sel ? th.surface : th.surface2
    ctx.fill()
    ctx.globalAlpha = alpha
    ctx.fillStyle = fg
    ctx.fillText(pillText, pillX + 10, pillY + 13.5)
    // 名称 + 副标题
    ctx.fillStyle = fg
    ctx.font = '700 15px sans-serif'
    ctx.fillText(truncate(ctx, name, w - pad * 2), x + pad, y + pad + 26 + 25)
    if (subtitle) {
      ctx.globalAlpha = alpha * (sel ? 0.65 : 1)
      ctx.fillStyle = sub
      ctx.font = '11px sans-serif'
      ctx.fillText(truncate(ctx, subtitle, w - pad * 2), x + pad, y + pad + 26 + 42)
      ctx.globalAlpha = alpha
    }
    // 大号大小（数值 + 小号单位）锚底，进度线在其下
    const [value, unit] = sizeText.split(' ')
    ctx.fillStyle = fg
    ctx.font = '700 24px sans-serif'
    ctx.fillText(value, x + pad, y + h - pad - 14)
    if (unit) {
      const vw = ctx.measureText(value).width
      ctx.globalAlpha = alpha * (sel ? 0.65 : 1)
      ctx.fillStyle = sub
      ctx.font = '12px sans-serif'
      ctx.fillText(unit, x + pad + vw + 5, y + h - pad - 14)
      ctx.globalAlpha = alpha
    }
    drawProgress(x + pad, y + h - pad - 4, w - pad * 2, 4)
  } else if (tier === 'M') {
    const pad = 12
    ctx.fillStyle = other ? th.muted : fg
    ctx.font = '700 13px sans-serif'
    ctx.fillText(truncate(ctx, name, w - pad * 2), x + pad, y + pad + 13)
    if (subtitle && !other) {
      ctx.globalAlpha = alpha * (sel ? 0.65 : 1)
      ctx.fillStyle = sub
      ctx.font = '11px sans-serif'
      ctx.fillText(truncate(ctx, subtitle, w - pad * 2), x + pad, y + pad + 29)
      ctx.globalAlpha = alpha
    }
    ctx.fillStyle = other ? th.muted : fg
    ctx.font = '700 18px sans-serif'
    ctx.fillText(sizeText, x + pad, y + h - pad - 11)
    drawProgress(x + pad, y + h - pad - 3, w - pad * 2, 3)
  } else if (tier === 'S') {
    const pad = 12
    ctx.fillStyle = other ? th.muted : fg
    ctx.font = '700 12px sans-serif'
    ctx.fillText(truncate(ctx, name, w - pad * 2), x + pad, y + pad + 12)
    ctx.font = '700 15px sans-serif'
    ctx.fillText(truncate(ctx, sizeText, w - pad * 2), x + pad, y + h - pad)
  } else if (tier === 'XS') {
    ctx.fillStyle = other ? th.muted : (sel ? fg : th.text2)
    ctx.font = '700 11px sans-serif'
    ctx.fillText(truncate(ctx, name, w - 20), x + 10, y + 21)
    ctx.fillStyle = other ? th.muted : fg
    ctx.font = '700 13px sans-serif'
    ctx.fillText(truncate(ctx, sizeText, w - 20), x + 10, y + h - 10)
  } else { // tiny：只留名称
    ctx.fillStyle = other ? th.muted : (sel ? fg : th.text2)
    ctx.font = '700 10px sans-serif'
    ctx.fillText(truncate(ctx, name, w - 12), x + 6, y + h / 2 + 3.5)
  }
  ctx.restore()
  ctx.globalAlpha = 1
}

// 静态层缓存：全部卡片只画一次到离屏 Canvas，hover/选中/缩放动画
// 只贴图 + 重绘叠加层。键含布局版本、尺寸、dpr、总量与主题，
// 任一变化才重建。
function ensureStatic(w, h, dpr) {
  if (!theme) readTheme()
  const key = [layoutVersion, Math.round(w), Math.round(h), dpr, props.total, themeKey].join('|')
  if (staticCanvas && staticKey === key) return staticCanvas
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(w * dpr))
  c.height = Math.max(1, Math.round(h * dpr))
  const ctx = c.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  for (const r of rects) drawCard(ctx, r, 1, 0)
  staticCanvas = c
  staticKey = key
  return c
}
function blitStatic(ctx, w, h, dpr, alpha = 1) {
  ctx.globalAlpha = alpha
  ctx.drawImage(ensureStatic(w, h, dpr), 0, 0, w, h)
  ctx.globalAlpha = 1
}
// 内缩描边：小块内缩后无面积就跳过，不产生负宽高/负半径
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
        drawCard(ctx, { ...r, x: r.x + shrink, y: r.y + shrink, w: r.w - shrink * 2, h: r.h - shrink * 2 }, le, 0)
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
    // 静止/hover：贴静态缓存，只重绘 hover 块与选中块（黑底反白）
    blitStatic(ctx, w, h, dpr)
    const sel = rects.find(r => r.item.path === props.selectedPath)
    if (hover && hoverT > 0 && hover !== sel) {
      drawCard(ctx, hover, 1, hoverT * 1.5, 'hover', hoverT)
    }
    if (sel) {
      drawCard(ctx, sel, 1, hover === sel ? hoverT * 1.5 : 0, 'selected')
      if (insetPath(ctx, sel, GAP, RADIUS)) {
        ctx.strokeStyle = (theme || readTheme()).text
        ctx.lineWidth = 1
        ctx.stroke()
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
let themeObs = null
onMounted(() => {
  readTheme()
  relayout()
  startAnim('in', entryAnimDuration(rects.length, 560))
  resizeObs = new ResizeObserver(() => { relayout(); kick() })
  resizeObs.observe(wrapEl.value)
  // 主题切换：失效主题与静态缓存后重绘（与 CoreWall/MetricChart 同做法）
  themeObs = new MutationObserver(() => { theme = null; staticKey = ''; kick() })
  themeObs.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
})
onUnmounted(() => {
  resizeObs?.disconnect()
  themeObs?.disconnect()
  if (raf) cancelAnimationFrame(raf)
})
</script>
<style scoped>
.dt-wrap{position:relative;flex:1;min-height:0;min-width:0}
.dt-canvas{position:absolute;inset:0;width:100%;height:100%;border-radius:8px;
  background:var(--surface-2)}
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
