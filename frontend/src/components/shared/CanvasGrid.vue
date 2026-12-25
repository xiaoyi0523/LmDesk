<template>
  <div ref="wrapEl" class="cg-wrap" :class="{ bordered }">
    <div ref="scrollEl" class="cg-scroll" tabindex="0" :title="hoverTitle"
         @scroll="onScroll" @click="onClick" @dblclick="onDblClick"
         @contextmenu.prevent.stop="onContextMenu" @mousemove="onMouseMove" @mouseleave="onMouseLeave"
         @mousedown="onMouseDown" @keydown="onKeyDown">
      <div class="cg-spacer" :style="{ height: totalHeight + 'px', width: totalWidth + 'px' }">
        <canvas ref="canvasEl" class="cg-canvas"></canvas>
      </div>
    </div>
    <!-- 单元格编辑覆盖层（DOM input，位置随滚动/列宽实时对齐） -->
    <input v-if="editing" ref="editEl" v-model="editing.val" class="cg-edit" :style="editStyle"
           :list="columns[editing.c]?.editList ? 'cg-edit-list' : undefined"
           :placeholder="columns[editing.c]?.editPlaceholder || ''"
           spellcheck="false" @click.stop @mousedown.stop @contextmenu.stop
           @keydown.enter.prevent="commitEdit(true)" @keydown.esc.prevent="cancelEdit"
           @keydown.tab.prevent="commitEdit(true, $event.shiftKey ? -1 : 1)" @blur="commitEdit(true)">
    <datalist v-if="editing && columns[editing.c]?.editList" id="cg-edit-list">
      <option v-for="o in columns[editing.c].editList" :key="o.value ?? o" :value="o.value ?? o" :label="o.label || ''" />
    </datalist>
    <!-- 草稿/新增行：整行 DOM input 覆盖层（表数据页 addRow/cloneRow） -->
    <template v-if="inputRow && inputRowVisible">
      <input v-for="{ col: c, ci } in visCols" :key="'in-' + ci" class="cg-edit cg-draft-input"
             :style="inputCellStyle(ci)" :value="inputRow.values[ci] ?? ''"
             :placeholder="inputRow.placeholders?.[ci] || c.title" spellcheck="false"
             @click.stop @mousedown.stop @contextmenu.stop
             @input="emit('input-row-change', ci, $event.target.value)">
    </template>
    <div v-if="!rows.length" class="cg-empty" :style="{ top: headerH + 'px' }">{{ emptyText }}</div>
  </div>
</template>

<script setup>
/*
 * CanvasGrid —— Canvas 数据网格（对齐参考实现 AdvancedTable 规格）
 * 参考实现 CSS（参考实现拆解包 前端拆解 AdvancedTable-*.css）：
 *   表头高 30px、字号 12px、th-bg 底；斑马纹 tr-striped-bg（偶数行）；
 *   选中 selected-list-bg / selected-font-color；边框 .5px border-light-color；
 *   排序按钮 absolute right:8px top:4px、图标 14px、asc 时 rotateX(180deg)；
 *   列宽拖动线 .line 宽 9px、right:-4px、opacity .3、内线 1px 宽 65% 高；
 *   排序列 th.asc/.desc font-weight:700。
 * 本工程变量映射见 styles/theme.css（--th-bg/--tr-striped/--selected-list/
 * --selected-font/--border-soft/--border），深浅主题均读 CSS 变量绘制。
 *
 * columns: [{ key, title, width?(number|'120px'), minWidth?, sub?(第二行类型/注释),
 *   subSuffix?, sortable?(默认 true), align?, mono?, pad?, bold?,
 *   format?(row,index)=> string | { text,color,muted,bold,mono,underline,indent,
 *     chip:{bg,fg,h?,pad?,mono?}, icons:[{name,color,size}] },
 *   value?(row)=>raw, headerIcons?: [{icon,action,title}] | (col)=>[...] }]
 * rows: 对象数组（按 key 取值）或数组行（key 为列下标数字）。
 * 事件兼容 LmTable：row-click(row,index,event,colIndex) / row-dblclick /
 *   row-contextmenu(row,index,event,colIndex) / selection(indexes)；
 * 另：cell-click / cell-edit({row,index,colIndex,key,value,oldValue}) /
 *   sort({key,dir,colIndex}) / header-action({action,colIndex,column,event}) /
 *   input-row-change(colIndex,value) / copy(text)
 */
import { ref, computed, watch, onMounted, onBeforeUnmount, onActivated, onDeactivated } from 'vue'
import { appSettings, settingBool, onSettingsChange } from '../../api/app-settings.js'
import { cmpVal, rawVal, readTheme, glyph, ellipsize, resolveColor, cellSpec, drawCheckbox, wrapLines, visibleColRange, colIndexAt, measureCached } from './canvas-grid-utils.js'
import { useCanvasGridEdit } from './canvas-grid-edit.js'
import { headerSubText, resolveAlign } from './table-ui.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  columns: { type: Array, required: true },
  rows: { type: Array, default: () => [] },
  selectable: Boolean,                 // 复选框列（34px，同 LmTable）
  rowNumber: Boolean,                  // 行号列
  gutterWidth: { type: Number, default: 38 },
  rowOffset: { type: Number, default: 0 },   // 行号起始偏移（分页）
  headerHeight: { type: Number, default: 0 }, // 0=自动（单行30/双行40）
  rowHeight: { type: Number, default: 30 },
  editable: { type: [Boolean, Function], default: false },
  sortable: { type: Boolean, default: true },
  sortKey: { type: [String, Number], default: undefined }, // 受控排序（外部已排好序时传）
  sortDir: { type: Number, default: 1 },
  sortIconMode: { type: String, default: 'sorted' }, // always|sorted|none
  selectedIndexes: { type: [Array, Set], default: undefined }, // 受控选中（显示行下标）
  activeIndex: { type: Number, default: undefined },
  activeCol: { type: Number, default: undefined },
  cellSelect: Boolean,                 // 单元格选中（表数据页：蓝底单元格+gutter ●）
  bordered: Boolean,                   // 纵向单元格边框 .5px
  fill: { type: Boolean, default: true }, // 总宽不足时撑满视口（参考实现 CanvasTable 余宽均分）
  fitWidth: Boolean, // 总宽超出时等比缩放撑满（参考实现 AdvancedTable table-layout:fixed width:100%）
  emptyText: { type: String, default: $t('暂无数据') },
  editedCells: { type: [Object, Set], default: null }, // {'行:列':任意} 或 Set<'行:列'>，下标为显示行
  deletedRows: { type: [Array, Set], default: null },
  inputRow: { type: Object, default: null }, // { index, values:[], placeholders:[] }
  cellPad: { type: Number, default: 7 }, // 参考实现 CanvasTable 单元格文字 x+7
  headerBg: { type: String, default: 'th' }, // th=--th-bg(AdvancedTable) card=--card-bg(CanvasTable)
  headerDividerInset: { type: Number, default: -1 }, // >=0 时分隔线上下内缩该值(CanvasTable)，-1=AdvancedTable 65%高
  roundRowScroll: { type: Boolean, default: true },
  hideHeader: Boolean,
  copyShortcut: { type: Boolean, default: true }, // 文件列表关掉，Ctrl+C 留给文件复制
  editOnClick: Boolean,                // 单击进入编辑（表设计器字段网格）
  selectionHighlight: { type: Boolean, default: true }, // false=勾选不整行高亮，仅 active 行浅底（Sync 对比）
  extraRow: { type: Boolean, default: true }, // 底部占位行；小表关掉避免多余滚动条
  highlightRows: { type: [Array, Set], default: null }, // 显示行下标高亮（行高亮）
  lockedCols: { type: Number, default: 0 }, // 左侧冻结列数（列锁定，横滚不移）
  stripeMode: { type: String, default: 'odd' }, // odd=下标奇数(Advanced/Canvas) third=每3行(SimpleDataTable nth-child(3n)/6n) // 参考实现滚动按行高取整
  rowDrag: Boolean, // 行拖出（文件列表）；Shift 仍走框选
  tableUi: { type: Object, default: null }, // 表格 UI 自定义（数据类表格传入，见 table-ui.js）
  hiddenKeys: { type: Array, default: () => [] }, // 隐藏列（列 title 或 key，事件下标仍为原列下标）
  initialWidths: { type: Object, default: null }, // 列宽记忆 {列名: px}
})
const emit = defineEmits(['row-click', 'row-dblclick', 'row-contextmenu', 'selection',
  'cell-click', 'cell-edit', 'sort', 'header-action', 'header-contextmenu',
  'input-row-change', 'copy', 'keydown', 'blank-click', 'row-drag-start', 'widths-change'])

