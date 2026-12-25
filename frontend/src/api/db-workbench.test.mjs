import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createQueryTab, tabToDraft, draftToTab, parsePaste,
  recordChange, revertRow, parseFilterValue, isTaskTerminal,
  buildBackupScope, buildBackupPlan, buildXlsxMappings, normalizeXlsxReport,
  migrateNeedsDecision, migrateBindingKey, normalizeMigrateResult,
  restoreResultLines, manifestDisplay,
} from './db-workbench.js'

test('查询标签各自独立状态', () => {
  const a = createQueryTab({ id: 'a1', name: '生产库', kind: 'mysql' }, 'shop')
  const b = createQueryTab({ id: 'a1', name: '生产库', kind: 'mysql' }, 'logs')
  assert.notEqual(a.id, b.id)
  a.sql = 'SELECT 1'
  assert.equal(b.sql, '')
  assert.equal(a.database, 'shop')
  assert.equal(b.database, 'logs')
})

test('草稿往返标明原连接且不带执行状态', () => {
  const tab = createQueryTab({ id: 'a1', name: '生产库', kind: 'mysql' }, 'shop')
  tab.sql = 'SELECT * FROM orders'
  tab.cursor = 7
  const draft = tabToDraft(tab)
  assert.equal(draft.asset_name, '生产库')
  const restored = draftToTab(draft)
  assert.equal(restored.sql, tab.sql)
  assert.equal(restored.cursor, 7)
  assert.equal(restored.taskId, null)
  assert.equal(restored.restored, true)
})

test('粘贴解析 TSV/CSV 引号', () => {
  assert.deepEqual(parsePaste('a\t1\nb\t2\n'), [['a', '1'], ['b', '2']])
  assert.deepEqual(parsePaste('"a,b",1\n"c""d",2'), [['a,b', '1'], ['c"d', '2']])
})

test('变更集按主键定位保留最初旧值', () => {
  const set = { rows: [] }
  recordChange(set, [['id', 7]], 'amount', 10, 12)
  recordChange(set, [['id', 7]], 'amount', 12, 15)
  assert.equal(set.rows[0].changes[0].old_value, 10)
  assert.equal(set.rows[0].changes[0].new_value, 15)
  recordChange(set, [['id', 7]], 'amount', 15, 10)
  assert.equal(set.rows.length, 0)
  recordChange(set, [['id', 8]], 'code', 'a', 'b')
  revertRow(set, [['id', 8]])
  assert.equal(set.rows.length, 0)
})

test('筛选值推断与任务终态', () => {
  assert.equal(parseFilterValue('42'), 42)
  assert.equal(parseFilterValue('3.5'), 3.5)
  assert.equal(parseFilterValue('007'), 7)
  assert.equal(parseFilterValue('paid'), 'paid')
  assert.equal(parseFilterValue(''), null)
  assert.ok(isTaskTerminal('server_terminated'))
  assert.ok(isTaskTerminal('unknown'))
  assert.ok(isTaskTerminal('cancelled')) // DB-06 排队取消为终态
  assert.ok(!isTaskTerminal('queued'))
  assert.ok(!isTaskTerminal('running'))
})

test('D01 备份范围：整库空数组、显式结构/数据、都不选抛错', () => {
  assert.deepEqual(buildBackupScope('', true, false),
    { tables: [], include_structure: true, include_data: false })
  assert.deepEqual(buildBackupScope('books, orders', false, true),
    { tables: ['books', 'orders'], include_structure: false, include_data: true })
  assert.throws(() => buildBackupScope('', false, false))
})

test('D01/D02 备份计划：retain 走 keep、带 id/version', () => {
  const plan = buildBackupPlan({
    existing: { id: 'p1', version: 3, last_run_at: 99 }, assetId: 'a1',
    assetName: '库', schema: 'shop', scope: buildBackupScope('', true, true),
    dir: '/tmp/b', intervalHours: 24, retain: 7,
  })
  assert.equal(plan.keep, 7)
  assert.equal(plan.id, 'p1')
  assert.equal(plan.version, 3)
  assert.equal(plan.last_run_at, 99)
  assert.equal('retain' in plan, false)
})

test('D03 XLSX 映射与坏行反馈对齐后端契约', () => {
  const mappings = buildXlsxMappings([
    { source_column: 'id', source_index: 0, target_column: 'id', target_type: 'integer', nullable: true, null_marker: null, keep_empty_string: false },
    { source_column: 'ok', source_index: 1, target_column: 'ok', target_type: 'boolean', nullable: false, null_marker: '\\N', keep_empty_string: true },
    { source_column: 'skip', source_index: 2, target_column: ' ', target_type: 'text' },
  ])
  assert.deepEqual(mappings, [
    { source_index: 0, source_name: 'id', target: 'id', target_type: 'number', nullable: true, null_token: 'NULL', keep_empty_string: false },
    { source_index: 1, source_name: 'ok', target: 'ok', target_type: 'bool', nullable: false, null_token: '\\N', keep_empty_string: true },
  ])
  const report = normalizeXlsxReport({
    mapped: { rows: [[1], [2]], skipped_empty: 1, errors: [
      { sheet: 'S', row: 4, column: 'A', message: 'x' },
      { sheet: 'S', row: 4, column: 'B', message: 'y' },
      { sheet: 'S', row: 6, column: 'A', message: 'z' },
    ] },
    inserted: 2,
  }, true)
  assert.equal(report.previewRows, 2)
  assert.equal(report.inserted, 2)
  assert.equal(report.badRows, 2)
  assert.equal(report.errors.length, 3)
  assert.equal(normalizeXlsxReport(null, false).inserted, 0)
})

test('D04 迁移确认/绑定/结果读取', () => {
  assert.equal(migrateNeedsDecision({ executable: false, columns: [] }), true)
  assert.equal(migrateNeedsDecision({ executable: true, columns: [{ needs_decision: false }] }), false)
  const base = { sourceId: 'a', sourceSchema: 's', table: 't', targetId: 'b', targetSchema: '', replace: false }
  assert.notEqual(migrateBindingKey(base), migrateBindingKey({ ...base, targetId: 'c' }))
  assert.notEqual(migrateBindingKey(base), migrateBindingKey({ ...base, replace: true }))
  const r = normalizeMigrateResult({
    copied_rows: 5, switched: true, rollback_table: 't__lm_rollback_1',
    verify: { source_rows: 5, target_rows: 5, matched: true, notes: [] },
  })
  assert.equal(r.matched, true)
  assert.equal(r.sourceRows, 5)
  assert.equal(r.rollbackTable, 't__lm_rollback_1')
})

test('D08 恢复结果分项与清单字段', () => {
  const lines = restoreResultLines({
    atomic: false, pre_backup_path: null, pre_backup_error: '目标表不存在',
    verify: { matched: false, notes: ['索引数不符'], table_rows: [['orders', 10, 9], ['users', 3, 3]] },
  })
  const text = lines.map((l) => l.text).join(' | ')
  assert.match(text, /核对不一致/)
  assert.match(text, /非原子/)
  assert.match(text, /补偿备份/)
  assert.match(text, /orders/)
  assert.deepEqual(manifestDisplay({ kind: 'mysql', bytes: 2048, checksum: 'abcdef0123', manual: false }),
    { engine: 'mysql', sizeKb: '2.0', checksum: 'abcdef01', manual: false, planId: null })
  assert.equal(manifestDisplay({}).sizeKb, '—')
})
