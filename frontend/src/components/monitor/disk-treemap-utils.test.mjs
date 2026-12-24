// 磁盘树图卡顿修复回归：其他聚合不失真、入场时长覆盖错峰、
// 小块描边几何不产生负宽高/负半径。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildTreemapItems, entryAnimDuration, entryDelay, insetGeometry,
  TREEMAP_LIMIT, ENTRY_BLOCK_MS } from './disk-treemap-utils.js'

const mk = (n) => Array.from({ length: n }, (_, i) => ({
  name: 'd' + i, path: '/d' + i, isDir: true, allocated: (n - i) * 100, category: '其他',
}))

test('不超过上限时原样返回（按占用降序，过滤零占用）', () => {
  const items = [...mk(5), { name: 'z', path: '/z', allocated: 0 }]
  const out = buildTreemapItems(items)
  assert.equal(out.length, 5)
  assert.equal(out[0].allocated, 500)
})

test('超过 80 项时其余合并为「其他」，总面积不丢', () => {
  const items = mk(200)
  const total = items.reduce((s, c) => s + c.allocated, 0)
  const out = buildTreemapItems(items, TREEMAP_LIMIT,
    (count) => ({ name: `其余 ${count} 项`, title: '合计' }))
  assert.equal(out.length, TREEMAP_LIMIT + 1)
  const other = out[out.length - 1]
  assert.equal(other.isOther, true)
  assert.equal(other.otherCount, 120)
  assert.equal(other.name, '其余 120 项')
  assert.equal(out.reduce((s, c) => s + c.allocated, 0), total)
  // 前 80 不再铺满：最大块占比按真实总量算
  assert.ok(out[0].allocated / total < 0.02)
})

test('入场时长覆盖最后一块错峰 + 单块动画', () => {
  // 81 块：延迟封顶 24*16=384 + 340 = 724，旧版 380/560 会截停
  assert.equal(entryAnimDuration(81, 380), 724)
  assert.equal(entryAnimDuration(81, 560), 724)
  assert.equal(entryDelay(80), 384)
  assert.equal(entryDelay(80) + ENTRY_BLOCK_MS, entryAnimDuration(81))
  // 块少时保留调用方给的下限时长
  assert.equal(entryAnimDuration(3, 560), 560)
  assert.equal(entryAnimDuration(0, 380), 380)
})

test('小矩形内缩描边返回 null 或非负半径，不进负值绘制', () => {
  assert.equal(insetGeometry({ x: 0, y: 0, w: 4, h: 40 }, 2.5, 6), null)
  assert.equal(insetGeometry({ x: 0, y: 0, w: 40, h: 8 }, 4.5, 5), null)
  const g = insetGeometry({ x: 10, y: 10, w: 12, h: 9 }, 2.5, 6)
  assert.deepEqual(g, { x: 12.5, y: 12.5, w: 7, h: 4, r: 2 })
  assert.ok(g.r >= 0)
})

test('卡片分级按块尺寸逐级省略信息', async () => {
  const { cardTier } = await import('./disk-treemap-utils.js')
  assert.equal(cardTier(220, 160), 'L')
  assert.equal(cardTier(167, 160), 'M')
  assert.equal(cardTier(220, 123), 'M')
  assert.equal(cardTier(120, 90), 'M')
  assert.equal(cardTier(103, 90), 'S')
  assert.equal(cardTier(80, 60), 'S')
  assert.equal(cardTier(59, 60), 'XS')
  assert.equal(cardTier(50, 40), 'XS')
  assert.equal(cardTier(41, 40), 'tiny')
  assert.equal(cardTier(60, 20), 'tiny')
  assert.equal(cardTier(20, 20), 'none')
  assert.equal(cardTier(0, 0), 'none')
})