const wrapEl = ref(null), scrollEl = ref(null), canvasEl = ref(null), editEl = ref(null)
const viewportW = ref(0), viewportH = ref(0)
const scrollTop = ref(0), scrollLeft = ref(0)
const hoverRow = ref(-1), hoverCol = ref(-1), hoverTitle = ref('')
const internalSel = ref(new Set())
const internalActive = ref({ r: -1, c: 0 })
const anchor = ref(-1)
const editing = ref(null) // {r,c,val,old}
const userWidths = ref({}) // key -> px（拖动后）
const internalSort = ref({ key: undefined, dir: 1 })
const cursorResize = ref(false)
const rightSel = ref(-1) // 右键行描边（参考实现 right-selected）

/* 表格 UI 自定义有效值：传了 tableUi 的数据类表格读设置，其余保持 prop 写死 */
const ui = computed(() => props.tableUi)
const effRowHeight = computed(() => {
  const base = ui.value ? ui.value.rowHeight : props.rowHeight
  return ui.value?.wrapText ? Math.max(base, (ui.value.fontSize || 12) * 3 + 14) : base
})
const effBordered = computed(() => ui.value ? ui.value.vDivider : props.bordered)
const effStripe = computed(() => ui.value ? ui.value.stripe : props.stripeMode)
const effRowNumber = computed(() => ui.value ? ui.value.rowNumber : props.rowNumber)
const effRowDivider = computed(() => ui.value ? ui.value.hDivider : true)
const subTextOf = (col) => headerSubText(col, ui.value)
/* 可见列：隐藏列不参与布局，但 ci 始终是原列下标（编辑/筛选/锁定映射不乱） */
const visCols = computed(() => {
  const hidden = new Set((props.hiddenKeys || []).map(String))
  const list = props.columns.map((col, ci) => ({ col, ci }))
    .filter(({ col }) => !hidden.has(String(col.title)) && !hidden.has(String(col.key)))
  return list.length ? list : props.columns.map((col, ci) => ({ col, ci }))
})
const viOfCi = computed(() => { const m = {}; visCols.value.forEach(({ ci }, vi) => { m[ci] = vi }); return m })
const headerH = computed(() => props.hideHeader ? 0 : (props.headerHeight || (visCols.value.some(({ col }) => subTextOf(col)) ? 40 : 30)))
const checkW = computed(() => props.selectable ? 34 : 0)
const gutterW = computed(() => checkW.value + (effRowNumber.value ? props.gutterWidth : 0))
const sortState = computed(() => props.sortKey !== undefined
  ? { key: props.sortKey, dir: props.sortDir } : internalSort.value)
const controlledSort = computed(() => props.sortKey !== undefined)

/* 显示行：内部排序时重排并保留原下标；受控排序/不排序时原样 */
const display = computed(() => {
  const list = props.rows.map((row, i) => ({ row, i }))
  const { key, dir } = internalSort.value
  if (!controlledSort.value && props.sortable && key !== undefined) {
    const col = props.columns.find(c => c.key === key)
    // decorate-sort：排序键每行只取一次（col.value 可能不便宜），不进比较器反复算
    if (col) {
      const keyed = list.map(w => ({ w, k: rawVal(w.row, col) }))
      keyed.sort((a, b) => cmpVal(a.k, b.k) * dir)
      return keyed.map(x => x.w)
    }
  }
  return list
})

const baseWidths = computed(() => visCols.value.map(({ col: c }) => {
  const w = userWidths.value[c.key] ?? c.width
  if (typeof w === 'number') return w
  if (typeof w === 'string' && w.endsWith('px')) return parseFloat(w)
  return null // flex
}))
const colWidths = computed(() => {
  const base = baseWidths.value.map(w => w ?? 120) // 参考实现 CanvasTable 列宽默认 120
  const total = gutterW.value + base.reduce((a, b) => a + b, 0)
  const avail = viewportW.value
  if (props.fitWidth && avail && total > avail) {
    const k = (avail - gutterW.value) / (total - gutterW.value)
    return base.map(w => Math.max(36, w * k))
  }
  if (!props.fill || !avail || total >= avail) return base
  const extra = avail - total
  // 参考实现 CanvasTable：余宽平均分给每一列
  const each = extra / base.length
  return base.map(w => w + each)
})
const colX = computed(() => { // 内容坐标（含 gutter）
  const xs = []; let x = gutterW.value
  for (const w of colWidths.value) { xs.push(x); x += w }
  return xs
})
const totalWidth = computed(() => Math.max(viewportW.value, gutterW.value + colWidths.value.reduce((a, b) => a + b, 0)))
const totalHeight = computed(() => headerH.value + (display.value.length + (props.extraRow ? 1 : 0)) * effRowHeight.value) // 参考实现多留一行占位

