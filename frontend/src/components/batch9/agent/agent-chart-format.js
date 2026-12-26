// AI 图表显示格式化：长标签、裸 bytes、英文图例的兜底处理。
// AI 给的 labels/series 名不可控，渲染层统一收拾，不改原始数据。
import { fmtBytes } from '../../../utils/table-meta.js'
import { t as $t } from '../../../locales/index.js'

/** 图表块安全归一化：历史恢复/旧形态的 block 可能缺 series/labels，
 * 或 series 不是数组、单组缺 data——一律收成空数组，渲染「暂无图表数据」，
 * 绝不让 block.series.map 之类直接崩掉整页（0.1.7 崩溃日志）。
 * series 缺失但留有 values/data 数值数组时合成一组，不丢数据。 */
export function chartLabels(block) {
  const raw = block?.labels ?? block?.categories ?? block?.x
  return Array.isArray(raw) ? raw.map(l => String(l ?? '')) : []
}
export function chartSeries(block) {
  if (Array.isArray(block?.series)) {
    return block.series
      .filter(s => s && typeof s === 'object')
      .map(s => ({ name: String(s.name ?? s.label ?? ''),
        data: Array.isArray(s.data) ? s.data
          : Array.isArray(s.values) ? s.values : [] }))
  }
  const points = block?.values ?? block?.data ?? block?.points
  if (Array.isArray(points) && points.length)
    return [{ name: String(block?.seriesName ?? block?.series_name ?? block?.name ?? ''),
      data: points }]
  return []
}

/** 标题/副标题/轴名/系列名出现 bytes/字节/MEMORY USAGE/内存占用 → 按字节格式化。 */
export function isByteChart(block) {
  const text = [block?.title, block?.subtitle, block?.yName, block?.xName,
    ...chartSeries(block).map(s => s.name)].filter(Boolean).join(' ')
  return /bytes?\b|字节|memory\s*usage|内存占用/i.test(text)
}

const trim1 = (n) => n.toFixed(1).replace(/\.0$/, '')

/** 数值显示：字节走 KB/MB；大数走万/亿；其余千分位。 */
export function fmtChartValue(v, byteMode) {
  if (typeof v !== 'number' || !Number.isFinite(v)) return '—'
  if (byteMode) return fmtBytes(v)
  const abs = Math.abs(v)
  if (abs >= 1e8) return $t('{0}亿', [trim1(v / 1e8)])
  if (abs >= 1e4) return $t('{0}万', [trim1(v / 1e4)])
  return Number.isInteger(v) ? v.toLocaleString('en-US')
    : String(Math.round(v * 100) / 100)
}

// 完整词匹配（词边界）：discount 里的 count、countdown、grows 里的
// rows 等子串不翻译，只译独立成词的英文。
const LEGEND_WORDS = [
  [/\bmemory\s+usage\b/gi, '内存占用'],
  [/\bmemory\b/gi, '内存'],
  [/\bbytes?\b/gi, '字节'],
  [/\bdisk\b/gi, '磁盘'],
  [/\bconnections?\b/gi, '连接数'],
  [/\brequests?\b/gi, '请求数'],
  [/\bduration\b/gi, '耗时'],
  [/\bcount\b/gi, '数量'],
  [/\btotal\b/gi, '总计'],
  [/\brows?\b/gi, '行数'],
  [/\bsize\b/gi, '大小'],
  [/\busage\b/gi, '使用量'],
  [/\bvalue\b/gi, '数值'],
]

/** 图例/轴名中文化：常见英文词翻译，值已带单位时去掉冗余的（字节）。
 *  先拆 camelCase 与下划线（totalCount / memory_usage 也能命中），
 *  再按完整词替换，避免 discount 被改成 dis数量。 */
export function legendLabel(name) {
  let s = String(name || '').trim()
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .replace(/_/g, ' ')
  for (const [re, zh] of LEGEND_WORDS) s = s.replace(re, zh)
  s = s.replace(/[（(]\s*字节\s*[)）]/g, '').replace(/\s+/g, ' ').trim()
  return s
}

/** 数值轴范围（含负数）：范围恒含 0，刻度取整步长（1/2/2.5/5/10×10^n）。
 *  纯正数与旧行为一致（0 起、向上取整）；负数/正负混合时 min 为负、
 *  零线落在图内。返回 { min, max, step, ticks }。 */
export function chartRange(values) {
  const finite = (Array.isArray(values) ? values : [])
    .filter(v => typeof v === 'number' && Number.isFinite(v))
  const lo = Math.min(0, ...finite)
  const hi = Math.max(0, ...finite)
  if (hi - lo <= 0) return { min: 0, max: 1, step: 1, ticks: [0, 1] }
  const raw = (hi - lo) / 7
  const pow = Math.pow(10, Math.floor(Math.log10(raw)))
  const step = [1, 2, 2.5, 5, 10].map(k => k * pow).find(k => k >= raw)
    || 10 * pow
  const round = (n) => Math.round(n * 1e10) / 1e10
  const min = round(Math.floor(lo / step) * step)
  let max = round(Math.ceil(hi / step) * step)
  if (max <= min) max = round(min + step)
  const n = Math.round((max - min) / step)
  const ticks = Array.from({ length: n + 1 }, (_, i) => round(min + step * i))
  return { min, max, step, ticks }
}

/** x 轴标签太长/太多时竖柱必重叠，改横向条形。 */
export function needsHorizontal(labels) {
  const list = (Array.isArray(labels) ? labels : []).map(l => String(l || ''))
  if (!list.length) return false
  const max = Math.max(...list.map(l => l.length))
  const avg = list.reduce((a, l) => a + l.length, 0) / list.length
  return max > 14 || (list.length >= 6 && avg > 10)
}

export function truncateLabel(label, max) {
  const s = String(label || '')
  return s.length > max ? `${s.slice(0, Math.max(1, max - 1))}…` : s
}
