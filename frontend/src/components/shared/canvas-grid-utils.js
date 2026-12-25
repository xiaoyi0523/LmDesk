// CanvasGrid 纯工具：比较/取值、主题变量读取、MDI 字形、文本省略、
// 颜色解析、单元格规格、复选框绘制、长文本换行（由 CanvasGrid.vue 内联拆出）。
import { maskCell } from '../safety/safety.js'
import { loadPrivacy } from '../safety/safety-runtime.js'
import { formatDisplayValue } from './table-ui.js'


export function cmpVal(a, b) {
  if (a == null && b == null) return 0
  if (a == null) return -1
  if (b == null) return 1
  if (typeof a === 'number' && typeof b === 'number') return a - b
  return String(a).localeCompare(String(b), 'zh', { numeric: true })
}
export function rawVal(row, col) {
  if (col.value) return col.value(row)
  return Array.isArray(row) ? row[col.key] : row?.[col.key]
}

export function readTheme(scrollEl) {
  const cs = getComputedStyle(document.documentElement)
  const v = (n, d) => cs.getPropertyValue(n).trim() || d
  const theme = {
    surface: v('--surface', '#fff'), thBg: v('--th-bg', '#F7F7F8'),
    striped: v('--tr-striped', '#F2F3F3'), striped2: v('--tr-striped2', '#F8F9FF'), selBg: v('--selected-list', '#ADC6FF'),
    selFg: v('--selected-font', '#fff'), borderSoft: v('--border-soft', '#EEE'),
    border: v('--border', '#CCC'), text: v('--text', '#111'), text2: v('--text-2', '#333'),
    muted: v('--muted', '#666'), primary: v('--primary', '#3671E8'),
    hover: v('--hover', 'rgba(0,0,0,.04)'), edited: v('--th-edited', '#D4E1F8'),
    danger: v('--danger', '#D84315'), info: v('--info', '#26A69A'),
    treeSel: v('--tree-selected', 'rgba(0,0,0,.15)'),
    inputFocus: v('--input-focus', 'rgba(0,122,255,.5)'),
    cardBg: v('--surface', '#fff'), hoverBg: v('--hover-bg', 'rgba(100,130,180,.10)'),
    inputDisabled: v('--input-disabled', '#D6D6D6'), fontFamily: '',
    rowHighlight: v('--row-highlight', 'rgba(255,193,7,.28)'),
    mono: v('--mono', 'ui-monospace,Menlo,monospace'),
  }
  if (scrollEl) theme.fontFamily = getComputedStyle(scrollEl).fontFamily
  return theme
}

/* ---------- MDI 图标字形（从 mdi-subset.css 的 ::before content 解析，缓存） ---------- */

const glyphCache = {}
export function glyph(name) {
  if (name in glyphCache) return glyphCache[name]
  let ch = ''
  try {
    const i = document.createElement('i')
    i.className = 'mdi ' + name
    i.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none'
    document.body.appendChild(i)
    const content = getComputedStyle(i, '::before').content
    i.remove()
    if (content && content !== 'none') ch = content.replace(/^"|"$/g, '')
  } catch { /* 图标缺失时不画 */ }
  glyphCache[name] = ch
  return ch
}


/* ---------- P07：有界 LRU / 可视列二分 / 文本测量缓存 ---------- */

/** 有界 LRU（Map 插入序即最近使用序）；超上限淘汰最旧，防长会话无界增长。 */
export function createLruCache(max = 1024) {
  const map = new Map()
  return {
    get(key) {
      if (!map.has(key)) return undefined
      const v = map.get(key)
      map.delete(key); map.set(key, v)
      return v
    },
    set(key, v) {
      if (map.has(key)) map.delete(key)
      map.set(key, v)
      while (map.size > max) map.delete(map.keys().next().value)
      return v
    },
    has: (key) => map.has(key),
    clear: () => map.clear(),
    get size() { return map.size },
  }
}

/**
 * 可视列范围（内容坐标二分，colX 为列左缘前缀和、单调不减）：
 * 返回主绘制层应遍历的 [start, end) 列下标，非可视列零遍历。
 * 冻结列（前 lockedCount 列）横滚后由冻结层单独绘制，主层跳过；
 * 未横滚（scrollLeft=0）时冻结列就在原位，主层照常画。
 * 可见判定与旧逐列逻辑一致：x+cw>gutterW 且 x<viewportW（x=colX-scrollLeft）。
 */
