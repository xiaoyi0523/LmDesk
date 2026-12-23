// 审计 DB-01~04 回归：新增撤销唯一主键 / 无唯一键禁撤销 /
// 多列聚合更新乐观锁 / 恢复严格行数校验与事务。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { installBrowserStubs } from '../../test-helpers.mjs'

installBrowserStubs()
const {
  buildTableBatch, buildRowUpdate, groupEditsByRow, settleTableSnapshot, settleVerified,
  restorePlanOf, checkRestoreCounts, restoreTxSql, verifyRestoreAffected,
  pkQueryFor, parsePkRows, parsePkMeta, insertPkCapture, extractInsertedPk,
  extractInsertedIdentity, isRestoreConflictError,
} = await import('./table-write-safety.js')

const cols = ['id', 'name', 'status']
const qi = (s) => '"' + s + '"'
const whereClause = (row) => cols.map((c, i) =>
  row[i] === null || row[i] === undefined ? qi(c) + ' IS NULL'
    : qi(c) + " = '" + String(row[i]).replace(/'/g, "''") + "'").join(' AND ')
const batch = (over) => buildTableBatch({
  asset: { database: 'main' }, qualName: () => '"t"', cols,
  edits: [], deletes: [], draft: null, qi, whereClause,
  pkCols: ['id'], dialect: 'sqlite', ...over,
})
const runPlan = (db, plan) => plan.map(p => Number(db.prepare(p.sql).run().changes))
const countOf = (db, sql) => Number(db.prepare(sql).get().c)

test('DB-01 已有两条同名记录、新增一条，撤销只删新增行', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'甲','on'),(2,'甲','on')")
  const b = batch({ draft: ['', '甲', 'on'] })
  // 回填前不可撤销（快照先落盘也不误用）
  assert.equal(b.snapshot.recoverable, false)
  assert.equal(b.insertUndo.state, 'pending-pk')
  const info = db.prepare("INSERT INTO t(name,status) VALUES('甲','on') RETURNING id").get()
  assert.equal(Number(info.id), 3)
  const patch = settleTableSnapshot(b.snapshot,
    { insertOutcome: 'applied', pkValues: { id: 3 }, identityProof: 'returning',
      applied: 1, appliedOps: ['insert'], qi })
  assert.equal(patch.recoverable, true)
  assert.match(patch.restorePlan[0].sql, /"id" = '3'/)
  assert.deepEqual(checkRestoreCounts(patch.restorePlan,
    patch.restorePlan.map(p => countOf(db, p.checkSql))), { ok: true, conflicts: [] })
  assert.deepEqual(runPlan(db, patch.restorePlan), [1])
  assert.equal(countOf(db, 'SELECT COUNT(*) AS c FROM t'), 2)
  assert.deepEqual(db.prepare('SELECT id FROM t ORDER BY id').all().map(r => Number(r.id)), [1, 2])
})

test('DB-01 无主键/主键未知时新增撤销禁用，不按输入值猜删', () => {
  for (const pkCols of [[], null]) {
    const b = batch({ draft: ['', '甲', 'on'], pkCols })
    assert.equal(b.insertUndo.state, 'unavailable')
    assert.equal(b.snapshot.recoverable, false)
    assert.equal(b.snapshot.restorePlan.some(p => p.kind === 'delete-inserted'), false)
  }
  // 取不到真实主键（返回为空）同样禁用
  const b = batch({ draft: ['', '甲', 'on'] })
  const patch = settleTableSnapshot(b.snapshot,
    { insertOutcome: 'applied', pkValues: null, applied: 1, qi })
  assert.equal(patch.recoverable, false)
  assert.equal(patch.restorePlan.length, 0)
  // 草稿填满主键可直接撤销；结算前一律不可恢复（R03），新增未执行时
  // 计划不含删除项
  const ready = batch({ draft: ['9', '甲', 'on'] })
  assert.equal(ready.snapshot.recoverable, false)
  assert.equal(settleTableSnapshot(ready.snapshot,
    { insertOutcome: 'applied', applied: 1, appliedOps: ['insert'], qi }).recoverable, true)
  const dropped = settleTableSnapshot(ready.snapshot,
    { insertOutcome: 'failed', applied: 0, qi })
  assert.equal(dropped.recoverable, false)
  assert.equal(dropped.restorePlan.length, 0)
})

