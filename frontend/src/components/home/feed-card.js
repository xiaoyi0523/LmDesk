// 首页智能动态卡片模板分类：按后端 kind 分模板，字段口径与 feed.rs FeedItem 一致。
// metric 指标告警（大数字+指标格+趋势柱）/ predict 预测建议（置信度+依据）/
// task 任务与备份（状态大字）/ list 列表类（慢查询/审计/增长，大数字+趋势柱）/
// status 状态类（离线/证书/容器/习惯等，图标+指标胶囊）
const METRIC_KINDS = new Set(['disk', 'memory', 'cpu', 'latency'])
const TASK_KINDS = new Set(['task', 'backup'])
const LIST_KINDS = new Set(['slow', 'audit', 'growth'])

export function templateOf(it) {
  if (!it) return 'status'
  if (it.kind === 'predict' || it.prediction) return 'predict'
  if (METRIC_KINDS.has(it.kind)) return 'metric'
  if (TASK_KINDS.has(it.kind)) return 'task'
  if (LIST_KINDS.has(it.kind)) return 'list'
  return 'status'
}

// 大数字是百分比时画进度条（布局自己说话，不加标签）
export function pctOf(it) {
  const m = String(it?.metric_value || '').match(/^(\d+(?:\.\d+)?)%$/)
  return m ? Math.max(0, Math.min(100, +m[1])) : null
}

// spark 趋势柱：归一到 8..100 高度百分比，最高柱单独标记；无数据返回空
export function sparkBars(it, max = 24) {
  const data = (it?.spark || []).filter(v => Number.isFinite(v)).slice(-max)
  if (data.length < 2) return []
  const hi = Math.max(...data)
  const lo = Math.min(...data)
  const span = hi - lo || 1
  return data.map(v => ({
    h: Math.round(14 + ((v - lo) / span) * 86),
    top: v === hi,
  }))
}

// 指标格只用真字段：连接名/状态等级/置信度，查不到不编
export function cellsOf(it, levelLabel) {
  const cells = []
  if (it?.asset_name) cells.push({ label: '连接', value: it.asset_name })
  if (levelLabel) cells.push({ label: '状态', value: levelLabel })
  if (it?.confidence) {
    cells.push({ label: '置信度', value: `${Math.round(it.confidence * 100)}%` })
  }
  return cells.slice(0, 3)
}
