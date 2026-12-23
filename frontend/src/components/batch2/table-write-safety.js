// 表数据编辑整批安全接线（SAFE02/05/06 + 审计 DB-01~04 + 第三轮 R01~R03）：
// 一次预览 + 写前快照 + 逆向恢复计划 + 脱敏值禁存。MysqlView / DbGenericView 共用。
// DB-01 新增撤销只认真实主键（草稿填满或插入返回），无唯一键禁用撤销；
// R01 身份必须来自插入语句本身：SQLite/PG 用 INSERT ... RETURNING 完整主键
// （含 TEXT PK / WITHOUT ROWID / 复合 PK / 默认 UUID / 触发器改值），禁止用
// last_insert_rowid 猜逻辑主键；MySQL 仅已确认 AUTO_INCREMENT 列才用
// LAST_INSERT_ID；ClickHouse 排序主键非唯一约束，永不生成删新增计划；
// 旧版快照（无版本/无身份证明）的删新增恢复一律禁用。
// DB-02 同行多列聚合为一条 UPDATE，整行旧值做乐观锁；
// DB-03 逆向 UPDATE 同样按行聚合，定位用全部字段变更后的整行；
// DB-04/R02 恢复校验在事务内完成：计数守卫 + 写 + affected 守卫同连接
// 同事务，任一不符守卫语句报错、后端回滚，COMMIT 永不先于校验；
// 非事务方言显式部分恢复，绝不承诺原子。
// R03 部分提交只含已确认执行的 op：快照带 ops 清单与状态
// （pending/applied/failed/unknown/not-attempted），结算前不可恢复。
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
// 主键只是排序键、非唯一约束的方言（R01）：不得据此定位删行
const NON_UNIQUE_PK = new Set(['clickhouse'])
// 可证明新增行身份的来源（R01）：RETURNING 返回 / 已确认自增列 / 草稿填满主键
export const IDENTITY_PROOFS = new Set(['returning', 'auto-increment', 'draft-pk'])
export const SNAPSHOT_VERSION = 2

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
      // R01：同时取 EXTRA，只有确认 AUTO_INCREMENT 才允许 LAST_INSERT_ID
      return database ? `SELECT COLUMN_NAME, EXTRA FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${esc(database)}' AND TABLE_NAME='${esc(table)}' AND COLUMN_KEY='PRI' ORDER BY ORDINAL_POSITION` : null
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
/** 主键元数据（R01）：MySQL 哪些主键列已确认 AUTO_INCREMENT。
 *  查不到/格式不对一律返回空集（未确认），绝不默认放行 LAST_INSERT_ID。 */
export function parsePkMeta(kind, rows) {
  const autoIncrement = []
  if (String(kind || '').toLowerCase() === 'mysql' && Array.isArray(rows)) {
    for (const r of rows) {
      if (Array.isArray(r) && /auto_increment/i.test(String(r[1] ?? ''))) {
        autoIncrement.push(String(r[0]))
      }
    }
  }
  return { autoIncrement }
}

/** 插入后取真实主键的方式（R01）；不支持/未确认返回 null（撤销禁用，
 *  插入本身照常执行）。驱动对裸 INSERT 走 execute 不回行，故
 *  SQLite/PG 用 INSERT ... RETURNING 同语句返回
 *  完整主键与整行新值（默认值/触发器改值以返回为准）；
 *  MySQL 仅缺失主键恰为已确认 AUTO_INCREMENT 列时同连接紧跟
 *  LAST_INSERT_ID()；last_insert_rowid 永不使用（rowid 不是逻辑主键，
 *  TEXT PK 时会定位到另一条原有记录）。DuckDB/SQLServer 无可靠回行
 *  通道，缺主键时撤销禁用。 */
