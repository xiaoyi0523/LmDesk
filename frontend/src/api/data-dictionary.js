// 数据库智能治理（审计五第三节-3）：基于已有 db_schema 结构拉取
// 做注释缺失率统计与数据字典导出。纯函数：输入结构、输出统计/Markdown，
// 不发请求、不写库；注释缺失如实标记，绝不用猜测注释填充。
// 结构形状：{database, tables:[{name, comment, columns:[
//   {name, data_type, nullable, primary_key, comment, default?}]}]}

import { t as $t } from '../locales/index.js'
const hasComment = (c) => typeof c === 'string' && c.trim().length > 0
const rate = (missing, total) =>
  total > 0 ? Math.round((missing / total) * 1000) / 10 : 0

/** 注释缺失率统计：总体 + 逐表（按缺失率降序，治理优先看最差的）。 */
export function commentCoverage(schema = {}) {
  const tables = Array.isArray(schema?.tables) ? schema.tables : []
  let columns = 0, missingColumns = 0, missingTables = 0
  const perTable = tables.map((t) => {
    const cols = Array.isArray(t?.columns) ? t.columns : []
    const miss = cols.filter((c) => !hasComment(c?.comment)).length
    columns += cols.length
    missingColumns += miss
    const tableMissing = !hasComment(t?.comment)
    if (tableMissing) missingTables += 1
    return {
      name: String(t?.name || ''),
      comment: hasComment(t?.comment) ? t.comment.trim() : '',
      tableMissing,
      columns: cols.length,
      missingColumns: miss,
      missingRate: rate(miss, cols.length),
    }
  }).sort((a, b) => b.missingRate - a.missingRate
    || b.missingColumns - a.missingColumns
    || a.name.localeCompare(b.name))
  return {
    database: String(schema?.database || ''),
    tables: tables.length,
    missingTables,
    tableMissingRate: rate(missingTables, tables.length),
    columns,
    missingColumns,
    columnMissingRate: rate(missingColumns, columns),
    // 总体缺失率：表注释与字段注释合并口径（分母=表数+字段数）
    overallMissingRate: rate(missingTables + missingColumns,
      tables.length + columns),
    perTable,
  }
}

const mdCell = (v) => String(v ?? '')
  .replace(/\|/g, '\\|').replace(/\r?\n/g, ' ').trim()

/** 数据字典 Markdown：概览（含缺失率）+ 逐表字段表
 *  （字段/类型/可空/主键/注释/缺失标记）。meta 带来源与生成时间，
 *  导出文件可核实出处；缺失注释写「⚠ 缺失」不留空白假装完整。 */
export function dataDictionaryMarkdown(schema = {}, meta = {}) {
  const cov = commentCoverage(schema)
  const tables = Array.isArray(schema?.tables) ? schema.tables : []
  const lines = []
  lines.push($t("# 数据字典{0}", [cov.database ? ` · ${mdCell(cov.database)}` : '']))
  lines.push('')
  if (meta.assetName) lines.push($t("- 连接：{0}", [mdCell(meta.assetName)]))
  if (meta.generatedAt)
    lines.push($t("- 生成时间：{0}", [new Date(meta.generatedAt).toLocaleString()]))
  lines.push($t("- 表：{0} 张（缺表注释 {1}，缺失率 {2}%）", [cov.tables, cov.missingTables, cov.tableMissingRate]))
  lines.push($t("- 字段：{0} 个（缺字段注释 {1}，缺失率 {2}%）", [cov.columns, cov.missingColumns, cov.columnMissingRate]))
  lines.push($t("- 总体注释缺失率：{0}%", [cov.overallMissingRate]))
  lines.push('')
  if (!tables.length) {
    lines.push('> 该库下暂无表（或结构拉取为空），无字典可导出。')
    return lines.join('\n') + '\n'
  }
  lines.push('## 注释缺失率（逐表）')
  lines.push('')
  lines.push('| 表 | 表注释 | 字段数 | 缺注释字段 | 缺失率 |')
  lines.push('| --- | --- | ---: | ---: | ---: |')
  for (const t of cov.perTable)
    lines.push(`| ${mdCell(t.name)} | ${t.tableMissing ? '⚠ 缺失' : mdCell(t.comment)} | ${t.columns} | ${t.missingColumns} | ${t.missingRate}% |`)
  lines.push('')
  // 明细按表名字典序（查阅稳定），缺失率表已按严重度排序
  const sorted = [...tables].sort((a, b) =>
    String(a?.name || '').localeCompare(String(b?.name || '')))
  for (const t of sorted) {
    lines.push(`## ${mdCell(t?.name)}${hasComment(t?.comment) ? ` · ${mdCell(t.comment)}` : ' · ⚠ 缺表注释'}`)
    lines.push('')
    lines.push('| 字段 | 类型 | 可空 | 主键 | 注释 |')
    lines.push('| --- | --- | --- | --- | --- |')
    for (const c of t?.columns || [])
      lines.push(`| ${mdCell(c?.name)} | ${mdCell(c?.data_type || '—')} | ${c?.nullable === false ? '否' : '是'} | ${c?.primary_key ? '是' : ''} | ${hasComment(c?.comment) ? mdCell(c.comment) : '⚠ 缺失'} |`)
    lines.push('')
  }
  return lines.join('\n')
}

/** 导出文件名：库名清洗后拼日期，避免非法字符。 */
export function dictionaryFileName(schema = {}, now = new Date()) {
  const db = String(schema?.database || 'database')
    .replace(/[^\w.-]+/g, '_').slice(0, 60) || 'database'
  const d = now instanceof Date ? now : new Date(now)
  const pad = (n) => String(n).padStart(2, '0')
  return $t("数据字典-{0}-{1}{2}{3}.md", [db, d.getFullYear(), pad(d.getMonth() + 1), pad(d.getDate())])
}
