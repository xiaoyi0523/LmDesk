import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createLogBuffer, rangeSince, parseLogTime, filterLogsByRange,
  findLogMatches, samplesInRange, recordStateChanges, mergeTimeline,
  exitInfo, diffLines } from './docker-features.js'

test('日志缓冲暂停不丢、继续按序续上', () => {
  const b = createLogBuffer(10)
  b.push('a'); b.pause(); b.push('b'); b.push('c')
  assert.deepEqual(b.lines, ['a'])
  assert.equal(b.pendingCount, 2)
  assert.equal(b.resume(), 2)
  assert.deepEqual(b.lines, ['a', 'b', 'c'])
  b.clear(); assert.deepEqual(b.lines, [])
})

test('时间范围 since 与前端过滤（无时间戳保留并计数）', () => {
  const now = new Date('2026-12-26T12:00:00').getTime()
  assert.equal(rangeSince('5m', now), Math.floor(now / 1000) - 300)
  assert.equal(rangeSince('all', now), 0)
  const today = rangeSince('today', now)
  assert.equal(new Date(today * 1000).getHours(), 0)
  const lines = ['2026-12-26 11:59:00 ok', '2026/12/26 10:00:00 old',
    'no timestamp']
  const r = filterLogsByRange(lines, '5m', now)
  assert.deepEqual(r.lines, [lines[0], lines[2]])
  assert.equal(r.undated, 1)
  assert.equal(parseLogTime('2026-12-26T11:59:00Z') != null, true)
  assert.equal(parseLogTime('plain'), null)
})

test('搜索定位与采样范围过滤', () => {
  assert.deepEqual(findLogMatches(['ERROR a', 'ok', 'error b'], 'error'),
    [0, 2])
  assert.deepEqual(findLogMatches(['x'], ''), [])
  const now = 10000000
  const s = [{ at: now - 1000 }, { at: now - 400000 }]
  assert.equal(samplesInRange(s, '5m', now).length, 1)
  assert.equal(samplesInRange(s, 'all', now).length, 2)
})

test('状态时间线：首次发现与变化事件、合并裁剪', () => {
  const first = recordStateChanges({}, [{ id: 'a', name: 'web', state: 'running' }], 1)
  assert.equal(first.events[0].kind, 'discovered')
  const second = recordStateChanges(first.states,
    [{ id: 'a', name: 'web', state: 'exited' }], 2)
  assert.deepEqual(second.events[0],
    { at: 2, id: 'a', name: 'web', from: 'running', to: 'exited', kind: 'change' })
  const none = recordStateChanges(second.states,
    [{ id: 'a', name: 'web', state: 'exited' }], 3)
  assert.equal(none.events.length, 0)
  assert.equal(mergeTimeline([1, 2], [3], 2).length, 2)
})

test('异常退出：inspect 真字段优先，列表文本兜底，未知为 null', () => {
  const insp = exitInfo({ state: 'exited', raw: { RestartCount: 3,
    State: { ExitCode: 137, OOMKilled: true, Error: '',
      FinishedAt: '2026-12-26T10:00:00Z',
      StartedAt: '0001-01-01T00:00:00Z' } } })
  assert.equal(insp.exitCode, 137)
  assert.equal(insp.oomKilled, true)
  assert.equal(insp.restartCount, 3)
  assert.equal(insp.startedAt, null)
  assert.equal(insp.fromInspect, true)
  const list = exitInfo({ state: 'exited', status: 'Exited (1) 2 hours ago' })
  assert.equal(list.exitCode, 1)
  assert.equal(list.oomKilled, null)
  assert.equal(list.fromInspect, false)
  assert.equal(exitInfo({ state: 'running', status: 'Up' }).abnormal, false)
})

test('Compose 行级 diff 增删与行号', () => {
  const d = diffLines('a\nb\nc', 'a\nB\nc\nd')
  assert.equal(d.added, 2)
  assert.equal(d.removed, 1)
  assert.deepEqual(d.rows.map((r) => r.kind),
    ['same', 'del', 'add', 'same', 'add'])
  assert.equal(diffLines('x', 'x').added, 0)
})
