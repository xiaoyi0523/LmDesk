// node --test src/api/transfers.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  transferTasks, startTransfer, cancelTransfer, clearFinishedTransfers, fmtSize,
} from './transfers.js'

const reset = () => transferTasks.splice(0, transferTasks.length)
const tick = (ms = 0) => new Promise(r => setTimeout(r, ms))

test('fmtSize：B/KB/MB/GB 进位与上限', () => {
  assert.equal(fmtSize(0), '0 B')
  assert.equal(fmtSize(undefined), '0 B')
  assert.equal(fmtSize(512), '512 B')
  assert.equal(fmtSize(1024), '1.0 KB')
  assert.equal(fmtSize(1536), '1.5 KB')
  assert.equal(fmtSize(1024 ** 2), '1.0 MB')
  assert.equal(fmtSize(1024 ** 4), '1024.0 GB') // 封顶 GB
})

test('startTransfer 成功：done、字节数落位、任务入列首', async () => {
  reset()
  const task = await startTransfer({
    name: 'a.zip', assetName: '服务器', direction: 'upload',
    run: async (transferId) => {
      assert.match(transferId, /^lm-/)
      return { bytes: 2048, files: 3 }
    },
  })
  assert.equal(task.status, 'done')
  assert.equal(task.transferred, 2048)
  assert.equal(task.total, 2048)
  assert.equal(task.result.files, 3)
  assert.equal(transferTasks[0], task)
  assert.ok(task.finishedAt >= task.startedAt > 0)
})

test('startTransfer 失败与取消报错分别落 failed / cancelled（R07 区分暂停）', async () => {
  reset()
  const bad = await startTransfer({
    name: 'b', direction: 'download',
    run: async () => { throw new Error('连接被拒绝') },
  })
  assert.equal(bad.status, 'failed')
  assert.equal(bad.error, '连接被拒绝')
  const cancelled = await startTransfer({
    name: 'c', direction: 'download',
    run: async () => { throw new Error('传输已取消') },
  })
  assert.equal(cancelled.status, 'cancelled')
  assert.equal(cancelled.error, '已取消')
})

test('串行队列：后任务等前任务结束；取消队列中任务不执行 run', async () => {
  reset()
  let release
  const order = []
  const first = startTransfer({
    name: 'first', direction: 'upload',
    run: async () => { order.push('first'); await new Promise(r => { release = r }); return 1 },
  })
  let secondRan = false
  const second = startTransfer({
    name: 'second', direction: 'upload',
    run: async () => { secondRan = true; order.push('second'); return 1 },
  })
  await tick(20)
  const secondTask = transferTasks.find(t => t.name === 'second')
  assert.equal(secondTask.status, 'queued')
  assert.equal(await cancelTransfer(secondTask), true)
  release()
  assert.equal((await first).status, 'done')
  assert.equal((await second).status, 'cancelled')
  assert.equal(secondRan, false)
  assert.deepEqual(order, ['first'])
})

test('取消进行中任务：立即 cancelled，run 随后报错仍落 cancelled', async () => {
  reset()
  let taskRef
  const p = startTransfer({
    name: 'big', direction: 'download',
    onTask: (t) => { taskRef = t },
    run: async (id, task) => {
      while (!task._cancelRequested) await tick(5)
      throw new Error('传输已取消')
    },
  })
  await tick(20)
  assert.equal(taskRef.status, 'running')
  await cancelTransfer(taskRef)
  assert.equal(taskRef.status, 'cancelled')
  assert.equal((await p).status, 'cancelled')
  // 已结束任务再取消无操作
  assert.equal(await cancelTransfer(taskRef), false)
  assert.equal(await cancelTransfer(null), false)
})

test('FILE-03/R07 clearFinishedTransfers 清 done/failed/cancelled，不清 paused/interrupted', async () => {
  reset()
  transferTasks.push(
    { status: 'done' }, { status: 'failed' }, { status: 'cancelled' },
    { status: 'paused' }, { status: 'interrupted' },
    { status: 'running' }, { status: 'queued' },
  )
  clearFinishedTransfers()
  assert.deepEqual(transferTasks.map(t => t.status),
    ['paused', 'interrupted', 'running', 'queued'])
  reset()
})

test('第3批冲突策略 skip/newer 真正跳过执行，overwrite 正常传', async () => {
  const { uploadSnapshot } = await import('./transfer-snapshot.js')
  reset()
  let ran = 0
  const mk = (policy, sM, tM) => startTransfer({
    name: 'a.txt', direction: 'upload', skipGuard: true,
    snapshot: uploadSnapshot({ localPath: '/tmp/a.txt', remoteDir: '/srv',
      conflictPolicy: policy, conflictExists: true,
      sourceMtimeUnix: sM, targetMtimeUnix: tM }),
    run: async () => { ran++; return 5 },
  })
  const skipped = await mk('skip', 200, 100)
  assert.equal(skipped.status, 'done')
  assert.match(skipped.error, /已跳过/)
  const notNewer = await mk('newer', 100, 200)
  assert.match(notNewer.error, /不比目标新/)
  const unknown = await mk('newer', null, 200)
  assert.match(unknown.error, /修改时间未知/)
  assert.equal(ran, 0)
  const over = await mk('overwrite', 100, 200)
  assert.equal(over.status, 'done')
  assert.equal(ran, 1)
})

test('第3批失败改目标重试：快照目标更新、run 读新目标', async () => {
  const { uploadSnapshot } = await import('./transfer-snapshot.js')
  const { retargetAndRetryTransfer } = await import('./transfers.js')
  reset()
  let attempt = 0
  const seenTargets = []
  const task = await startTransfer({
    name: 'a.txt', direction: 'upload', skipGuard: true,
    snapshot: uploadSnapshot({ localPath: '/tmp/a.txt', remoteDir: '/srv' }),
    run: async (tid, t) => {
      seenTargets.push(t.snapshot.remotePath)
      if (++attempt === 1) throw new Error('目标目录不存在')
      return 5
    },
  })
  assert.equal(task.status, 'failed')
  const retried = await retargetAndRetryTransfer(task, '/data/a.txt')
  assert.equal(retried.status, 'done')
  assert.deepEqual(seenTargets, ['/srv/a.txt', '/data/a.txt'])
  assert.equal(task.remotePath, '/data/a.txt')
})
