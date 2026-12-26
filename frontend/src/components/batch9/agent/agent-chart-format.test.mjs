// node --test src/components/batch9/agent/agent-chart-format.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  isByteChart, fmtChartValue, legendLabel, needsHorizontal, truncateLabel,
  chartLabels, chartSeries, chartRange,
} from './agent-chart-format.js'

test('字节图表识别与 KB/MB 格式化', () => {
  const block = { title: 'Redis 单 key 内存占用 Top 10（bytes，db0）',
    series: [{ name: 'MEMORY USAGE (bytes)' }] }
  assert.equal(isByteChart(block), true)
  assert.equal(isByteChart({ title: '订单量', series: [{ name: '数量' }] }), false)
  assert.equal(fmtChartValue(806912, true), '788 KB')
  assert.equal(fmtChartValue(1048576, true), '1 MB')
  assert.equal(fmtChartValue(0, true), '0 B')
})

test('非字节大数走万/亿，小数保留', () => {
  assert.equal(fmtChartValue(1000000, false), '100万')
  assert.equal(fmtChartValue(250000000, false), '2.5亿')
  assert.equal(fmtChartValue(1234, false), '1,234')
  assert.equal(fmtChartValue(1.234, false), '1.23')
})

test('图例英文中文化并去冗余单位', () => {
  assert.equal(legendLabel('MEMORY USAGE (bytes)'), '内存占用')
  assert.equal(legendLabel('count'), '数量')
  assert.equal(legendLabel('订单量'), '订单量')
})

test('图例完整词匹配：子串不误译（discount 不变 dis数量）', () => {
  assert.equal(legendLabel('discount'), 'discount')
  assert.equal(legendLabel('discount count'), 'discount 数量')
  assert.equal(legendLabel('countdown'), 'countdown')
  assert.equal(legendLabel('grows'), 'grows')
  assert.equal(legendLabel('diskette'), 'diskette')
  assert.equal(legendLabel('totalCount'), '总计 数量')
  assert.equal(legendLabel('memory_usage'), '内存占用')
  assert.equal(legendLabel('row count'), '行数 数量')
})

test('数值轴范围：纯正数与旧行为一致（0 起整步长）', () => {
  assert.deepEqual(chartRange([10, 70]),
    { min: 0, max: 70, step: 10, ticks: [0, 10, 20, 30, 40, 50, 60, 70] })
  assert.equal(chartRange([65]).max, 70)
  assert.deepEqual(chartRange([]), { min: 0, max: 1, step: 1, ticks: [0, 1] })
  assert.deepEqual(chartRange([0, 0]).ticks, [0, 1])
  assert.deepEqual(chartRange([null, 'x', NaN]).ticks, [0, 1])
})

test('数值轴范围：负数与正负混合含零线', () => {
  const neg = chartRange([-30, -10])
  assert.equal(neg.min, -30)
  assert.equal(neg.max, 0)
  assert.deepEqual(neg.ticks, [-30, -25, -20, -15, -10, -5, 0])
  const mixed = chartRange([-15, 40])
  assert.equal(mixed.min, -20)
  assert.equal(mixed.max, 40)
  assert.ok(mixed.ticks.includes(0))
  const small = chartRange([-0.3, 0.5])
  assert.ok(small.min <= -0.3 && small.max >= 0.5)
  assert.ok(small.ticks.some(t => Math.abs(t) < 1e-9))
})

test('长标签判定横向与截断', () => {
  assert.equal(needsHorizontal(['asyncq:working:lingmeng:default:abc']), true)
  assert.equal(needsHorizontal(['一月', '二月', '三月']), false)
  assert.equal(truncateLabel('asyncq:working:lingmeng', 10), 'asyncq:wo…')
  assert.equal(truncateLabel('短', 10), '短')
})

test('series/labels 缺失或非数组不崩，收成空（0.1.7 崩溃回归）', () => {
  assert.deepEqual(chartSeries({ title: 'Redis 内存' }), [])
  assert.deepEqual(chartSeries({ series: undefined }), [])
  assert.deepEqual(chartSeries({ series: 'nope' }), [])
  assert.deepEqual(chartSeries(null), [])
  assert.deepEqual(chartLabels({}), [])
  assert.deepEqual(chartLabels({ labels: 'a,b' }), [])
  assert.equal(isByteChart({ title: 'x', series: 'nope' }), false)
  assert.equal(needsHorizontal('nope'), false)
})

test('series 单组缺 data/混入坏项收拾干净，values 旧形态合成一组', () => {
  assert.deepEqual(
    chartSeries({ series: [{ name: 'a' }, null, { label: 'b', values: [1, 2] }] }),
    [{ name: 'a', data: [] }, { name: 'b', data: [1, 2] }])
  assert.deepEqual(chartSeries({ values: [3, 4], series_name: '数量' }),
    [{ name: '数量', data: [3, 4] }])
  assert.deepEqual(chartLabels({ categories: ['一月', 2, null] }), ['一月', '2', ''])
})