export function insertPkCapture(kind, pkCols, qi, { cols = null, pkMeta = null, missingPk = null } = {}) {
  if (!pkCols?.length) return null
  const k = String(kind || '').toLowerCase()
  if (NON_UNIQUE_PK.has(k)) return null
  switch (k) {
    case 'mysql': {
      const missing = missingPk || pkCols
      if (missing.length !== 1) return null
      if (!(pkMeta?.autoIncrement || []).includes(missing[0])) return null
      return { mode: 'last-insert-id', proof: 'auto-increment',
        sql: 'SELECT LAST_INSERT_ID() AS lm_last_id' }
    }
    case 'sqlite': case 'postgres': {
      const retCols = (cols?.length ? cols : pkCols)
      // 裸 INSERT ... RETURNING 同语句回行（SQLite 不支持数据修改 CTE；
      // 后端 returns_rows 分类负责取行，见 lm-db sql_text）
      return { mode: 'returning', proof: 'returning',
        clause: ' RETURNING ' + retCols.map(qi).join(', ') }
    }
    default: return null
  }
}
/** 从插入执行结果提取已证明身份（R01）；证明不足返回 null。
 *  返回 { pkValues, rowValues, proof }：rowValues 为 RETURNING 整行
 *  （含默认值/触发器结果），MySQL 自增路径为 null。 */
