// 查询结果对比（纯前端）：列差异、行数差异、同主键行值差异。
// 主键推断：两边共有的 id / *_id 列且两边都唯一时按主键对齐；
// 否则按行序对齐并如实标注 mode='row-order'，不假装有主键。

const cellOf = (row, cols, i) => (Array.isArray(row) ? row[i] : row?.[cols[i]])
const norm = (v) => (v == null ? null : typeof v === 'object' ? JSON.stringify(v) : String(v))

export function inferKeyColumn(a, b) {
  const colsB = new Set(b?.columns || [])
  const candidates = (a?.columns || []).filter((c) => colsB.has(c)
    && (c === 'id' || /_id$/i.test(c) || /^(uuid|guid|code|no)$/i.test(c)))
  for (const c of candidates) {
    const unique = (r) => {
      const i = r.columns.indexOf(c)
      const seen = new Set()
      for (const row of r.rows || []) {
        const k = norm(cellOf(row, r.columns, i))
        if (k == null || seen.has(k)) return false
        seen.add(k)
      }
      return seen.size > 0
    }
    if (unique(a) && unique(b)) return c
  }
  return null
}

/**
 * compareResults(a, b, { keyColumn, maxDiffs })
 * → { mode, keyColumn, columns:{onlyA,onlyB,common}, rowCounts:{a,b,delta},
 *     added:[{key,row}], removed:[{key,row}],
 *     changed:[{key,cells:[{column,a,b}]}], unchanged, truncated }
 * added = B 有 A 无，removed = A 有 B 无（按主键或行序）。
 */
export function compareResults(a, b, opts = {}) {
  const colsA = a?.columns || [], colsB = b?.columns || []
  const rowsA = a?.rows || [], rowsB = b?.rows || []
  const common = colsA.filter((c) => colsB.includes(c))
  const keyColumn = opts.keyColumn && common.includes(opts.keyColumn)
    ? opts.keyColumn : inferKeyColumn(a, b)
  const maxDiffs = opts.maxDiffs ?? 500
  const added = [], removed = [], changed = []
  let unchanged = 0, truncated = false
  const push = (list, item) => {
    if (added.length + removed.length + changed.length >= maxDiffs) { truncated = true; return }
    list.push(item)
  }
  const diffCells = (ra, rb) => common.flatMap((c) => {
    const va = cellOf(ra, colsA, colsA.indexOf(c))
    const vb = cellOf(rb, colsB, colsB.indexOf(c))
    return norm(va) === norm(vb) ? [] : [{ column: c, a: va ?? null, b: vb ?? null }]
  })
  if (keyColumn) {
    const ia = colsA.indexOf(keyColumn), ib = colsB.indexOf(keyColumn)
    const mapB = new Map(rowsB.map((r) => [norm(cellOf(r, colsB, ib)), r]))
    const seenB = new Set()
    for (const ra of rowsA) {
      const k = norm(cellOf(ra, colsA, ia))
      const rb = mapB.get(k)
      if (!rb) { push(removed, { key: k, row: ra }); continue }
      seenB.add(k)
      const cells = diffCells(ra, rb)
      if (cells.length) push(changed, { key: k, cells }); else unchanged++
    }
    for (const rb of rowsB) {
      const k = norm(cellOf(rb, colsB, ib))
      if (!seenB.has(k)) push(added, { key: k, row: rb })
    }
  } else {
    const n = Math.max(rowsA.length, rowsB.length)
    for (let i = 0; i < n; i++) {
      if (i >= rowsA.length) { push(added, { key: '#' + (i + 1), row: rowsB[i] }); continue }
      if (i >= rowsB.length) { push(removed, { key: '#' + (i + 1), row: rowsA[i] }); continue }
      const cells = diffCells(rowsA[i], rowsB[i])
      if (cells.length) push(changed, { key: '#' + (i + 1), cells }); else unchanged++
    }
  }
  return {
    mode: keyColumn ? 'key' : 'row-order', keyColumn,
    columns: {
      onlyA: colsA.filter((c) => !colsB.includes(c)),
      onlyB: colsB.filter((c) => !colsA.includes(c)),
      common,
    },
    rowCounts: { a: rowsA.length, b: rowsB.length, delta: rowsB.length - rowsA.length },
    added, removed, changed, unchanged, truncated,
  }
}
