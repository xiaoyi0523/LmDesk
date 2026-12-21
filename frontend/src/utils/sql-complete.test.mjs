// node --test src/utils/sql-complete.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  wordAt, completionCandidates, applyCompletion, moveIndex,
  tableOptions, collectColumns, tableAliases,
} from './sql-complete.js'
import { lastDbKey, rememberLastDb, restoreLastDb } from './last-db.js'

const TABLES = [
  { name: 'orders', columns: ['id', 'order_no', 'user_id', 'amount'] },
  { name: 'users', columns: ['id', 'name', 'email'] },
  { name: 'order_items', columns: ['id', 'order_id', 'sku'] },
]

test('wordAt：取光标前正在输入的词', () => {
  assert.deepEqual(wordAt('SELECT * FROM ord', 17), { word: 'ord', start: 14, end: 17 })
  assert.deepEqual(wordAt('SELECT ', 7), { word: '', start: 7, end: 7 })
  assert.deepEqual(wordAt('sel', 0), { word: '', start: 0, end: 0 })
})

test('自动补全关闭：无候选', () => {
  assert.deepEqual(completionCandidates({ text: 'sel', caret: 3, tables: TABLES, enabled: false }), [])
  assert.deepEqual(completionCandidates({ text: 'SELECT * FROM ', caret: 14, tables: TABLES, enabled: false }), [])
})

test('关键字补全：前缀匹配、插入带尾随空格', () => {
  const items = completionCandidates({ text: 'sel', caret: 3, tables: TABLES })
  assert.equal(items[0].label, 'SELECT')
  assert.equal(items[0].kind, 'keyword')
  assert.deepEqual(applyCompletion('sel', 3, items[0]), { text: 'SELECT ', caret: 7 })
})

test('FROM 后补表名（含空词触发），不混字段', () => {
  const items = completionCandidates({ text: 'SELECT * FROM ord', caret: 17, tables: TABLES })
  assert.deepEqual(items.map(i => i.label), ['orders', 'order_items'])
  assert.ok(items.every(i => i.kind === 'table'))
  const empty = completionCandidates({ text: 'SELECT * FROM ', caret: 14, tables: TABLES })
  assert.deepEqual(empty.slice(0, 3).map(i => i.label), ['users', 'orders', 'order_items'])
})

test('字段补全：当前库字段参与混合候选', () => {
  const items = completionCandidates({ text: 'SELECT ord', caret: 10, tables: TABLES, columns: ['order_no'] })
  assert.ok(items.some(i => i.label === 'order_no' && i.kind === 'column'))
})

test('点号后补该表字段，别名可解析', () => {
  const sql = 'SELECT o. FROM orders o'
  const items = completionCandidates({ text: sql, caret: 9, tables: TABLES })
  assert.deepEqual(items.map(i => i.label), ['id', 'amount', 'user_id', 'order_no'])
  assert.ok(items.every(i => i.kind === 'column'))
  assert.deepEqual(tableAliases('select * from app.orders as o join users u on 1=1'),
    { orders: 'orders', o: 'orders', users: 'users', u: 'users' })
})

test('已输入完整词不重复推荐自身；无词非表上下文不弹', () => {
  assert.ok(!completionCandidates({ text: 'orders', caret: 6, tables: TABLES }).some(i => i.label === 'orders'))
  assert.deepEqual(completionCandidates({ text: 'SELECT ', caret: 7, tables: TABLES }), [])
})

test('applyCompletion 只替换当前词', () => {
  const items = completionCandidates({ text: 'SELECT * FROM ord WHERE id=1', caret: 17, tables: TABLES })
  assert.deepEqual(applyCompletion('SELECT * FROM ord WHERE id=1', 17, items[0]),
    { text: 'SELECT * FROM orders WHERE id=1', caret: 20 })
})

test('moveIndex 上下循环', () => {
  assert.equal(moveIndex(0, 1, 3), 1)
  assert.equal(moveIndex(2, 1, 3), 0)
  assert.equal(moveIndex(0, -1, 3), 2)
  assert.equal(moveIndex(0, 1, 0), -1)
})

test('tableOptions 按当前库过滤并合并同名字段；collectColumns 去重', () => {
  const meta = [
    { name: 'orders', db: 'order_db', children: [{ name: 'id' }, { name: 'amount' }] },
    { name: 'users', db: 'user_db', children: [{ name: 'id' }] },
    { name: 'orders', db: 'order_db', children: ['order_no'] },
    { name: 'sys_config', db: '', children: [] },
  ]
  assert.deepEqual(tableOptions(meta, 'order_db'), [
    { name: 'orders', columns: ['id', 'amount', 'order_no'] },
    { name: 'sys_config', columns: [] },
  ])
  assert.deepEqual(collectColumns(TABLES, ['id', 'extra_col']),
    ['id', 'order_no', 'user_id', 'amount', 'name', 'email', 'order_id', 'sku', 'extra_col'])
})

// ---- last-db ----
const fakeStorage = () => {
  const m = new Map()
  return { getItem: k => m.get(k) ?? null, setItem: (k, v) => m.set(k, v), map: m }
}

test('lastDbKey 按连接 id（raw.id 优先，name 兜底）', () => {
  assert.equal(lastDbKey({ id: 7 }), 'last-db:7')
  assert.equal(lastDbKey({ id: 7, raw: { id: 'a1' } }), 'last-db:a1')
  assert.equal(lastDbKey({ name: '本地库' }), 'last-db:本地库')
})

test('选库持久化：localStorage + 真环境 setting 键；开启时恢复', async () => {
  const storage = fakeStorage(), sets = []
  const deps = { storage, set: async (k, v) => sets.push([k, v]), get: async () => null }
  await rememberLastDb({ id: 7 }, 'report_db', deps)
  assert.equal(storage.map.get('last-db:7'), '"report_db"')
  assert.deepEqual(sets, [['last-db:7', '"report_db"']])
  assert.equal(await restoreLastDb({ id: 7 }, ['order_db', 'report_db'], true, deps), 'report_db')
})

test('设置关闭不恢复；存的库已不存在不恢复', async () => {
  const storage = fakeStorage()
  const deps = { storage, set: async () => {}, get: async () => null }
  await rememberLastDb({ id: 7 }, 'report_db', deps)
  assert.equal(await restoreLastDb({ id: 7 }, ['report_db'], false, deps), null)
  assert.equal(await restoreLastDb({ id: 7 }, ['order_db'], true, deps), null)
})

test('本地无记录时真库 setting 兜底；{db,schema} 形态可存取', async () => {
  const deps = { storage: fakeStorage(), set: async () => {}, get: async k => k === 'last-db:9' ? '{"db":"user_db","schema":"app"}' : null }
  assert.deepEqual(await restoreLastDb({ id: 9 }, ['user_db'], true, deps), { db: 'user_db', schema: 'app' })
  assert.equal(await restoreLastDb({ id: 9 }, ['order_db'], true, deps), null)
})
