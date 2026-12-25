import { test } from 'node:test'
import assert from 'node:assert/strict'
import { slowSamplesFromDiag, indexesFromResults,
  stepsFromCheckAndRuns, materialsFromData } from './roadmap-ai-data.js'

test('慢查询采集映射样本，采集失败如实空态带原因', () => {
  const ok = slowSamplesFromDiag({ queries: [{ status: 'ok', result: [{
    columns: ['digest', 'sample_sql', 'exec_count', 'avg_ms', 'total_ms'],
    rows: [['d1', 'SELECT * FROM orders WHERE uid=?', 10, 900, 9000]] }] }] })
  assert.equal(ok.samples.length, 1)
  assert.match(ok.samples[0], /avg_ms=900/)
  const bad = slowSamplesFromDiag({ queries: [{ status: 'permission_denied',
    name: '慢SQL摘要', error: 'denied', result: null }] })
  assert.deepEqual(bad.samples, [])
  assert.match(bad.note, /permission_denied/)
})

test('索引清单 MySQL 聚合列、PG 解析 indexdef', () => {
  const mysql = indexesFromResults([{ columns: ['table_name', 'index_name',
    'seq_in_index', 'column_name'], rows: [
    ['orders', 'idx_uid', 2, 'created_at'], ['orders', 'idx_uid', 1, 'uid']] }])
  assert.deepEqual(mysql, ['orders:uid,created_at'])
  const pg = indexesFromResults([{ columns: ['table_name', 'index_name', 'index_def'],
    rows: [['orders', 'idx_uid', 'CREATE INDEX idx_uid ON orders USING btree (uid, created_at)']] }])
  assert.deepEqual(pg, ['orders:uid,created_at'])
})

test('步骤来自巡检问题与待审批，恢复项记已完成', () => {
  const hist = [
    { conclusions: [{ item_id: 'a-cpu', name: 'CPU', target_name: 'db1',
      status: 'warn', detail: '90%' }] },
    { conclusions: [
      { item_id: 'a-cpu', name: 'CPU', target_name: 'db1', status: 'ok' },
      { item_id: 'a-mem', name: '内存', target_name: 'db1', status: 'fail',
        detail: '97%', detail_ref: 'a1' }] },
  ]
  const { steps, completedIds } = stepsFromCheckAndRuns(hist,
    [{ id: 's1', name: '备份', last_status: 'awaiting_approval' },
     { id: 's2', name: '巡检', last_status: 'completed' }])
  assert.deepEqual(completedIds, ['check-a-cpu'])
  assert.ok(steps.some((s) => s.id === 'check-a-mem' && s.approval === 'pending'))
  assert.ok(steps.some((s) => s.id === 'schedule-s1'))
  assert.ok(!steps.some((s) => s.id === 'schedule-s2'))
})

test('材料只收有内容的数据源', () => {
  const mats = materialsFromData({ checkHistory: [], slowSamples: [],
    indexes: ['orders:uid'], evidence: [], auditEntries: [
      { action: 'sql', target: 'orders', result: 'failed', detail: 'timeout' },
      { action: 'sql', target: 'orders', result: 'completed' }],
    assetName: 'db1' })
  assert.deepEqual(mats.map((m) => m.id), ['material-indexes', 'material-audit'])
})
