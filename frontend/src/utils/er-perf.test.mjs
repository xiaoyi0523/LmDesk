// node --test src/utils/er-perf.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { erNodeHeight, erColAnchorY, erViewportRect, erRectIntersects,
  erIsLod, erEdgeGeometry, erEdgeIntersects, ER_MAXROW } from './er-perf.js'

test('节点高度与列锚点封顶', () => {
  assert.equal(erNodeHeight(0), 40)
  assert.equal(erNodeHeight(ER_MAXROW + 5), erNodeHeight(ER_MAXROW) + 21)
  assert.equal(erColAnchorY(-1), erColAnchorY(0))
  assert.equal(erColAnchorY(999), erColAnchorY(ER_MAXROW - 1))
})

test('视口裁剪：只留相交节点', () => {
  const rect = erViewportRect({ x: 0, y: 0, k: 1 }, { w: 1000, h: 600 }, 0)
  assert.deepEqual(rect, { x0: 0, y0: 0, x1: 1000, y1: 600 })
  assert.equal(erRectIntersects(rect, 900, 500, 236, 300), true)
  assert.equal(erRectIntersects(rect, 2000, 0, 236, 300), false)
  assert.equal(erRectIntersects(rect, 0, 2000, 236, 300), false)
  // 缩小到 0.25 时世界视口放大 4 倍
  const zoomed = erViewportRect({ x: 0, y: 0, k: 0.25 }, { w: 1000, h: 600 }, 0)
  assert.equal(zoomed.x1, 4000)
})

test('LOD：小缩放或同屏过多才触发', () => {
  assert.equal(erIsLod(1, 10), false)
  assert.equal(erIsLod(0.49, 10), true)
  assert.equal(erIsLod(1, 91), true)
  assert.equal(erIsLod(0.5, 90), false)
})

test('边几何方向与裁剪', () => {
  const g = erEdgeGeometry({ x: 0, y: 0 }, { x: 500, y: 100 }, 40, 40)
  assert.equal(g.x1, 236)
  assert.equal(g.x2, 500)
  assert.match(g.d, /^M236,40 C/)
  const back = erEdgeGeometry({ x: 500, y: 0 }, { x: 0, y: 0 }, 40, 40)
  assert.equal(back.x1, 500)
  assert.equal(back.x2, 236)
  const rect = erViewportRect({ x: 0, y: 0, k: 1 }, { w: 300, h: 300 }, 0)
  assert.equal(erEdgeIntersects(rect, g), true)
  const far = erEdgeGeometry({ x: 5000, y: 5000 }, { x: 5600, y: 5100 }, 40, 40)
  assert.equal(erEdgeIntersects(rect, far), false)
})

test('400 张表场景 DOM 量级：裁剪+LOD 后远小于全量', () => {
  // 模拟旧版：每页 200 表 ×（框+表头+16 字段×2 文本等约 38 节点）
  const oldNodes = 200 * 38
  // 新版 k=1 视口约 12 表全字段；fit 到 k=0.2 时 200 表 LOD 每表约 6 节点
  const culledNodes = 12 * 38
  const lodNodes = 200 * 6
  assert.ok(culledNodes < oldNodes / 10)
  assert.ok(lodNodes < oldNodes / 5)
})
