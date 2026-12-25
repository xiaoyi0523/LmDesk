import { test } from 'node:test'
import assert from 'node:assert/strict'
import { sqlTokens, highlightSqlHtml } from './sql-highlight.js'

test('关键字/字符串/数字/函数/注释着色', () => {
  const toks = sqlTokens("SELECT count(*) FROM orders WHERE amount > 100 AND name = 'pay' -- 备注")
  const byCls = c => toks.filter(t => t.cls === c).map(t => t.text)
  assert.ok(byCls('tok-kw').includes('SELECT'))
  assert.ok(byCls('tok-fn').includes('count'))
  assert.ok(byCls('tok-num').includes('100'))
  assert.ok(byCls('tok-str').includes("'pay'"))
  assert.ok(byCls('tok-meta').some(t => t.includes('备注')))
})
test('高亮 HTML 转义且 token 文本不丢失', () => {
  const sql = "SELECT * FROM t WHERE a < 1 AND b = '<x>'"
  const html = highlightSqlHtml(sql)
  assert.ok(!html.includes('<x>'))
  assert.equal(html.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&'), sql + '\n')
})

const byCls = (sql, c) => sqlTokens(sql).filter(t => t.cls === c).map(t => t.text)
const joined = sql => sqlTokens(sql).map(t => t.text).join('')

test('数字扫描：1-2 拆开、科学计数与十六进制整体（审计 F01）', () => {
  assert.deepEqual(byCls('SELECT 1-2', 'tok-num'), ['1', '2'])
  assert.deepEqual(byCls('SELECT 1+2', 'tok-num'), ['1', '2'])
  assert.deepEqual(byCls('SELECT 1e-2, 1E+2, 1.5e-3, .5, 0x1F', 'tok-num'),
    ['1e-2', '1E+2', '1.5e-3', '.5', '0x1F'])
  // 指数后无数字不吞字母；小数点后无数字不吞点
  assert.equal(joined('SELECT 1e, 1.x'), 'SELECT 1e, 1.x')
  assert.deepEqual(byCls('SELECT 1e', 'tok-num'), ['1'])
})

test('引号样本：双写转义、前缀串、美元引号、反引号/方括号标识符', () => {
  assert.deepEqual(byCls("SELECT 'it''s', 'a\\'b'", 'tok-str'), ["'it''s'", "'a\\'b'"])
  assert.deepEqual(byCls('SELECT "col name" FROM t', 'tok-str'), ['"col name"'])
  assert.deepEqual(byCls("SELECT E'it\\'s', N'中文', X'0A'", 'tok-str'),
    ["E'it\\'s'", "N'中文'", "X'0A'"])
  assert.deepEqual(byCls('SELECT $$a;b$$, $tag$x$tag$, $1', 'tok-str'), ['$$a;b$$', '$tag$x$tag$'])
  assert.deepEqual(byCls('SELECT `a``b`, [c]]d] FROM t', 'tok-def'), ['`a``b`', '[c]]d]'])
})

test('方言注释样本：-- / 行首 # / 嵌套块注释，行中 # 运算符不误吞', () => {
  assert.deepEqual(byCls('SELECT 1 -- 备注\n, 2', 'tok-meta'), ['-- 备注'])
  assert.deepEqual(byCls('# MySQL 注释\nSELECT 1', 'tok-meta'), ['# MySQL 注释'])
  assert.deepEqual(byCls('SELECT /* 外 /* 内 */ 仍注释 */ 1', 'tok-meta'),
    ['/* 外 /* 内 */ 仍注释 */'])
  assert.deepEqual(byCls("SELECT data #> '{a}' FROM t", 'tok-meta'), [])
  assert.equal(joined("SELECT data #> '{a}' FROM t"), "SELECT data #> '{a}' FROM t")
})

test('超阈值降级纯文本：无 span、文本不丢失、阈值可调（审计 F01）', async () => {
  const { SQL_HIGHLIGHT_MAX_CHARS } = await import('./sql-highlight.js')
  const big = 'SELECT x FROM t WHERE a = 1; '.repeat(Math.ceil((SQL_HIGHLIGHT_MAX_CHARS + 1) / 29))
  const html = highlightSqlHtml(big)
  assert.ok(!html.includes('<span'))
  assert.equal(html, big + '\n')
  // 恰在阈值内仍高亮；显式调小阈值立即降级
  assert.ok(highlightSqlHtml('SELECT 1').includes('<span'))
  assert.ok(!highlightSqlHtml('SELECT 1', { maxChars: 4 }).includes('<span'))
  assert.ok(highlightSqlHtml('SELECT 1', { maxChars: Infinity }).includes('<span'))
})

test('token 文本拼接与原文一致（混合样本）', () => {
  const sql = "SELECT `列`, count(*) FROM t WHERE a=1e-2 AND b='x''y' /* 注 /* 套 */ 完 */ -- 尾"
  assert.equal(joined(sql), sql)
})
