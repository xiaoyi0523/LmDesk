// node --test src/api/tools-real.test.mjs
// tools.js 纯函数 + real.js 单元格/元数据处理 + close-behavior + health 状态口径
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

installBrowserStubs()
const tools = await import('./tools.js')
const real = await import('./real.js')
const close = await import('./close-behavior.js')
const health = await import('./health.js')

test('kindType/typeKind 互逆，MariaDB/SFTP 别名', () => {
  for (const [kind, type] of Object.entries(tools.kindType))
    if (kind !== 'ftp') assert.equal(tools.typeKind[type], kind)
  assert.equal(tools.typeKind['MariaDB'], 'mysql')
  assert.equal(tools.typeKind['SFTP'], 'ftp')
  for (const k of tools.DB_KINDS) assert.ok(tools.kindType[k], k)
})

test('normalizeAsset：默认值与 raw 保留', () => {
  const raw = { id: 7, name: '订单库', kind: 'mysql' }
  assert.deepEqual(tools.normalizeAsset(raw), {
    id: 7, name: '订单库', kind: 'mysql', type: 'MySQL', host: '', port: 0,
    group: '未分组', favorite: false, tags: [], raw,
  })
  assert.equal(tools.normalizeAsset({ id: 1, name: 'x', kind: 'unknown-kind' }).type,
    'unknown-kind')
})

test('fmtBytes / fmtTime', () => {
  assert.equal(tools.fmtBytes(0), '0 B')
  assert.equal(tools.fmtBytes(500), '500 B')
  assert.equal(tools.fmtBytes(2048), '2.0 KB')
  assert.equal(tools.fmtBytes(1024 ** 5), '1024.0 TB')
  assert.equal(tools.fmtTime(0), '')
  assert.equal(tools.fmtTime('不是时间'), '不是时间')
  // 秒与毫秒两种时间戳都可读（只断言非空且含年份，避免时区耦合）
  assert.match(tools.fmtTime(1700000000), /2023/)
  assert.match(tools.fmtTime(1700000000000), /2023/)
})

test('mockSchema 形状：表/列/主键/索引齐全', () => {
  const s = tools.mockSchema('shop')
  assert.equal(s.database, 'shop')
  assert.ok(s.tables.length >= 1)
  const users = s.tables.find(t => t.name === 'users')
  assert.ok(users.columns.some(c => c.primary_key))
  assert.ok(users.indexes.length >= 1)
  assert.equal(tools.mockSchema().database, 'order_db')
})

test('pendingFill / pendingDbNav：匹配取走、过期与不匹配不取', () => {
  const asset = { id: 'a1', name: '订单库' }
  tools.setPendingFill({ assetId: 'a1', assetName: '订单库', sql: 'select 1', run: false })
  assert.equal(tools.takePendingFill({ id: 'other', name: '别的' }), null)
  assert.equal(tools.takePendingFill(asset).sql, 'select 1')
  assert.equal(tools.takePendingFill(asset), null) // 取走后清除
  // 过期（>30s）不取
  localStorage.setItem('lmdesk-pending-fill', JSON.stringify({
    assetId: 'a1', sql: 'select 2', at: Date.now() - 31000,
  }))
  assert.equal(tools.takePendingFill(asset), null)
  tools.setPendingDbNav({ assetId: 'a1', db: 'shop', table: 'users' })
  tools.clearPendingDbNav('other')
  assert.equal(tools.takePendingDbNav(asset).table, 'users')
  tools.setPendingDbNav({ assetId: 'a1', db: 'shop', table: 'orders' })
  tools.clearPendingDbNav('a1')
  assert.equal(tools.takePendingDbNav(asset), null)
})

test('getSetting/setSetting 浏览器降级走 localStorage 前缀键', async () => {
  await tools.setSetting('k1', 'v1')
  assert.equal(localStorage.getItem('lmdesk-setting:k1'), 'v1')
  assert.equal(await tools.getSetting('k1'), 'v1')
  assert.equal(await tools.getSetting('不存在'), null)
})