test('DB-02 同行多列聚合一条 UPDATE，整行旧值乐观锁', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'甲','on'),(2,'乙','off')")
  const edits = [
    { key: '0:1', r: 0, c: 1, v: '丙', row: [1, '甲', 'on'] },
    { key: '0:2', r: 0, c: 2, v: 'off', row: [1, '甲', 'on'] },
  ]
  const groups = groupEditsByRow(edits)
  assert.equal(groups.length, 1)
  assert.equal(groups[0].cells.length, 2)
  const sql = buildRowUpdate({ table: '"t"', cols, group: groups[0], qi, whereClause })
  assert.match(sql, /SET "name" = '丙', "status" = 'off'/)
  assert.equal(Number(db.prepare(sql).run().changes), 1)
  assert.deepEqual({ ...db.prepare('SELECT name,status FROM t WHERE id=1').get() },
    { name: '丙', status: 'off' })
  // 乐观锁：原行已被他人改动时同一 SQL 命中 0 行（严格判定为失败）
  assert.equal(Number(db.prepare(sql).run().changes), 0)
})

test('DB-03 两字段同时变更，逆向一条 UPDATE 完整恢复', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'甲','on')")
  const edits = [
    { key: '0:1', r: 0, c: 1, v: '丙', row: [1, '甲', 'on'] },
    { key: '0:2', r: 0, c: 2, v: 'off', row: [1, '甲', 'on'] },
  ]
  const b = batch({ edits })
  assert.equal(b.snapshot.restorePlan.length, 1)
  assert.match(b.snapshot.restorePlan[0].sql, /SET "name" = '甲', "status" = 'on'/)
  db.exec("UPDATE t SET name='丙', status='off' WHERE id=1")
  const plan = b.snapshot.restorePlan
  assert.equal(checkRestoreCounts(plan, plan.map(p => countOf(db, p.checkSql))).ok, true)
  assert.deepEqual(runPlan(db, plan), [1])
  assert.deepEqual({ ...db.prepare('SELECT name,status FROM t WHERE id=1').get() },
    { name: '甲', status: 'on' })
})

test('DB-04 恢复计数严格校验：NaN/多行/零行/重插已存在都冲突', () => {
  const plan = [
    { kind: 'update', sql: 'U', checkSql: 'C1', expectCheck: 1, expectAffected: 1 },
    { kind: 'reinsert', sql: 'I', checkSql: 'C2', expectCheck: 0, expectAffected: 1 },
  ]
  assert.equal(checkRestoreCounts(plan, [1, 0]).ok, true)
  assert.deepEqual(checkRestoreCounts(plan, [0, 0]).conflicts, [0])
  assert.deepEqual(checkRestoreCounts(plan, [2, 0]).conflicts, [0])
  assert.deepEqual(checkRestoreCounts(plan, [NaN, 0]).conflicts, [0])
  assert.deepEqual(checkRestoreCounts(plan, [1, 1]).conflicts, [1])
  assert.deepEqual(checkRestoreCounts([{ ...plan[0], checkSql: null }], [1]).conflicts, [0])
  // affected 严格相等
  assert.equal(verifyRestoreAffected(plan, [{ affected: 0 }, { affected: 1 }, { affected: 1 }, { affected: 0 }], 1).ok, true)
  assert.deepEqual(verifyRestoreAffected(plan, [{ affected: 0 }, { affected: 0 }, { affected: 1 }], 1).bad, [0])
  assert.deepEqual(verifyRestoreAffected(plan, [{ affected: 1 }], 1).bad, [0, 1])
  // 旧快照推导：INSERT 预期 0，其余预期 1
  const legacy = restorePlanOf({
    restoreSql: ['UPDATE t SET a=1', 'INSERT INTO t VALUES(1)', 'DELETE FROM t WHERE id=2'],
    checkSql: ['c1', 'c2', 'c3'],
  })
  assert.deepEqual(legacy.map(p => p.expectCheck), [1, 0, 1])
})

