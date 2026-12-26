import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseSearchQuery, matchSearchQuery, searchItemActions }
  from './global-search-query.js'

test('parseSearchQuery 语法与关键词组合', () => {
  const p = parseSearchQuery('db:orders ssh: prod')
  assert.deepEqual(p.scopes, [{ key: 'db', value: 'orders' },
    { key: 'ssh', value: '' }])
  assert.deepEqual(p.keywords, ['prod'])
  assert.equal(p.plain, 'prod orders')
  // 未知前缀不吞，按关键词
  assert.deepEqual(parseSearchQuery('foo:bar').keywords, ['foo:bar'])
})

test('matchSearchQuery 类型限定真生效', () => {
  const table = { kind: 'table', name: 'orders', type: 'MySQL',
    subtitle: '订单库', asset: { name: '订单库 MySQL' } }
  const ssh = { kind: 'asset', name: 'prod-ssh', type: 'SSH', host: '1.2.3.4' }
  const task = { kind: 'task', name: 'orders 备份', taskId: 't1' }
  assert.equal(matchSearchQuery(table, parseSearchQuery('db:orders')), true)
  assert.equal(matchSearchQuery(ssh, parseSearchQuery('db:orders')), false)
  assert.equal(matchSearchQuery(ssh, parseSearchQuery('ssh:prod')), true)
  assert.equal(matchSearchQuery(table, parseSearchQuery('ssh:orders')), false)
  assert.equal(matchSearchQuery(task, parseSearchQuery('task:orders')), true)
  assert.equal(matchSearchQuery(table, parseSearchQuery('table:orders 订单')), true)
  assert.equal(matchSearchQuery(table, parseSearchQuery('table:orders 不存在')), false)
  assert.equal(matchSearchQuery({ kind: 'file', name: 'a.log',
    subtitle: '/var/log/a.log' }, parseSearchQuery('file:a.log')), true)
  assert.equal(matchSearchQuery({ kind: 'container', name: 'web',
    type: 'Docker' }, parseSearchQuery('docker:web')), true)
})

test('searchItemActions 只给真能做的操作', () => {
  const keys = (i) => searchItemActions(i).map(a => a.key)
  assert.ok(keys({ kind: 'task', taskId: 't1' }).includes('history'))
  assert.ok(!keys({ kind: 'task' }).includes('history'))
  assert.ok(keys({ kind: 'file', filePath: '/tmp', asset: { id: 1 } })
    .includes('copy-path'))
  assert.ok(keys({ kind: 'asset', host: 'h' }).includes('copy-host'))
  assert.ok(!keys({ kind: 'asset' }).includes('locate'))
})
