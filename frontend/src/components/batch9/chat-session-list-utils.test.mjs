// 会话列表分组/时间标签回归：今天/昨天/本周/更早边界与跨年标签。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { groupSessions, sessionGroupKey, sessionTimeLabel, sessionTs } from './chat-session-list-utils.js'

const NOW = new Date(2026, 11, 25, 17, 0, 0).getTime() // 2026-12-25 17:00 本地
const at = (y, m, d, h = 10, min = 5) => new Date(y, m, d, h, min).getTime()

test('分组边界：今天/昨天/近7天/更早/无时间', () => {
  assert.equal(sessionGroupKey(at(2026, 11, 25, 0, 1), NOW), 'today')
  assert.equal(sessionGroupKey(at(2026, 11, 24, 23, 59), NOW), 'yesterday')
  assert.equal(sessionGroupKey(at(2026, 11, 19), NOW), 'week')
  assert.equal(sessionGroupKey(at(2026, 11, 18), NOW), 'earlier')
  assert.equal(sessionGroupKey(0, NOW), 'earlier')
})

test('groupSessions 倒序分组且不输出空组，秒级时间戳可识别', () => {
  const list = [
    { id: 'old', updated_at: at(2026, 10, 2) },
    { id: 'today-b', updated_at: at(2026, 11, 25, 9) },
    { id: 'today-a', updated_at: Math.floor(at(2026, 11, 25, 16) / 1000) },
    { id: 'none' },
  ]
  const groups = groupSessions(list, NOW)
  assert.deepEqual(groups.map(g => g.key), ['today', 'earlier'])
  assert.deepEqual(groups[0].items.map(s => s.id), ['today-a', 'today-b'])
  assert.equal(sessionTs(list[2]), at(2026, 11, 25, 16))
})

test('时间标签：今昨时分、本年月日、跨年带年份', () => {
  assert.equal(sessionTimeLabel(at(2026, 11, 25, 9, 7), NOW), '09:07')
  assert.equal(sessionTimeLabel(at(2026, 11, 24, 23, 2), NOW), '23:02')
  assert.equal(sessionTimeLabel(at(2026, 11, 21), NOW), '12月21日')
  assert.equal(sessionTimeLabel(at(2025, 0, 3), NOW), '2025年1月3日')
  assert.equal(sessionTimeLabel(0, NOW), '')
})