test('DB-04 恢复事务：中途失败整批回滚', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'丙','off'),(2,'乙','off')")
  const plan = [
    { kind: 'update', sql: `UPDATE "t" SET "name" = '甲' WHERE "id" = '1'`,
      checkSql: `SELECT COUNT(*) AS c FROM "t" WHERE "id" = '1'`, expectCheck: 1, expectAffected: 1 },
    { kind: 'update', sql: `UPDATE "nope" SET "name" = 'x'`,
      checkSql: `SELECT COUNT(*) AS c FROM "t" WHERE "id" = '2'`, expectCheck: 1, expectAffected: 1 },
  ]
  const tx = restoreTxSql('sqlite', plan)
  assert.equal(tx.transactional, true)
  assert.match(tx.sql, /^BEGIN IMMEDIATE;/)
  assert.match(tx.sql, /lm_restore_guard/)
  assert.match(tx.sql, /COMMIT$/)
  assert.throws(() => db.exec(tx.sql))
  // 后端报错同连接 ROLLBACK 语义：第一条改动不落盘
  try { db.exec('ROLLBACK') } catch { /* 已回滚 */ }
  assert.equal(db.prepare('SELECT name FROM t WHERE id=1').get().name, '丙')
  const myTx = restoreTxSql('mysql', plan)
  assert.equal(myTx.transactional, true)
  assert.match(myTx.sql, /START TRANSACTION/)
  assert.match(myTx.sql, /ROW_COUNT\(\)/)
  assert.ok(myTx.sql.indexOf('lm_restore_guard') < myTx.sql.indexOf('COMMIT'))
  assert.equal(restoreTxSql('clickhouse', plan).transactional, false)
  assert.equal(restoreTxSql('doris', plan).transactional, false)
})

test('DB-01 主键查询/解析与插入返回提取', () => {
  assert.match(pkQueryFor('mysql', { database: 'd', table: 't' }), /COLUMN_KEY='PRI'/)
  assert.match(pkQueryFor('sqlite', { schema: 'main', table: 't' }), /PRAGMA main\.table_info/)
  assert.equal(pkQueryFor('cassandra', { database: 'k', table: 't' }), null)
  assert.deepEqual(parsePkRows('sqlite', [[0, 'id', 'INTEGER', 0, null, 1], [1, 'name', 'TEXT', 0, null, 0]]), ['id'])
  assert.deepEqual(parsePkRows('mysql', [['id'], ['tenant']]), ['id', 'tenant'])
  assert.equal(insertPkCapture('clickhouse', ['id'], qi), null)
  // R01：MySQL 未确认 AUTO_INCREMENT 时捕获与提取一律禁用
  const meta = parsePkMeta('mysql', [['id', 'auto_increment']])
  assert.deepEqual(meta, { autoIncrement: ['id'] })
  assert.deepEqual(parsePkMeta('mysql', [['id', '']]), { autoIncrement: [] })
  assert.equal(insertPkCapture('mysql', ['id'], qi, { missingPk: ['id'] }), null)
  assert.equal(insertPkCapture('mysql', ['id'], qi,
    { missingPk: ['id'], pkMeta: meta }).mode, 'last-insert-id')
  assert.equal(extractInsertedPk('mysql', ['id'], ['id'],
    [{ affected: 1 }, { columns: ['lm_last_id'], rows: [[42]] }]), null)
  assert.deepEqual(extractInsertedPk('mysql', ['id'], ['id'],
    [{ affected: 1 }, { columns: ['lm_last_id'], rows: [[42]] }], { pkMeta: meta }), { id: 42 })
  assert.equal(extractInsertedPk('mysql', ['id'], ['id'],
    [{ affected: 1 }, { columns: ['lm_last_id'], rows: [[0]] }], { pkMeta: meta }), null)
  assert.deepEqual(extractInsertedPk('postgres', ['id'], ['id'],
    [{ columns: ['id'], rows: [[7]] }]), { id: 7 })
  // R01：SQLite/PG 走裸 RETURNING 完整主键，永不 last_insert_rowid；
  // DuckDB/SQLServer 无可靠通道则禁用撤销
  assert.equal(insertPkCapture('postgres', ['id'], qi).mode, 'returning')
  const liteCap = insertPkCapture('sqlite', ['id'], qi, { cols, missingPk: ['id'] })
  assert.equal(liteCap.mode, 'returning')
  assert.match(liteCap.clause, /RETURNING "id", "name", "status"/)
  assert.equal(insertPkCapture('duckdb', ['id'], qi), null)
  assert.equal(insertPkCapture('sql_server', ['id'], qi), null)
})

