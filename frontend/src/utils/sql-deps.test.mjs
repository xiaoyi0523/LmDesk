// node --test src/utils/sql-deps.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildDepGraph, impactOf, dependenciesOf, findBrokenRefs } from './sql-deps.js'

const OBJECTS = [
  { name: 'orders', kind: 'table', sql: 'CREATE TABLE orders (id INT, user_id INT REFERENCES users(id))' },
  { name: 'users', kind: 'table', sql: 'CREATE TABLE users (id INT, name VARCHAR(50))' },
  { name: 'v_big_orders', kind: 'view', sql: 'CREATE VIEW v_big_orders AS SELECT * FROM orders WHERE amount > 100' },
  { name: 'v_report', kind: 'view', sql: 'SELECT b.id, u.name FROM v_big_orders b JOIN users u ON u.id = b.user_id' },
  { name: 'p_archive', kind: 'procedure', sql: 'BEGIN INSERT INTO archive SELECT * FROM orders; CALL p_log(); END' },
  { name: 'archive', kind: 'table', sql: '' },
  { name: 'p_log', kind: 'procedure', sql: 'BEGIN INSERT INTO logs (msg) VALUES (\'x\'); END' },
  { name: 'logs', kind: 'table', sql: '' },
  { name: 'trg_orders', kind: 'trigger', sql: 'CREATE TRIGGER trg_orders BEFORE INSERT ON orders FOR EACH ROW BEGIN INSERT INTO logs (msg) VALUES (NEW.id); END' },
]

test('buildDepGraph：视图/过程/触发器/外键的引用边', () => {
  const graph = buildDepGraph(OBJECTS)
  assert.equal(graph.nodes.length, OBJECTS.length)
  const has = (from, to) => graph.edges.some(e => e.from === from && e.to === to)
  assert.ok(has('orders', 'users')) // 外键 REFERENCES
  assert.ok(has('v_big_orders', 'orders'))
  assert.ok(has('v_report', 'v_big_orders'))
  assert.ok(has('v_report', 'users'))
  assert.ok(has('p_archive', 'archive'))
  assert.ok(has('p_archive', 'orders'))
  assert.ok(has('p_archive', 'p_log')) // CALL
  assert.ok(has('trg_orders', 'orders')) // ON 表
  assert.ok(has('trg_orders', 'logs'))
  // 无自引用、无重复边
  assert.ok(!graph.edges.some(e => e.from === e.to))
  assert.equal(new Set(graph.edges.map(e => e.from + '->' + e.to)).size, graph.edges.length)
})

test('buildDepGraph：CTE 名与未知表不产生边，函数调用算边', () => {
  const graph = buildDepGraph([
    { name: 'v1', kind: 'view', sql: 'WITH r AS (SELECT id FROM orders) SELECT * FROM r JOIN mystery m ON m.id = r.id' },
    { name: 'orders', kind: 'table', sql: '' },
    { name: 'fn_tax', kind: 'function', sql: 'BEGIN RETURN 1; END' },
    { name: 'v2', kind: 'view', sql: 'SELECT fn_tax(amount) FROM orders' },
  ])
  assert.deepEqual(graph.edges, [
    { from: 'v1', to: 'orders' },
    { from: 'v2', to: 'fn_tax' },
    { from: 'v2', to: 'orders' },
  ])
})

test('impactOf：传递下游影响带深度', () => {
  const graph = buildDepGraph(OBJECTS)
  const impact = impactOf(graph, 'orders')
  const byName = Object.fromEntries(impact.map(i => [i.name, i]))
  assert.equal(byName.v_big_orders.depth, 1)
  assert.equal(byName.p_archive.depth, 1)
  assert.equal(byName.trg_orders.depth, 1)
  assert.equal(byName.v_report.depth, 2) // 经 v_big_orders 传递
  assert.equal(byName.v_report.kind, 'view')
  assert.ok(!byName.orders)
  assert.deepEqual(impactOf(graph, 'nope'), [])
  assert.deepEqual(impactOf(graph, 'v_report'), [])
})

test('dependenciesOf：传递依赖带深度', () => {
  const graph = buildDepGraph(OBJECTS)
  const deps = dependenciesOf(graph, 'v_report')
  assert.deepEqual(deps, [
    { name: 'users', kind: 'table', depth: 1 },
    { name: 'v_big_orders', kind: 'view', depth: 1 },
    { name: 'orders', kind: 'table', depth: 2 },
  ])
  assert.deepEqual(dependenciesOf(graph, 'nope'), [])
})

test('环安全：互相引用的视图不死循环', () => {
  const graph = buildDepGraph([
    { name: 'va', kind: 'view', sql: 'SELECT * FROM vb' },
    { name: 'vb', kind: 'view', sql: 'SELECT * FROM va' },
  ])
  assert.deepEqual(impactOf(graph, 'va'), [{ name: 'vb', kind: 'view', depth: 1 }])
  assert.deepEqual(dependenciesOf(graph, 'va'), [{ name: 'vb', kind: 'view', depth: 1 }])
})

test('findBrokenRefs：引用不存在的表，knownTables 与对象自身算已知', () => {
  const objects = [
    { name: 'v1', kind: 'view', sql: 'SELECT * FROM orders JOIN ghost g ON g.id = orders.id' },
    { name: 'p1', kind: 'procedure', sql: 'BEGIN DELETE FROM phantom; INSERT INTO orders SELECT * FROM ghost; END' },
    { name: 'orders', kind: 'table', sql: '' },
  ]
  assert.deepEqual(findBrokenRefs(objects, []), [
    { object: 'p1', missing: 'ghost' },
    { object: 'p1', missing: 'phantom' },
    { object: 'v1', missing: 'ghost' },
  ])
  assert.deepEqual(findBrokenRefs(objects, ['ghost', { name: 'phantom' }]), [])
  // CTE 名不是失效引用
  assert.deepEqual(findBrokenRefs([
    { name: 'v2', kind: 'view', sql: 'WITH r AS (SELECT id FROM orders) SELECT * FROM r' },
    { name: 'orders', kind: 'table', sql: '' },
  ], []), [])
})
