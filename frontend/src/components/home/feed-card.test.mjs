// node --test src/components/home/feed-card.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { templateOf, pctOf, sparkBars, cellsOf } from './feed-card.js'

test('按 kind 分模板', () => {
  assert.equal(templateOf({ kind: 'disk' }), 'metric')
  assert.equal(templateOf({ kind: 'memory' }), 'metric')
  assert.equal(templateOf({ kind: 'latency' }), 'metric')
  assert.equal(templateOf({ kind: 'predict' }), 'predict')
  assert.equal(templateOf({ kind: 'slow', prediction: '预测：…' }), 'predict')
  assert.equal(templateOf({ kind: 'backup' }), 'task')
  assert.equal(templateOf({ kind: 'task' }), 'task')
  assert.equal(templateOf({ kind: 'slow' }), 'list')
  assert.equal(templateOf({ kind: 'audit' }), 'list')
  assert.equal(templateOf({ kind: 'growth' }), 'list')
  assert.equal(templateOf({ kind: 'offline' }), 'status')
  assert.equal(templateOf({ kind: 'cert' }), 'status')
  assert.equal(templateOf({ kind: 'habit' }), 'status')
  assert.equal(templateOf(null), 'status')
})

test('百分比大数字才有进度条', () => {
  assert.equal(pctOf({ metric_value: '86%' }), 86)
  assert.equal(pctOf({ metric_value: '120%' }), 100)
  assert.equal(pctOf({ metric_value: '4.2s' }), null)
  assert.equal(pctOf({}), null)
})

test('趋势柱归一并标记最高柱', () => {
  const bars = sparkBars({ spark: [10, 20, 40] })
  assert.equal(bars.length, 3)
  assert.equal(bars[2].h, 100)
  assert.equal(bars[2].top, true)
  assert.equal(bars[0].top, false)
  assert.deepEqual(sparkBars({ spark: [5] }), [])
  assert.deepEqual(sparkBars({}), [])
})

test('指标格只用真字段', () => {
  assert.deepEqual(
    cellsOf({ asset_name: '订单库', confidence: 0.82 }, '留意'),
    [{ label: '连接', value: '订单库' },
     { label: '状态', value: '留意' },
     { label: '置信度', value: '82%' }])
  assert.deepEqual(cellsOf({}, ''), [])
})