export function visibleColRange(colX, colWidths, scrollLeft, viewportW, gutterW, lockedCount = 0) {
  const n = colX.length
  if (!n || viewportW <= 0) return { start: 0, end: 0 }
  const viewLeft = scrollLeft + gutterW // 内容坐标：左缘被 gutter 遮住的列不画
  const viewRight = scrollLeft + viewportW
  // start = 第一个右缘 > viewLeft 的列（右缘序列单调不减，二分下界）
  let lo = 0, hi = n
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (colX[mid] + colWidths[mid] > viewLeft) hi = mid; else lo = mid + 1
  }
  let start = lo
  // end = 第一个左缘 >= viewRight 的列（左缘二分下界）
  lo = start; hi = n
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (colX[mid] >= viewRight) hi = mid; else lo = mid + 1
  }
  const end = lo
  if (scrollLeft > 0 && lockedCount > 0) start = Math.max(start, Math.min(lockedCount, n))
  return { start: Math.min(start, end), end }
}

/** 内容坐标 x 命中的列下标（二分），未命中 -1；替代命中测试逐列线性扫。 */
export function colIndexAt(colX, colWidths, x) {
  let lo = 0, hi = colX.length
  while (lo < hi) { // 第一个左缘 > x 的列，其前一列即候选
    const mid = (lo + hi) >> 1
    if (colX[mid] > x) hi = mid; else lo = mid + 1
  }
  const vi = lo - 1
  return vi >= 0 && x < colX[vi] + colWidths[vi] ? vi : -1
}

const measureCache = createLruCache(4096)
/** measureText 缓存（键含 font+文本）；长文本不入缓存，避免大键驻留。 */
export function measureCached(ctx, text) {
  if (text.length > 512) return ctx.measureText(text).width
  const key = ctx.font + '\0' + text
  let w = measureCache.get(key)
  if (w === undefined) w = measureCache.set(key, ctx.measureText(text).width)
  return w
}

/* 最大 n 使 measure(text.slice(0,n)+suffix) <= maxW。
 * 探针倍增先圈定上界：长字段只量到「装得下」附近，不整串测量。 */
function fitCount(ctx, text, maxW, suffix = '') {
  let lo = 0, probe = 16
  while (probe < text.length && measureCached(ctx, text.slice(0, probe) + suffix) <= maxW) {
    lo = probe; probe *= 2
  }
  let hi = Math.min(text.length, probe)
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2)
    if (measureCached(ctx, text.slice(0, mid) + suffix) <= maxW) lo = mid; else hi = mid - 1
  }
  return lo
}