const selectedSet = computed(() => props.selectedIndexes !== undefined
  ? new Set(props.selectedIndexes) : internalSel.value)
const active = computed(() => ({
  r: props.activeIndex !== undefined ? props.activeIndex : internalActive.value.r,
  c: props.activeCol !== undefined ? props.activeCol : internalActive.value.c,
}))
const deletedSet = computed(() => new Set(props.deletedRows || []))
const highlightSet = computed(() => new Set(props.highlightRows || []))
const lockedCount = computed(() => visCols.value.filter(({ ci }) => ci < (props.lockedCols || 0)).length)
const lockEdge = computed(() => lockedCount.value
  ? colX.value[lockedCount.value - 1] + colWidths.value[lockedCount.value - 1] : gutterW.value)
const colPos = (ci) => { const vi = viOfCi.value[ci]; return vi === undefined ? null
  : { x: colX.value[vi], w: colWidths.value[vi], locked: vi < lockedCount.value } }
function isEdited(r, c) {
  const e = props.editedCells; if (!e) return false
  const k = r + ':' + c
  return e instanceof Set ? e.has(k) : e[k] !== undefined
}

/* ---------- 主题变量 ---------- */
let theme = {}
const applyTheme = () => { theme = readTheme(scrollEl.value) }
/* ---------- 绘制 ---------- */
const bodyFontSize = () => parseFloat(appSettings['database/查询/结果集字体大小']) || 12
const fontOf = (weight = '', size = 12) => `${weight}${size}px ${theme.fontFamily || 'Roboto,"NotoSansSC","PingFang SC","Microsoft YaHei",sans-serif'}`
let rafId = 0, drawCount = 0, drawMsTotal = 0, drawMsLast = 0, visibleRows = 0
let headerZones = [] // {x,w,ci,action}
const snapTop = v => props.roundRowScroll ? v - (v % effRowHeight.value) : v
/* P07 相同滚动位置不重绘：drawDirty 由一切非滚动变更（数据/主题/尺寸/
 * hover/选中…）经 scheduleDraw() 置位；纯滚动事件只在吸附后位置真变了
 * 或有脏标记时才排帧，scroll 事件连发同位置直接丢弃。 */
let drawDirty = true, lastDrawnSt = null, lastDrawnSl = null
function scheduleDraw() {
  drawDirty = true
  if (!rafId) rafId = requestAnimationFrame(() => { rafId = 0; draw() })
}
function scheduleScrollDraw() {
  const el = scrollEl.value; if (!el) return
  if (!drawDirty && snapTop(el.scrollTop) === lastDrawnSt && el.scrollLeft === lastDrawnSl) return
  if (!rafId) rafId = requestAnimationFrame(() => { rafId = 0; draw() })
}

