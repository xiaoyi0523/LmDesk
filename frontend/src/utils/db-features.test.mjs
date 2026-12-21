// node --test src/utils/db-features.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  ENV_VALUES, assetEnv, parseDirs, createDir, renameDir, deleteDir, moveToDir,
  toggleDirCollapsed, groupRows, transposeData, nextLockedCols, mongoPlan, esPlan,
} from './db-features.js'

test('环境选项含开发/测试/预发/生产，assetEnv 读 config.env', () => {
  assert.deepEqual(ENV_VALUES, ['本地', '开发', '测试', '预发', '生产'])
  assert.equal(assetEnv({ raw: { extra: { config: { env: '预发' } } } }), '预发')
  assert.equal(assetEnv({ env: '生产' }), '生产')
  assert.equal(assetEnv({}), '')
})

test('目录增删改移与分组行组装', () => {
  let s = parseDirs('坏 json')
  assert.deepEqual(s, { dirs: [], assign: {} })
  s = createDir(s, '订单').state
  assert.equal(createDir(s, '订单').error, '目录「订单」已存在')
  s = moveToDir(s, ['orders', 'payments'], '订单')
  const rows = [{ name: 'orders' }, { name: 'users' }, { name: 'payments' }]
  let out = groupRows(rows, s)
  assert.deepEqual(out.map(r => r.name), ['订单', 'orders', 'payments', 'users'])
  assert.equal(out[0]._dir, true); assert.equal(out[1]._inDir, '订单')
  s = toggleDirCollapsed(s, '订单')
  out = groupRows(rows, s)
  assert.deepEqual(out.map(r => r.name), ['订单', 'users'])
  // 搜索时强制展开
  out = groupRows(rows.filter(r => r.name.includes('pay')), s, 'pay')
  assert.deepEqual(out.map(r => r.name), ['订单', 'payments'])
  s = renameDir(s, '订单', '交易').state
  assert.equal(s.assign.orders, '交易')
  s = moveToDir(s, ['orders'], '')
  assert.equal(s.assign.orders, undefined)
  s = deleteDir(s, '交易')
  assert.deepEqual(s, { dirs: [], assign: {} })
})

test('列式转置与列锁定切换', () => {
  const t = transposeData(['id', 'name'], ['bigint', 'varchar(64)'],
    [[1, '张三'], [2, '李四']])
  assert.deepEqual(t, [
    { field: 'id', type: 'bigint', srcCol: 0, values: [1, 2] },
    { field: 'name', type: 'varchar(64)', srcCol: 1, values: ['张三', '李四'] },
  ])
  assert.equal(nextLockedCols(0, 2), 3)
  assert.equal(nextLockedCols(3, 2), 0)
  assert.equal(nextLockedCols(3, 0), 1)
})

test('Mongo 计划走 aggregate $out，ES 计划拼语句真发', () => {
  assert.deepEqual(mongoPlan('create', '', 'logs').steps,
    [{ collection: 'logs', pipeline: [{ $limit: 0 }, { $out: 'logs' }] }])
  const rn = mongoPlan('rename', 'users', 'users2')
  assert.equal(rn.steps.length, 2)
  assert.match(rn.note, /空的原集合/)
  assert.match(mongoPlan('delete', 'users').note, /已清空/)
  assert.equal(esPlan('create', '', 'idx-1').sql, 'CREATE INDEX "idx-1"')
  assert.equal(esPlan('delete', 'idx-1').sql, 'DROP INDEX "idx-1"')
  assert.equal(esPlan('rename', 'a', 'b').sql, 'ALTER INDEX "a" RENAME TO "b"')
})