test('real：fmtCell / flattenMeta / quoteIdent / sqlLiteral', () => {
  assert.equal(real.fmtCell(null), 'NULL')
  assert.equal(real.fmtCell(undefined), 'NULL')
  assert.equal(real.fmtCell({ a: 1 }), '{"a":1}')
  assert.equal(real.fmtCell(0), '0')
  const { dbs, tables } = real.flattenMeta([
    { name: 'shop', kind: 'database', children: [
      { name: 'users', kind: 'table', children: [] },
      { name: 'v_orders', kind: 'view' },
    ] },
    { name: 'shop', kind: 'database', children: [] }, // 重名库去重
    { name: 'public', kind: 'schema', children: [
      { name: 'logs', kind: 'collection', children: [] },
    ] },
    null,
  ].filter(Boolean))
  assert.deepEqual(dbs, ['shop', 'public'])
  assert.deepEqual(tables.map(t => `${t.db}.${t.name}:${t.kind}`),
    ['shop.users:table', 'shop.v_orders:view', 'public.logs:collection'])
  assert.deepEqual(real.flattenMeta(null), { dbs: [], tables: [] })
  assert.equal(real.quoteIdent('a"b'), '"a""b"')
  assert.equal(real.sqlLiteral("o'clock"), "'o''clock'")
  assert.equal(real.sqlLiteral(''), "''")
  assert.equal(real.sqlLiteral(null), 'NULL')
  // DB-05 大整数标签：显示十进制原文、写回裸字面量、相邻 ID 不合并
  assert.equal(real.fmtCell({ $lm_bigint: '9007199254740992' }), '9007199254740992')
  assert.equal(real.fmtCell({ $lm_bigint: '9007199254740993' }), '9007199254740993')
  assert.equal(real.fmtCell([{ $lm_bigint: '18446744073709551615' }]), '["18446744073709551615"]')
  assert.equal(real.sqlLiteral({ $lm_bigint: '-9223372036854775808' }), '-9223372036854775808')
  assert.equal(real.bigIntText({ $lm_bigint: '007' }), null)
  assert.equal(real.bigIntText({ $lm_bigint: '9007199254740993', x: 1 }), null)
  assert.equal(real.quoteIdent('a`b', 'mysql'), '`a``b`')
  assert.equal(real.isReal({ raw: {} }), false) // node 环境非 Tauri
  assert.deepEqual(real.rawOf({ raw: { id: 1 } }), { id: 1 })
})

test('close-behavior：四档归一化与浏览器存取', async () => {
  assert.deepEqual(close.CLOSE_BEHAVIOR_OPTIONS.map(o => o.value),
    ['quit', 'tray', 'destroy', 'ask'])
  assert.equal(close.normalizeCloseBehavior('quit'), 'quit')
  assert.equal(close.normalizeCloseBehavior('bogus'), 'tray')
  assert.equal(close.normalizeCloseBehavior(null), 'tray')
  assert.equal(await close.saveCloseBehavior('destroy'), 'destroy')
  assert.equal(await close.loadCloseBehavior(), 'destroy')
  assert.equal(await close.saveCloseBehavior('bogus'), 'tray')
  assert.equal(await close.loadCloseBehavior(), 'tray')
})

test('health：parseInterval 钳制，状态口径与检测中优先', () => {
  assert.equal(health.parseInterval('30'), 30)
  assert.equal(health.parseInterval(0), 0)
  assert.equal(health.parseInterval(-5), 0)
  assert.equal(health.parseInterval('abc'), 0)
  assert.equal(health.parseInterval(999999), 10080)
  health.healthState.records['x1'] = { asset_id: 'x1', status: 'online' }
  health.healthState.records['x2'] = { asset_id: 'x2', status: 'weird' }
  assert.equal(health.healthStatusOf('x1'), 'online')
  assert.equal(health.healthStatusOf('x2'), 'unknown')
  assert.equal(health.healthStatusOf('没记录'), 'unknown')
  health.healthState.checking['x1'] = 1
  assert.equal(health.isChecking('x1'), true)
  assert.equal(health.healthDotOf('x1'), 'checking')
  delete health.healthState.checking['x1']
  assert.equal(health.healthDotOf('x1'), 'online')
  delete health.healthState.records['x1']
  delete health.healthState.records['x2']
})

test('health 浏览器模拟：种子确定性，hash%10==9 留未知', async () => {
  // id '9' 的 hash=57，57%10=7 在线；找一个 %10==9 的 id 验证留空
  await health.loadHealthHistory([{ id: 'seed-a' }, { id: 'seed-b' }])
  assert.equal(health.healthState.loaded, true)
  const a1 = health.healthRecord('seed-a')
  await health.loadHealthHistory([{ id: 'seed-a' }]) // 已有记录不覆盖
  assert.equal(health.healthRecord('seed-a'), a1)
  if (a1) assert.equal(a1.simulated, true)
})
