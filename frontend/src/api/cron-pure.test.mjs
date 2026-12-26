// node --test src/api/cron-pure.test.mjs
// P1-7：cron 六段往返不丢秒、每 10 秒预览五次含秒、时长格式化
// 进位、IANA 时区夏令时偏移。纯逻辑模块，无需 node_modules。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseCron, nextCronRuns, splitCronParts, joinCronParts,
  fmtDateTimeSec, fmtDuration, tzOffsetMinutes, tzOffsetLabel } from './cron-pure.js'

test('六段表达式拆分/拼回往返，秒字段保留', () => {
  const r = splitCronParts('*/10 * * * * *')
  assert.deepEqual(r, { parts: ['*/10', '*', '*', '*', '*', '*'], hasSec: true })
  assert.equal(joinCronParts(r.parts, r.hasSec), '*/10 * * * * *')
  const r2 = splitCronParts('30 5 9 * * 1-5')
  assert.equal(r2.parts[0], '30')
  // 可视化改分钟后秒仍在
  r2.parts[1] = '15'
  assert.equal(joinCronParts(r2.parts, r2.hasSec), '30 15 9 * * 1-5')
})

test('五段表达式往返不变；改秒位升为六段', () => {
  const r = splitCronParts('0 3 * * *')
  assert.deepEqual(r.parts, ['0', '0', '3', '*', '*', '*'])
  assert.equal(r.hasSec, false)
  assert.equal(joinCronParts(r.parts, r.hasSec), '0 3 * * *')
  r.parts[0] = '45'
  assert.equal(joinCronParts(r.parts, r.hasSec), '45 0 3 * * *')
  r.parts[0] = '*'
  assert.equal(joinCronParts(r.parts, r.hasSec), '* 0 3 * * *')
  assert.equal(splitCronParts('@daily'), null)
  assert.equal(splitCronParts('1 2 3'), null)
})

test('每 10 秒预览五次：间隔 10 秒且落在整十秒', () => {
  const from = new Date(2026, 0, 1, 12, 0, 3).getTime()
  const runs = nextCronRuns('*/10 * * * * *', 5, from)
  assert.equal(runs.length, 5)
  assert.deepEqual(runs.map(t => new Date(t).getSeconds()), [10, 20, 30, 40, 50])
  for (let i = 1; i < runs.length; i++) assert.equal(runs[i] - runs[i - 1], 10000)
  // 跨分钟继续整十秒
  const runs2 = nextCronRuns('*/10 * * * * *', 3,
    new Date(2026, 0, 1, 12, 0, 55).getTime())
  assert.deepEqual(runs2.map(t => new Date(t).getSeconds()), [0, 10, 20])
})

test('六段定点秒与五段兼容；预览格式带秒', () => {
  const from = new Date(2026, 0, 1, 12, 0, 0).getTime()
  const [t] = nextCronRuns('30 5 9 * * *', 1, from)
  const d = new Date(t)
  assert.deepEqual([d.getHours(), d.getMinutes(), d.getSeconds()], [9, 5, 30])
  assert.ok(fmtDateTimeSec(t).endsWith('09:05:30'), fmtDateTimeSec(t))
  const [t5] = nextCronRuns('5 9 * * *', 1, from)
  assert.equal(new Date(t5).getSeconds(), 0)
  assert.equal(parseCron('*/10 * * * * *').hasSec, true)
  assert.equal(parseCron('0 3 * * *').hasSec, false)
})

test('fmtDuration 进位：119.9 秒不出 1m 60s', () => {
  assert.equal(fmtDuration(119900), '2m 0s')
  assert.equal(fmtDuration(119400), '1m 59s')
  assert.equal(fmtDuration(59950), '1m 0s')
  assert.equal(fmtDuration(59900), '59.9s')
  assert.equal(fmtDuration(60000), '1m 0s')
  assert.equal(fmtDuration(90000), '1m 30s')
  assert.equal(fmtDuration(500), '500ms')
  assert.equal(fmtDuration(null), '—')
})

test('IANA 时区偏移随夏令时变', () => {
  const jan = new Date(Date.UTC(2026, 0, 15, 12))
  const jul = new Date(Date.UTC(2026, 6, 15, 12))
  assert.equal(tzOffsetMinutes('Europe/London', jan), 0)
  assert.equal(tzOffsetMinutes('Europe/London', jul), 60)
  assert.equal(tzOffsetMinutes('Europe/Berlin', jan), 60)
  assert.equal(tzOffsetMinutes('Europe/Berlin', jul), 120)
  assert.equal(tzOffsetMinutes('America/New_York', jan), -300)
  assert.equal(tzOffsetMinutes('America/New_York', jul), -240)
  assert.equal(tzOffsetMinutes('America/Los_Angeles', jul), -420)
  assert.equal(tzOffsetMinutes('Asia/Shanghai', jul), 480)
  assert.equal(tzOffsetMinutes('UTC', jul), 0)
  assert.equal(tzOffsetLabel('America/New_York', jul), '-04:00')
  assert.equal(tzOffsetLabel('Asia/Shanghai', jan), '+08:00')
  assert.equal(tzOffsetMinutes('No/Such_Zone', jan), null)
  assert.equal(tzOffsetMinutes('', jan), null)
})
