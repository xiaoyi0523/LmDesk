// 多结果集数据层（UI 标签在第 2 批，本批先数据层）：
// 结果集容器、分页、导出（CSV/JSON）、结果固定（pin 后不被新查询
// 清理、关闭需强制）。接口按「一个结果集 = 一个标签」设计：
// { id, title, columns, rows, meta, pinned, page, pageSize }。
import { ref, computed } from 'vue'

let autoId = 0

const csvCell = (v) => {
  const s = v == null ? '' : String(v)
  return /[",\n\r]/.test(s) ? '"' + s.replaceAll('"', '""') + '"' : s
}

/** 结果集 → CSV 文本（表头 + 行，null 输出空串）。 */
export function resultToCsv(result) {
  const cols = result?.columns || []
  const lines = [cols.map(csvCell).join(',')]
  for (const row of result?.rows || [])
    lines.push(cols.map((_, i) => csvCell(Array.isArray(row) ? row[i] : row?.[cols[i]])).join(','))
  return lines.join('\n')
}
/** 结果集 → JSON 文本（对象数组，列名为键）。 */
export function resultToJson(result) {
  const cols = result?.columns || []
  const objs = (result?.rows || []).map((row) => {
    const o = {}
    cols.forEach((c, i) => { o[c] = Array.isArray(row) ? (row[i] ?? null) : (row?.[c] ?? null) })
    return o
  })
  return JSON.stringify(objs, null, 2)
}

export function useQueryResults(opts = {}) {
  const results = ref([])
  const activeId = ref(null)
  const defaultPageSize = opts.pageSize ?? 50
  const maxResults = opts.maxResults ?? 20

  const active = computed(() =>
    results.value.find((r) => r.id === activeId.value) || null)
  const pinned = computed(() => results.value.filter((r) => r.pinned))

  function addResult(input = {}) {
    const result = {
      id: input.id || `result-${++autoId}`,
      title: input.title || '',
      columns: input.columns || [],
      rows: input.rows || [],
      meta: input.meta || null,
      pinned: !!input.pinned,
      page: 1,
      pageSize: input.pageSize || defaultPageSize,
      createdAt: input.createdAt || Date.now(),
    }
    results.value = [...results.value, result]
    // 超上限先淘汰最旧的未固定结果，固定结果永不自动淘汰
    while (results.value.length > maxResults) {
      const idx = results.value.findIndex((r) => !r.pinned && r.id !== result.id)
      if (idx < 0) break
      results.value.splice(idx, 1)
    }
    activeId.value = result.id
    return result
  }
  /** 新查询前清理：只清未固定，固定结果保留对照。 */
  function clearUnpinned() {
    results.value = results.value.filter((r) => r.pinned)
    if (!results.value.some((r) => r.id === activeId.value))
      activeId.value = results.value[results.value.length - 1]?.id ?? null
  }
  function closeResult(id, { force = false } = {}) {
    const r = results.value.find((x) => x.id === id)
    if (!r || (r.pinned && !force)) return false
    results.value = results.value.filter((x) => x.id !== id)
    if (activeId.value === id)
      activeId.value = results.value[results.value.length - 1]?.id ?? null
    return true
  }
  function setPinned(id, value) {
    const r = results.value.find((x) => x.id === id)
    if (!r) return false
    r.pinned = value ?? !r.pinned
    return r.pinned
  }
  const togglePin = (id) => setPinned(id)
  function activate(id) {
    if (results.value.some((r) => r.id === id)) activeId.value = id
    return active.value
  }
  /** 分页切片：page 越界自动夹到 [1, totalPages]。 */
  function pageOf(result, page = result?.page ?? 1) {
    if (!result) return { rows: [], page: 1, totalPages: 1, total: 0 }
    const total = result.rows.length
    const totalPages = Math.max(1, Math.ceil(total / result.pageSize))
    const p = Math.min(totalPages, Math.max(1, page))
    result.page = p
    return {
      rows: result.rows.slice((p - 1) * result.pageSize, p * result.pageSize),
      page: p, totalPages, total,
    }
  }
  function exportResult(id, format = 'csv') {
    const r = results.value.find((x) => x.id === id) || active.value
    if (!r) return null
    return format === 'json' ? resultToJson(r) : resultToCsv(r)
  }
  return {
    results, activeId, active, pinned,
    addResult, clearUnpinned, closeResult, setPinned, togglePin,
    activate, pageOf, exportResult,
  }
}