export function extractInsertedIdentity(kind, pkCols, missingPk, result,
  { cols = null, pkMeta = null } = {}) {
  const k = String(kind || '').toLowerCase()
  const sets = Array.isArray(result) ? result : [result]
  const rowSet = [...sets].reverse().find(s => Array.isArray(s?.rows) && s.rows.length)
  const row = rowSet?.rows?.[0]
  if (!row) return null
  if (k === 'mysql') {
    // 未确认 AUTO_INCREMENT 时 LAST_INSERT_ID 不能证明身份（R01）
    if (!missingPk || missingPk.length !== 1) return null
    if (!(pkMeta?.autoIncrement || []).includes(missingPk[0])) return null
    const v = Array.isArray(row) ? row[0] : row.lm_last_id
    if (v === null || v === undefined || v === '' || Number(v) === 0) return null
    return { pkValues: { [missingPk[0]]: v }, rowValues: null, proof: 'auto-increment' }
  }
  if (k !== 'sqlite' && k !== 'postgres') return null
  // RETURNING 单行插入恰返回一行；多行说明身份不唯一，禁用撤销
  if (rowSet.rows.length !== 1) return null
  const retCols = rowSet.columns?.length ? rowSet.columns : (cols || pkCols)
  const valueOf = (c) => {
    const i = retCols.indexOf(c)
    return Array.isArray(row) ? (i >= 0 ? row[i] : undefined) : row[c]
  }
  const pkValues = {}
  for (const c of pkCols || []) {
    const v = valueOf(c)
    if (v === null || v === undefined || v === '' || isObj(v)) return null
    pkValues[c] = v
  }
  if (!Object.keys(pkValues).length) return null
  const rowValues = {}
  for (const c of cols || retCols) {
    const v = valueOf(c)
    if (v !== undefined) rowValues[c] = v
  }
  return { pkValues, rowValues, proof: 'returning' }
}
/** 兼容旧调用：只取主键值。 */
export function extractInsertedPk(kind, pkCols, missingPk, result, opts = {}) {
  return extractInsertedIdentity(kind, pkCols, missingPk, result, opts)?.pkValues ?? null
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

function deleteInsertedItem({ table, cols, draft, pkCols, pkValues, qi, expectAffected,
  rowValues = null, identityProof = null }) {
  if (!IDENTITY_PROOFS.has(identityProof)) return null
  const wPk = pkCond(pkCols, pkValues, qi)
  if (!wPk) return null
  // 主键 + 已知完整新值做乐观条件：行已被改过则计数不为 1，恢复中止。
  // RETURNING 整行优先（含默认值/触发器结果，NULL 也作条件）；
  // 无整行时退回草稿提供的非空值。
  const extra = rowValues
    ? cols.filter(c => !pkCols.includes(c) && c in rowValues && !isObj(rowValues[c]))
      .map(c => rowValues[c] === null || rowValues[c] === undefined
        ? qi(c) + ' IS NULL' : qi(c) + ' = ' + sqlLiteral(rowValues[c]))
    : cols.map((c, i) => [c, draft[i]])
      .filter(([c, v]) => !pkCols.includes(c) && v !== '' && v !== null && v !== undefined && !isObj(v))
      .map(([c, v]) => qi(c) + ' = ' + sqlLiteral(v))
  const w = [wPk, ...extra].join(' AND ')
  return {
    kind: 'delete-inserted', opId: 'insert', identityProof,
    sql: 'DELETE FROM ' + table + ' WHERE ' + w,
    checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
    expectCheck: 1, expectAffected,
    postCheckSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + wPk,
    expectPostCheck: 0,
  }
}

/** edits: [{r,c,v,row}] deletes: [{r,row}] draft: array|null
 *  pkCols: string[]|null（null=未知） dialect: canonical kind
 *  pkMeta: parsePkMeta 结果（MySQL 自增确认，R01） */
export function buildTableBatch({ asset, qualName, cols, edits, deletes, draft, qi, whereClause, pkCols = null, dialect = '', pkMeta = null }) {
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
  // R03：执行顺序的 op 清单（编辑组 → 删除 → 新增），结算只认已执行 op
  const ops = [
    ...groups.map((g, i) => ({ id: 'edit:' + i, kind: 'update', state: 'pending' })),
    ...deletes.map((d, i) => ({ id: 'delete:' + i, kind: 'delete', state: 'pending' })),
    ...(draft ? [{ id: 'insert', kind: 'insert', state: 'pending' }] : []),
  ]
  // 逆向顺序与执行相反：新增撤销 → 删除重插 → 编辑改回
  const updateItems = []
  ;[...groups].reverse().forEach((g, revIdx) => {
    const opId = 'edit:' + (groups.length - 1 - revIdx)
    const afterRow = [...g.row]
    for (const { c, v } of g.cells) afterRow[c] = v === '' ? null : v
    const wFull = whereClause(afterRow)
    const wPk = pkCond(pkCols, rowPkValues(cols, pkCols, afterRow), qi)
    const locatable = !!wPk || (!!wFull && !afterRow.some(isObj))
    if (!locatable) { complete = false; notes.push($t('有编辑行无法唯一定位，该批不可自动撤销')); return }
    const w = [wPk, wFull].filter(Boolean).join(' AND ')
    const wPost = [pkCond(pkCols, rowPkValues(cols, pkCols, g.row), qi),
      whereClause(g.row)].filter(Boolean).join(' AND ')
    const set = g.cells.map(({ c }) => qi(cols[c]) + ' = '
      + (g.row[c] === null || g.row[c] === undefined ? 'NULL' : sqlLiteral(g.row[c]))).join(', ')
    updateItems.push({
      kind: 'update', opId,
      sql: 'UPDATE ' + table + ' SET ' + set + ' WHERE ' + w,
      checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
      expectCheck: 1, expectAffected,
      postCheckSql: wPost ? 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + wPost : null,
      expectPostCheck: 1,
    })
  })
  const reinsertItems = []
  ;[...deletes].reverse().forEach((d, revIdx) => {
    const opId = 'delete:' + (deletes.length - 1 - revIdx)
    if (d.r !== undefined && d.r !== null && editRows.has(d.r)) {
      complete = false; notes.push($t('同一行同时编辑又删除，该批不可自动撤销')); return
    }
    if (d.row.some(isObj)) { complete = false; notes.push($t('删除行含对象列，无法自动恢复')); return }
    const w = pkCond(pkCols, rowPkValues(cols, pkCols, d.row), qi) || whereClause(d.row)
    if (!w) { complete = false; notes.push($t('删除行无法定位，该批不可自动撤销')); return }
    reinsertItems.push({
      kind: 'reinsert', opId,
      sql: 'INSERT INTO ' + table + ' (' + cols.map(qi).join(', ') + ') VALUES ('
        + d.row.map(v => (v === null || v === undefined ? 'NULL' : sqlLiteral(v))).join(', ') + ')',
      checkSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
      expectCheck: 0, expectAffected,
      postCheckSql: 'SELECT COUNT(*) AS c FROM ' + table + ' WHERE ' + w,
      expectPostCheck: 1,
    })
  })
  // DB-01/R01：新增撤销必须有已证明身份的真实主键；草稿填满可立即生成，
  // 缺失等插入 RETURNING/已确认自增回填，无主键/未知/排序主键/取不到
  // 一律禁用（不按输入值或 rowid 猜删）。
  let insertUndo = { state: 'none' }
  let insertItem = null
  let insertComplete = true
  if (draft) {
    const draftPk = Object.fromEntries((pkCols || []).map(c => [c, draft[cols.indexOf(c)]]))
    const missingPk = (pkCols || []).filter(c =>
      draftPk[c] === '' || draftPk[c] === null || draftPk[c] === undefined)
    const capture = missingPk.length
      ? insertPkCapture(dialect, pkCols, qi, { cols, pkMeta, missingPk }) : null
    if (NON_UNIQUE_PK.has(String(dialect || '').toLowerCase())) {
      insertUndo = { state: 'unavailable', missingPk }
      insertComplete = false
      notes.push($t('该表主键只是排序键、不是唯一约束，新增行不可自动撤销'))
    } else if (!pkCols?.length) {
      insertUndo = { state: 'unavailable', missingPk: [] }
      insertComplete = false; notes.push($t('该表无可用唯一主键，新增行不可自动撤销'))
    } else if (!missingPk.length) {
      insertUndo = { state: 'ready', missingPk: [], pkValues: draftPk, proof: 'draft-pk' }
      insertItem = deleteInsertedItem({ table, cols, draft, pkCols, pkValues: draftPk, qi,
        expectAffected, identityProof: 'draft-pk' })
      if (!insertItem) insertComplete = false
    } else if (capture) {
      insertUndo = { state: 'pending-pk', missingPk, proof: capture.proof }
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
    kind: 'table', version: SNAPSHOT_VERSION, settled: false,
    table, database: asset?.database || '', dialect,
    cols: [...cols], pkCols: pkCols ? [...pkCols] : null,
    before: [...groups.map(g => g.row), ...deletes.map(d => d.row)],
    after: changes,
    ops,
    restorePlan: plan,
    restoreSql: plan.map(p => p.sql),
    checkSql: plan.map(p => p.checkSql),
    insertUndo: draft ? { ...insertUndo, draft: [...draft] } : { state: 'none' },
    planComplete, planCompleteExcludingInsert: complete,
    // R03：结算前一律不可恢复——崩溃/未执行完时计划可能含未执行行
    recoverable: false,
    note: notes.join('；') || (plan.length ? '' : $t('无可定位行，未生成逆向 SQL，无法自动恢复')),
  }
  return { preview, snapshot, groups, insertUndo }
}

/** 整批提交结束后结算快照（R01/R03）：恢复计划只含已确认执行的 op，
 *  未执行/失败/结果未知的 op 不进计划；已执行 op 若缺逆向项（如新增
 *  未取得已证明主键）整批不可自动撤销。返回 updateSnapshot 的 patch。
 *  appliedOps: 已确认执行的 opId 数组（首选）；仅传 applied 计数时按
 *  执行顺序取前缀（写入器遇失败即停，成功项必为前缀）。 */
export function settleTableSnapshot(snapshot, { insertOutcome = 'none', pkValues = null,
  rowValues = null, identityProof = null, applied = 0, appliedOps = null,
  opStates = null, qi } = {}) {
  const ops = (snapshot.ops || []).map(o => ({ ...o }))
  const appliedSet = new Set(appliedOps
    || ops.slice(0, Math.max(0, applied)).map(o => o.id))
  if (insertOutcome !== 'applied') appliedSet.delete('insert')
  const notes = []
  // 编辑/删除逆向项：只保留已执行 op 的（R03 核心）
  let plan = (snapshot.restorePlan || [])
    .filter(p => p.kind !== 'delete-inserted' && p.opId && appliedSet.has(p.opId))
  const covered = new Set(plan.map(p => p.opId))
  let insertReady = false
  const iu = snapshot.insertUndo || { state: 'none' }
  if (appliedSet.has('insert')) {
    // proof 必须来自实际捕获结果；仅草稿填满主键（ready）可沿用计划证明，
    // pending-pk 时调用方没带回证明一律视为未证明（R01）
    const proof = identityProof || (iu.state === 'ready' ? iu.proof : null)
    const merged = { ...(iu.pkValues || {}), ...(pkValues || {}) }
    const item = snapshot.pkCols?.length && qi && IDENTITY_PROOFS.has(proof)
      ? deleteInsertedItem({
          table: snapshot.table, cols: snapshot.cols || [], draft: iu.draft || [],
          pkCols: snapshot.pkCols, pkValues: merged, qi, rowValues,
          expectAffected: affectedVerifiable(snapshot.dialect) ? 1 : null,
          identityProof: proof,
        }) : null
    if (item) { plan = [item, ...plan]; covered.add('insert'); insertReady = true }
    else notes.push($t('未取得新增行真实主键，新增行不可自动撤销'))
  }
  // 已执行但无逆向项 = 无法完整撤销已生效变更，整批禁用自动恢复
  const uncoveredApplied = [...appliedSet].filter(id => !covered.has(id))
  if (uncoveredApplied.length && !notes.length) {
    notes.push($t('有已执行变更无法唯一定位，该批不可自动撤销'))
  }
  for (const o of ops) {
    o.state = appliedSet.has(o.id) ? 'applied'
      : opStates?.[o.id]
        || (o.id === 'insert'
          ? (insertOutcome === 'failed' ? 'failed' : 'not-attempted')
          : 'not-attempted')
  }
  const notApplied = ops.filter(o => o.state !== 'applied')
  if (appliedSet.size > 0 && notApplied.length) {
    notes.push($t('部分提交：恢复计划仅含已确认执行的 {0} 项，另 {1} 项未执行/失败/结果未知不在计划内',
      [appliedSet.size, notApplied.length]))
  }
  const recoverable = appliedSet.size > 0 && uncoveredApplied.length === 0 && plan.length > 0
  return {
    status: ops.length && appliedSet.size === ops.length ? 'completed'
      : appliedSet.size > 0 ? 'partial' : 'failed',
    settled: true,
    ops,
    restorePlan: plan,
    restoreSql: plan.map(p => p.sql),
    checkSql: plan.map(p => p.checkSql),
    insertUndo: { ...iu, state: insertReady ? 'ready' : iu.state },
    planComplete: recoverable,
    recoverable,
    note: notes.join('；') || (recoverable ? '' : snapshot.note || ''),
  }
}

/** 结算前复核捕获的主键确实唯一定位新增行（防自增 ID 与真实行不一致
 *  等情况误启用撤销）；复核不过则撤销禁用。RETURNING 身份同样复核
 *  整行条件计数，触发器/并发改动后计数不为 1 即禁用。 */
export async function settleVerified(snapshot, opts, countQuery) {
  const patch = settleTableSnapshot(snapshot, opts)
  const item = patch.restorePlan.find(p => p.kind === 'delete-inserted')
  if (!item || opts.insertOutcome !== 'applied') return patch
  const n = await countQuery(item.checkSql).catch(() => NaN)
  if (n === 1) return patch
  return settleTableSnapshot(snapshot, { ...opts, pkValues: null, identityProof: null })
}

// ---- DB-04/R02 恢复严格校验与事务内守卫 ----
/** 取恢复计划并标注禁用项（R01/R03）：旧版快照（无 version）或删新增
 *  项无身份证明时该项 blocked，绝不执行；未结算的新版快照整批 blocked。
 *  旧快照无 plan 时按 restoreSql/checkSql 顺序推导预期行数。 */
export function restorePlanOf(snap, kindHint = '') {
  let plan
  if (Array.isArray(snap?.restorePlan) && snap.restorePlan.length) {
    plan = snap.restorePlan.map(p => ({ ...p }))
  } else {
    const sqls = snap?.restoreSql || []
    const checks = snap?.checkSql || []
    const expectAffected = affectedVerifiable(snap?.dialect || kindHint) ? 1 : null
    plan = sqls.map((sql, i) => {
      const verb = (String(sql).trim().match(/^[a-zA-Z]+/) || [''])[0].toUpperCase()
      return {
        kind: verb === 'INSERT' ? 'reinsert' : verb === 'DELETE' ? 'delete-inserted' : 'update',
        sql, checkSql: checks[i] || null,
        expectCheck: verb === 'INSERT' ? 0 : 1, expectAffected,
      }
    })
  }
  const legacy = !(Number(snap?.version) >= SNAPSHOT_VERSION)
  const unsettled = !legacy && snap?.settled === false
  return plan.map(p => {
    if (unsettled) return { ...p, blocked: 'unsettled-snapshot' }
    if (p.kind === 'delete-inserted' && (legacy || !IDENTITY_PROOFS.has(p.identityProof))) {
      return { ...p, blocked: 'unverified-insert-identity' }
    }
    return p
  })
}
/** counts 与 plan 等长；blocked/NaN/非整数/与预期不等一律冲突（DB-04）。 */
export function checkRestoreCounts(plan, counts) {
  const conflicts = []
  plan.forEach((p, i) => {
    const n = counts?.[i]
    if (p.blocked || !p.checkSql || !Number.isInteger(n) || n !== p.expectCheck) conflicts.push(i)
  })
  return { ok: conflicts.length === 0, conflicts }
}
const countSub = (checkSql) =>
  '(SELECT c FROM (' + String(checkSql).replace(/;\s*$/, '') + ') AS lm_chk)'
/** 恢复执行 SQL（R02）：事务方言把计数守卫、写、affected 守卫全部
 *  放进同一事务同一连接（单次 dbExecute 顺序执行），任一守卫不符即
 *  语句报错，后端对未提交事务回滚，COMMIT 永不先于校验。
 *  返回 affectedIndexes：每条计划对应结果下标（null=已在 SQL 内校验）。
 *  非事务方言 transactional:false，调用方必须逐条执行并显式报部分状态。 */
export function restoreTxSql(kind, plan) {
  const k = String(kind || '').toLowerCase()
  const stmts = plan.map(p => p.sql)
  const plain = { sql: stmts.join(';\n'), offset: 0, transactional: false,
    affectedIndexes: plan.map((_, i) => i) }
  if (plan.some(p => p.blocked)) return { ...plain, blocked: 'blocked-plan-item' }
  if (plan.some(p => !p.checkSql)) return { ...plain, blocked: 'missing-check-sql' }
  const build = (head, perItem, tail) => {
    const all = [...head]
    const affectedIndexes = []
    plan.forEach((p, i) => {
      const parts = perItem(p, i)
      affectedIndexes.push(parts.affectedAt === null || parts.affectedAt === undefined
        ? null : all.length + parts.affectedAt)
      all.push(...parts.sql)
    })
    all.push(...tail)
    return { sql: all.join(';\n'), offset: head.length, transactional: true, affectedIndexes }
  }
  switch (k) {
    case 'sqlite':
      // BEGIN IMMEDIATE 先拿写锁，计数与写之间无并发写入窗口；
      // 守卫表 CHECK 失败即报错回滚；changes() 核每条 affected
      return build(
        ['BEGIN IMMEDIATE',
          'DROP TABLE IF EXISTS temp.lm_restore_guard',
          'CREATE TEMP TABLE lm_restore_guard(ok INTEGER CONSTRAINT lm_restore_conflict CHECK(ok = 1))'],
        (p) => ({ affectedAt: 1, sql: [
          `INSERT INTO lm_restore_guard SELECT CASE WHEN ${countSub(p.checkSql)} = ${p.expectCheck} THEN 1 ELSE 0 END`,
          p.sql,
          ...(p.expectAffected === null || p.expectAffected === undefined ? []
            : [`INSERT INTO lm_restore_guard SELECT CASE WHEN changes() = ${p.expectAffected} THEN 1 ELSE 0 END`]),
        ] }),
        ['DROP TABLE IF EXISTS temp.lm_restore_guard', 'COMMIT'])
    case 'postgres':
      // 计数守卫用除零报错；写包 CTE RETURNING 核 affected，全在事务内
      return build(['BEGIN TRANSACTION'], (p) => ({
        affectedAt: null,
        sql: [
          `SELECT 1 / (CASE WHEN ${countSub(p.checkSql)} = ${p.expectCheck} THEN 1 ELSE 0 END) AS lm_restore_guard`,
          p.expectAffected === null || p.expectAffected === undefined ? p.sql
            : `WITH lm_w AS (${p.sql} RETURNING 1 AS one) SELECT 1 / (CASE WHEN (SELECT COUNT(*) FROM lm_w) = ${p.expectAffected} THEN 1 ELSE 0 END) AS lm_restore_guard`,
        ],
      }), ['COMMIT'])
    case 'mysql':
      // 守卫表在事务外建（临时表 DDL 不隐式提交亦不冒险）；重复键报错
      // 中止整批；ROW_COUNT() 先捕获再核，防守卫语句自身覆盖
      return build(
        ['DROP TEMPORARY TABLE IF EXISTS lm_restore_guard',
          'CREATE TEMPORARY TABLE lm_restore_guard(id INT PRIMARY KEY)',
          'START TRANSACTION',
          'INSERT INTO lm_restore_guard VALUES (1)'],
        (p) => ({ affectedAt: 1, sql: [
          `INSERT INTO lm_restore_guard SELECT 1 WHERE ${countSub(p.checkSql)} <> ${p.expectCheck}`,
          p.sql,
          ...(p.expectAffected === null || p.expectAffected === undefined ? []
            : ['SET @lm_restore_aff = ROW_COUNT()',
              `INSERT INTO lm_restore_guard SELECT 1 WHERE @lm_restore_aff <> ${p.expectAffected}`]),
        ] }),
        ['COMMIT', 'DROP TEMPORARY TABLE IF EXISTS lm_restore_guard'])
    case 'sql_server':
      // XACT_ABORT ON：THROW 即自动回滚整事务；@@ROWCOUNT 核 affected
      return build(['SET XACT_ABORT ON', 'BEGIN TRANSACTION'], (p) => ({
        affectedAt: 1,
        sql: [
          `IF ${countSub(p.checkSql)} <> ${p.expectCheck} THROW 51000, 'lm_restore_conflict', 1`,
          p.sql,
          ...(p.expectAffected === null || p.expectAffected === undefined ? []
            : [`IF @@ROWCOUNT <> ${p.expectAffected} THROW 51000, 'lm_restore_conflict', 1`]),
        ],
      }), ['COMMIT'])
    case 'duckdb': {
      // 无 changes()/ROW_COUNT 通道：计数守卫 + 写后状态守卫同事务；
      // 旧计划缺 postCheckSql 时无法事务内核对，明确禁用而非先提交后核
      if (plan.some(p => !p.postCheckSql)) return { ...plain, blocked: 'missing-post-check-sql' }
      return build(
        ['BEGIN TRANSACTION',
          'CREATE OR REPLACE TEMP TABLE lm_restore_guard(ok BOOLEAN CONSTRAINT lm_restore_conflict CHECK(ok))'],
        (p) => ({ affectedAt: 1, sql: [
          `INSERT INTO lm_restore_guard SELECT ${countSub(p.checkSql)} = ${p.expectCheck}`,
          p.sql,
          `INSERT INTO lm_restore_guard SELECT ${countSub(p.postCheckSql)} = ${p.expectPostCheck}`,
        ] }),
        ['DROP TABLE IF EXISTS lm_restore_guard', 'COMMIT'])
    }
    default:
      // clickhouse/cassandra/doris/starrocks/tdengine 等：无可靠事务，
      // 显式部分恢复（调用方逐条执行、逐条报告），不承诺原子
      return plain
  }
}
/** 核对每条恢复语句的 affected 与预期严格相等（DB-04）。
 *  offsetOrIndexes 为 restoreTxSql 的 affectedIndexes 数组或旧式偏移。 */
export function verifyRestoreAffected(plan, results, offsetOrIndexes = 0) {
  const sets = Array.isArray(results) ? results : [results]
  const bad = []
  plan.forEach((p, i) => {
    if (p.expectAffected === null || p.expectAffected === undefined) return
    const idx = Array.isArray(offsetOrIndexes) ? offsetOrIndexes[i] : offsetOrIndexes + i
    if (idx === null || idx === undefined) return // 已在事务内 SQL 守卫核对
    const aff = sets[idx]?.affected
    if (!Number.isInteger(aff) || aff !== p.expectAffected) bad.push(i)
  })
  return { ok: bad.length === 0, bad }
}
/** 事务内守卫冲突错误识别（R02）：命中即整批已回滚、未写入。 */
export function isRestoreConflictError(e) {
  return /lm_restore|division by zero|CHECK constraint|Duplicate entry.*lm_restore_guard/i
    .test(String(e?.message || e || ''))
}
