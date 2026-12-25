// node --test src/utils/sql-refactor.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { findUsages, applyRenameToText, extractCte, expandSelectStar } from './sql-refactor.js'

const SOURCES = [
  { id: 'q1', label: '查询1', text: 'SELECT o.id, o.amount\nFROM orders o\nWHERE o.amount > 1' },
  { id: 'v1', label: '视图 v', text: 'CREATE VIEW v AS SELECT orders.id, amount FROM orders' },
  { id: 'note', label: '备注', text: "SELECT 'orders amount' FROM users -- orders.amount\nWHERE id = 1" },
]

test('findUsages：表引用含表名限定符，不含别名与字符串/注释', () => {
  const hits = findUsages(SOURCES, { kind: 'table', name: 'orders' })
  assert.deepEqual(hits.map(h => [h.sourceId, h.line]), [['q1', 2], ['v1', 1], ['v1', 1]])
  for (const h of hits) {
    const src = SOURCES.find(s => s.id === h.sourceId)
    assert.equal(src.text.slice(h.start, h.end), 'orders')
    assert.ok(h.snippet.includes('orders'))
    assert.equal(h.label, src.label)
  }
})

test('findUsages：字段带 qualifier 时别名/表名等价，单表未限定也命中', () => {
  const hits = findUsages(SOURCES, { kind: 'column', name: 'amount', qualifier: 'orders' })
  assert.deepEqual(hits.map(h => h.sourceId), ['q1', 'q1', 'v1'])
  // qualifier 给别名同样命中
  const byAlias = findUsages(SOURCES, { kind: 'column', name: 'amount', qualifier: 'o' })
  assert.deepEqual(byAlias.map(h => h.sourceId), ['q1', 'q1'])
  // 不带 qualifier 全部命中（字符串/注释里的不算）
  const all = findUsages(SOURCES, { kind: 'column', name: 'amount' })
  assert.equal(all.length, 3)
  assert.deepEqual(findUsages(SOURCES, { kind: 'table', name: 'nope' }), [])
  assert.deepEqual(findUsages(SOURCES, null), [])
})

test('applyRenameToText：倒序替换、保留引用风格、跳过重叠', () => {
  const src = SOURCES[1]
  const hits = findUsages([src], { kind: 'table', name: 'orders' })
  assert.equal(applyRenameToText(src.text, hits, 'orders_2026'),
    'CREATE VIEW v AS SELECT orders_2026.id, amount FROM orders_2026')

  const quoted = 'SELECT * FROM `orders` o JOIN "users" u ON u.id = o.user_id'
  const qHits = findUsages([{ id: 1, label: 'x', text: quoted }], { kind: 'table', name: 'orders' })
  assert.equal(applyRenameToText(quoted, qHits, 'my orders'),
    'SELECT * FROM `my orders` o JOIN "users" u ON u.id = o.user_id')

  // 无引号原名 + 需引用的新名自动加反引号；空新名不改
  assert.equal(applyRenameToText('SELECT * FROM orders', [{ start: 14, end: 20 }], 'my orders'),
    'SELECT * FROM `my orders`')
  assert.equal(applyRenameToText('SELECT * FROM orders', [{ start: 14, end: 20 }], ''),
    'SELECT * FROM orders')
  // 重叠命中只应用靠后的一处
  assert.equal(applyRenameToText('orders orders',
    [{ start: 0, end: 6 }, { start: 3, end: 9 }], 'x'), 'ordxders')
})

test('extractCte：派生表位置替换为 CTE 名，别名保留', () => {
  const sql = 'SELECT * FROM (SELECT id, amount FROM orders WHERE amount > 10) d ' +
    'JOIN users u ON u.id = d.id'
  const out = extractCte(sql, 'SELECT id, amount FROM orders WHERE amount > 10', 'big_orders')
  assert.equal(out,
    'WITH big_orders AS (\nSELECT id, amount FROM orders WHERE amount > 10\n)\n' +
    'SELECT * FROM big_orders d JOIN users u ON u.id = d.id')
})

test('extractCte：IN 子查询、已有 WITH、空白差异、重复出现', () => {
  assert.equal(
    extractCte('SELECT * FROM users WHERE id IN (SELECT user_id FROM orders)',
      'SELECT user_id FROM orders', 'buyers'),
    'WITH buyers AS (\nSELECT user_id FROM orders\n)\n' +
    'SELECT * FROM users WHERE id IN (SELECT * FROM buyers)')

  const withSql = 'WITH r AS (SELECT id FROM orders) SELECT * FROM r WHERE id IN (SELECT user_id FROM users)'
  assert.match(extractCte(withSql, 'SELECT user_id FROM users', 'u'),
    /^WITH u AS \([\s\S]*\), r AS/)

  // 子查询文本空白与原文不同也能定位
  const messy = 'SELECT * FROM (\n  SELECT id\n  FROM orders\n) d'
  assert.ok(extractCte(messy, 'SELECT id FROM orders', 'o_ids').includes('FROM o_ids d'))

  // 同一子查询出现两次全部替换
  const twice = 'SELECT (SELECT MAX(amount) FROM orders) AS a, (SELECT MAX(amount) FROM orders) AS b FROM users'
  const out = extractCte(twice, 'SELECT MAX(amount) FROM orders', 'top_amt')
  assert.equal(out.match(/SELECT \* FROM top_amt/g).length, 2)
})

test('extractCte：不成立时返回 null', () => {
  assert.equal(extractCte('SELECT id FROM orders', 'SELECT id FROM orders', 'x'), null) // 整条语句
  assert.equal(extractCte('SELECT id FROM orders', 'SELECT id FROM users', 'x'), null) // 找不到
  assert.equal(extractCte('SELECT id FROM orders; SELECT id FROM users',
    'SELECT id FROM orders', 'x'), null) // 多语句
  assert.equal(extractCte('SELECT * FROM (SELECT id FROM orders) d',
    'SELECT id FROM orders', 'orders'), null) // 名字冲突
  assert.equal(extractCte('SELECT * FROM (SELECT id FROM orders) d',
    'DELETE FROM orders', 'x'), null) // 不是查询
  assert.equal(extractCte('SELECT * FROM (SELECT id FROM orders) d',
    'SELECT id FROM orders', 'bad name'), null)
})

test('expandSelectStar：展开 * 与 t.*，未知表保持原样', () => {
  const schema = { tables: { orders: ['id', 'amount'], users: ['id', 'name'] } }
  assert.equal(
    expandSelectStar('SELECT o.* FROM orders o JOIN users u ON u.id = o.user_id', schema),
    'SELECT o.id, o.amount FROM orders o JOIN users u ON u.id = o.user_id')
  assert.equal(
    expandSelectStar('SELECT * FROM orders', schema),
    'SELECT orders.id, orders.amount FROM orders')
  assert.equal(expandSelectStar('SELECT * FROM mystery', schema), 'SELECT * FROM mystery')
  assert.equal(expandSelectStar('SELECT * FROM orders', null), 'SELECT * FROM orders')
  assert.equal(expandSelectStar('SELECT COUNT(*) AS cnt FROM orders', schema),
    'SELECT COUNT(*) AS cnt FROM orders')
})
