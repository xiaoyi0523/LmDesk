import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createTask, runTask, cancelTask, canRetry, availableActions, filterTasks,
  clearFinished, reconcileTask, nextRun, missedCount, catchupRuns, shouldStart } from './task-center.js'

test('TASK01 并发任务取消只影响对应任务', async () => {
  const a = createTask({ kind: 'query', title: 'A' })
  const b = createTask({ kind: 'query', title: 'B' })
  const slow = (task, { cancelled }) => new Promise((resolve, reject) => {
    const t = setInterval(() => {
      if (cancelled()) { clearInterval(t); reject(new Error('cancelled')) }
    }, 5)
    setTimeout(() => { clearInterval(t); resolve('ok') }, 60)
  })
  const pa = runTask(a, slow).catch(() => {})
  const pb = runTask(b, slow)
  cancelTask(a)
  await pa; assert.equal(a.status, 'cancelled')
  assert.equal(await pb, 'ok'); assert.equal(b.status, 'completed')
  assert.notEqual(a.id, b.id)
})

test('TASK02 只展示真支持操作、按项目过滤、清理历史', () => {
  const t = createTask({ kind: 'transfer', title: '上传', project: '灵萌',
    supportsPause: true, supportsRetry: true })
  t.status = 'running'
  assert.deepEqual(availableActions(t), ['detail', 'pause', 'cancel'])
  t.status = 'failed'; assert.equal(canRetry(t), true)
  const list = [t, createTask({ kind: 'query', title: '查', project: '其他' })]
  assert.equal(filterTasks(list, { project: '灵萌' }).length, 1)
  assert.equal(clearFinished(list), 1); assert.equal(list.length, 1)
})

test('TASK03 重启核对：写入未知禁重试、传输可续、查询不重跑', () => {
  const write = createTask({ kind: 'sync', title: '同步', isWrite: true, supportsRetry: true })
  write.status = 'running'; reconcileTask(write)
  assert.equal(write.status, 'unknown'); assert.equal(canRetry(write), false)
  const transfer = createTask({ kind: 'transfer', title: '下载', resumeOffset: 4096 })
  transfer.status = 'running'; reconcileTask(transfer)
  assert.equal(transfer.status, 'paused')
  const query = createTask({ kind: 'query', title: '查' })
  query.status = 'queued'; reconcileTask(query)
  assert.equal(query.status, 'cancelled')
})

test('TASK04 时区/错过/并发策略', () => {
  const daily = { kind: 'daily', hour: 2, minute: 30, weekday: 0, tzOffsetMinutes: 480,
    missed: 'run_once', concurrency: 'skip_if_running', enabled: true }
  const after = 1767225600
  const next = nextRun(daily, after)
  assert.equal((next + 480 * 60) % 86400, 2 * 3600 + 30 * 60)
  assert.equal(missedCount(daily, after, after + 3 * 86400), 3)
  assert.equal(catchupRuns(daily, after, after + 3 * 86400), 1)
  assert.equal(catchupRuns({ ...daily, missed: 'skip' }, after, after + 3 * 86400), 0)
  assert.equal(shouldStart(daily, 1), false)
  assert.equal(shouldStart({ ...daily, concurrency: 'allow_parallel' }, 2), true)
})
