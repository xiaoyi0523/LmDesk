import { test } from 'node:test'
import assert from 'node:assert'
import { popoverPos } from './ai-popover-pos.js'

const overlap = (p, a, h = 340) =>
  p.left < (a.right ?? a.left) && p.left + p.width > a.left &&
  (p.above ? p.top - h : p.top) < a.bottom &&
  (p.above ? p.top : p.top + h) > a.top

test('贴选区下方', () => {
  const p = popoverPos({ left: 100, top: 200, bottom: 220 }, 1440, 900)
  assert.equal(p.top, 228); assert.equal(p.left, 100); assert.equal(p.above, false)
})
test('选区整块时弹窗在原文下方不遮挡', () => {
  const a = { left: 350, top: 130, right: 830, bottom: 210 }
  const p = popoverPos(a, 1440, 900)
  assert.equal(p.placement, 'below'); assert.equal(p.top, 218)
  assert.equal(overlap(p, a), false)
})
test('下方不够翻上方', () => {
  const p = popoverPos({ left: 100, top: 700, bottom: 720 }, 1440, 900)
  assert.equal(p.above, true); assert.equal(p.top, 692)
})
test('上下都不够放右侧', () => {
  const a = { left: 100, top: 300, right: 500, bottom: 620 }
  const p = popoverPos(a, 1440, 900)
  assert.equal(p.placement, 'right'); assert.equal(p.left, 508)
  assert.equal(overlap(p, a), false)
})
test('右侧不够放左侧', () => {
  const a = { left: 900, top: 300, right: 1400, bottom: 620 }
  const p = popoverPos(a, 1440, 900)
  assert.equal(p.placement, 'left'); assert.equal(p.left, 900 - 8 - 380)
  assert.equal(overlap(p, a), false)
})
test('侧边空间不足全宽时收窄不压选区', () => {
  const a = { left: 100, top: 300, right: 1100, bottom: 620 }
  const p = popoverPos(a, 1440, 900)
  assert.equal(p.placement, 'right'); assert.equal(p.left, 1108)
  assert.equal(p.width, 1440 - 8 - 1108)
  assert.equal(overlap(p, a), false)
})
test('选区占满视口时收回视口内限高', () => {
  const p = popoverPos({ left: 0, top: 0, right: 1440, bottom: 900 }, 1440, 900)
  assert.ok(p.top >= 8 && p.top + p.maxHeight <= 900 - 8)
  assert.ok(p.left >= 8 && p.left + p.width <= 1440 - 8)
})
test('横向夹紧视口', () => {
  const p = popoverPos({ left: 1400, top: 100, bottom: 120 }, 1440, 900)
  assert.equal(p.left, 1440 - 380 - 8)
  const q = popoverPos({ left: -50, top: 100, bottom: 120 }, 1440, 900)
  assert.equal(q.left, 8)
})
test('窄窗宽度收缩', () => {
  const p = popoverPos({ left: 0, top: 0, bottom: 10 }, 320, 600)
  assert.equal(p.width, 304)
})
