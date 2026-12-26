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

const LEGEND_WORDS = [
  [/memory\s*usage/gi, '内存占用'],
  [/memory/gi, '内存'],
  [/bytes?/gi, '字节'],
  [/disk/gi, '磁盘'],
  [/connections?/gi, '连接数'],
  [/requests?/gi, '请求数'],
  [/duration/gi, '耗时'],
  [/count/gi, '数量'],
  [/total/gi, '总计'],
  [/rows?/gi, '行数'],
  [/size/gi, '大小'],
  [/usage/gi, '使用量'],
  [/value/gi, '数值'],
]

/** 图例/轴名中文化：常见英文词翻译，值已带单位时去掉冗余的（字节）。 */
export function legendLabel(name) {
  let s = String(name || '').trim()
  for (const [re, zh] of LEGEND_WORDS) s = s.replace(re, zh)
  s = s.replace(/[（(]\s*字节\s*[)）]/g, '').replace(/\s+/g, ' ').trim()
  return s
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
