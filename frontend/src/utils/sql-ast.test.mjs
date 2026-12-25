// node --test src/utils/sql-ast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { tokenizeSql, parseSql, collectRefs } from './sql-ast.js'

const tablesOf = (sql) => parseSql(sql).statements.flatMap(s => s.tables)
const colsOf = (sql) => parseSql(sql).statements.flatMap(s => s.columns)
const colNames = (sql) => colsOf(sql).map(c => (c.qualifier ? c.qualifier + '.' : '') + c.name)

test('tokenizeSql：类型、位置与 value 约定', () => {
  const toks = tokenizeSql("SELECT 'a''b', `weird name`, 1.5e3, x FROM t -- 注释\nWHERE y >= 2")
  assert.deepEqual(toks.map(t => t.type),
    ['keyword', 'string', 'punct', 'ident', 'punct', 'number', 'punct', 'ident', 'keyword', 'ident', 'comment', 'keyword', 'ident', 'punct', 'number'])
  assert.equal(toks[1].value, "a'b")
  assert.equal(toks[3].value, 'weird name')
  assert.equal(toks[13].value, '>=')
  // start/end 覆盖原文片段
  const sql = 'SELECT id FROM orders'
  const id = tokenizeSql(sql).find(t => t.value === 'id')
  assert.equal(sql.slice(id.start, id.end), 'id')
})

test('tokenizeSql：引号标识符、变量、参数与块注释', () => {
  const toks = tokenizeSql('SELECT "name", [age], @var, :p, $1, ? /* 注 */ FROM t')
  assert.deepEqual(toks.filter(t => t.type === 'ident').map(t => t.value),
    ['name', 'age', '@var', ':p', '$1', 't'])
  assert.equal(toks.find(t => t.type === 'comment').value, '/* 注 */')
})

test('parseSql：SELECT + JOIN 的表与字段引用带位置', () => {
  const sql = 'SELECT o.id, u.name FROM orders o JOIN users u ON u.id = o.user_id WHERE o.amount > 10'
  const r = parseSql(sql)
  assert.equal(r.ok, true)
  assert.equal(r.statements.length, 1)
  const st = r.statements[0]
  assert.equal(st.kind, 'select')
  assert.deepEqual(st.tables.map(t => [t.name, t.alias]), [['orders', 'o'], ['users', 'u']])
  assert.equal(sql.slice(st.tables[0].start, st.tables[0].end), 'orders')
  assert.deepEqual(colNames(sql), ['o.id', 'u.name', 'u.id', 'o.user_id', 'o.amount'])
  const idCol = st.columns[0]
  assert.equal(sql.slice(idCol.start, idCol.end), 'id')
  assert.equal(sql.slice(idCol.qualifierStart, idCol.qualifierEnd), 'o')
})

test('parseSql：CTE 与子查询（派生表、IN、标量）', () => {
  const sql = 'WITH recent AS (SELECT id, user_id FROM orders) ' +
    'SELECT r.id FROM recent r WHERE r.id IN (SELECT order_id FROM order_items)'
  const st = parseSql(sql).statements[0]
  assert.equal(st.kind, 'select')
  assert.deepEqual(st.ctes, ['recent'])
  assert.deepEqual(st.tables.map(t => t.name), ['orders', 'recent', 'order_items'])
  assert.ok(colNames(sql).includes('order_id'))

  const derived = parseSql('SELECT d.cnt FROM (SELECT COUNT(*) AS cnt FROM orders) d').statements[0]
  assert.deepEqual(derived.derivedAliases, ['d'])
  assert.deepEqual(derived.tables.map(t => t.name), ['orders'])
  assert.deepEqual(derived.columnAliases, ['cnt'])

  const scalar = parseSql('SELECT (SELECT MAX(amount) FROM orders) AS top_amt FROM users').statements[0]
  assert.deepEqual(scalar.tables.map(t => t.name), ['orders', 'users'])
  assert.deepEqual(scalar.columnAliases, ['top_amt'])
})

test('parseSql：INSERT / UPDATE / DELETE', () => {
  const ins = parseSql('INSERT INTO orders (id, amount) VALUES (1, 2)').statements[0]
  assert.equal(ins.kind, 'insert')
  assert.deepEqual(ins.tables.map(t => t.name), ['orders'])
  assert.deepEqual(ins.columns.map(c => [c.name, c.qualifier]), [['id', 'orders'], ['amount', 'orders']])

  const insSel = parseSql('INSERT INTO archive SELECT * FROM orders').statements[0]
  assert.deepEqual(insSel.tables.map(t => t.name), ['archive', 'orders'])

  const upd = parseSql('UPDATE orders o JOIN users u ON u.id = o.user_id SET o.amount = 1 WHERE o.id = 2').statements[0]
  assert.equal(upd.kind, 'update')
  assert.deepEqual(upd.tables.map(t => [t.name, t.alias]), [['orders', 'o'], ['users', 'u']])
  assert.ok(colNames('UPDATE orders SET amount = 1').includes('amount'))

  const del = parseSql('DELETE o FROM orders o JOIN users u ON u.id = o.user_id WHERE o.id = 1').statements[0]
  assert.equal(del.kind, 'delete')
  assert.deepEqual(del.tables.map(t => t.name), ['orders', 'users'])
  assert.ok(!del.columns.some(c => c.name === 'o' && !c.qualifier))
})

