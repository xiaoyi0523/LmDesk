import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  quoteIdent, qualifiedTableName, gridUpdateSql, gridDeleteSql, gridInsertSql,
  renameTableSql, optimizeTableSql, explainStatement, formatSqlText, sqlLiteral,
} from './db-dialect.js'

// golden：与 lm-db dialect.rs 同输入同输出（第 21 条契约）
test('引用符与全限定名', () => {
  assert.equal(quoteIdent('a]b', 'sql_server'), '[a]]b]')
  assert.equal(quoteIdent('a`b', 'clickhouse'), '`a``b`')
  assert.equal(quoteIdent('Ab', 'cassandra'), '"Ab"')
  assert.equal(qualifiedTableName({ kind: 'sql_server', database: 'erp', schema: 'dbo', table: 'users' }), '[erp].[dbo].[users]')
  assert.equal(qualifiedTableName({ kind: 'clickhouse', database: 'report', table: 'events' }), '`report`.`events`')
  assert.equal(qualifiedTableName({ kind: 'postgres', schema: 'public', table: 'users' }), '"public"."users"')
  assert.throws(() => qualifiedTableName({ kind: 'mysql', table: 'users' }), /缺库坐标/)
  assert.throws(() => qualifiedTableName({ kind: 'postgres', table: 'users' }), /缺 schema/)
})

test('网格写方言分发', () => {
  const ch = { kind: 'clickhouse', database: 'db', table: 't' }
  assert.equal(gridUpdateSql(ch, ['id'], { id: 1 }, { name: '甲' }),
    "ALTER TABLE `db`.`t` UPDATE `name` = '甲' WHERE `id` = 1")
  assert.equal(gridDeleteSql(ch, ['id'], { id: 1 }),
    'ALTER TABLE `db`.`t` DELETE WHERE `id` = 1')
  const cass = { kind: 'cassandra', database: 'ks', table: 't' }
  assert.throws(() => gridUpdateSql(cass, ['id', 'ts'], { id: 1 }, { v: 2 }), /主键列 ts/)
  assert.equal(gridInsertSql(cass, { id: 1, v: 'x' }),
    'INSERT INTO "ks"."t" ("id", "v") VALUES (1, \'x\')')
})

test('重命名与优化逐 kind', () => {
  assert.match(renameTableSql({ kind: 'sql_server', database: 'd', schema: 'dbo', table: 't' }, 't2'), /sp_rename/)
  assert.match(renameTableSql({ kind: 'clickhouse', database: 'd', table: 't' }, 't2'), /RENAME TABLE/)
  assert.throws(() => renameTableSql({ kind: 'cassandra', database: 'k', table: 't' }, 't2'), /迁移/)
  assert.equal(optimizeTableSql({ kind: 'doris', database: 'd', table: 't' }), 'ALTER TABLE `d`.`t` COMPACT')
  assert.equal(optimizeTableSql({ kind: 'clickhouse', database: 'd', table: 't' }), 'OPTIMIZE TABLE `d`.`t` FINAL')
  assert.match(optimizeTableSql({ kind: 'elasticsearch', table: 'idx' }), /_forcemerge/)
})

test('EXPLAIN 分发', () => {
  assert.match(explainStatement('sql_server', 'SELECT 1'), /SHOWPLAN_XML ON; SELECT 1; SET SHOWPLAN_XML OFF/)
  assert.match(explainStatement('clickhouse', 'SELECT 1'), /^EXPLAIN PLAN/)
  assert.match(explainStatement('cassandra', 'SELECT * FROM k.t'), /TRACING ON/)
  assert.match(explainStatement('mongo', 'db.users.find({})'), /explain\("executionStats"\)\.find/)
  assert.match(explainStatement('elasticsearch', '{"query":{"match_all":{}}}'), /"profile": true/)
  assert.match(explainStatement('redis', 'GET k'), /SLOWLOG/)
})

test('格式化不改字面量', () => {
  const sql = "select * from users where name = 'a  FROM  b' and note = 'it''s -- x' order by id limit 10"
  const out = formatSqlText(sql)
  assert.ok(out.includes("'a  FROM  b'"), out)
  assert.ok(out.includes("'it''s -- x'"), out)
  assert.ok(out.includes('\nFROM'), out)
  assert.ok(out.includes('\nWHERE'), out)
  const dollar = 'SELECT $$a; FROM b$$, "Weird Col" FROM t'
  assert.ok(formatSqlText(dollar).includes('$$a; FROM b$$'))
  assert.throws(() => formatSqlText("SELECT '未闭合"), /未闭合/)
})

test('DB-05 大整数标签写回裸十进制', () => {
  assert.equal(sqlLiteral({ $lm_bigint: '9007199254740993' }), '9007199254740993')
  assert.equal(sqlLiteral({ $lm_bigint: '-9223372036854775808' }), '-9223372036854775808')
  assert.equal(sqlLiteral({ $lm_bigint: '18446744073709551615' }), '18446744073709551615')
  // 畸形标签不冒充数字
  assert.notEqual(sqlLiteral({ $lm_bigint: '007' }), '007')
})
