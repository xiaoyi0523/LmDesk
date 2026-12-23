// 表数据编辑整批安全接线（SAFE02/05/06 + 审计 DB-01~04）：一次预览 +
// 写前快照 + 逆向恢复计划 + 脱敏值禁存。MysqlView / DbGenericView 共用。
// DB-01 新增撤销只认真实主键（草稿填满或插入返回），无唯一键禁用撤销；
// DB-02 同行多列聚合为一条 UPDATE，整行旧值做乐观锁；
// DB-03 逆向 UPDATE 同样按行聚合，定位用全部字段变更后的整行；
// DB-04 恢复计划带每条的预期校验行数/影响行数，严格核对后才算成功。
import { t as $t } from '../../locales/index.js'
import { basePreview, isMaskedValue } from '../safety/safety.js'
import { sqlLiteral, fmtCell } from '../../api/real.js'

const cellText = (v) => (v === null || v === undefined ? null : fmtCell(v))
// {$lm_bigint:'…'} 是标量传输标记（DB-05），不算对象列
const isObj = (v) => v !== null && typeof v === 'object'
  && !(Object.keys(v).length === 1 && typeof v.$lm_bigint === 'string')
// 影响行数不可靠/异步 mutation 的方言：恢复时只做事前计数校验，不核 affected
const NO_AFFECTED = new Set(['clickhouse', 'cassandra', 'doris', 'starrocks', 'tdengine'])
export const affectedVerifiable = (kind) => !NO_AFFECTED.has(String(kind || '').toLowerCase())

/** edits 按行聚合（DB-02）：同行多列一次更新，不再逐格用原行条件。 */
export function groupEditsByRow(edits) {
  const groups = []
  const byKey = new Map()
  for (const e of edits || []) {
    const key = e.r !== undefined && e.r !== null ? 'r:' + e.r : 'row:' + JSON.stringify(e.row)
    let g = byKey.get(key)
    if (!g) {
      g = { r: e.r ?? null, row: [...e.row], cells: [], keys: [] }
      byKey.set(key, g); groups.push(g)
    }
    const exist = g.cells.findIndex(c => c.c === e.c)
    if (exist >= 0) g.cells[exist] = { c: e.c, v: e.v }
    else g.cells.push({ c: e.c, v: e.v })
    if (e.key) g.keys.push(e.key)
  }
  return groups
}

/** 聚合 UPDATE：SET 全部变更列，WHERE 为修改前整行（乐观锁，DB-02）。 */
export function buildRowUpdate({ table, cols, group, qi, whereClause }) {
  const set = group.cells.map(({ c, v }) =>
    qi(cols[c]) + ' = ' + (v === '' || v === null || v === undefined ? 'NULL' : sqlLiteral(v))).join(', ')
  const w = whereClause(group.row)
  return w ? 'UPDATE ' + table + ' SET ' + set + ' WHERE ' + w : null
}

