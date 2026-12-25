// R02/R03 回归：打开代号失效后迟到会话不被接纳；待处理缓冲只收
// 本次 clientSessionId 的数据且有字节/时间上限，关闭清空为零。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createOpenGuard, createPendingBuffer, newClientSessionId }
  from './tauri.js'

test('连接中关闭：代号失效，迟到返回不再是当前代', () => {
  const guard = createOpenGuard()
  const gen = guard.begin()
  assert.equal(guard.isCurrent(gen), true)
  guard.invalidate() // 关闭/卸载/切资产
  assert.equal(guard.isCurrent(gen), false)
  const gen2 = guard.begin() // 快速重开是新代，旧代仍失效
  assert.equal(guard.isCurrent(gen), false)
  assert.equal(guard.isCurrent(gen2), true)
})

test('clientSessionId 每次唯一', () => {
  assert.notEqual(newClientSessionId('ssh'), newClientSessionId('ssh'))
})

test('缓冲字节上限：高输出只留上限内，断开清空为零', () => {
  const buf = createPendingBuffer({ maxBytes: 4096, maxAgeMs: 10_000 })
  for (let i = 0; i < 20000; i++) buf.push('x'.repeat(1024), 1000)
  assert.ok(buf.bytes <= 4096, `bytes=${buf.bytes}`)
  assert.ok(buf.size <= 4)
  assert.equal(buf.truncated, true)
  buf.clear()
  assert.equal(buf.bytes, 0)
  assert.equal(buf.size, 0)
  assert.deepEqual(buf.drain(), [])
})

test('缓冲时间上限：过期数据不回放', () => {
  const buf = createPendingBuffer({ maxBytes: 1 << 20, maxAgeMs: 1000 })
  buf.push('old', 0)
  buf.push('new', 500)
  assert.deepEqual(buf.drain(1600), [])
  buf.push('fresh', 2000)
  assert.deepEqual(buf.drain(2500), ['fresh'])
})

test('单条超上限直接丢弃不撑爆', () => {
  const buf = createPendingBuffer({ maxBytes: 100, maxAgeMs: 1000 })
  assert.equal(buf.push('x'.repeat(101), 0), false)
  assert.equal(buf.bytes, 0)
})
