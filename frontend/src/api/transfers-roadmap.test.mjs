import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  transferTasks, startTransfer, pauseTransfer, resumeTransfer, retryTransfer,
} from './transfers.js'

const reset = () => transferTasks.splice(0, transferTasks.length)
const tick = (ms = 0) => new Promise(r => setTimeout(r, ms))

test('FILE02 自动重试限制次数后成功', async () => {
  reset()
  let calls = 0
  const task = await startTransfer({
    name: 'retry.bin', direction: 'upload', maxAutoRetries: 2, retryDelayMs: 1,
    run: async () => { calls++; if (calls < 3) throw new Error('网络抖动'); return 10 },
  })
  assert.equal(task.status, 'done')
  assert.equal(task.attempts, 3)
})

test('FILE02 自动重试耗尽落 failed，手动重试可再执行', async () => {
  reset()
  const task = await startTransfer({
    name: 'fail.bin', direction: 'upload', maxAutoRetries: 1, retryDelayMs: 1,
    run: async () => { throw new Error('一直失败') },
  })
  assert.equal(task.status, 'failed')
  assert.equal(task.attempts, 2)
  const again = await retryTransfer(task)
  assert.equal(again.status, 'failed')
  assert.notEqual(again, task)
})

test('FILE02 并发上限 2 时两任务并行', async () => {
  reset()
  let running = 0, peak = 0
  const make = name => startTransfer({
    name, direction: 'download', concurrency: 2,
    run: async () => {
      running++; peak = Math.max(peak, running)
      await tick(30)
      running--
      return 1
    },
  })
  const [a, b] = await Promise.all([make('a'), make('b')])
  assert.equal(a.status, 'done')
  assert.equal(b.status, 'done')
  assert.equal(peak, 2)
})

test('FILE02 暂停与取消区分，暂停可继续', async () => {
  reset()
  let taskRef
  const p = startTransfer({
    name: 'pause.bin', direction: 'download',
    onTask: t => { taskRef = t },
    run: async (id, task) => {
      while (!task._cancelRequested) await tick(5)
      throw new Error('传输已取消')
    },
  })
  await tick(20)
  await pauseTransfer(taskRef)
  const paused = await p
  assert.equal(paused.status, 'paused')
  assert.equal(paused.control, 'paused')
  assert.match(paused.error, /已暂停/)
  // 继续：同一 run 再次执行（本次直接成功需换 run 行为——用标志位）
  taskRef._run = async () => 42
  const resumed = await resumeTransfer(taskRef)
  assert.equal(resumed.status, 'done')
  assert.equal(resumed.transferred, 42)
})