test('parseSql：CREATE VIEW / TABLE 与外键引用', () => {
  const view = parseSql('CREATE VIEW v_orders AS SELECT o.id FROM orders o').statements[0]
  assert.equal(view.kind, 'create')
  assert.deepEqual(view.tables.map(t => [t.name, t.definition]), [['v_orders', true], ['orders', false]])

  const tbl = parseSql('CREATE TABLE t (id INT PRIMARY KEY, user_id INT REFERENCES users(id), name VARCHAR(50))').statements[0]
  assert.equal(tbl.kind, 'create')
  assert.deepEqual(tbl.tables.map(t => t.name), ['t', 'users'])
  // 定义区的类型名不算字段引用
  assert.deepEqual(tbl.columns.map(c => c.name), ['id'])
  assert.equal(tbl.columns[0].qualifier, 'users')
})

test('parseSql：多语句、UNION、逗号表列表、schema 限定', () => {
  const r = parseSql('SELECT a.id FROM db.a, b WHERE a.id = b.id UNION ALL SELECT id FROM c; DROP TABLE a, b')
  assert.equal(r.statements.length, 2)
  assert.deepEqual(r.statements[0].tables.map(t => [t.name, t.schema]),
    [['a', 'db'], ['b', null], ['c', null]])
  assert.deepEqual(r.statements[1].tables.map(t => t.name), ['a', 'b'])
})

test('parseSql：字符串与注释里的内容不算引用', () => {
  const sql = "SELECT * FROM t WHERE note = 'FROM fake_table JOIN ghost' -- JOIN phantom\n AND x = 1 /* FROM specter */"
  assert.deepEqual(tablesOf(sql).map(t => t.name), ['t'])
  assert.deepEqual(colNames(sql), ['*', 'note', 'x'])
  assert.ok(!collectRefs(sql).some(r => r.name === 'fake_table' || r.name === 'ghost'))
})

test('parseSql：SELECT * 收集、COUNT(*) 不收集、别名认领', () => {
  assert.deepEqual(colNames('SELECT *, COUNT(*) AS cnt FROM orders'), ['*'])
  assert.deepEqual(colNames('SELECT o.* FROM orders o'), ['o.*'])
  const st = parseSql('SELECT id user_id, amount AS amt, password, action FROM orders').statements[0]
  assert.deepEqual(st.columnAliases.sort(), ['amt', 'user_id'])
  assert.deepEqual(st.columns.map(c => c.name), ['id', 'amount', 'password', 'action'])
})

test('parseSql：EXTRACT / CAST / :: / 窗口函数不误报', () => {
  assert.deepEqual(colNames('SELECT EXTRACT(YEAR FROM created_at) AS y FROM orders'), ['created_at'])
  assert.deepEqual(colNames('SELECT CAST(amount AS DECIMAL(10,2)), created_at::date FROM orders'),
    ['amount', 'created_at'])
  assert.deepEqual(
    colNames('SELECT ROW_NUMBER() OVER (PARTITION BY user_id ORDER BY amount DESC) AS rn FROM orders'),
    ['user_id', 'amount'])
})

test('parseSql：未闭合括号/引号/注释报错，空输入不报错', () => {
  const r = parseSql("SELECT * FROM t WHERE (a = 1 AND b = 'x")
  assert.equal(r.ok, false)
  assert.deepEqual(r.errors.map(e => e.code).sort(), ['unclosed-bracket', 'unclosed-quote'])
  assert.equal(parseSql('SELECT * FROM t)').errors[0].code, 'unclosed-bracket')
  assert.equal(parseSql('SELECT /* 未完').errors[0].code, 'unclosed-comment')
  assert.deepEqual(parseSql(''), { ok: true, errors: [], statements: [] })
  assert.deepEqual(parseSql(null).statements, [])
  assert.deepEqual(parseSql('  -- 只有注释\n').statements, [])
})

test('collectRefs：表与字段合并按位置排序', () => {
  const sql = 'SELECT o.id FROM db.orders o WHERE o.amount > 1'
  const refs = collectRefs(sql)
  assert.deepEqual(refs.map(r => [r.kind, r.name, r.qualifier]), [
    ['column', 'id', 'o'],
    ['table', 'orders', 'db'],
    ['column', 'amount', 'o'],
  ])
  for (const r of refs) assert.equal(sql.slice(r.start, r.end), r.name)
})
