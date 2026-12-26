import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  tokenizeSql, formatSqlText, compressSqlText, sqlTokensEquivalent, applyMysqlRowLimit,
} from './sql-format.js'

// 审计 P1-2：格式化/压缩只动 token 间空白，字面量逐字节保留
test('格式化保留字符串内多空格与关键字', () => {
  const sql = "select * from users where name = 'a  b' and note = 'foo FROM bar' order by id"
  const out = formatSqlText(sql)
  assert.ok(out.includes("'a  b'"), out)
  assert.ok(out.includes("'foo FROM bar'"), out)
  assert.ok(out.includes('\nFROM'), out)
  assert.ok(sqlTokensEquivalent(sql, out))
})

test('压缩保留字符串内多空格与关键字', () => {
  const sql = "SELECT *\nFROM users\nWHERE name = 'a  b' AND note = 'foo FROM bar'"
  const out = compressSqlText(sql)
  assert.ok(out.includes("'a  b'"), out)
  assert.ok(out.includes("'foo FROM bar'"), out)
  assert.ok(!out.includes('\n'), out)
  assert.ok(sqlTokensEquivalent(sql, out))
})

test('字符串内换行格式化/压缩均原样保留', () => {
  const sql = "SELECT 'line1\n  line2' AS t FROM users WHERE x = 'a\n\nb'"
  for (const out of [formatSqlText(sql), compressSqlText(sql)]) {
    assert.ok(out.includes("'line1\n  line2'"), out)
    assert.ok(out.includes("'a\n\nb'"), out)
    assert.ok(sqlTokensEquivalent(sql, out), out)
  }
})

test('压缩保留行注释且注释后 SQL 不被吞', () => {
  const sql = 'SELECT id -- 主键\n, name FROM users -- 用户表\nWHERE age >= 18'
  const out = compressSqlText(sql)
  assert.ok(out.includes('-- 主键\n'), out)
  assert.ok(out.includes('-- 用户表\n'), out)
  assert.ok(out.includes('WHERE'), out)
  assert.ok(sqlTokensEquivalent(sql, out), out)
  const formatted = formatSqlText(sql)
  assert.ok(formatted.includes('-- 主键\n'), formatted)
  assert.ok(sqlTokensEquivalent(sql, formatted), formatted)
})

test('MySQL # 注释与块注释保留', () => {
  const sql = 'SELECT /* 注释 FROM x */ id # 行尾\nFROM users'
  for (const out of [formatSqlText(sql), compressSqlText(sql)]) {
    assert.ok(out.includes('/* 注释 FROM x */'), out)
    assert.ok(out.includes('# 行尾\n'), out)
    assert.ok(sqlTokensEquivalent(sql, out), out)
  }
})

test('引用标识符与前缀字符串不被拆开', () => {
  const sql = "SELECT `foo FROM bar`, \"Weird  Col\", N'a  b', E'x\\nFROM' FROM t"
  for (const out of [formatSqlText(sql), compressSqlText(sql)]) {
    assert.ok(out.includes('`foo FROM bar`'), out)
    assert.ok(out.includes('"Weird  Col"'), out)
    assert.ok(out.includes("N'a  b'"), out)
    assert.ok(out.includes("E'x\\nFROM'"), out)
    assert.ok(sqlTokensEquivalent(sql, out), out)
  }
})

test('压缩不拼出注释或新 token', () => {
  const sql = 'SELECT a - -1, b + +2 FROM t WHERE c >= 1 AND d <> 2'
  const out = compressSqlText(sql)
  assert.ok(!out.includes('--'), out)
  assert.ok(sqlTokensEquivalent(sql, out), out)
})

test('词法异常抛错（调用方保留原文），等价检查识别改动', () => {
  assert.throws(() => formatSqlText("SELECT '未闭合"), /未闭合/)
  assert.throws(() => compressSqlText('SELECT /* 未闭合'), /未闭合/)
  assert.equal(sqlTokensEquivalent("SELECT 'a  b'", "SELECT 'a b'"), false)
  assert.equal(sqlTokensEquivalent('select a from t', 'SELECT a\nFROM t'), true)
  assert.equal(tokenizeSql("SELECT 'a  b'")[1].text, "'a  b'")
})

test('MySQL 限制行数拼进真实查询', () => {
  assert.deepEqual(applyMysqlRowLimit('SELECT * FROM t', 100),
    { sql: 'SELECT * FROM t LIMIT 100', applied: true })
  assert.equal(applyMysqlRowLimit('SELECT * FROM t;', 100).sql, 'SELECT * FROM t LIMIT 100')
  assert.equal(applyMysqlRowLimit("SELECT * FROM t WHERE note = 'LIMIT 1'", 100).applied, true)
  assert.equal(applyMysqlRowLimit('WITH x AS (SELECT 1) SELECT * FROM x', 10).applied, true)
  // 已有顶层 LIMIT / 非 SELECT / 多语句 / 尾随子句：不拼，只限制显示
  for (const sql of [
    'SELECT * FROM t LIMIT 5',
    'UPDATE t SET a = 1',
    'SELECT * FROM t; SELECT * FROM u',
    'SELECT * FROM t FOR UPDATE',
    'SELECT * INTO OUTFILE "/tmp/x" FROM t',
    'EXPLAIN SELECT * FROM t',
  ]) assert.equal(applyMysqlRowLimit(sql, 100).applied, false, sql)
  // 子查询里的 LIMIT 不挡外层
  assert.equal(applyMysqlRowLimit('SELECT * FROM (SELECT * FROM t LIMIT 5) s', 100).applied, true)
  assert.equal(applyMysqlRowLimit('SELECT * FROM t', '无限制').applied, false)
  assert.equal(applyMysqlRowLimit('SELECT * FROM t', 0).applied, false)
})
