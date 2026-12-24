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


export function ellipsize(ctx, text, maxW) {
  if (maxW <= 0) return ''
  if (ctx.measureText(text).width <= maxW) return text
  let lo = 0, hi = text.length
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2)
    if (ctx.measureText(text.slice(0, mid) + '…').width <= maxW) lo = mid; else hi = mid - 1
  }
  return lo ? text.slice(0, lo) + '…' : '…'
}
export function resolveColor(c) {
  if (typeof c === 'string' && c.startsWith('var(--')) {
    const name = c.slice(6, -1)
    return getComputedStyle(document.documentElement).getPropertyValue('--' + name).trim() || c
  }
  return c
}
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
  if (typeof v === 'object') return { text: mask(JSON.stringify(v)) }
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

/* 长文本换行：按字符折行（中英文混排），最多 3 行，末行省略 */
export function wrapLines(ctx, text, maxW, maxLines = 3) {
  const lines = []; let cur = ''
  for (const ch of String(text)) {
    if (ch === '\n') { lines.push(cur); cur = ''; if (lines.length >= maxLines) break; continue }
    if (cur && ctx.measureText(cur + ch).width > maxW) {
      lines.push(cur); cur = ch
      if (lines.length >= maxLines) { cur = ''; break }
    } else cur += ch
  }
  if (cur && lines.length < maxLines) lines.push(cur)
  if (lines.length === maxLines && ctx.measureText(lines[maxLines - 1]).width > maxW)
    lines[maxLines - 1] = ellipsize(ctx, lines[maxLines - 1], maxW)
  else if (lines.length === maxLines && String(text).length > lines.join('').length)
    lines[maxLines - 1] = ellipsize(ctx, lines[maxLines - 1] + '…', maxW)
  return lines.length ? lines : ['']
}
