// 表数据编辑整批安全接线（SAFE02/05/06）：一次预览 + 写前快照 +
// 逆向 SQL 恢复 + 脱敏值禁存。MysqlView / DbGenericView 共用。
import { t as $t } from '../../locales/index.js'
import { basePreview, isMaskedValue } from '../safety/safety.js'
import { sqlLiteral } from '../../api/real.js'

const cellText = (v) => (v === null || v === undefined ? null : String(v))

/** edits: [{c,v,row}] deletes: [{row}] draft: array|null */
export function buildTableBatch({ asset, qualName, cols, edits, deletes, draft, qi, whereClause }) {
  for (const e of edits) {
    const orig = e.row[e.c]
    if (isMaskedValue(cols[e.c], orig, e.v)) {
      throw new Error($t('字段「{0}」当前为脱敏展示，不能把脱敏值保存为真实值', [cols[e.c]]))
    }
  }
  const changes = [
    ...edits.map(e => ({ field: cols[e.c], before: cellText(e.row[e.c]), after: e.v === '' ? null : e.v })),
    ...deletes.map(d => ({
      field: $t('删除行'), before: d.row.map(cellText).join(' | '), after: null,
    })),
    ...(draft ? [{ field: $t('新增行'), before: null, after: draft.join(' | ') }] : []),
  ]
  const table = qualName()
  const preview = basePreview(asset || {}, {
    database: asset?.database || '', table,
    summary: $t('提交表格修改：更新 {0} 处、删除 {1} 行{2}',
      [edits.length, deletes.length, draft ? $t('、新增 1 行') : '']),
    changes, deleteCount: deletes.length,
    estimatedRows: edits.length + deletes.length + (draft ? 1 : 0),
    filter: JSON.stringify(changes),
  })
  // 逆向 SQL：更新改回原值（按新行全列定位）、删除重新插入、新增按值删除
  const restoreSql = []
  const checkSql = []
  for (const e of edits) {
    const afterRow = [...e.row]; afterRow[e.c] = e.v === '' ? null : e.v
    const wAfter = whereClause(afterRow)
    if (wAfter) {
      restoreSql.push('UPDATE ' + table + ' SET ' + qi(cols[e.c]) + ' = '
        + (e.row[e.c] === null || e.row[e.c] === undefined ? 'NULL' : sqlLiteral(e.row[e.c]))
        + ' WHERE ' + wAfter)
      checkSql.push('SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + wAfter)
    }
  }
  for (const d of deletes) {
    restoreSql.push('INSERT INTO ' + table + ' (' + cols.map(qi).join(', ') + ') VALUES ('
      + d.row.map(v => (v === null || v === undefined ? 'NULL' : sqlLiteral(v))).join(', ') + ')')
    const w = whereClause(d.row)
    if (w) checkSql.push('SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w)
  }
  if (draft) {
    const entries = cols.map((c, i) => [c, draft[i]]).filter(([, v]) => v !== '')
    if (entries.length) {
      const w = entries.map(([c, v]) => qi(c) + ' = ' + sqlLiteral(v)).join(' AND ')
      restoreSql.push('DELETE FROM ' + table + ' WHERE ' + w)
      checkSql.push('SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w)
    }
  }
  const snapshot = {
    kind: 'table', table, database: asset?.database || '',
    before: [...edits.map(e => e.row), ...deletes.map(d => d.row)],
    after: changes, restoreSql, checkSql,
    recoverable: restoreSql.length > 0,
    note: restoreSql.length ? '' : $t('无可定位行，未生成逆向 SQL，无法自动恢复'),
  }
  return { preview, snapshot }
}