// ---- 主键发现（DB-01）：查不到/不支持返回 null（未知），无主键返回 [] ----
const esc = (s) => String(s ?? '').replace(/'/g, "''")
export function pkQueryFor(kind, { database = '', schema = '', table = '' } = {}) {
  if (!table) return null
  switch (String(kind || '').toLowerCase()) {
    case 'mysql': case 'doris': case 'starrocks':
      return database ? `SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${esc(database)}' AND TABLE_NAME='${esc(table)}' AND COLUMN_KEY='PRI' ORDER BY ORDINAL_POSITION` : null
    case 'postgres': case 'duckdb':
      return schema ? `SELECT kcu.column_name FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage kcu ON tc.constraint_name=kcu.constraint_name AND tc.table_schema=kcu.table_schema WHERE tc.constraint_type='PRIMARY KEY' AND tc.table_schema='${esc(schema)}' AND tc.table_name='${esc(table)}' ORDER BY kcu.ordinal_position` : null
    case 'sqlite':
      return `PRAGMA ${schema || 'main'}.table_info('${esc(table)}')`
    case 'sql_server':
      return database && schema ? `SELECT kcu.COLUMN_NAME FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu ON tc.CONSTRAINT_NAME=kcu.CONSTRAINT_NAME WHERE tc.CONSTRAINT_TYPE='PRIMARY KEY' AND tc.TABLE_CATALOG='${esc(database)}' AND tc.TABLE_SCHEMA='${esc(schema)}' AND tc.TABLE_NAME='${esc(table)}' ORDER BY kcu.ORDINAL_POSITION` : null
    case 'clickhouse':
      return database ? `SELECT name FROM system.columns WHERE database='${esc(database)}' AND table='${esc(table)}' AND is_in_primary_key=1 ORDER BY position` : null
    default:
      return null
  }
}
export function parsePkRows(kind, rows) {
  if (!Array.isArray(rows)) return null
  if (String(kind).toLowerCase() === 'sqlite') {
    // PRAGMA table_info 行：[cid, name, type, notnull, dflt, pk序号]
    return rows.filter(r => Number(r?.[5]) > 0)
      .sort((a, b) => Number(a[5]) - Number(b[5])).map(r => String(r[1]))
  }
  return rows.map(r => String(Array.isArray(r) ? r[0] : r)).filter(Boolean)
}

/** 插入后取真实主键的方式（DB-01）；不支持返回 null。
 *  注意驱动对 INSERT 走 execute 不回行，RETURNING/OUTPUT 会被丢弃，
 *  故 PG 用 CTE 包裹成 SELECT、SQLite/MySQL 同连接紧跟取 ID 函数；
 *  DuckDB/SQLServer 无可靠回行通道，缺主键时撤销禁用。 */
export function insertPkCapture(kind, pkCols, qi) {
  if (!pkCols?.length) return null
  switch (String(kind || '').toLowerCase()) {
    case 'mysql': return { mode: 'last-insert-id', sql: 'SELECT LAST_INSERT_ID() AS lm_last_id' }
    case 'sqlite': return { mode: 'last-insert-id', sql: 'SELECT last_insert_rowid() AS lm_last_id' }
    case 'postgres':
      return { mode: 'cte-returning', clause: ' RETURNING ' + pkCols.map(qi).join(', '),
        select: 'SELECT ' + pkCols.map(qi).join(', ') + ' FROM lm_ins' }
    default: return null
  }
}
/** 从插入执行结果里提取主键值；取不到/为空返回 null（撤销禁用）。 */
export function extractInsertedPk(kind, pkCols, missingPk, result) {
  const sets = Array.isArray(result) ? result : [result]
  const rowSet = [...sets].reverse().find(s => Array.isArray(s?.rows) && s.rows.length)
  const row = rowSet?.rows?.[0]
  if (!row) return null
  const out = {}
  if (['mysql', 'sqlite'].includes(String(kind).toLowerCase())) {
    if (missingPk.length !== 1) return null
    const v = Array.isArray(row) ? row[0] : row.lm_last_id
    if (v === null || v === undefined || v === '' || Number(v) === 0) return null
    out[missingPk[0]] = v
    return out
  }
  const cols = rowSet.columns || []
  for (const c of pkCols) {
    const i = cols.indexOf(c)
    const v = Array.isArray(row) ? (i >= 0 ? row[i] : row[pkCols.indexOf(c)]) : row[c]
    if (v === null || v === undefined || v === '') return null
    out[c] = v
  }
  return out
}

const pkCond = (pkCols, values, qi) => {
  if (!pkCols?.length) return ''
  const parts = []
  for (const c of pkCols) {
    const v = values?.[c]
    if (v === null || v === undefined || v === '' || isObj(v)) return ''
    parts.push(qi(c) + ' = ' + sqlLiteral(v))
  }
  return parts.join(' AND ')
}
const rowPkValues = (cols, pkCols, row) =>
  Object.fromEntries((pkCols || []).map(c => [c, row[cols.indexOf(c)]]))

function deleteInsertedItem({ table, cols, draft, pkCols, pkValues, qi, expectAffected }) {
  const wPk = pkCond(pkCols, pkValues, qi)
  if (!wPk) return null
  // 主键 + 草稿提供的完整新值做乐观条件：行已被改过则计数不为 1，恢复中止
  const extra = cols.map((c, i) => [c, draft[i]])
    .filter(([c, v]) => !pkCols.includes(c) && v !== '' && v !== null && v !== undefined && !isObj(v))
    .map(([c, v]) => qi(c) + ' = ' + sqlLiteral(v))
  const w = [wPk, ...extra].join(' AND ')
  return {
    kind: 'delete-inserted', sql: 'DELETE FROM ' + table + ' WHERE ' + w,
    checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
    expectCheck: 1, expectAffected,
  }
}

/** edits: [{r,c,v,row}] deletes: [{r,row}] draft: array|null
 *  pkCols: string[]|null（null=未知） dialect: canonical kind */
export function buildTableBatch({ asset, qualName, cols, edits, deletes, draft, qi, whereClause, pkCols = null, dialect = '' }) {
  for (const e of edits) {
    const orig = e.row[e.c]
    if (isMaskedValue(cols[e.c], orig, e.v)) {
      throw new Error($t('字段「{0}」当前为脱敏展示，不能把脱敏值保存为真实值', [cols[e.c]]))
    }
  }
  const groups = groupEditsByRow(edits)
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
    estimatedRows: groups.length + deletes.length + (draft ? 1 : 0),
    filter: JSON.stringify(changes),
  })
  const expectAffected = affectedVerifiable(dialect) ? 1 : null
  const notes = []
  let complete = true // 编辑/删除部分的撤销是否完整（新增单独计）
  const editRows = new Set(groups.map(g => g.r).filter(r => r !== null))
  // 逆向顺序与执行相反：新增撤销 → 删除重插 → 编辑改回
  const updateItems = []
  for (const g of [...groups].reverse()) {
    const afterRow = [...g.row]
    for (const { c, v } of g.cells) afterRow[c] = v === '' ? null : v
    const wFull = whereClause(afterRow)
    const wPk = pkCond(pkCols, rowPkValues(cols, pkCols, afterRow), qi)
    const locatable = !!wPk || (!!wFull && !afterRow.some(isObj))
    if (!locatable) { complete = false; notes.push($t('有编辑行无法唯一定位，该批不可自动撤销')); continue }
    const w = [wPk, wFull].filter(Boolean).join(' AND ')
    const set = g.cells.map(({ c }) => qi(cols[c]) + ' = '
      + (g.row[c] === null || g.row[c] === undefined ? 'NULL' : sqlLiteral(g.row[c]))).join(', ')
    updateItems.push({
      kind: 'update', sql: 'UPDATE ' + table + ' SET ' + set + ' WHERE ' + w,
      checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
      expectCheck: 1, expectAffected,
    })
  }
  const reinsertItems = []
  for (const d of [...deletes].reverse()) {
    if (d.r !== undefined && d.r !== null && editRows.has(d.r)) {
      complete = false; notes.push($t('同一行同时编辑又删除，该批不可自动撤销')); continue
    }
    if (d.row.some(isObj)) { complete = false; notes.push($t('删除行含对象列，无法自动恢复')); continue }
    const w = pkCond(pkCols, rowPkValues(cols, pkCols, d.row), qi) || whereClause(d.row)
    if (!w) { complete = false; notes.push($t('删除行无法定位，该批不可自动撤销')); continue }
    reinsertItems.push({
      kind: 'reinsert',
      sql: 'INSERT INTO ' + table + ' (' + cols.map(qi).join(', ') + ') VALUES ('
        + d.row.map(v => (v === null || v === undefined ? 'NULL' : sqlLiteral(v))).join(', ') + ')',
      checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
      expectCheck: 0, expectAffected,
    })
  }
  // DB-01：新增撤销必须有真实主键；草稿填满可立即生成，缺失等插入返回回填，
  // 无主键/未知/方言取不到返回主键一律禁用（不按输入值猜删）。
  let insertUndo = { state: 'none' }
  let insertItem = null
  let insertComplete = true
  if (draft) {
    const draftPk = Object.fromEntries((pkCols || []).map(c => [c, draft[cols.indexOf(c)]]))
    const missingPk = (pkCols || []).filter(c =>
      draftPk[c] === '' || draftPk[c] === null || draftPk[c] === undefined)
    if (!pkCols?.length) {
      insertUndo = { state: 'unavailable', missingPk: [] }
      insertComplete = false; notes.push($t('该表无可用唯一主键，新增行不可自动撤销'))
    } else if (!missingPk.length) {
      insertUndo = { state: 'ready', missingPk: [], pkValues: draftPk }
      insertItem = deleteInsertedItem({ table, cols, draft, pkCols, pkValues: draftPk, qi, expectAffected })
      if (!insertItem) insertComplete = false
    } else if (insertPkCapture(dialect, pkCols, qi)
      && !(['mysql', 'sqlite'].includes(String(dialect).toLowerCase()) && missingPk.length > 1)) {
      insertUndo = { state: 'pending-pk', missingPk }
      insertComplete = false // 回填真实主键前不可撤销，防快照先行落盘被误用
      notes.push($t('新增行主键待插入后回填，回填前不可自动撤销'))
    } else {
      insertUndo = { state: 'unavailable', missingPk }
      insertComplete = false; notes.push($t('无法取得新增行真实主键，新增行不可自动撤销'))
    }
  }
  const plan = [...(insertItem ? [insertItem] : []), ...reinsertItems, ...updateItems]
  const planComplete = complete && insertComplete
  const snapshot = {
    id: 'snap-table-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 8),
    kind: 'table', table, database: asset?.database || '', dialect,
    cols: [...cols], pkCols: pkCols ? [...pkCols] : null,
    before: [...groups.map(g => g.row), ...deletes.map(d => d.row)],
    after: changes,
    restorePlan: plan,
    restoreSql: plan.map(p => p.sql),
    checkSql: plan.map(p => p.checkSql),
    insertUndo: draft ? { ...insertUndo, draft: [...draft] } : { state: 'none' },
    planComplete, planCompleteExcludingInsert: complete,
    recoverable: planComplete && plan.length > 0,
    note: notes.join('；') || (plan.length ? '' : $t('无可定位行，未生成逆向 SQL，无法自动恢复')),
  }
  return { preview, snapshot, groups, insertUndo }
}

