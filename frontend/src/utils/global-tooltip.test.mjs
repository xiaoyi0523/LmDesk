// node --test src/utils/global-tooltip.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { computeTipPosition } from './global-tooltip.js'

const VP = { width: 1280, height: 800 }
const TIP = { width: 120, height: 32 }

test('默认贴目标上方居中', () => {
  const pos = computeTipPosition({ left: 600, top: 400, right: 628, bottom: 428, width: 28, height: 28 }, TIP, VP)
  assert.equal(pos.placement, 'top')
  assert.equal(pos.top, 400 - 8 - 32)
  assert.equal(pos.left, 614 - 60)
  assert.equal(pos.arrowLeft, 60)
})

test('上方放不下翻到下方', () => {
  const pos = computeTipPosition({ left: 600, top: 10, right: 628, bottom: 38, width: 28, height: 28 }, TIP, VP)
  assert.equal(pos.placement, 'bottom')
  assert.equal(pos.top, 38 + 8)
})

test('贴左右边缘时横向钳制且箭头仍指向目标', () => {
  const left = computeTipPosition({ left: 4, top: 400, right: 32, bottom: 428, width: 28, height: 28 }, TIP, VP)
  assert.equal(left.left, 8)
  assert.equal(left.arrowLeft, 18 - 8)
  const right = computeTipPosition({ left: 1248, top: 400, right: 1276, bottom: 428, width: 28, height: 28 }, TIP, VP)
  assert.equal(right.left, 1280 - 8 - 120)
  assert.equal(right.arrowLeft, 1262 - right.left)
})