test('DB-01 捕获主键复核计数不为 1 时撤销禁用', async () => {
  const b = batch({ draft: ['', '甲', 'on'] })
  const ok = await settleVerified(b.snapshot,
    { insertOutcome: 'applied', pkValues: { id: 3 }, identityProof: 'returning',
      applied: 1, appliedOps: ['insert'], qi }, async () => 1)
  assert.equal(ok.recoverable, true)
  const bad = await settleVerified(b.snapshot,
    { insertOutcome: 'applied', pkValues: { id: 999 }, identityProof: 'returning',
      applied: 1, appliedOps: ['insert'], qi }, async () => 0)
  assert.equal(bad.recoverable, false)
  assert.equal(bad.restorePlan.some(p => p.kind === 'delete-inserted'), false)
})

// R04：bigint typed-cell 编辑/WHERE/克隆（2^53+1、i64/u64 极值）
const { useDbDataWrite } = await import('./db-generic-write.js')
const { useMysqlDataWrite } = await import('./mysql-data-write.js')
const { bigIntText, fmtCell, sqlLiteral, cloneCellText, isObjectCell } =
  await import('../../api/real.js')
test('R04 bigint 标签：编辑不拒绝、WHERE 裸十进制、克隆不丢精度', () => {
  const big = { $lm_bigint: '9007199254740993' } // 2^53+1
  assert.equal(bigIntText(big), '9007199254740993')
  assert.equal(fmtCell(big), '9007199254740993')
  assert.equal(sqlLiteral(big), '9007199254740993')
  assert.equal(cloneCellText(big), '9007199254740993')
  assert.equal(cloneCellText({ $lm_bigint: '-9223372036854775808' }), '-9223372036854775808')
  assert.equal(cloneCellText({ $lm_bigint: '18446744073709551615' }), '18446744073709551615')
  assert.equal(cloneCellText({ a: 1 }), '{"a":1}') // 真对象克隆为 JSON，不再 [object Object]
  assert.equal(cloneCellText(null), '')
  assert.equal(isObjectCell(big), false)
  assert.equal(isObjectCell({ $lm_bigint: 'not-a-number' }), true) // 伪标签按真对象
  const ref = (v) => ({ value: v })
  const mk = () => ({
    dataCols: ref(['id', 'name']),
    dataRows: ref([[big, 'same'], [{ $lm_bigint: '9007199254740992' }, 'same']]),
    selData: ref(null), editing: ref(null), draft: ref(null), dataMsg: ref(''),
    pendingEdits: ref({}), pendingDelete: ref(new Set()), hasPending: ref(false),
    page: ref(1), loadPage: async () => {},
  })
  const g = mk()
  const gw = useDbDataWrite({ props: { asset: { type: 'sqlite' } }, cfg: {},
    real: true, sel: ref({ name: 't' }), db: ref(''), schema: ref(''), ...g })
  // WHERE 含 bigint 主键，两行同 name 也能唯一定位
  assert.match(gw.whereClause(g.dataRows.value[0]), /9007199254740993/)
  assert.match(gw.whereClause(g.dataRows.value[1]), /9007199254740992/)
  gw.startEdit(0, 0)
  assert.equal(g.editing.value.val, '9007199254740993')
  gw.saveEdit() // 未改动不记 pending（旧 String(orig) 会误判变更）
  assert.deepEqual(g.pendingEdits.value, {})
  gw.startEdit(0, 0); g.editing.value.val = '9007199254740994'; gw.saveEdit()
  assert.deepEqual(Object.values(g.pendingEdits.value), ['9007199254740994'])
  gw.startEdit(0, 0); g.editing.value.val = '1.5'; gw.saveEdit()
  assert.deepEqual(Object.values(g.pendingEdits.value), ['9007199254740994']) // 非整数拒绝
  const m = mk()
  const mw = useMysqlDataWrite({ props: { asset: {} }, real: true,
    qualName: () => '`db`.`t`', logHook: () => {}, ...m })
  assert.match(mw.whereClause(m.dataRows.value[0]), /`id` = 9007199254740993/)
  mw.startEdit(0, 0)
  assert.equal(m.editing.value.val, '9007199254740993')
  m.dataRows.value = [[{ a: 1 }, 'x']]
  mw.startEdit(0, 0)
  assert.equal(m.editing.value.val, '9007199254740993') // 真对象仍拒绝编辑
})