/** 整批提交结束后结算快照（DB-01/04）：插入成败与真实主键决定撤销计划，
 *  返回 updateSnapshot 的 patch；未实际写入任何行时撤销一律禁用。 */
export function settleTableSnapshot(snapshot, { insertOutcome = 'none', pkValues = null, applied = 0, qi } = {}) {
  let plan = (snapshot.restorePlan || []).filter(p => p.kind !== 'delete-inserted')
  let complete = snapshot.planCompleteExcludingInsert !== false
  const notes = []
  const iu = snapshot.insertUndo || { state: 'none' }
  let insertReady = false
  if (iu.state !== 'none' && insertOutcome === 'applied') {
    const merged = { ...(iu.pkValues || {}), ...(pkValues || {}) }
    const item = snapshot.pkCols?.length && qi
      ? deleteInsertedItem({
          table: snapshot.table, cols: snapshot.cols || [], draft: iu.draft || [],
          pkCols: snapshot.pkCols, pkValues: merged, qi,
          expectAffected: affectedVerifiable(snapshot.dialect) ? 1 : null,
        }) : null
    if (item) { plan = [item, ...plan]; insertReady = true }
    else { complete = false; notes.push($t('未取得新增行真实主键，新增行不可自动撤销')) }
  }
  // 新增未执行/失败时计划不含新增项，其余部分完整性以 planCompleteExcludingInsert 为准
  const recoverable = complete && plan.length > 0 && applied > 0
  return {
    status: 'completed',
    restorePlan: plan,
    restoreSql: plan.map(p => p.sql),
    checkSql: plan.map(p => p.checkSql),
    insertUndo: { ...iu, state: insertReady ? 'ready' : iu.state },
    planComplete: complete,
    recoverable,
    note: notes.join('；') || (recoverable ? '' : snapshot.note || ''),
  }
}

