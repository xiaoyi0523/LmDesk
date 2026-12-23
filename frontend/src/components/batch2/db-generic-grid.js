// DbGenericView Canvas 网格适配：列定义/选中下标/编辑回写（原 DbGenericView.vue 内联拆出）。
import { computed } from 'vue'
import { fmtCell } from '../../api/real.js'
import { transposeData } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'

export function useDbGrid({ cfg, columns, groupedRows, checked, dataCols, dataColTypes, dataColComments, displayRows, page, pageSize, pendingEdits, editing, saveEdit, resultCols, colWidth, isPk, dataSort, pendingDelete, selData, draft, openFilter, sortDataBy, selectCell }) {
  const listCols = computed(() => columns.value.map((c, i) => ({ ...c, width: i === 0 ? 218 : 135, pad: i === 0 ? 10 : 7,
    align: ['rows','data','index','autoInc'].includes(c.key) ? 'right' : undefined,
    format: i === 0 ? r => r._dir
      ? { text: r.name, bold: true, icons: [{ name: r._collapsed ? 'mdi-folder' : 'mdi-folder-open', color: '#E8B93C', size: 16 }] }
      : { text: r.name, indent: r._inDir ? 18 : 0 }
      : (r => {
        if (r._dir) return { text: c.key === 'comment' ? (r.comment || '') : '', muted: true }
        const v = r[c.key]
        return { text: v == null || v === '' ? '' : String(v) }
      }) })))
  const listSelIdx = computed(() => groupedRows.value.map((r, i) => !r._dir && checked.value.has(r.name) ? i : -1).filter(i => i >= 0))
  // 列式视图：字段/类型冻结两列，其后每行一列，编辑回写 pendingEdits
  const columnGridRows = computed(() => transposeData(dataCols.value, dataColTypes.value, displayRows.value))
  const columnGridCols = computed(() => [
    { key: 'field', title: $t('字段'), width: 170, bold: true },
    { key: 'type', title: $t('类型'), width: 130, format: r => ({ text: r.type, muted: true, mono: true }) },
    ...displayRows.value.map((r, di) => ({ key: 'v' + di, title: $t('行 ') + ((page.value - 1) * pageSize.value + di + 1),
      width: 170, format: row => { const v = pendingEdits.value[r._rowId + ':' + row.srcCol] !== undefined
          ? pendingEdits.value[r._rowId + ':' + row.srcCol] : row.values[di]
        return v === null || v === undefined ? { text: 'NULL', null: true } : { text: fmtCell(v) } } })),
  ])
  function onColumnCellEdit({ row, colIndex, value }) {
    const di = colIndex - 2, target = displayRows.value[di]
    if (!target) return
    editing.value = { r: target._idx, c: row.srcCol, val: value }; saveEdit()
  }
  const resultGridCols = computed(() => resultCols.value.map((c, ci) => ({ key: ci, title: c, mono: true })))
  const dataGridCols = computed(() => dataCols.value.map((c, ci) => {
    const ty = dataColTypes.value[ci] || ''
    const comment = (dataColComments?.value?.[ci] || '').trim()
    const subParts = cfg.commitBar ? [ty, comment].filter(Boolean) : [comment].filter(Boolean)
    return { key: ci, title: c, width: colWidth(c, ci), align: /int|decimal|float|double|numeric|real|money/i.test(ty) && ci > 0 ? 'right' : undefined,
    sub: subParts.length ? subParts.join(' · ') : undefined,
    subSuffix: isPk(c) && !comment.includes($t('主键')) ? $t('主键') : '',
    headerIcons: () => [{ icon: 'mdi-filter-outline', action: 'filter', title: $t('筛选') },
      { icon: dataSort.value.col === ci ? (dataSort.value.dir > 0 ? 'mdi-chevron-up' : 'mdi-chevron-down') : 'mdi-unfold-more-horizontal', action: 'sort', title: $t('排序'), active: dataSort.value.col === ci }],
    format: r => { const v = pendingEdits.value[r._rowId + ':' + ci] !== undefined ? pendingEdits.value[r._rowId + ':' + ci] : r[ci]
      return v === null || v === undefined ? { text: 'NULL', null: true } : { text: fmtCell(v) } } }
  }))
  const dataEditedCells = computed(() => { const o = {}
    displayRows.value.forEach((r, di) => dataCols.value.forEach((c, ci) => {
      if (pendingEdits.value[r._rowId + ':' + ci] !== undefined) o[di + ':' + ci] = 1 })); return o })
  const dataDeletedRows = computed(() => displayRows.value.map((r, di) => pendingDelete.value.has(r._rowId) ? di : -1).filter(i => i >= 0))
  const dataActiveIdx = computed(() => displayRows.value.findIndex(r => r._idx === selData.value))
  const draftInputRow = computed(() => draft.value ? { index: displayRows.value.length, values: draft.value, placeholders: dataCols.value } : null)
  const dataGridRows = computed(() => draft.value ? [...displayRows.value, dataCols.value.map(() => '')] : displayRows.value)
  function onDataHeaderAction({ action, colIndex }) { if (action === 'filter') openFilter(colIndex); else sortDataBy(colIndex) }
  function onDataCellEdit({ row, colIndex, value }) {
    if (row && row._idx !== undefined) { editing.value = { r: row._idx, c: colIndex, val: value }; saveEdit() }
    else if (draft.value) draft.value[colIndex] = value
  }
  function onDataRowClick(row, di, e, ci) { if (row && row._idx !== undefined) selectCell(row._idx, ci >= 0 ? ci : 0) }
  function setGridCols(cols) { return (cols || []).map((c, ci) => ({ key: ci, title: c, mono: true })) }
  function setGridRows(s) { return (s.rows || []).map(r => Array.isArray(r) ? r : (s.columns || []).map(c => r?.[c])) }
  return { listCols, listSelIdx, columnGridRows, columnGridCols, onColumnCellEdit, resultGridCols, dataGridCols, dataEditedCells, dataDeletedRows, dataActiveIdx, draftInputRow, dataGridRows, onDataHeaderAction, onDataCellEdit, onDataRowClick, setGridCols, setGridRows }
}
