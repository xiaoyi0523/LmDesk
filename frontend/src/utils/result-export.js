// 超大结果保护：内存占用估算 + 分片导出。
// 后端 dbExecute 无流式接口，结果已全量在前端内存；导出按块生成
// Blob 分片（不拼一整条大字符串），界面如实标注这一边界。

const cellOf = (row, cols, i) => (Array.isArray(row) ? row[i] : row?.[cols[i]])

/** 估算结果集内存（字节）：字符串按 UTF-16 2 字节/字符 + 每格固定开销。 */
export function estimateResultBytes(result) {
  const cols = result?.columns || [], rows = result?.rows || []
  let bytes = cols.reduce((n, c) => n + String(c).length * 2 + 24, 64)
  // 超大结果抽样估算，避免估算本身遍历百万格卡界面
  const step = rows.length > 2000 ? Math.ceil(rows.length / 2000) : 1
  let sampled = 0, sampledBytes = 0
  for (let r = 0; r < rows.length; r += step) {
    sampled++
    for (let i = 0; i < cols.length; i++) {
      const v = cellOf(rows[r], cols, i)
      sampledBytes += 16 + (v == null ? 0
        : typeof v === 'string' ? v.length * 2 + 24
        : typeof v === 'object' ? JSON.stringify(v).length * 2 + 24 : 8)
    }
  }
  if (sampled) bytes += Math.round(sampledBytes / sampled) * rows.length
  return bytes
}

export function formatBytes(bytes) {
  const n = Number(bytes) || 0
  if (n < 1024) return n + ' B'
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + ' KB'
  if (n < 1024 * 1024 * 1024) return (n / 1024 / 1024).toFixed(1) + ' MB'
  return (n / 1024 / 1024 / 1024).toFixed(2) + ' GB'
}

const csvCell = (v) => {
  const s = v == null ? '' : typeof v === 'object' ? JSON.stringify(v) : String(v)
  return /[",\n\r]/.test(s) ? '"' + s.replaceAll('"', '""') + '"' : s
}

/** CSV 分片生成器：每片至多 chunkRows 行，调用方逐片喂 Blob 并让出主线程。 */
export function* csvChunks(result, chunkRows = 1000) {
  const cols = result?.columns || [], rows = result?.rows || []
  yield '\ufeff' + cols.map(csvCell).join(',') + '\n'
  for (let s = 0; s < rows.length; s += chunkRows) {
    const lines = []
    for (const row of rows.slice(s, s + chunkRows))
      lines.push(cols.map((_, i) => csvCell(cellOf(row, cols, i))).join(','))
    yield lines.join('\n') + '\n'
  }
}

/** JSON 分片生成器：对象数组，逐片拼接不构造整表对象数组。 */
export function* jsonChunks(result, chunkRows = 1000) {
  const cols = result?.columns || [], rows = result?.rows || []
  yield '[\n'
  for (let s = 0; s < rows.length; s += chunkRows) {
    const parts = rows.slice(s, s + chunkRows).map((row) => {
      const o = {}
      cols.forEach((c, i) => { o[c] = cellOf(row, cols, i) ?? null })
      return JSON.stringify(o)
    })
    yield parts.join(',\n') + (s + chunkRows < rows.length ? ',\n' : '\n')
  }
  yield ']\n'
}

/** 分片下载：逐片收集 Blob 分片并让出主线程，避免大结果导出卡死界面。 */
export async function downloadResultChunked(result, format, filename) {
  const gen = format === 'json' ? jsonChunks(result) : csvChunks(result)
  const parts = []
  for (const chunk of gen) {
    parts.push(chunk)
    if (parts.length % 20 === 0) await new Promise((r) => setTimeout(r, 0))
  }
  const blob = new Blob(parts, {
    type: format === 'json' ? 'application/json' : 'text/csv;charset=utf-8',
  })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url; a.download = filename
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 4000)
  return { bytes: blob.size, chunks: parts.length }
}