function draw() {
  const el = scrollEl.value, cv = canvasEl.value
  if (!el || !cv) return
  const t0 = performance.now()
  const w = el.clientWidth, h = el.clientHeight
  if (!w || !h) return // 隐藏中：保留 drawDirty，激活/尺寸恢复时再绘
  drawDirty = false
  if (viewportW.value !== w) viewportW.value = w
  if (viewportH.value !== h) viewportH.value = h
  const dpr = window.devicePixelRatio || 1
  if (cv.width !== Math.round(w * dpr) || cv.height !== Math.round(h * dpr)) {
    cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr)
    cv.style.width = w + 'px'; cv.style.height = h + 'px'
  }
  const ctx = cv.getContext('2d')
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  const st = snapTop(el.scrollTop), sl = el.scrollLeft
  lastDrawnSt = st; lastDrawnSl = sl
  /* P07 二维裁剪：colX 前缀和二分可视列范围，行/表头只遍历可视列，
   * 非可视列零遍历（旧版每可视行扫全部列再逐个判 x）。冻结列横滚后
   * 由 paintLocked 单独画，主层范围已将其排除。 */
  const colRange = visibleColRange(colX.value, colWidths.value, sl, w, gutterW.value, lockedCount.value)
  const hh = headerH.value, rh = effRowHeight.value
  const rows = display.value, sel = selectedSet.value, act = active.value
  ctx.fillStyle = theme.surface; ctx.fillRect(0, 0, w, h)
  ctx.textBaseline = 'middle'

  const start = Math.max(0, Math.floor(st / rh))
  const end = Math.min(rows.length, start + Math.ceil((h - hh) / rh) + 2)
  visibleRows = Math.max(0, end - start)

  for (let di = start; di < end; di++) {
    const { row } = rows[di]
    const y = hh + di * rh - st
    if (y + rh < hh || y > h) continue
    const isSel = sel.has(di) && props.selectionHighlight
    // 行底色：选中 > 斑马（偶数行 nth-child(2n) 即下标奇数）> hover 叠加
    if (isSel && !props.cellSelect) { ctx.fillStyle = theme.selBg; ctx.fillRect(0, y, w, rh) }
    else if (!props.selectionHighlight && act.r === di) { ctx.fillStyle = theme.treeSel; ctx.fillRect(0, y, w, rh) }
    else if (effStripe.value !== 'none' && (effStripe.value === 'third' ? di % 3 === 2 : di % 2 === 1)) {
      ctx.fillStyle = effStripe.value === 'third' && di % 6 === 5 ? theme.striped2 : theme.striped
      ctx.fillRect(0, y, w, rh)
    }
    if (hoverRow.value === di && !isSel) { ctx.fillStyle = theme.hoverBg; ctx.fillRect(0, y, w, rh) }
    if (highlightSet.value.has(di) && !(isSel && !props.cellSelect)) { ctx.fillStyle = theme.rowHighlight; ctx.fillRect(0, y, w, rh) }
    const deleted = deletedSet.value.has(di)
    if (rightSel.value === di) { // 参考实现 right-selected：选中虚线/未选中实线描边
      ctx.save(); ctx.strokeStyle = theme.borderSoft; ctx.setLineDash(isSel ? [2, 2] : [])
      ctx.strokeRect(.5, y + .5, Math.max(0, w - 1), rh - 1); ctx.restore()
    }

    // gutter：复选框 / 行号
    if (gutterW.value) {
      ctx.fillStyle = theme.thBg; ctx.fillRect(0, y, gutterW.value, rh)
      if (effRowNumber.value && act.r === di) { ctx.fillStyle = theme.inputDisabled; ctx.fillRect(checkW.value, y, props.gutterWidth, rh) }
      if (props.selectable) drawCheckbox(ctx, checkW.value / 2, y + rh / 2, sel.has(di) ? 1 : 0, theme)
      if (effRowNumber.value) {
        ctx.font = '11px ' + fontOf().slice(5); ctx.textAlign = 'center'
        ctx.fillStyle = act.r === di ? theme.text : theme.muted
        ctx.fillText(act.r === di ? '●' : String(props.rowOffset + di + 1),
          checkW.value + props.gutterWidth / 2, y + rh / 2 + (act.r === di ? -1 : 0))
        ctx.textAlign = 'left'
      }
      ctx.fillStyle = theme.borderSoft; ctx.fillRect(gutterW.value - .5, y, .5, rh)
    }

    for (let vi = colRange.start; vi < colRange.end; vi++) {
      const { col, ci } = visCols.value[vi]
      const x = colX.value[vi] - sl, cw = colWidths.value[vi]
      const spec = cellSpec(row, col, di, 'screen', ui.value)
      const isActiveCell = props.cellSelect && act.r === di && act.c === ci
      if (isActiveCell) { ctx.fillStyle = theme.selBg; ctx.fillRect(x, y, cw, rh) }
      else if (isEdited(di, ci)) { ctx.fillStyle = theme.edited; ctx.fillRect(x, y, cw, rh) }
      else if (spec.bg && !(isSel && !props.cellSelect)) { ctx.fillStyle = spec.bg; ctx.fillRect(x, y, cw, rh) }
      if (effBordered.value) { ctx.fillStyle = theme.borderSoft; ctx.fillRect(Math.round(x + cw) + .5, y, 1, rh) }

      const pad = col.pad ?? props.cellPad
      let tx = x + pad + (spec.indent || 0)
      const maxRight = x + cw - pad
      ctx.save(); ctx.beginPath(); ctx.rect(Math.max(x, gutterW.value), y, cw, rh); ctx.clip()
      for (const ic of spec.icons || []) {
        if (ic.hoverOnly && hoverRow.value !== di) continue
        const g = glyph(ic.name); if (!g) continue
        const size = ic.size || 15
        ctx.font = size + 'px "Material Design Icons"'
        ctx.fillStyle = isSel && !props.cellSelect ? theme.selFg : (ic.color || theme.muted)
        ctx.fillText(g, tx, y + rh / 2)
        tx += size + 5
      }
      const mono = ui.value ? ui.value.mono : (spec.mono ?? col.mono)
      const bold = spec.bold || col.bold || spec.null
      const italic = spec.null && (ui.value ? ui.value.nullItalic : settingBool('database/查询/NULL 显示为斜体')) ? 'italic ' : ''
      ctx.font = mono ? italic + (bold ? '700 ' : '') + bodyFontSize() + 'px ' + theme.mono : fontOf(italic + (bold ? '700 ' : 'normal '), bodyFontSize())
      let color = resolveColor(spec.color) || (spec.null ? theme.inputDisabled : spec.bool ? theme.info
        : spec.muted ? theme.muted : theme.text)
      if (isActiveCell) color = theme.selFg
      else if (isSel && !props.cellSelect) color = theme.selFg
      else if (deleted) color = theme.danger
      const text = spec.text ?? ''
      if (spec.chip) {
        const chipH = spec.chip.h || 20, chipPad = spec.chip.pad ?? 8
        ctx.font = '11px ' + (spec.chip.mono === false ? fontOf().slice(5) : theme.mono)
        const tw = measureCached(ctx, text)
        const chipW = Math.min(tw + chipPad * 2, cw - pad * 2)
        ctx.fillStyle = resolveColor(spec.chip.bg)
        ctx.beginPath(); ctx.roundRect(tx, y + (rh - chipH) / 2, chipW, chipH, 4); ctx.fill()
        ctx.fillStyle = resolveColor(spec.chip.fg)
        ctx.fillText(ellipsize(ctx, text, chipW - chipPad * 2), tx + chipPad, y + rh / 2)
      } else if (text && ui.value?.wrapText) {
        ctx.fillStyle = color
        const lines = wrapLines(ctx, text, maxRight - tx)
        const lh = (ui.value.fontSize || 12) + 4
        lines.forEach((ln, li) => ctx.fillText(ln, tx, y + rh / 2 + (li - (lines.length - 1) / 2) * lh))
      } else if (text) {
        const align = resolveAlign(col, spec, ui.value)
        const shown = ellipsize(ctx, text, maxRight - tx)
        ctx.fillStyle = color
        let drawX = tx
        if (align === 'right') drawX = maxRight - measureCached(ctx, shown)
        else if (align === 'center') drawX = x + (cw - measureCached(ctx, shown)) / 2
        ctx.fillText(shown, drawX, y + rh / 2)
        if (spec.underline) {
          const uw = measureCached(ctx, shown)
          ctx.fillRect(drawX, y + rh / 2 + 8, uw, 1)
        }
        if (deleted) ctx.fillRect(drawX, y + rh / 2, measureCached(ctx, shown), 1)
      }
      ctx.restore()
    }
    // 行底边框 .5px（横向分割线开关）
    if (effRowDivider.value) { ctx.fillStyle = theme.borderSoft; ctx.fillRect(0, Math.round(y + rh) + .5, w, 1) }
  }

  /* 表头（sticky） */
  headerZones = []
  ctx.fillStyle = props.headerBg === 'card' ? theme.cardBg : theme.thBg; ctx.fillRect(0, 0, w, hh)
  if (gutterW.value) {
    if (props.selectable) {
      const n = sel.size
      drawCheckbox(ctx, checkW.value / 2, hh / 2, n === 0 ? 0 : n >= rows.length && rows.length ? 1 : 2, theme)
    }
    ctx.fillStyle = theme.borderSoft; ctx.fillRect(gutterW.value - .5, 0, .5, hh)
  }
  const { key: sk, dir: sd } = sortState.value
  for (let vi = colRange.start; vi < colRange.end; vi++) {
    const { col, ci } = visCols.value[vi]
    const x = colX.value[vi] - sl, cw = colWidths.value[vi]
    const isSorted = sk !== undefined && col.key === sk
    const pad = col.pad ?? props.cellPad
    const tools = typeof col.headerIcons === 'function' ? col.headerIcons(col) : (col.headerIcons || [])
    const toolW = tools.length * 20
    const showSort = props.sortable && col.sortable !== false && !tools.length &&
      (props.sortIconMode === 'always' || (props.sortIconMode === 'sorted' && (isSorted || hoverCol.value === ci)))
    const reserve = toolW + (showSort ? 22 : 0) // 参考实现表头文字预留 22
    ctx.save(); ctx.beginPath(); ctx.rect(Math.max(x, gutterW.value), 0, cw, hh); ctx.clip()
    ctx.font = fontOf(isSorted ? '700 ' : props.headerBg === 'card' ? '600 ' : '400 ') // Canvas表头600 / Advanced表头400
    ctx.fillStyle = isSorted ? theme.text : theme.text2
    const subText = subTextOf(col)
    const titleY = subText ? 13 : hh / 2
    ctx.fillText(ellipsize(ctx, String(col.title ?? ''), cw - pad * 2 - reserve), x + pad, titleY)
    if (subText) {
      ctx.font = '10px ' + fontOf().slice(5); ctx.fillStyle = theme.muted
      ctx.fillText(ellipsize(ctx, subText, cw - pad * 2), x + pad, 29)
    }
    // 表头工具图标（筛选/排序等）
    tools.forEach((t, ti) => {
      const ix = x + cw - 5 - (tools.length - ti) * 20 + 2 // 参考实现 sort right:5 / filter right:25
      const g = glyph(t.icon)
      if (g) {
        ctx.font = '13px "Material Design Icons"'
        ctx.fillStyle = t.active ? theme.text : theme.muted
        ctx.fillText(g, ix, titleY)
      }
      headerZones.push({ x: ix - 2, w: 20, ci, action: t.action, title: t.title })
    })
    // 排序箭头：参考实现 right:8px、图标 14px；asc 上箭头 / desc 下箭头，未排序 unfold
    if (showSort) {
      const g = glyph(isSorted ? (sd > 0 ? 'mdi-chevron-up' : 'mdi-chevron-down') : 'mdi-unfold-more-horizontal')
      if (g) {
        const isCanvas = props.headerBg === 'card'
        ctx.font = (isCanvas ? 16 : 14) + 'px "Material Design Icons"' // Canvas 16px距右17 / Advanced 14px right:8
        ctx.fillStyle = isSorted ? theme.text : theme.muted
        ctx.fillText(g, x + cw - (isCanvas ? 17 : 22), hh / 2)
      }
    }
    ctx.restore()
    // 列分隔线：参考实现 .line 内线 1px、65% 高、opacity .3；hover 拖动区时整高
    const lx = Math.round(x + cw) + .5
    if (lx > gutterW.value && lx < w) {
      ctx.strokeStyle = theme.borderSoft; ctx.lineWidth = 1; ctx.beginPath()
      if (props.headerDividerInset >= 0) { // CanvasTable：分隔线内缩 headerDividerInset
        const ins = Math.min(hh / 2, props.headerDividerInset)
        ctx.moveTo(lx, ins); ctx.lineTo(lx, hh - ins)
      } else { // AdvancedTable .line div：1px、65% 高、opacity .3、margin-top 35%
        ctx.globalAlpha = .3; ctx.strokeStyle = theme.border
        ctx.moveTo(lx, hh * .35); ctx.lineTo(lx, hh * .35 + hh * .65)
      }
      ctx.stroke(); ctx.globalAlpha = 1
    }
  }
  ctx.fillStyle = theme.borderSoft; ctx.fillRect(0, hh - .5, w, .5)
  // 左右边框 .5px（参考实现 container border-left/right）
  ctx.fillRect(0, 0, .5, h); ctx.fillRect(w - .5, 0, .5, h)

  if (lockedCount.value && sl > 0) paintLocked(ctx, w, h, st, hh, rh, rows, sel, act, start, end)
  drawCount++; drawMsLast = performance.now() - t0; drawMsTotal += drawMsLast
}