// ---- 第三轮 R01：插入撤销真实主键身份 ----
const runCaptureInsert = (db, baseSql, capture) => {
  const sql = baseSql + capture.clause // 裸 RETURNING，SQLite 不支持数据修改 CTE
  const stmt = db.prepare(sql)
  const rows = stmt.all()
  return [{ columns: stmt.columns().map(c => c.name),
    rows: rows.map(r => Object.values(r)) }]
}

test('R01 TEXT 主键默认 new：撤销只删新增行，原有 id=2 记录不动', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id TEXT PRIMARY KEY DEFAULT 'new', name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES('2','same','on')") // rowid=1.. 审计场景同构
  const b = batch({ draft: ['', 'same', 'on'] })
  assert.equal(b.insertUndo.state, 'pending-pk')
  const capture = insertPkCapture('sqlite', ['id'], qi, { cols, missingPk: ['id'] })
  assert.equal(capture.proof, 'returning')
  const identity = extractInsertedIdentity('sqlite', ['id'], ['id'],
    runCaptureInsert(db, `INSERT INTO "t" ("name","status") VALUES ('same','on')`, capture),
    { cols })
  assert.deepEqual(identity.pkValues, { id: 'new' }) // 真实主键，不是 rowid
  const patch = settleTableSnapshot(b.snapshot, { insertOutcome: 'applied',
    pkValues: identity.pkValues, rowValues: identity.rowValues,
    identityProof: identity.proof, applied: 1, appliedOps: ['insert'], qi })
  assert.equal(patch.recoverable, true)
  assert.match(patch.restorePlan[0].sql, /"id" = 'new'/)
  assert.deepEqual(runPlan(db, patch.restorePlan), [1])
  assert.deepEqual(db.prepare('SELECT id,name FROM t').all().map(r => ({ ...r })),
    [{ id: '2', name: 'same' }])
})