const ellipsizeCache = createLruCache(2048)
export function ellipsize(ctx, text, maxW) {
  if (maxW <= 0) return ''
  text = String(text)
  const cacheable = text.length <= 512
  const key = cacheable ? ctx.font + '\0' + maxW + '\0' + text : null
  if (key) { const hit = ellipsizeCache.get(key); if (hit !== undefined) return hit }
  let out
  if (fitCount(ctx, text, maxW) >= text.length) out = text
  else {
    const lo = fitCount(ctx, text, maxW, '…')
    out = lo ? text.slice(0, lo) + '…' : '…'
  }
  if (key) ellipsizeCache.set(key, out)
  return out
}
export function resolveColor(c) {
  if (typeof c === 'string' && c.startsWith('var(--')) {
    const name = c.slice(6, -1)
    return getComputedStyle(document.documentElement).getPropertyValue('--' + name).trim() || c
  }
  return c
}
const objTextCache = new WeakMap() // row -> Map(col -> {raw, text})
export function cellSpec(row, col, di, exit = 'screen', ui = null) {
  // SAFE05：表格是用户看自己的数据，屏幕展示不脱敏（雪花 ID/手机号/余额
  // 曾被 screen 出口误伤）；只有复制等真正离开应用的出口才按策略脱敏。
  // 原值不被改写，编辑入口读 rawVal 原值，脱敏值禁存由提交侧拦截。
  // 表格 UI 格式化（千分位/日期/布尔/空标记/NULL 文本）只许 screen 出口，
  // 复制出口永远是原值文本——防数据事故红线。
  const mask = (text) => exit === 'screen' ? text
    : maskCell(col.title || col.key, text, exit, loadPrivacy())
  const screenUi = exit === 'screen' ? ui : null
  if (col.format) {
    const f = col.format(row, di)
    if (f && typeof f === 'object') {
      if (screenUi && f.null) return { ...f, text: screenUi.nullText }
      if (screenUi && 'raw' in f) {
        const t = formatDisplayValue(f.raw, col, screenUi)
        if (t !== null) return { ...f, text: t, muted: f.raw === '' ? true : f.muted }
      }
      return f.text ? { ...f, text: mask(String(f.text)) } : f
    }
    return { text: f == null ? '' : mask(String(f)) }
  }
  const v = rawVal(row, col)
  if (v === null || v === undefined) return { text: screenUi ? screenUi.nullText : 'NULL', null: true }
  if (typeof v === 'boolean') {
    const t = screenUi ? formatDisplayValue(v, col, screenUi) : null
    return { text: t ?? String(v), bool: true, raw: v }
  }
  if (typeof v === 'object') {
    // P07 长字段格式化移出 draw 热路径：screen 出口按 (row,col,原值引用)
    // 缓存 JSON 文本，滚动重绘不再每帧 stringify；原值换引用即失效。
    // 非 screen 出口走脱敏、结果随策略变，不缓存。row 释放后 WeakMap 自动回收。
    if (exit === 'screen' && row && typeof row === 'object') {
      let byCol = objTextCache.get(row)
      if (!byCol) { byCol = new Map(); objTextCache.set(row, byCol) }
      const hit = byCol.get(col)
      if (hit && hit.raw === v) return { text: hit.text }
      const text = JSON.stringify(v)
      byCol.set(col, { raw: v, text })
      return { text }
    }
    return { text: mask(JSON.stringify(v)) }
  }
  if (screenUi) {
    const t = formatDisplayValue(v, col, screenUi)
    if (t !== null) return { text: t, num: typeof v === 'number', raw: v, muted: v === '' }
  }
  return { text: mask(String(v)), num: typeof v === 'number', raw: v }
}
export function drawCheckbox(ctx, cx, cy, state, theme) { // state: 0 空 1 选中 2 半选
  const s = 18, x = cx - s / 2, y = cy - s / 2
  ctx.beginPath(); ctx.roundRect(x, y, s, s, 3)
  if (state) { ctx.fillStyle = theme.primary; ctx.fill(); ctx.strokeStyle = theme.primary }
  else ctx.strokeStyle = 'rgba(128,128,128,.65)'
  ctx.lineWidth = state ? 1 : 2; ctx.stroke()
  ctx.strokeStyle = '#fff'; ctx.lineWidth = 2; ctx.lineCap = 'round'; ctx.lineJoin = 'round'
  ctx.beginPath()
  if (state === 1) { ctx.moveTo(cx - 5, cy); ctx.lineTo(cx - 1.5, cy + 3.5); ctx.lineTo(cx + 5, cy - 4) }
  else if (state === 2) { ctx.moveTo(cx - 4.5, cy); ctx.lineTo(cx + 4.5, cy) }
  ctx.stroke()
}

/* 长文本换行：按字符折行（中英文混排），最多 3 行，末行省略。
 * P07：每行用 fitCount 二分找最大可装前缀（旧版逐字 measureText(cur+ch)
 * 是 O(n²) 测量），结果按 font/宽度/文本进有界 LRU，滚动重绘直接命中。 */
const wrapCache = createLruCache(1024)
export function wrapLines(ctx, text, maxW, maxLines = 3) {
  text = String(text)
  const cacheable = text.length <= 1024
  const key = cacheable ? ctx.font + '\0' + maxW + '\0' + maxLines + '\0' + text : null
  if (key) { const hit = wrapCache.get(key); if (hit) return hit.slice() }
  const lines = []
  let rest = text
  while (lines.length < maxLines && rest.length) {
    const nl = rest.indexOf('\n')
    const seg = nl >= 0 ? rest.slice(0, nl) : rest
    if (!seg) { // 空行（连续换行）
      lines.push(''); rest = rest.slice(1); continue
    }
    const fit = fitCount(ctx, seg, maxW)
    if (fit >= seg.length) {
      lines.push(seg)
      rest = nl >= 0 ? rest.slice(nl + 1) : ''
    } else {
      const take = Math.max(1, fit) // 单字宽于列宽也独占一行（与旧逐字逻辑一致）
      lines.push(seg.slice(0, take))
      rest = seg.slice(take) + (nl >= 0 ? rest.slice(nl) : '')
    }
  }
  if (!lines.length) lines.push('')
  // 末行省略判定与旧版逐字一致（含换行符计入长度差的既有行为）
  if (lines.length === maxLines && measureCached(ctx, lines[maxLines - 1]) > maxW)
    lines[maxLines - 1] = ellipsize(ctx, lines[maxLines - 1], maxW)
  else if (lines.length === maxLines && text.length > lines.join('').length)
    lines[maxLines - 1] = ellipsize(ctx, lines[maxLines - 1] + '…', maxW)
  if (key) wrapCache.set(key, lines.slice())
  return lines
}