/* 列锁定冻结层：横滚后在原位重绘左侧锁定列（行+表头），右缘投影分隔 */
function paintLocked(ctx, w, h, st, hh, rh, rows, sel, act, start, end) {
  const edge = lockEdge.value
  for (let di = start; di < end; di++) {
    const { row } = rows[di]
    const y = hh + di * rh - st
    if (y + rh < hh || y > h) continue
    const isSel = sel.has(di) && props.selectionHighlight
    ctx.fillStyle = theme.surface; ctx.fillRect(gutterW.value, y, edge - gutterW.value, rh)
    if (isSel && !props.cellSelect) { ctx.fillStyle = theme.selBg; ctx.fillRect(gutterW.value, y, edge - gutterW.value, rh) }
    else if (effStripe.value !== 'none' && (effStripe.value === 'third' ? di % 3 === 2 : di % 2 === 1)) {
      ctx.fillStyle = effStripe.value === 'third' && di % 6 === 5 ? theme.striped2 : theme.striped
      ctx.fillRect(gutterW.value, y, edge - gutterW.value, rh)
    }
    if (highlightSet.value.has(di) && !(isSel && !props.cellSelect)) { ctx.fillStyle = theme.rowHighlight; ctx.fillRect(gutterW.value, y, edge - gutterW.value, rh) }
    const deleted = deletedSet.value.has(di)
    for (let vi = 0; vi < lockedCount.value; vi++) {
      const { col, ci } = visCols.value[vi]
      const x = colX.value[vi], cw = colWidths.value[vi]
      const spec = cellSpec(row, col, di, 'screen', ui.value)
      const isActiveCell = props.cellSelect && act.r === di && act.c === ci
      if (isActiveCell) { ctx.fillStyle = theme.selBg; ctx.fillRect(x, y, cw, rh) }
      else if (isEdited(di, ci)) { ctx.fillStyle = theme.edited; ctx.fillRect(x, y, cw, rh) }
      else if (spec.bg && !(isSel && !props.cellSelect)) { ctx.fillStyle = spec.bg; ctx.fillRect(x, y, cw, rh) }
      if (effBordered.value) { ctx.fillStyle = theme.borderSoft; ctx.fillRect(Math.round(x + cw) + .5, y, 1, rh) }
      const pad = col.pad ?? props.cellPad
      let tx = x + pad + (spec.indent || 0)
      ctx.save(); ctx.beginPath(); ctx.rect(x, y, cw, rh); ctx.clip()
      for (const ic of spec.icons || []) {
        const g = glyph(ic.name); if (!g) continue
        const size = ic.size || 15
        ctx.font = size + 'px "Material Design Icons"'
        ctx.fillStyle = isSel && !props.cellSelect ? theme.selFg : (ic.color || theme.muted)
        ctx.fillText(g, tx, y + rh / 2); tx += size + 5
      }
      const mono = ui.value ? ui.value.mono : (spec.mono ?? col.mono), bold = spec.bold || col.bold || spec.null
      ctx.font = mono ? (bold ? '700 ' : '') + bodyFontSize() + 'px ' + theme.mono
        : fontOf(bold ? '700 ' : 'normal ', bodyFontSize())
      let color = resolveColor(spec.color) || (spec.null ? theme.inputDisabled
        : spec.muted ? theme.muted : theme.text)
      if (isActiveCell || (isSel && !props.cellSelect)) color = theme.selFg
      else if (deleted) color = theme.danger
      const text = spec.text ?? ''
      if (text && !spec.chip && ui.value?.wrapText) {
        ctx.fillStyle = color
        const lines = wrapLines(ctx, text, x + cw - pad - tx)
        const lh = (ui.value.fontSize || 12) + 4
        lines.forEach((ln, li) => ctx.fillText(ln, tx, y + rh / 2 + (li - (lines.length - 1) / 2) * lh))
      } else if (text && !spec.chip) {
        ctx.fillStyle = color
        const align = resolveAlign(col, spec, ui.value)
        const shown = ellipsize(ctx, text, x + cw - pad - tx)
        const drawX = align === 'right' ? x + cw - pad - measureCached(ctx, shown) : tx
        ctx.fillText(shown, drawX, y + rh / 2)
      } else if (text && spec.chip) {
        const chipH = spec.chip.h || 20, chipPad = spec.chip.pad ?? 8
        ctx.font = '11px ' + theme.mono
        const chipW = Math.min(measureCached(ctx, text) + chipPad * 2, cw - pad * 2)
        ctx.fillStyle = resolveColor(spec.chip.bg)
        ctx.beginPath(); ctx.roundRect(tx, y + (rh - chipH) / 2, chipW, chipH, 4); ctx.fill()
        ctx.fillStyle = resolveColor(spec.chip.fg)
        ctx.fillText(ellipsize(ctx, text, chipW - chipPad * 2), tx + chipPad, y + rh / 2)
      }
      ctx.restore()
    }
    if (effRowDivider.value) { ctx.fillStyle = theme.borderSoft; ctx.fillRect(gutterW.value, Math.round(y + rh) + .5, edge - gutterW.value, 1) }
  }
  if (hh > 0) {
    ctx.fillStyle = props.headerBg === 'card' ? theme.cardBg : theme.thBg
    ctx.fillRect(gutterW.value, 0, edge - gutterW.value, hh)
    const { key: sk } = sortState.value
    for (let vi = 0; vi < lockedCount.value; vi++) {
      const { col, ci } = visCols.value[vi]
      const x = colX.value[vi], cw = colWidths.value[vi]
      const pad = col.pad ?? props.cellPad
      const tools = typeof col.headerIcons === 'function' ? col.headerIcons(col) : (col.headerIcons || [])
      ctx.save(); ctx.beginPath(); ctx.rect(x, 0, cw, hh); ctx.clip()
      ctx.font = fontOf(sk !== undefined && col.key === sk ? '700 ' : props.headerBg === 'card' ? '600 ' : '400 ')
      ctx.fillStyle = theme.text2
      const subText = subTextOf(col)
      const titleY = subText ? 13 : hh / 2
      ctx.fillText(ellipsize(ctx, String(col.title ?? ''), cw - pad * 2 - Math.max(22, tools.length * 20)), x + pad, titleY)
      if (subText) {
        ctx.font = '10px ' + fontOf().slice(5); ctx.fillStyle = theme.muted
        ctx.fillText(ellipsize(ctx, subText, cw - pad * 2), x + pad, 29)
      }
      // 冻结列表头工具：主层已跳过冻结列，图标与点击区在此承接（位置固定不随横滚）
      tools.forEach((t, ti) => {
        const ix = x + cw - 5 - (tools.length - ti) * 20 + 2
        const g = glyph(t.icon)
        if (g) {
          ctx.font = '13px "Material Design Icons"'
          ctx.fillStyle = t.active ? theme.text : theme.muted
          ctx.fillText(g, ix, titleY)
        }
        headerZones.push({ x: ix - 2, w: 20, ci, action: t.action, title: t.title })
      })
      ctx.restore()
    }
    ctx.fillStyle = theme.borderSoft; ctx.fillRect(gutterW.value, hh - .5, edge - gutterW.value, .5)
  }
  ctx.fillStyle = 'rgba(0,0,0,.14)'; ctx.fillRect(edge, 0, 3, h)
  ctx.fillStyle = theme.border; ctx.fillRect(edge - .5, 0, .5, h)
}

