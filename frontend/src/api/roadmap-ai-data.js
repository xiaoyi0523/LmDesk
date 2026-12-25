// RoadmapHub AI 面板真实数据链映射：把诊断采集/索引清单/巡检历史/
// 审计与待审批运行映射成 AiInsightPanel 的 props 形状。纯函数可单测；
// 拿不到数据时返回空数组并由调用方标注原因，绝不编造样本。
import { t as $t } from '../locales/index.js'

const rowsOf = (result) => (result?.columns && Array.isArray(result.rows)
  ? result.rows.map((row) => Object.fromEntries(
    result.columns.map((c, i) => [c, row[i]]))) : [])

/** 慢查询采集结果 -> slowSamples 字符串样本（封顶 20 条）。
 *  采集分区状态非 ok 时返回空并带原因 note。 */
export function slowSamplesFromDiag(diag) {
  const q = (diag?.queries || []).find((x) => x.result?.some(
    (r) => r.columns?.includes('digest')))
  if (!q) {
    const bad = (diag?.queries || []).find((x) => x.status !== 'ok')
    return { samples: [], note: bad
      ? $t('慢查询采集{0}：{1}', [bad.status, bad.error || bad.name])
      : $t('暂无慢查询采集结果') }
  }
  const samples = q.result.flatMap(rowsOf).slice(0, 20).map((r) => [
    String(r.sample_sql || r.digest || '').slice(0, 300),
    r.exec_count != null ? `exec=${r.exec_count}` : '',
    r.avg_ms != null ? `avg_ms=${r.avg_ms}` : '',
    r.total_ms != null ? `total_ms=${r.total_ms}` : '',
    r.rows_examined != null ? `rows_examined=${r.rows_examined}` : '',
  ].filter(Boolean).join(' | '))
  return { samples, note: samples.length ? '' : $t('慢查询摘要为空（无语句样本）') }
}

/** db_indexes 查询结果 -> existingIndexes（"表名:列1,列2"）。
 *  MySQL 按 seq_in_index 聚合列；PostgreSQL 从 indexdef 解析列清单；
 *  其他方言退化为 "表名:索引名"，不假装知道列。 */
export function indexesFromResults(results) {
  const rows = (results || []).flatMap(rowsOf)
  const grouped = new Map()
  const out = []
  for (const r of rows) {
    const table = String(r.table_name || '')
    if (!table) continue
    if (r.column_name) {
      const key = `${table}\u0000${r.index_name || ''}`
      if (!grouped.has(key)) grouped.set(key, [])
      grouped.get(key).push({ seq: Number(r.seq_in_index) || 0,
        col: String(r.column_name) })
    } else if (r.index_def) {
      const m = String(r.index_def).match(/\(([^)]+)\)\s*$/)
      const cols = m ? m[1].split(',').map((c) => c.trim()
        .replace(/["`[\]]/g, '').split(/\s+/)[0]).filter(Boolean) : []
      out.push(cols.length ? `${table}:${cols.join(',')}`
        : `${table}:${r.index_name || ''}`)
    } else if (r.index_name) {
      out.push(`${table}:${r.index_name}`)
    }
  }
  for (const [key, cols] of grouped) {
    const table = key.split('\u0000')[0]
    cols.sort((a, b) => a.seq - b.seq)
    out.push(`${table}:${cols.map((c) => c.col).join(',')}`)
  }
  return [...new Set(out)].slice(0, 200)
}

/** 巡检历史 + 待审批运行 -> 审批步骤与已完成 id。
 *  当前问题/未知结论为待处理步骤；上一轮问题本轮恢复的记已完成；
 *  awaiting_approval 的自动化运行单列（审批在运行中心完成，此处只展示）。 */
export function stepsFromCheckAndRuns(checkHistory, schedules) {
  const last = checkHistory?.[checkHistory.length - 1]
  const prev = checkHistory?.[checkHistory.length - 2]
  const prevBad = new Map((prev?.conclusions || [])
    .filter((c) => ['warn', 'fail'].includes(c.status))
    .map((c) => [c.item_id, c]))
  const steps = []
  const completedIds = []
  for (const c of last?.conclusions || []) {
    const id = `check-${c.item_id}`
    if (['warn', 'fail'].includes(c.status)
      || !['ok', 'warn', 'fail'].includes(c.status)) {
      steps.push({ id, target: c.target_name || c.target_id || '',
        action: $t('处理巡检{0}：{1}（{2}）', [
          c.status === 'warn' ? $t('警告') : c.status === 'fail' ? $t('异常') : $t('未知'),
          c.name, c.detail || c.status]),
        impact_scope: c.detail_ref || c.target_id || '',
        recoverable: $t('待确认'), approval: 'pending' })
    } else if (prevBad.has(c.item_id)) {
      steps.push({ id, target: c.target_name || c.target_id || '',
        action: $t('巡检已恢复：{0}', [c.name]),
        impact_scope: c.detail_ref || c.target_id || '',
        recoverable: $t('已恢复'), approval: 'approved' })
      completedIds.push(id)
    }
  }
  for (const s of schedules || []) {
    if (s.last_status !== 'awaiting_approval') continue
    steps.push({ id: `schedule-${s.id}`, target: s.name || s.id,
      action: $t('自动化运行等待审批（在运行中心批准/拒绝）'),
      impact_scope: s.id, recoverable: $t('待确认'), approval: 'pending' })
  }
  return { steps: steps.slice(0, 50), completedIds }
}

/** 真实材料组装：只收有内容的数据源，来源与类型如实标注。 */
export function materialsFromData({ checkHistory, slowSamples, indexes,
  evidence, auditEntries, assetName } = {}) {
  const out = []
  const last = checkHistory?.[checkHistory.length - 1]
  if (last?.conclusions?.length) {
    out.push({ id: 'material-check', kind: 'check',
      title: $t('最近巡检结论'), source: $t('项目巡检'),
      content: last.conclusions.map((c) =>
        `${c.name} ${c.target_name} ${c.status} ${c.actual ?? ''}${c.unit || ''} ${c.detail || ''}`)
        .join('\n').slice(0, 4000), selected: false })
  }
  if (slowSamples?.length) {
    out.push({ id: 'material-slow', kind: 'slow_query',
      title: $t('慢查询样本'), source: assetName || $t('当前连接'),
      content: slowSamples.join('\n').slice(0, 4000), selected: false })
  }
  if (indexes?.length) {
    out.push({ id: 'material-indexes', kind: 'schema',
      title: $t('已有索引清单'), source: assetName || $t('当前连接'),
      content: indexes.join('\n').slice(0, 4000), selected: false })
  }
  if (evidence?.length) {
    out.push({ id: 'material-evidence', kind: 'incident',
      title: $t('异常证据'), source: $t('监控总览'),
      content: evidence.map((e) => `${e.title} ${e.detail || ''}`)
        .join('\n').slice(0, 4000), selected: false })
  }
  const badAudit = (auditEntries || [])
    .filter((e) => ['failed', 'unknown', 'partial'].includes(e.result))
  if (badAudit.length) {
    out.push({ id: 'material-audit', kind: 'audit',
      title: $t('近期异常审计'), source: $t('操作审计'),
      content: badAudit.slice(0, 20).map((e) =>
        `${e.action} ${e.target || e.asset_name || ''} ${e.result} ${e.detail || ''}`)
        .join('\n').slice(0, 4000), selected: false })
  }
  return out
}
