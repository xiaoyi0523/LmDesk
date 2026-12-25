// node --test src/utils/sql-lint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { lintSql } from './sql-lint.js'

const SCHEMA = {
  tables: {
    orders: ['id', 'user_id', 'amount', 'created_at'],
    users: ['id', 'name', 'email'],
  },
}
const codes = (sql, schema = SCHEMA) => lintSql(sql, schema).map(d => d.code)
const applyFix = (sql, fix) => sql.slice(0, fix.start) + fix.text + sql.slice(fix.end)

test('干净的 JOIN 查询无诊断', () => {
  assert.deepEqual(lintSql(
    'SELECT o.id, u.name FROM orders o JOIN users u ON u.id = o.user_id WHERE o.amount > 10', SCHEMA), [])
  assert.deepEqual(lintSql('SELECT id, amount FROM orders WHERE id = 1', SCHEMA), [])
})

test('括号/引号未闭合（无 schema 也查）', () => {
  const diags = lintSql("SELECT id FROM t WHERE (a = 1 AND b = 'x", null)
  assert.deepEqual(diags.map(d => d.code).sort(), ['unclosed-bracket', 'unclosed-quote'])
  assert.ok(diags.every(d => d.severity === 'error' && d.fix === null && d.message))
  assert.deepEqual(codes('SELECT /* 未完', null), ['unclosed-comment'])
})

test('表不存在 + 拼写接近给 fix', () => {
  const sql = 'SELECT id FROM orderz'
  const [d] = lintSql(sql, SCHEMA)
  assert.equal(d.code, 'unknown-table')
  assert.equal(d.severity, 'error')
  assert.match(d.message, /orders/)
  assert.equal(applyFix(sql, d.fix), 'SELECT id FROM orders')
  // 差太远不给 fix
  const [far] = lintSql('SELECT id FROM zzz_table', SCHEMA)
  assert.equal(far.code, 'unknown-table')
  assert.equal(far.fix, null)
  // 无 schema 不查表存在性
  assert.deepEqual(lintSql('SELECT id FROM whatever', null), [])
})

test('字段不存在 + 最接近候选 fix（限定与未限定）', () => {
  const sql = 'SELECT o.amout FROM orders o'
  const [d] = lintSql(sql, SCHEMA)
  assert.equal(d.code, 'unknown-column')
  assert.equal(applyFix(sql, d.fix), 'SELECT o.amount FROM orders o')

  const [d2] = lintSql('SELECT amout FROM orders', SCHEMA)
  assert.equal(d2.code, 'unknown-column')
  assert.equal(d2.fix.text, 'amount')

  const [d3] = lintSql('INSERT INTO orders (id, amout) VALUES (1, 2)', SCHEMA)
  assert.equal(d3.code, 'unknown-column')
  assert.equal(d3.fix.text, 'amount')
})

test('别名未定义', () => {
  const [d] = lintSql('SELECT x.id FROM orders o', SCHEMA)
  assert.equal(d.code, 'unknown-alias')
  assert.equal(d.severity, 'error')
  assert.match(d.message, /x/)
  // 派生表别名与 CTE 别名是合法限定符
  assert.deepEqual(lintSql('SELECT d.cnt FROM (SELECT COUNT(*) AS cnt FROM orders) d', SCHEMA), [])
  assert.deepEqual(lintSql('WITH r AS (SELECT id FROM orders) SELECT r.id FROM r', SCHEMA), [])
})

test('字段歧义与未限定补别名 fix', () => {
  const [amb] = lintSql('SELECT id FROM orders o JOIN users u ON u.id = o.user_id', SCHEMA)
  assert.equal(amb.code, 'ambiguous-column')
  assert.equal(amb.severity, 'error')
  assert.match(amb.message, /orders、users/)

  const sql = 'SELECT amount FROM orders o JOIN users u ON u.id = o.user_id'
  const [unq] = lintSql(sql, SCHEMA)
  assert.equal(unq.code, 'unqualified-column')
  assert.equal(unq.severity, 'warning')
  assert.equal(applyFix(sql, unq.fix), 'SELECT o.amount FROM orders o JOIN users u ON u.id = o.user_id')
})

test('SELECT * 警告 + 展开 fix', () => {
  const sql = 'SELECT * FROM orders o'
  const [d] = lintSql(sql, SCHEMA)
  assert.equal(d.code, 'select-star')
  assert.equal(d.severity, 'warning')
  assert.equal(applyFix(sql, d.fix),
    'SELECT o.id, o.user_id, o.amount, o.created_at FROM orders o')

  const sql2 = 'SELECT o.* FROM orders o JOIN users u ON u.id = o.user_id'
  const [d2] = lintSql(sql2, SCHEMA)
  assert.equal(applyFix(sql2, d2.fix),
    'SELECT o.id, o.user_id, o.amount, o.created_at FROM orders o JOIN users u ON u.id = o.user_id')

  // 无 schema 只警告不给 fix；COUNT(*) 不警告
  const [d3] = lintSql('SELECT * FROM orders', null)
  assert.equal(d3.code, 'select-star')
  assert.equal(d3.fix, null)
  assert.deepEqual(lintSql('SELECT COUNT(*) AS cnt FROM orders', SCHEMA), [])
})

test('DELETE/UPDATE 无 WHERE 警告，子查询里的 WHERE 不算', () => {
  assert.deepEqual(codes('DELETE FROM orders'), ['missing-where'])
  assert.deepEqual(codes('UPDATE orders SET amount = 1'), ['missing-where'])
  assert.deepEqual(lintSql('DELETE FROM orders WHERE id = 1', SCHEMA), [])
  assert.deepEqual(lintSql('UPDATE orders SET amount = 1 WHERE id = 1', SCHEMA), [])
  assert.deepEqual(codes('DELETE FROM orders WHERE id IN (SELECT user_id FROM users)'), [])
  assert.deepEqual(codes('UPDATE orders SET amount = (SELECT MAX(amount) FROM orders)'), ['missing-where'])
})

test('保守判定：别名引用、子查询作用域、未知来源不误报', () => {
  // 字段别名在 ORDER BY 中引用
  assert.deepEqual(lintSql('SELECT amount AS amt FROM orders ORDER BY amt', SCHEMA), [])
  // 子查询内外同名字段不算歧义
  assert.deepEqual(lintSql('SELECT id FROM users WHERE id IN (SELECT user_id FROM orders)', SCHEMA), [])
  // 混有 schema 外的表时未限定字段不判存在性（表本身仍报错）
  assert.deepEqual(codes('SELECT whatever_col FROM orders JOIN mystery m ON m.id = orders.id'),
    ['unknown-table'])
  // 大小写不敏感
  assert.deepEqual(lintSql('SELECT ID, Amount FROM ORDERS', SCHEMA), [])
})

test('诊断按位置排序且字段齐全', () => {
  const diags = lintSql('SELECT *, o.amout FROM orders o', SCHEMA)
  assert.deepEqual(diags.map(d => d.code), ['select-star', 'unknown-column'])
  for (const d of diags) {
    assert.ok(Number.isInteger(d.start) && Number.isInteger(d.end) && d.end > d.start)
    assert.ok(['error', 'warning'].includes(d.severity))
    assert.ok(d.message.length > 0)
    assert.ok(d.fix === null || (d.fix.label && typeof d.fix.text === 'string'))
  }
})