/** 结算前复核捕获的主键确实唯一定位新增行（防 last_insert_rowid 与
 *  非 rowid 主键不一致等情况误启用撤销）；复核不过则撤销禁用。 */
export async function settleVerified(snapshot, opts, countQuery) {
  const patch = settleTableSnapshot(snapshot, opts)
  const item = patch.restorePlan.find(p => p.kind === 'delete-inserted')
  if (!item || opts.insertOutcome !== 'applied' || !opts.pkValues) return patch
  const n = await countQuery(item.checkSql).catch(() => NaN)
  if (n === 1) return patch
  return settleTableSnapshot(snapshot, { ...opts, pkValues: null })
}

// ---- DB-04 恢复严格校验 ----
/** 取恢复计划；旧快照无 plan 时按 restoreSql/checkSql 顺序推导预期行数
 *  （重插预期旧行不存在=0，更新/删新增预期恰 1 行）。 */
export function restorePlanOf(snap, kindHint = '') {
  if (Array.isArray(snap?.restorePlan) && snap.restorePlan.length) return snap.restorePlan
  const sqls = snap?.restoreSql || []
  const checks = snap?.checkSql || []
  const expectAffected = affectedVerifiable(snap?.dialect || kindHint) ? 1 : null
  return sqls.map((sql, i) => {
    const verb = (String(sql).trim().match(/^[a-zA-Z]+/) || [''])[0].toUpperCase()
    return {
      kind: verb === 'INSERT' ? 'reinsert' : verb === 'DELETE' ? 'delete-inserted' : 'update',
      sql, checkSql: checks[i] || null,
      expectCheck: verb === 'INSERT' ? 0 : 1, expectAffected,
    }
  })
}
/** counts 与 plan 等长；NaN/非整数/与预期不等一律冲突（DB-04）。 */
export function checkRestoreCounts(plan, counts) {
  const conflicts = []
  plan.forEach((p, i) => {
    const n = counts?.[i]
    if (!p.checkSql || !Number.isInteger(n) || n !== p.expectCheck) conflicts.push(i)
  })
  return { ok: conflicts.length === 0, conflicts }
}
/** 恢复执行 SQL：支持事务的方言整批一个事务（单次 dbExecute 同连接顺序执行，
 *  任一语句报错连接断开即回滚）；不支持的方言逐句拼接、靠 affected 严格核对。 */
export function restoreTxSql(kind, plan) {
  const stmts = plan.map(p => p.sql)
  switch (String(kind || '').toLowerCase()) {
    case 'mysql': case 'doris': case 'starrocks':
      return { sql: ['START TRANSACTION', ...stmts, 'COMMIT'].join(';\n'), offset: 1, transactional: true }
    case 'postgres': case 'sqlite': case 'duckdb': case 'sql_server':
      return { sql: ['BEGIN TRANSACTION', ...stmts, 'COMMIT'].join(';\n'), offset: 1, transactional: true }
    default:
      return { sql: stmts.join(';\n'), offset: 0, transactional: false }
  }
}
/** 核对每条恢复语句的 affected 与预期严格相等（DB-04）。 */
export function verifyRestoreAffected(plan, results, offset = 0) {
  const sets = Array.isArray(results) ? results : [results]
  const bad = []
  plan.forEach((p, i) => {
    if (p.expectAffected === null || p.expectAffected === undefined) return
    const aff = sets[offset + i]?.affected
    if (!Number.isInteger(aff) || aff !== p.expectAffected) bad.push(i)
  })
  return { ok: bad.length === 0, bad }
}
