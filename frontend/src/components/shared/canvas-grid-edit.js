// CanvasGrid 单元格编辑与键盘导航（原 CanvasGrid.vue 内联拆出，逻辑逐字保留）。
import { computed, nextTick } from 'vue'
import { rawVal, cellSpec } from './canvas-grid-utils.js'

export function useCanvasGridEdit({ props, emit, display, editing, internalActive, editEl, scrollEl, scheduleDraw, isEditable, colPos, visCols, effRowHeight, scrollLeft, scrollTop, headerH, snapTop, viewportH, anchor, setSelection, selectedSet, active, gutterW }) {
  const rh = () => effRowHeight?.value ?? props.rowHeight
  const visCis = () => (visCols?.value || props.columns.map((col, ci) => ({ col, ci }))).map(v => v.ci)
  const stepCol = (ci, dir) => { const list = visCis(); const i = list.indexOf(ci); if (i < 0) return list[0] ?? 0; return list[Math.max(0, Math.min(list.length - 1, i + dir))] }
  function cellRect(di, ci) {
    const pos = colPos(ci) || { x: gutterW.value, w: 120, locked: false }
    return {
      left: pos.x - (pos.locked ? 0 : scrollLeft.value),
      top: headerH.value + di * rh() - snapTop(scrollTop.value),
      width: pos.w, height: rh(),
    }
  }
  const editStyle = computed(() => {
    if (!editing.value) return {}
    const r = cellRect(editing.value.r, editing.value.c)
    return { left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' }
  })
  const inputRowVisible = computed(() => {
    if (!props.inputRow) return false
    // 草稿行始终可见：滚出视口时钉在表头下或视口底部，避免点「添加」无反馈
    return true
  })
  function inputCellStyle(ci) {
    const r = cellRect(props.inputRow.index, ci)
    let top = r.top
    const maxTop = Math.max(headerH.value, viewportH.value - rh())
    if (top < headerH.value) top = headerH.value
    else if (top > maxTop) top = maxTop
    return { left: r.left + 'px', top: top + 'px', width: r.width + 'px', height: r.height + 'px' }
  }
  function startEdit(di, ci) {
    const { row } = display.value[di]
    const col = props.columns[ci]
    const v = rawVal(row, col)
    if (v !== null && typeof v === 'object') { emit('row-dblclick', row, di, null, ci); return }
    editing.value = { r: di, c: ci, val: v == null ? '' : String(v), old: v }
    internalActive.value = { r: di, c: ci }
    nextTick(() => { editEl.value?.focus(); editEl.value?.select() })
  }
  function commitEdit(emitIt, move = 0) {
    if (!editing.value) return
    const { r, c, val, old } = editing.value
    editing.value = null
    if (emitIt && val !== (old == null ? '' : String(old))) {
      emit('cell-edit', { row: display.value[r].row, index: r, colIndex: c,
        key: props.columns[c].key, value: val, oldValue: old })
    }
    scheduleDraw()
    if (move) {
      const nc = stepCol(c, move)
      internalActive.value = { r, c: nc }
      if (isEditable(r, nc)) startEdit(r, nc)
      else scrollEl.value.focus({ preventScroll: true })
    } else scrollEl.value.focus({ preventScroll: true })
  }
  function cancelEdit() { editing.value = null; scrollEl.value.focus({ preventScroll: true }); scheduleDraw() }

  /* ---------- 键盘 ---------- */
  function ensureVisible(di, ci) {
    const el = scrollEl.value, hh = headerH.value
    const top = di * rh(), bottom = top + rh()
    if (top < el.scrollTop) el.scrollTop = top
    else if (bottom > el.scrollTop + el.clientHeight - hh) el.scrollTop = bottom - (el.clientHeight - hh)
    if (ci >= 0 && colPos(ci)) {
      const { x, w } = colPos(ci)
      if (x - gutterW.value < el.scrollLeft) el.scrollLeft = Math.max(0, x - gutterW.value)
      else if (x + w > el.scrollLeft + el.clientWidth) el.scrollLeft = x + w - el.clientWidth
    }
  }
  function moveActive(di, ci, e) {
    const n = display.value.length
    if (!n) return
    di = Math.min(n - 1, Math.max(0, di))
    ci = visCis().includes(ci) ? ci : stepCol(ci, ci > (active.value.c ?? 0) ? 1 : -1)
    if (e?.shiftKey && anchor.value >= 0) {
      const set = new Set()
      for (let i = Math.min(anchor.value, di); i <= Math.max(anchor.value, di); i++) set.add(i)
      setSelection(set, di, ci)
    } else { anchor.value = di; setSelection(new Set([di]), di, ci) }
    ensureVisible(di, ci)
    emit('row-click', display.value[di].row, di, e, ci)
  }
  function copySelection() {
    const idx = [...selectedSet.value].sort((a, b) => a - b)
    let text
    if (props.cellSelect && idx.length <= 1 && active.value.r >= 0 && display.value[active.value.r]) {
      const col = props.columns[active.value.c]
      text = cellSpec(display.value[active.value.r].row, col, active.value.r, 'copy').text ?? ''
    } else {
      text = idx.map(di => (visCols?.value || props.columns.map(col => ({ col }))).map(({ col }) =>
        cellSpec(display.value[di].row, col, di, 'copy').text ?? '').join('\t')).join('\n')
    }
    if (text) {
      navigator.clipboard?.writeText(text).catch(() => {})
      emit('copy', text)
    }
  }
  function onKeyDown(e) {
    if (editing.value) return
    emit('keydown', e)
    const act = active.value, n = display.value.length
    const page = Math.max(1, Math.floor((viewportH.value - headerH.value) / rh()) - 1)
    const mod = e.ctrlKey || e.metaKey
    switch (e.key) {
      case 'ArrowDown': e.preventDefault(); moveActive((act.r < 0 ? -1 : act.r) + 1, act.c, e); break
      case 'ArrowUp': e.preventDefault(); moveActive((act.r < 0 ? 1 : act.r) - 1, act.c, e); break
      case 'ArrowRight': e.preventDefault(); moveActive(Math.max(0, act.r), stepCol(act.c, 1), e); break
      case 'ArrowLeft': e.preventDefault(); moveActive(Math.max(0, act.r), stepCol(act.c, -1), e); break
      case 'PageDown': e.preventDefault(); moveActive(Math.max(0, act.r) + page, act.c, e); break
      case 'PageUp': e.preventDefault(); moveActive(Math.max(0, act.r) - page, act.c, e); break
      case 'Home':
        e.preventDefault()
        if (mod || !props.cellSelect) moveActive(0, act.c, e); else moveActive(Math.max(0, act.r), visCis()[0] ?? 0, e)
        break
      case 'End':
        e.preventDefault()
        if (mod || !props.cellSelect) moveActive(n - 1, act.c, e)
        else moveActive(Math.max(0, act.r), visCis().at(-1) ?? 0, e)
        break
      case 'Enter': case 'F2':
        if (act.r >= 0 && isEditable(act.r, act.c)) { e.preventDefault(); startEdit(act.r, act.c) }
        else if (act.r >= 0 && display.value[act.r]) emit('row-dblclick', display.value[act.r].row, act.r, e, act.c)
        break
      case ' ':
        if (props.selectable && act.r >= 0) {
          e.preventDefault()
          const set = new Set(selectedSet.value)
          set.has(act.r) ? set.delete(act.r) : set.add(act.r)
          setSelection(set, act.r, act.c)
        }
        break
      default:
        if (mod && e.key.toLowerCase() === 'a') {
          e.preventDefault(); setSelection(new Set(display.value.map((_, i) => i)))
        } else if (mod && e.key.toLowerCase() === 'c') { e.preventDefault(); copySelection() }
    }
  }
  return { editStyle, inputRowVisible, inputCellStyle, startEdit, commitEdit, cancelEdit, ensureVisible, onKeyDown }
}
