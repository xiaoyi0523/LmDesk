// node --test src/utils/query-builder-sql.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildQuerySql, parseQueryToModel, suggestJoins } from './query-builder-sql.js'

const MODEL = {
  tables: [{ name: 'orders', alias: 'o' }, { name: 'users', alias: 'u' }],
  joins: [{ type: 'LEFT', leftTable: 'o', leftField: 'user_id', rightTable: 'u', rightField: 'id' }],
  selects: [
    { table: 'o', field: 'id', agg: null, alias: null },
    { table: 'u', field: 'name', agg: null, alias: 'user_name' },
    { table: 'o', field: 'amount', agg: 'SUM', alias: 'total' },
  ],
  conditions: [
    { table: 'o', field: 'amount', op: '>', value: 10, connector: 'AND' },
    { table: 'u', field: 'name', op: 'LIKE', value: "O'%", connector: 'OR' },
    { table: 'o', field: 'status', op: 'IN', value: ['paid', 'shipped'], connector: 'AND' },
  ],
  groupBy: [{ table: 'o', field: 'id' }, { table: 'u', field: 'name' }],
  having: [{ table: 'o', field: 'amount', agg: 'SUM', op: '>', value: 100, connector: 'AND' }],
  orderBy: [{ table: 'o', field: 'id', dir: 'DESC' }],
  limit: 20,
  offset: 40,
}

test('buildQuerySql：完整 model 生成 SQL', () => {
  assert.equal(buildQuerySql(MODEL),
    "SELECT o.id, u.name AS user_name, SUM(o.amount) AS total FROM orders AS o " +
    "LEFT JOIN users AS u ON o.user_id = u.id " +
    "WHERE o.amount > 10 OR u.name LIKE 'O''%' AND o.status IN ('paid', 'shipped') " +
    'GROUP BY o.id, u.name HAVING SUM(o.amount) > 100 ORDER BY o.id DESC LIMIT 20 OFFSET 40')
})

test('buildQuerySql：空 model、默认 SELECT *、未 join 的表补 CROSS JOIN', () => {
  assert.equal(buildQuerySql(null), '')
  assert.equal(buildQuerySql({ tables: [], selects: [] }), '')
  assert.equal(buildQuerySql({ tables: [{ name: 'orders', alias: null }] }), 'SELECT * FROM orders')
  assert.equal(
    buildQuerySql({ tables: [{ name: 'orders', alias: 'o' }, { name: 'users', alias: 'u' }], selects: [] }),
    'SELECT * FROM orders AS o CROSS JOIN users AS u')
})

test('buildQuerySql：条件字面量（NULL/IN/BETWEEN/布尔/空 IN）', () => {
  const sql = buildQuerySql({
    tables: [{ name: 'orders', alias: 'o' }],
    selects: [{ table: 'o', field: 'id', agg: null, alias: null }],
    conditions: [
      { table: 'o', field: 'deleted_at', op: '=', value: null, connector: 'AND' },
      { table: 'o', field: 'amount', op: 'BETWEEN', value: [1, 5], connector: 'AND' },
      { table: 'o', field: 'paid', op: '=', value: true, connector: 'AND' },
      { table: 'o', field: 'status', op: 'IN', value: [], connector: 'AND' },
    ],
  })
  assert.equal(sql,
    'SELECT o.id FROM orders AS o WHERE o.deleted_at IS NULL AND o.amount BETWEEN 1 AND 5 ' +
    'AND o.paid = TRUE AND 1 = 0')
})

test('buildQuerySql：方言引用与 sqlserver TOP', () => {
  const model = {
    tables: [{ name: 'order', alias: 'o' }],
    selects: [{ table: 'o', field: 'user name', agg: null, alias: null }],
    limit: 5,
  }
  assert.equal(buildQuerySql(model, 'mysql'), 'SELECT o.`user name` FROM `order` AS o LIMIT 5')
  assert.equal(buildQuerySql(model, 'postgres'), 'SELECT o."user name" FROM "order" AS o LIMIT 5')
  assert.equal(buildQuerySql(model, 'sqlserver'), 'SELECT TOP 5 o.[user name] FROM [order] AS o')
})