test('R01 WITHOUT ROWID 复合主键/触发器改值/相同 payload 撤销定位准确', async () => {
  const db = new DatabaseSync(':memory:')
  db.exec(`CREATE TABLE t(a TEXT, b TEXT, name TEXT, PRIMARY KEY(a,b)) WITHOUT ROWID`)
  db.exec("INSERT INTO t VALUES('x','1','same'),('x','2','same')")
  const cols2 = ['a', 'b', 'name']
  const wc2 = (row) => cols2.map((c, i) => qi(c) + " = '" + row[i] + "'").join(' AND ')
  const b = buildTableBatch({ asset: { database: 'main' }, qualName: () => '"t"',
    cols: cols2, edits: [], deletes: [], draft: ['x', '', 'same'], qi,
    whereClause: wc2, pkCols: ['a', 'b'], dialect: 'sqlite' })
  assert.equal(b.insertUndo.state, 'pending-pk')
  const capture = insertPkCapture('sqlite', ['a', 'b'], qi, { cols: cols2, missingPk: ['b'] })
  // b 由默认值补齐（模拟 DEFAULT/触发器结果以 RETURNING 为准）
  db.exec("ALTER TABLE t ADD COLUMN dummy TEXT")
  const identity = extractInsertedIdentity('sqlite', ['a', 'b'], ['b'],
    runCaptureInsert(db, `INSERT INTO "t" ("a","b","name") VALUES ('x','3','same')`, capture),
    { cols: cols2 })
  assert.deepEqual(identity.pkValues, { a: 'x', b: '3' })
  const patch = settleTableSnapshot(b.snapshot, { insertOutcome: 'applied',
    pkValues: identity.pkValues, rowValues: identity.rowValues,
    identityProof: identity.proof, applied: 1, appliedOps: ['insert'], qi })
  assert.deepEqual(runPlan(db, patch.restorePlan), [1])
  assert.equal(countOf(db, 'SELECT COUNT(*) AS c FROM t'), 2)

  // 触发器改非主键列：RETURNING 主键身份仍准确；整行条件与触发后
  // 实际值不符时结算复核禁用撤销（安全阻断，绝不误删/误判成功）
  const db2 = new DatabaseSync(':memory:')
  db2.exec("CREATE TABLE t(id TEXT PRIMARY KEY DEFAULT 'u-1', name TEXT, status TEXT)")
  db2.exec(`CREATE TRIGGER trg AFTER INSERT ON t BEGIN
    UPDATE t SET status='triggered' WHERE id=NEW.id; END`)
  const b2 = batch({ draft: ['', '甲', 'on'] })
  const cap2 = insertPkCapture('sqlite', ['id'], qi, { cols, missingPk: ['id'] })
  const id2 = extractInsertedIdentity('sqlite', ['id'], ['id'],
    runCaptureInsert(db2, `INSERT INTO "t" ("name","status") VALUES ('甲','on')`, cap2), { cols })
  assert.deepEqual(id2.pkValues, { id: 'u-1' })
  const patch2 = await settleVerified(b2.snapshot, { insertOutcome: 'applied',
    pkValues: id2.pkValues, rowValues: id2.rowValues, identityProof: id2.proof,
    applied: 1, appliedOps: ['insert'], qi },
    async (sql) => countOf(db2, sql))
  assert.equal(patch2.recoverable, false)
  assert.equal(countOf(db2, 'SELECT COUNT(*) AS c FROM t'), 1)
})

