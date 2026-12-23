// R09 表格草稿稳定行 ID：pendingEdits/pendingDelete 不再按行号记录。
// 行号在刷新/分页/筛选/排序后会指向另一条记录；稳定 ID 由
// 「列名 + 整行原始值快照」的内容身份 + 同内容出现序构成，
// 刷新后只有原行内容未变才重绑到同一 ID，原行被他人改动则
// 草稿保留为未绑定项（提交时明示拦截），绝不绑到别的行。

function cellKey(v) {
  if (v === null) return 'null'
  if (v === undefined) return 'undef'
  if (typeof v === 'number') return 'n:' + (Object.is(v, -0) ? '-0' : String(v))
  if (typeof v === 'boolean') return 'b:' + v
  if (typeof v === 'string') return 's:' + v
  if (typeof v === 'object') {
    if (Array.isArray(v)) return 'a:[' + v.map(cellKey).join(',') + ']'
    return 'o:{' + Object.keys(v).sort()
      .map(k => JSON.stringify(k) + ':' + cellKey(v[k])).join(',') + '}'
  }
  return typeof v + ':' + String(v)
}

function hash64(text, seed) {
  let h = seed
  for (const b of new TextEncoder().encode(text)) {
    h ^= BigInt(b); h = (h * 0x100000001b3n) & 0xffffffffffffffffn
  }
  return h.toString(16).padStart(16, '0')
}

/** 整行内容身份（不含出现序）。cols 参与身份，换表/换列不重绑。 */
export function rowIdentity(cols, row) {
  const text = JSON.stringify(cols || []) + '\x1f'
    + (row || []).map(cellKey).join('\x1f')
  return 'r' + hash64(text, 0xcbf29ce484222325n) + hash64(text, 0x84222325cbf29ce4n)
}

/** 一页行集的稳定 ID 数组（同内容行按出现序区分）。 */
export function rowIdsFor(cols, rows) {
  const seen = new Map()
  return (rows || []).map(row => {
    const id = rowIdentity(cols, row)
    const occ = seen.get(id) || 0
    seen.set(id, occ + 1)
    return id + '-' + occ
  })
}

export const rowIdAt = (cols, rows, index) => rowIdsFor(cols, rows)[index] || null

/** pendingEdits 键：`<rowId>:<colIndex>`（rowId 本身不含冒号）。 */
export const pendingKey = (rowId, colIndex) => rowId + ':' + colIndex
export function parsePendingKey(key) {
  const i = String(key).lastIndexOf(':')
  if (i <= 0) return null
  const c = Number(String(key).slice(i + 1))
  return Number.isInteger(c) && c >= 0
    ? { rowId: String(key).slice(0, i), c } : null
}

/** 在当前行集中按稳定 ID 定位；找不到返回 -1（草稿未绑定）。 */
export function findRowIndex(cols, rows, rowId) {
  return rowIdsFor(cols, rows).indexOf(rowId)
}
