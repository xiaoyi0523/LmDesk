import { test } from 'node:test'
import assert from 'node:assert'
import { popoverPos } from './ai-popover-pos.js'

test('贴选区下方', () => {
  const p = popoverPos({ left: 100, top: 200, bottom: 220 }, 1440, 900)
  assert.equal(p.top, 228); assert.equal(p.left, 100); assert.equal(p.above, false)
})
test('下方不够翻上方', () => {
  const p = popoverPos({ left: 100, top: 700, bottom: 720 }, 1440, 900)
  assert.equal(p.above, true); assert.equal(p.top, 692)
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
