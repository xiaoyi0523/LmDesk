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
  pkQueryFor, parsePkRows, insertPkCapture, extractInsertedPk,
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
    { insertOutcome: 'applied', pkValues: { id: 3 }, applied: 1, qi })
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
  // 草稿填满主键可直接撤销；新增未执行时计划不含删除项
  const ready = batch({ draft: ['9', '甲', 'on'] })
  assert.equal(ready.snapshot.recoverable, true)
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
    { kind: 'update', sql: `UPDATE "t" SET "name" = '甲' WHERE "id" = '1'`, checkSql: 'x', expectCheck: 1, expectAffected: 1 },
    { kind: 'update', sql: `UPDATE "nope" SET "name" = 'x'`, checkSql: 'x', expectCheck: 1, expectAffected: 1 },
  ]
  const tx = restoreTxSql('sqlite', plan)
  assert.equal(tx.transactional, true)
  assert.match(tx.sql, /^BEGIN TRANSACTION;/)
  assert.match(tx.sql, /COMMIT$/)
  assert.throws(() => db.exec(tx.sql))
  // 连接关闭/回滚语义：显式 ROLLBACK 后第一条改动不落盘
  try { db.exec('ROLLBACK') } catch { /* 已回滚 */ }
  assert.equal(db.prepare('SELECT name FROM t WHERE id=1').get().name, '丙')
  assert.equal(restoreTxSql('mysql', plan).sql.startsWith('START TRANSACTION;'), true)
  assert.equal(restoreTxSql('clickhouse', plan).transactional, false)
})

test('DB-01 主键查询/解析与插入返回提取', () => {
  assert.match(pkQueryFor('mysql', { database: 'd', table: 't' }), /COLUMN_KEY='PRI'/)
  assert.match(pkQueryFor('sqlite', { schema: 'main', table: 't' }), /PRAGMA main\.table_info/)
  assert.equal(pkQueryFor('cassandra', { database: 'k', table: 't' }), null)
  assert.deepEqual(parsePkRows('sqlite', [[0, 'id', 'INTEGER', 0, null, 1], [1, 'name', 'TEXT', 0, null, 0]]), ['id'])
  assert.deepEqual(parsePkRows('mysql', [['id'], ['tenant']]), ['id', 'tenant'])
  assert.equal(insertPkCapture('clickhouse', ['id'], qi), null)
  assert.deepEqual(extractInsertedPk('mysql', ['id'], ['id'],
    [{ affected: 1 }, { columns: ['lm_last_id'], rows: [[42]] }]), { id: 42 })
  assert.equal(extractInsertedPk('mysql', ['id'], ['id'],
    [{ affected: 1 }, { columns: ['lm_last_id'], rows: [[0]] }]), null)
  assert.deepEqual(extractInsertedPk('postgres', ['id'], ['id'],
    [{ columns: ['id'], rows: [[7]] }]), { id: 7 })
  // 驱动对裸 INSERT 不回行：PG 走 CTE、SQLite 走 last_insert_rowid，
  // DuckDB/SQLServer 无可靠通道则禁用撤销
  assert.equal(insertPkCapture('postgres', ['id'], qi).mode, 'cte-returning')
  assert.match(insertPkCapture('sqlite', ['id'], qi).sql, /last_insert_rowid/)
  assert.equal(insertPkCapture('duckdb', ['id'], qi), null)
  assert.equal(insertPkCapture('sql_server', ['id'], qi), null)
})

test('DB-01 捕获主键复核计数不为 1 时撤销禁用', async () => {
  const b = batch({ draft: ['', '甲', 'on'] })
  const ok = await settleVerified(b.snapshot,
    { insertOutcome: 'applied', pkValues: { id: 3 }, applied: 1, qi }, async () => 1)
  assert.equal(ok.recoverable, true)
  const bad = await settleVerified(b.snapshot,
    { insertOutcome: 'applied', pkValues: { id: 999 }, applied: 1, qi }, async () => 0)
  assert.equal(bad.recoverable, false)
  assert.equal(bad.restorePlan.some(p => p.kind === 'delete-inserted'), false)
})
