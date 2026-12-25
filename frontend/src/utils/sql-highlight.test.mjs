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