/* ---------- 命中测试 ---------- */
function pos(e) {
  const rect = scrollEl.value.getBoundingClientRect()
  return { x: e.clientX - rect.left, y: e.clientY - rect.top }
}
function hit(e) {
  const { x, y } = pos(e)
  const sl = scrollEl.value.scrollLeft, st = snapTop(scrollEl.value.scrollTop)
  const inHeader = y < headerH.value
  const di = inHeader ? -1 : Math.floor((y - headerH.value + st) / effRowHeight.value)
  const cx = (lockedCount.value && x < lockEdge.value) ? x : x + sl
  const vi = colIndexAt(colX.value, colWidths.value, cx)
  const ci = vi >= 0 ? visCols.value[vi].ci : -1
  return { x, y, di, ci, inHeader, inGutter: x < gutterW.value, inCheck: props.selectable && x < checkW.value }
}
function resizeColAt(e) {
  const { x, y } = pos(e)
  if (y >= headerH.value) return -1
  const cx = (lockedCount.value && x < lockEdge.value) ? x : x + scrollEl.value.scrollLeft
  // 只需查命中列与前一列的右缘（二分定位），9px 拖动区语义不变
  let at = colIndexAt(colX.value, colWidths.value, cx)
  if (at < 0 && colX.value.length && cx >= colX.value[colX.value.length - 1]) at = colX.value.length - 1
  for (const vi of [at, at - 1, at + 1])
    if (vi >= 0 && vi < visCols.value.length &&
        Math.abs(cx - (colX.value[vi] + colWidths.value[vi])) <= 4) return visCols.value[vi].ci
  return -1
}

