// node --test src/api/ai-delta-batch.test.mjs
// P13：AI 流式 delta 32ms 合并——同类连续分片合并、切换保序、
// 满额/显式 flush 立即发出、tool_args 参数拼接等价逐片累加。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

installBrowserStubs()
const { createDeltaBatcher } = await import('./ai.js')
const sleep = (ms) => new Promise(r => setTimeout(r, ms))

test('同类分片在窗口内合并为一段', async () => {
  const out = []
  const b = createDeltaBatcher({ flushMs: 20, emit: s => out.push(s) })
  b.push({ type: 'text', key: '', text: '你' })
  b.push({ type: 'text', key: '', text: '好' })
  b.push({ type: 'text', key: '', text: '呀' })
  assert.equal(out.length, 0)
  await sleep(40)
  assert.deepEqual(out.map(s => s.text), ['你好呀'])
})

test('类型切换先 flush 保序，交错不合并', () => {
  const out = []
  const b = createDeltaBatcher({ flushMs: 1000, emit: s => out.push(s.type + ':' + s.text) })
  b.push({ type: 'text', key: '', text: 'A' })
  b.push({ type: 'reasoning', key: '', text: 'B' })
  b.push({ type: 'text', key: '', text: 'C' })
  b.flush()
  assert.deepEqual(out, ['text:A', 'reasoning:B', 'text:C'])
})

test('满 maxChars 立即 flush，不等窗口', () => {
  const out = []
  const b = createDeltaBatcher({ flushMs: 1000, maxChars: 4, emit: s => out.push(s.text) })
  b.push({ type: 'text', key: '', text: 'ab' })
  assert.equal(out.length, 0)
  b.push({ type: 'text', key: '', text: 'cd' })
  assert.deepEqual(out, ['abcd'])
})

test('tool_args 同 index 合并拼接，不同 index 分段', () => {
  const out = []
  const b = createDeltaBatcher({ flushMs: 1000, emit: s => out.push(s.payload) })
  b.push({ type: 'tool_args', key: '0', text: '{"a":', payload: { index: 0, name: 'f', arguments_delta: '{"a":' } })
  b.push({ type: 'tool_args', key: '0', text: '1}', payload: { index: 0, arguments_delta: '1}' } })
  b.push({ type: 'tool_args', key: '1', text: '{}', payload: { index: 1, name: 'g', arguments_delta: '{}' } })
  b.flush()
  assert.equal(out.length, 2)
  assert.equal(out[0].arguments_delta, '{"a":1}')
  assert.equal(out[0].name, 'f')
  assert.equal(out[1].arguments_delta, '{}')
})

test('空文本分片忽略，重复 flush 无副作用', () => {
  const out = []
  const b = createDeltaBatcher({ flushMs: 1000, emit: s => out.push(s) })
  b.push({ type: 'text', key: '', text: '' })
  b.flush(); b.flush()
  assert.equal(out.length, 0)
})