test('R01 旧快照/无证明删新增禁用，ClickHouse 排序主键不生成删计划', () => {
  const legacy = restorePlanOf({ kind: 'table', dialect: 'sqlite',
    restorePlan: [{ kind: 'delete-inserted', sql: "DELETE FROM t WHERE id='2'",
      checkSql: 'SELECT COUNT(*) AS c FROM t', expectCheck: 1, expectAffected: 1 }] })
  assert.equal(legacy[0].blocked, 'unverified-insert-identity')
  assert.equal(checkRestoreCounts(legacy, [1]).ok, false)
  assert.equal(restoreTxSql('sqlite', legacy).blocked, 'blocked-plan-item')
  const legacySql = restorePlanOf({ restoreSql: ["DELETE FROM t WHERE id='2'"],
    checkSql: ['SELECT COUNT(*) AS c FROM t'] })
  assert.equal(legacySql[0].blocked, 'unverified-insert-identity')
  // 新版未结算整批禁用
  const b = batch({ draft: ['9', '甲', 'on'] })
  assert.equal(restorePlanOf(b.snapshot)[0].blocked, 'unsettled-snapshot')
  // 已执行新增但无身份证明 -> 不可撤销
  const b2 = batch({ draft: ['', '甲', 'on'] })
  const noProof = settleTableSnapshot(b2.snapshot, { insertOutcome: 'applied',
    pkValues: { id: 2 }, applied: 1, appliedOps: ['insert'], qi })
  assert.equal(noProof.recoverable, false)
  assert.equal(noProof.restorePlan.length, 0)
  // ClickHouse 草稿填满主键也不生成删新增（排序键非唯一）
  const ch = batch({ draft: ['9', '甲', 'on'], dialect: 'clickhouse' })
  assert.equal(ch.insertUndo.state, 'unavailable')
  assert.equal(ch.snapshot.restorePlan.some(p => p.kind === 'delete-inserted'), false)
})

// ---- 第三轮 R02：恢复事务内校验回滚 ----
test('R02 并发改动第二行：守卫在 COMMIT 前报错，整批回滚', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'甲','on'),(2,'乙','on')")
  const edits = [
    { key: '0:1', r: 0, c: 1, v: '丙', row: [1, '甲', 'on'] },
    { key: '1:1', r: 1, c: 1, v: '丁', row: [2, '乙', 'on'] },
  ]
  const b = batch({ edits })
  db.exec("UPDATE t SET name='丙' WHERE id=1")
  db.exec("UPDATE t SET name='丁' WHERE id=2")
  const patch = settleTableSnapshot(b.snapshot,
    { applied: 2, appliedOps: ['edit:0', 'edit:1'], qi })
  assert.equal(patch.recoverable, true)
  // 预检后其他客户端改动第二行（审计 R02 场景）
  db.exec("UPDATE t SET name='他人' WHERE id=2")
  const tx = restoreTxSql('sqlite', patch.restorePlan)
  assert.equal(tx.transactional, true)
  let err = null
  try { db.exec(tx.sql) } catch (e) { err = e }
  assert.ok(err, '守卫必须报错')
  assert.equal(isRestoreConflictError(err), true)
  try { db.exec('ROLLBACK') } catch { /* 后端同连接回滚语义 */ }
  // 第一行未被部分恢复，第二行保留他人改动
  assert.deepEqual(db.prepare('SELECT id,name FROM t ORDER BY id').all()
    .map(r => ({ ...r })), [{ id: 1, name: '丙' }, { id: 2, name: '他人' }])
})