/* ---------- 选择 ---------- */
function setSelection(set, actR, actC) {
  internalSel.value = new Set(set)
  if (actR !== undefined) internalActive.value = { r: actR, c: actC ?? internalActive.value.c }
  emit('selection', [...internalSel.value].sort((a, b) => a - b))
  scheduleDraw()
}
function pick(di, ci, e) {
  const n = display.value.length
  if (di < 0 || di >= n) return
  let set
  if (e?.shiftKey && anchor.value >= 0) {
    set = new Set()
    for (let i = Math.min(anchor.value, di); i <= Math.max(anchor.value, di); i++) set.add(i)
  } else if (e?.ctrlKey || e?.metaKey) {
    set = new Set(selectedSet.value)
    set.has(di) ? set.delete(di) : set.add(di)
    anchor.value = di
  } else { set = new Set([di]); anchor.value = di }
  setSelection(set, di, ci >= 0 ? ci : internalActive.value.c)
}

/* ---------- 事件 ---------- */
function onScroll() {
  scrollTop.value = scrollEl.value.scrollTop
  scrollLeft.value = scrollEl.value.scrollLeft
  scheduleScrollDraw() // 同吸附位置且无脏标记时不重绘
}
function onClick(e) {
  if (dragMoved) { dragMoved = false; return }
  rightSel.value = -1
  scrollEl.value.focus({ preventScroll: true })
  const h = hit(e)
  if (h.inHeader) {
    if (h.inCheck) { // 全选/取消
      const all = selectedSet.value.size >= display.value.length && display.value.length
      setSelection(all ? new Set() : new Set(display.value.map((_, i) => i)))
      return
    }
    const zone = headerZones.find(z => h.x >= z.x && h.x < z.x + z.w)
    if (zone) { emit('header-action', { action: zone.action, colIndex: zone.ci, column: props.columns[zone.ci], event: e }); return }
    if (resizeColAt(e) >= 0) return
    if (props.sortable && h.ci >= 0 && props.columns[h.ci].sortable !== false) {
      const col = props.columns[h.ci]
      const dir = sortState.value.key === col.key ? -sortState.value.dir : 1
      if (!controlledSort.value) internalSort.value = { key: col.key, dir }
      emit('sort', { key: col.key, dir, colIndex: h.ci, column: col })
      scheduleDraw()
    }
    return
  }
  if (h.di < 0 || h.di >= display.value.length) {
    // 点在行区域外（底部占位/空白）：取消选中
    if (selectedSet.value.size || active.value.r >= 0) {
      setSelection(new Set(), -1, -1)
      anchor.value = -1
    }
    emit('blank-click', e)
    return
  }
  const { row, i } = display.value[h.di]
  if (h.inCheck) { // 复选框切换（不改变 active 行语义外仍发 row-click 供父级同步）
    const set = new Set(selectedSet.value)
    set.has(h.di) ? set.delete(h.di) : set.add(h.di)
    anchor.value = h.di
    setSelection(set, h.di, internalActive.value.c)
  } else pick(h.di, h.ci, e)
  e._cgInCheck = !!h.inCheck
  e._cgCellX = h.ci >= 0 && colPos(h.ci) ? h.x - (colPos(h.ci).x - (colPos(h.ci).locked ? 0 : scrollEl.value.scrollLeft)) : 0
  emit('cell-click', row, h.di, e, h.ci)
  emit('row-click', row, h.di, e, h.ci)
  if (props.editOnClick && !h.inCheck && isEditable(h.di, h.ci)) startEdit(h.di, h.ci)
  void i
}
function isEditable(di, ci) {
  if (ci < 0) return false
  const col = props.columns[ci]
  if (col.editable === false) return false
  if (typeof props.editable === 'function') return !!props.editable(display.value[di]?.row, col, di, ci)
  return !!props.editable
}
function onDblClick(e) {
  const h = hit(e)
  if (h.inHeader) { // 双击列宽线自适应
    const ci = resizeColAt(e)
    if (ci >= 0) autoFit(ci)
    return
  }
  if (h.di < 0 || h.di >= display.value.length) return
  if (isEditable(h.di, h.ci)) startEdit(h.di, h.ci)
  else emit('row-dblclick', display.value[h.di].row, h.di, e, h.ci)
}
function onContextMenu(e) {
  e.preventDefault()
  const h = hit(e)
  if (h.inHeader) { emit('header-contextmenu', h.ci, e); return }
  if (h.di < 0 || h.di >= display.value.length) {
    emit('row-contextmenu', null, -1, e, h.ci); return
  }
  rightSel.value = h.di
  if (!selectedSet.value.has(h.di)) pick(h.di, h.ci, null)
  else internalActive.value = { r: h.di, c: h.ci >= 0 ? h.ci : internalActive.value.c }
  emit('row-contextmenu', display.value[h.di].row, h.di, e, h.ci)
  scheduleDraw()
}
function onMouseMove(e) {
  if (dragging) return
  const h = hit(e)
  const rc = resizeColAt(e)
  cursorResize.value = rc >= 0
  scrollEl.value.style.cursor = rc >= 0 ? 'ew-resize' : 'default'
  const zone = h.inHeader ? headerZones.find(z => h.x >= z.x && h.x < z.x + z.w) : null
  if (zone?.title) hoverTitle.value = zone.title
  else if (h.inHeader && h.ci >= 0) {
    const col = props.columns[h.ci]
    const bits = [col?.title, col?.subType || col?.sub, col?.subComment, col?.subSuffix].filter(Boolean)
    hoverTitle.value = bits.join('\n')
  } else if (!h.inHeader && h.di >= 0 && h.ci >= 0 && display.value[h.di]) {
    if (hoverRow.value !== h.di || hoverCol.value !== h.ci) {
      const spec = cellSpec(display.value[h.di].row, props.columns[h.ci], h.di, 'copy')
      hoverTitle.value = spec.text && spec.text.length > 24 ? spec.text : ''
    }
  } else hoverTitle.value = ''
  if (hoverRow.value !== h.di || hoverCol.value !== h.ci) {
    hoverRow.value = h.di; hoverCol.value = h.ci; scheduleDraw()
  }
}
function onMouseLeave() { hoverRow.value = -1; hoverCol.value = -1; hoverTitle.value = ''; scheduleDraw() }