test('parseQueryToModel：与 buildQuerySql 往返一致', () => {
  const sql = buildQuerySql(MODEL)
  const back = parseQueryToModel(sql)
  assert.deepEqual(back.tables, MODEL.tables)
  assert.deepEqual(back.joins, MODEL.joins)
  assert.deepEqual(back.selects, MODEL.selects)
  assert.deepEqual(back.groupBy, MODEL.groupBy)
  assert.deepEqual(back.orderBy, MODEL.orderBy)
  assert.equal(back.limit, 20)
  assert.equal(back.offset, 40)
  assert.equal(buildQuerySql(back), sql)
})

test('parseQueryToModel：逗号表、BETWEEN/IS NOT NULL、LIMIT offset,count', () => {
  const model = parseQueryToModel(
    'SELECT * FROM orders o, users u WHERE o.amount BETWEEN 1 AND 5 AND o.id IS NOT NULL LIMIT 10, 20')
  assert.deepEqual(model.joins, [{
    type: 'CROSS', leftTable: 'o', leftField: null, rightTable: 'u', rightField: null,
  }])
  assert.deepEqual(model.conditions.map(c => [c.op, c.value]),
    [['BETWEEN', [1, 5]], ['IS NOT NULL', null]])
  assert.equal(model.limit, 20)
  assert.equal(model.offset, 10)
})

test('parseQueryToModel：JOIN 的 ON 方向自动校正到新表', () => {
  const model = parseQueryToModel(
    'SELECT o.id FROM orders o INNER JOIN users u ON u.id = o.user_id')
  assert.deepEqual(model.joins, [{
    type: 'INNER', leftTable: 'o', leftField: 'user_id', rightTable: 'u', rightField: 'id',
  }])
})

test('parseQueryToModel：超出子集返回 null 降级', () => {
  for (const sql of [
    'WITH r AS (SELECT id FROM orders) SELECT * FROM r',
    'SELECT DISTINCT id FROM orders',
    'SELECT * FROM orders WHERE id IN (SELECT user_id FROM users)',
    'SELECT amount + 1 FROM orders',
    'SELECT * FROM orders UNION SELECT * FROM archive',
    'DELETE FROM orders WHERE id = 1',
    'SELECT * FROM a FULL JOIN b ON a.id = b.id',
    'SELECT CASE WHEN amount > 1 THEN 1 END FROM orders',
    'SELECT * FROM (SELECT id FROM orders) d',
    'SELECT * FROM orders WHERE amount > (SELECT AVG(amount) FROM orders)',
    '',
    null,
  ]) {
    assert.equal(parseQueryToModel(sql), null, String(sql))
  }
})

test('suggestJoins：按外键连通生成树，连不上的不硬凑', () => {
  const joins = suggestJoins(
    [{ name: 'orders', alias: 'o' }, { name: 'users', alias: 'u' },
     { name: 'order_items', alias: 'i' }, { name: 'logs', alias: null }],
    [
      { fromTable: 'orders', fromField: 'user_id', toTable: 'users', toField: 'id' },
      { fromTable: 'order_items', fromField: 'order_id', toTable: 'orders', toField: 'id' },
      { fromTable: 'users', fromField: 'id', toTable: 'orders', toField: 'user_id' },
    ])
  assert.deepEqual(joins, [
    { type: 'INNER', leftTable: 'o', leftField: 'user_id', rightTable: 'u', rightField: 'id' },
    { type: 'INNER', leftTable: 'o', leftField: 'id', rightTable: 'i', rightField: 'order_id' },
  ])
  assert.deepEqual(suggestJoins([{ name: 'orders', alias: null }], []), [])
  assert.deepEqual(suggestJoins(['orders', 'users'], []), [])
})
