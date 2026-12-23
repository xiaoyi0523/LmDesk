import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createQueryTab, tabToDraft, draftToTab, parsePaste,
  recordChange, revertRow, parseFilterValue, isTaskTerminal,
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