test('R02 affected 守卫：计数通过但写命中 0 行同样整批回滚', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'丙','on'),(2,'丁','on')")
  const plan = [
    { kind: 'update', sql: `UPDATE "t" SET "name"='甲' WHERE "id"='1'`,
      checkSql: `SELECT COUNT(*) AS c FROM "t" WHERE "id"='1'`, expectCheck: 1, expectAffected: 1 },
    { kind: 'update', sql: `UPDATE "t" SET "name"='乙' WHERE "id"='2' AND "name"='不存在'`,
      checkSql: `SELECT COUNT(*) AS c FROM "t" WHERE "id"='2'`, expectCheck: 1, expectAffected: 1 },
  ]
  const tx = restoreTxSql('sqlite', plan)
  assert.throws(() => db.exec(tx.sql), /lm_restore_conflict|CHECK constraint/)
  try { db.exec('ROLLBACK') } catch { /* 已回滚 */ }
  assert.equal(db.prepare('SELECT name FROM t WHERE id=1').get().name, '丙')
  // PG/SQLServer 守卫形态：校验在 COMMIT 之前
  const pg = restoreTxSql('postgres', plan)
  assert.match(pg.sql, /^BEGIN TRANSACTION;/)
  assert.match(pg.sql, /WITH lm_w AS \(UPDATE[\s\S]*RETURNING 1 AS one\)/)
  assert.ok(pg.sql.lastIndexOf('lm_restore_guard') < pg.sql.indexOf('COMMIT'))
  assert.deepEqual(pg.affectedIndexes, [null, null])
  const ms = restoreTxSql('sql_server', plan)
  assert.match(ms.sql, /SET XACT_ABORT ON/)
  assert.match(ms.sql, /THROW 51000, 'lm_restore_conflict'/)
  assert.match(ms.sql, /@@ROWCOUNT/)
  // DuckDB 旧计划缺写后校验 -> 明确禁用；新计划可事务恢复
  assert.equal(restoreTxSql('duckdb', plan).blocked, 'missing-post-check-sql')
  const duckPlan = plan.map(p => ({ ...p,
    postCheckSql: p.checkSql, expectPostCheck: 1 }))
  assert.equal(restoreTxSql('duckdb', duckPlan).transactional, true)
})

// ---- 第三轮 R03：部分提交只含已执行 ----
test('R03 两行更新仅第一行成功：计划只含已执行行且可撤销', () => {
  const db = new DatabaseSync(':memory:')
  db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, status TEXT)")
  db.exec("INSERT INTO t VALUES(1,'甲','on'),(2,'乙','on')")
  const edits = [
    { key: '0:1', r: 0, c: 1, v: '丙', row: [1, '甲', 'on'] },
    { key: '1:1', r: 1, c: 1, v: '丁', row: [2, '乙', 'on'] },
  ]
  const b = batch({ edits })
  db.exec("UPDATE t SET name='丙' WHERE id=1") // 仅第一行实际成功
  const patch = settleTableSnapshot(b.snapshot, { applied: 1,
    appliedOps: ['edit:0'], opStates: { 'edit:1': 'unknown' }, qi })
  assert.equal(patch.status, 'partial')
  assert.equal(patch.recoverable, true)
  assert.equal(patch.restorePlan.length, 1)
  assert.equal(patch.restorePlan[0].opId, 'edit:0')
  assert.deepEqual(patch.ops.map(o => o.state), ['applied', 'unknown'])
  assert.match(patch.note, /部分提交/)
  // 恢复校验不再被未执行行拖垮（审计场景计数 [0,1] 整批被拒）
  assert.equal(checkRestoreCounts(patch.restorePlan,
    patch.restorePlan.map(p => countOf(db, p.checkSql))).ok, true)
  const tx = restoreTxSql('sqlite', patch.restorePlan)
  db.exec(tx.sql)
  assert.deepEqual(db.prepare('SELECT id,name FROM t ORDER BY id').all()
    .map(r => ({ ...r })), [{ id: 1, name: '甲' }, { id: 2, name: '乙' }])
  // 仅传 applied 计数时按执行顺序前缀结算
  const prefix = settleTableSnapshot(b.snapshot, { applied: 1, qi })
  assert.deepEqual(prefix.restorePlan.map(p => p.opId), ['edit:0'])
  // 新增未执行时不进计划，编辑部分照常可撤销
  const b2 = batch({ edits: [edits[0]], draft: ['', '新', 'on'] })
  const patch2 = settleTableSnapshot(b2.snapshot, { insertOutcome: 'not-attempted',
    applied: 1, appliedOps: ['edit:0'], qi })
  assert.equal(patch2.recoverable, true)
  assert.equal(patch2.restorePlan.some(p => p.kind === 'delete-inserted'), false)
  assert.deepEqual(patch2.ops.map(o => o.state), ['applied', 'not-attempted'])
})