/* 列宽记忆：按列名存（表结构变更对不上的列回退估算宽度） */
function widthsByTitle() {
  const out = {}
  for (const { col } of visCols.value)
    if (userWidths.value[col.key] !== undefined) out[col.title] = Math.round(userWidths.value[col.key])
  return out
}
function applyInitialWidths() {
  const init = props.initialWidths || {}
  const next = {}
  for (const col of props.columns)
    if (init[col.title] !== undefined) next[col.key] = init[col.title]
  userWidths.value = next
}
/* 列宽拖动 */
let dragging = null, dragMoved = false
function onMouseDown(e) {
  const ci = resizeColAt(e)
  if (ci < 0) { startDragSelect(e); return }
  e.preventDefault()
  dragging = { ci, startX: e.clientX, startW: colWidths.value[viOfCi.value[ci]] }
  const move = ev => {
    const col = props.columns[dragging.ci]
    const min = col.minWidth || 40
    userWidths.value = { ...userWidths.value, [col.key]: Math.max(min, dragging.startW + ev.clientX - dragging.startX) }
    scheduleDraw()
  }
  const up = () => {
    dragging = null
    removeEventListener('mousemove', move); removeEventListener('mouseup', up)
    emit('widths-change', widthsByTitle())
    scheduleDraw()
  }
  addEventListener('mousemove', move); addEventListener('mouseup', up)
}
/* 拖动框选（参考实现 AdvancedTable/CanvasTable：移动 >3px 进入框选，边缘自动滚动）
 * rowDrag 开启时：非 Shift 拖行为文件拖出；Shift 仍框选 */
function startDragSelect(e) {
  if (e.button !== 0) return
  const h = hit(e)
  if (h.inHeader || h.inCheck || h.di < 0 || h.di >= display.value.length) return
  const startDi = h.di, startX = e.clientX, startY = e.clientY, additive = e.ctrlKey || e.metaKey
  const base = new Set(selectedSet.value)
  const wantFileDrag = props.rowDrag && !e.shiftKey
  let moved = false, fileDragging = false
  const move = ev => {
    if (fileDragging) return
    if (!moved && Math.abs(ev.clientY - startY) <= 4 && Math.abs(ev.clientX - startX) <= 4) return
    moved = true; dragMoved = true
    if (wantFileDrag) {
      fileDragging = true
      removeEventListener('mousemove', move); removeEventListener('mouseup', up)
      let idxs = [...selectedSet.value]
      if (!idxs.includes(startDi)) {
        idxs = [startDi]
        setSelection(new Set([startDi]), startDi, h.ci)
      }
      emit('row-drag-start', { indexes: idxs.sort((a, b) => a - b), event: ev })
      return
    }
    const el = scrollEl.value, rect = el.getBoundingClientRect()
    if (ev.clientY < rect.top + headerH.value) el.scrollTop -= Math.min(32, Math.max(4, rect.top + headerH.value - ev.clientY))
    else if (ev.clientY > rect.bottom) el.scrollTop += Math.min(32, Math.max(4, ev.clientY - rect.bottom))
    const cur = hit(ev).di
    const endDi = Math.min(display.value.length - 1, Math.max(0, cur < 0 ? startDi : cur))
    const set = additive ? new Set(base) : new Set()
    for (let i = Math.min(startDi, endDi); i <= Math.max(startDi, endDi); i++) set.add(i)
    anchor.value = startDi
    setSelection(set, endDi, h.ci)
  }
  const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up) }
  addEventListener('mousemove', move); addEventListener('mouseup', up)
}
function autoFit(ci) {
  const col = props.columns[ci]
  const ctx = canvasEl.value.getContext('2d')
  ctx.font = fontOf()
  let max = ctx.measureText(String(col.title ?? '')).width + 36
  for (const { row } of display.value.slice(0, 200)) {
    const spec = cellSpec(row, col, 0, 'screen', ui.value)
    max = Math.max(max, ctx.measureText(spec.text || '').width + (col.pad ?? props.cellPad) * 2 + 4)
  }
  userWidths.value = { ...userWidths.value, [col.key]: Math.min(560, Math.max(col.minWidth || 40, Math.ceil(max))) }
  emit('widths-change', widthsByTitle())
  scheduleDraw()
}

/* ---------- 编辑与键盘（见 canvas-grid-edit.js） ---------- */
const { editStyle, inputRowVisible, inputCellStyle, startEdit, commitEdit, cancelEdit, ensureVisible, onKeyDown } = useCanvasGridEdit({ props, emit, display, editing, internalActive, editEl, scrollEl, scheduleDraw, isEditable, colPos, visCols, effRowHeight, scrollLeft, scrollTop, headerH, snapTop, viewportH, anchor, setSelection, selectedSet, active, gutterW })

/* ---------- 生命周期 ---------- */
let ro = null, mo = null, offSettings = null
onMounted(() => {
  applyTheme()
  ro = new ResizeObserver(() => scheduleDraw())
  ro.observe(scrollEl.value)
  mo = new MutationObserver(() => { applyTheme(); scheduleDraw() })
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'class', 'style'] })
  document.fonts?.ready.then(() => scheduleDraw())
  offSettings = onSettingsChange(() => scheduleDraw())
  scheduleDraw()
})
onBeforeUnmount(() => { offSettings?.(); ro?.disconnect(); mo?.disconnect(); if (rafId) cancelAnimationFrame(rafId) })
/* P11 KeepAlive 隐藏页释放：停用时取消待绘帧并清 canvas 后备存储
 * （GPU/位图内存归还），行数据等轻量状态保留；激活时按当前滚动位置重绘。 */
onDeactivated(() => {
  if (rafId) { cancelAnimationFrame(rafId); rafId = 0 }
  drawDirty = true; lastDrawnSt = null; lastDrawnSl = null
  const cv = canvasEl.value
  if (cv && (cv.width || cv.height)) { cv.width = 0; cv.height = 0 }
})
onActivated(() => scheduleDraw())
watch(() => [props.rows, props.columns, props.selectedIndexes, props.activeIndex,
  props.activeCol, props.editedCells, props.deletedRows, props.inputRow?.values,
  props.highlightRows, props.lockedCols, props.hideHeader, props.tableUi, props.hiddenKeys],
  () => scheduleDraw(), { deep: true })
watch(() => props.columns.map(c => c.title).join(','), () => { applyInitialWidths(); scheduleDraw() })
watch(() => props.initialWidths, () => { applyInitialWidths(); scheduleDraw() }, { deep: true })
applyInitialWidths()

defineExpose({
  redraw: scheduleDraw,
  focus: () => scrollEl.value?.focus({ preventScroll: true }),
  scrollToRow: di => { ensureVisible(di, -1); scheduleDraw() },
  getSelection: () => [...selectedSet.value].sort((a, b) => a - b),
  setSelection: idx => setSelection(new Set(idx)),
  startEdit,
  resetWidths: () => { userWidths.value = {}; emit('widths-change', {}); scheduleDraw() },
  getWidths: widthsByTitle,
  getStats: () => ({ draws: drawCount, lastMs: drawMsLast,
    avgMs: drawCount ? drawMsTotal / drawCount : 0, visibleRows, totalRows: display.value.length }),
})
</script>

<style scoped src="./canvas-grid.css"></style>
