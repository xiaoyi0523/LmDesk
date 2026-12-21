// 前端崩溃收集测试：脱敏、归一化、去重、预览缓冲、桌面 invoke。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { redactText, formatError, reportCrash, _resetForTest } from './crash-report.js'

test('redactText 脱敏且不误伤普通文本', () => {
  assert.ok(!redactText('password=hunter2 失败').includes('hunter2'))
  assert.ok(!redactText('Authorization: Bearer abcdefgh1234').includes('abcdefgh1234'))
  assert.ok(!redactText('mysql://root:s3cret@db:3306/app').includes('s3cret'))
  assert.ok(!redactText('ghp_1234567890abcdef').includes('ghp_'))
  assert.equal(redactText('连接超时 0.1.0'), '连接超时 0.1.0')
})

test('formatError 归一化', () => {
  const e = formatError('error', new Error('boom'))
  assert.equal(e.message, 'boom')
  assert.ok(e.stack.includes('boom'))
  assert.equal(formatError('x', '字符串错误').message, '字符串错误')
  assert.equal(formatError('x', { code: 1 }).message, '{"code":1}')
})

test('reportCrash: 桌面走 invoke 且已脱敏，5 秒内去重', async () => {
  _resetForTest()
  const calls = []
  const deps = { inTauri: true, url: 'app:///', now: 1000,
    invoke: async (cmd, args) => calls.push([cmd, args]) }
  assert.equal(await reportCrash('error', new Error('password=hunter2'), deps), true)
  assert.equal(await reportCrash('error', new Error('password=hunter2'), deps), false)
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], 'crash_log_report_frontend')
  assert.ok(!calls[0][1].message.includes('hunter2'))
  // 超过去重窗口可再报
  assert.equal(await reportCrash('error', new Error('password=hunter2'),
    { ...deps, now: 1000 + 6000 }), true)
})

test('reportCrash: 浏览器预览存本地缓冲不联网', async () => {
  _resetForTest()
  const map = new Map()
  const storage = { getItem: (k) => map.get(k) ?? null, setItem: (k, v) => map.set(k, v) }
  assert.equal(await reportCrash('unhandledrejection', '异步失败',
    { inTauri: false, storage, url: 'http://localhost/' }), true)
  const list = JSON.parse(map.get('lmdesk-crash-preview'))
  assert.equal(list.length, 1)
  assert.equal(list[0].kind, 'unhandledrejection')
})
