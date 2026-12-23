import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  transferTasks, startTransfer, pauseTransfer, resumeTransfer, retryTransfer,
  restoredRunFactory, restorePersistedTransfers, clearFinishedTransfers,
} from './transfers.js'
import { targetFingerprint } from './target-identity.js'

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
  // R07：重试复用同一 durable task，不生成新记录
  assert.equal(again, task)
  assert.equal(again.attempt, 1)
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

// ---- FILE-01/02/03 审计修复 ----

const META = { protocol: 'sftp', localPath: '/tmp/a.bin', remotePath: '/srv/a.bin',
  rateBps: 2048, partPath: '/tmp/a.bin.part', total: 100, transferred: 40 }
function assertMeta(task) {
  assert.equal(task.protocol, META.protocol)
  assert.equal(task.assetId, 'asset-1')
  assert.equal(task.localPath, META.localPath)
  assert.equal(task.remotePath, META.remotePath)
  assert.equal(task.rateBps, META.rateBps)
  assert.equal(task.partPath, META.partPath)
  assert.equal(task.total, META.total)
  assert.equal(task.transferred, META.transferred)
}

test('FILE-02 手动重试保留整份元数据', async () => {
  reset()
  const task = await startTransfer({
    name: 'a.bin', assetName: 'srv', direction: 'download', skipGuard: true,
    asset: { id: 'asset-1', raw: { id: 'asset-1' } }, ...META,
    run: async () => { throw new Error('断开') },
  })
  assert.equal(task.status, 'failed')
  assertMeta(task)
  const again = await retryTransfer(task)
  assert.equal(again.status, 'failed')
  assert.equal(again, task) // R07 同一任务 ID 重试，不留幽灵记录
  assertMeta(again)
})

test('FILE-02 继续暂停任务保留整份元数据', async () => {
  reset()
  const paused = { name: 'a.bin', assetName: 'srv', direction: 'download',
    status: 'paused', control: 'paused', transferId: 'lm-x', assetId: 'asset-1',
    ...META, _run: async () => { throw new Error('仍断开') },
    _concurrency: 1, _maxAutoRetries: 0, _retryDelayMs: 1, _cancelRequested: false }
  const again = await resumeTransfer(paused)
  assert.equal(again.status, 'failed')
  assertMeta(again)
})

test('FILE-01 restoredRunFactory 按协议/方向重建执行器', async () => {
  const calls = []
  const rec = name => async (...args) => { calls.push([name, ...args]); return 7 }
  const asset = { id: 'asset-1', kind: 'ssh', host: 'srv-a', port: 22, username: 'ops' }
  const deps = { assetList: async () => [asset],
    sftpUpload: rec('sftpUpload'), sftpDownload: rec('sftpDownload'),
    sftpUploadDir: rec('sftpUploadDir'), sftpDownloadDir: rec('sftpDownloadDir'),
    ftpUpload: rec('ftpUpload'), ftpDownload: rec('ftpDownload'),
    ftpUploadDir: rec('ftpUploadDir'), ftpDownloadDir: rec('ftpDownloadDir'),
    scpUpload: rec('scpUpload'), scpDownload: rec('scpDownload') }
  const base = { asset_id: 'asset-1', local_path: '/tmp/a', remote_path: '/srv/a' }
  const fp = (protocol) => targetFingerprint(asset, { protocol, database: '' })
  await restoredRunFactory({ ...base, protocol: 'sftp', direction: 'download', target_fingerprint: fp('sftp') }, deps)('tid1')
  await restoredRunFactory({ ...base, protocol: 'ftp-dir', direction: 'upload', target_fingerprint: fp('ftp-dir') }, deps)('tid2')
  await restoredRunFactory({ ...base, protocol: 'scp', direction: 'download', target_fingerprint: fp('scp') }, deps)('tid3')
  // R08：目标已变更 / 旧记录无指纹都拒绝静默续传
  const moved = { ...deps, assetList: async () => [{ ...asset, host: 'prod-b' }] }
  await assert.rejects(
    restoredRunFactory({ ...base, protocol: 'sftp', direction: 'download', target_fingerprint: fp('sftp') }, moved)('tidX'),
    /连接目标已变更/)
  await assert.rejects(
    restoredRunFactory({ ...base, protocol: 'sftp', direction: 'download' }, deps)('tidY'),
    /未记录目标指纹/)
  assert.deepEqual(calls.map(c => c[0]), ['sftpDownload', 'ftpUploadDir', 'scpDownload'])
  assert.deepEqual(calls[0].slice(2), ['/srv/a', '/tmp/a', 'tid1'])
  assert.deepEqual(calls[1].slice(2), ['/tmp/a', '/srv/a', 'tid2'])
  assert.deepEqual(calls[2].slice(2), ['/srv/a', '/tmp/a', false, 'tid3'])
  // 元数据不全不给假执行器；连接已删如实报错
  assert.equal(restoredRunFactory({ ...base, asset_id: '', protocol: 'sftp' }, deps), null)
  assert.equal(restoredRunFactory({ ...base, remote_path: '', protocol: 'sftp' }, deps), null)
  const gone = restoredRunFactory({ ...base, asset_id: 'gone', protocol: 'sftp', direction: 'upload' }, deps)
  await assert.rejects(gone('tid4'), /原连接已不存在/)
})

test('FILE-01 重启恢复 interrupted 可续传，旧记录无元数据如实标注', async () => {
  reset()
  const calls = []
  const asset = { id: 'asset-1', kind: 'ssh', host: 'srv-a', port: 22, username: 'ops' }
  const deps = { assetList: async () => [asset],
    sftpDownload: async (...args) => { calls.push(args); return 100 },
    saved: [
      { id: 'lm-old-1', direction: 'download', local_path: '/tmp/a.bin',
        remote_path: '/srv/a.bin', status: 'interrupted', total_bytes: 100,
        transferred_bytes: 40, error: '中断', protocol: 'sftp', asset_id: 'asset-1',
        asset_name: 'srv', part_path: '/tmp/a.bin.part', rate_bps: 2048,
        created_unix: 1, updated_unix: 2,
        target_fingerprint: targetFingerprint(asset, { protocol: 'sftp', database: '' }),
        target_label: 'ssh srv-a:22 @ops', attempt: 0, state_version: 5 },
      { id: 'lm-old-2', direction: 'upload', local_path: 'b.bin', remote_path: '',
        status: 'paused', total_bytes: null, transferred_bytes: 0, error: null,
        protocol: '', asset_id: '', asset_name: '', part_path: '', rate_bps: 0,
        created_unix: 1, updated_unix: 2 },
    ] }
  const restored = await restorePersistedTransfers(null, deps)
  assert.equal(restored.length, 2)
  const [task, legacy] = restored
  assert.equal(task.status, 'interrupted') // R07 与暂停区分
  assert.equal(task.name, 'a.bin')
  assert.equal(typeof task._run, 'function')
  const done = await resumeTransfer(task, { assetList: deps.assetList, deps })
  assert.equal(done, task) // R07 同一 durable ID，不生成新任务
  assert.equal(done.attempt, 1)
  assert.equal(done.status, 'done')
  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0].slice(1, 3), ['/srv/a.bin', '/tmp/a.bin'])
  assertMeta({ ...done, transferred: 40 }) // 完成时 transferred 已落满量，偏移种子见下
  assert.equal(done.transferred, 100)
  assert.match(legacy.error, /缺少连接\/路径信息/)
  assert.equal(await resumeTransfer(legacy), null)
  // FILE-03：清理完成不清暂停（legacy 仍在）
  clearFinishedTransfers()
  assert.ok(transferTasks.includes(legacy))
  assert.ok(!transferTasks.some(t => t.status === 'done'))
  reset()
})

test('R07 重启恢复 cancelled 不伪装 paused，确认后同 ID 恢复且无幽灵 queued', async () => {
  reset()
  const asset = { id: 'asset-1', kind: 'ssh', host: 'srv-a', port: 22, username: 'ops' }
  let downloads = 0
  const deps = { assetList: async () => [asset],
    sftpDownload: async () => { downloads++; return 100 },
    saved: [{ id: 'lm-cancelled-1', direction: 'download', local_path: '/tmp/a.bin',
      remote_path: '/srv/a.bin', status: 'cancelled', total_bytes: 100,
      transferred_bytes: 40, error: '已取消', protocol: 'sftp', asset_id: 'asset-1',
      asset_name: 'srv', part_path: '/tmp/a.bin.part', rate_bps: 0,
      created_unix: 1, updated_unix: 2,
      target_fingerprint: targetFingerprint(asset, { protocol: 'sftp', database: '' }),
      target_label: 'ssh srv-a:22 @ops', attempt: 0, state_version: 3 }] }
  const [task] = await restorePersistedTransfers(null, deps)
  assert.equal(task.status, 'cancelled')
  // 未确认不恢复（取消后恢复必须重新核对覆盖目标）
  assert.equal(await resumeTransfer(task, { assetList: deps.assetList, deps, confirm: () => false }), null)
  assert.equal(task.status, 'cancelled')
  assert.equal(downloads, 0)
  const done = await resumeTransfer(task, { assetList: deps.assetList, deps, confirm: () => true })
  assert.equal(done, task)
  assert.equal(done.status, 'done')
  assert.equal(downloads, 1)
  clearFinishedTransfers()
  assert.equal(transferTasks.length, 0) // 无永远 queued 的幽灵记录
  reset()
})

test('R08 恢复时连接目标已变更须确认，确认后重定指纹；拒绝则不执行', async () => {
  reset()
  const before = { id: 'asset-1', kind: 'ssh', host: 'test-a', port: 22, username: 'ops' }
  const after = { ...before, host: 'prod-b' }
  let downloads = 0
  const deps = { assetList: async () => [after],
    sftpDownload: async () => { downloads++; return 100 },
    saved: [{ id: 'lm-moved-1', direction: 'download', local_path: '/tmp/a.bin',
      remote_path: '/srv/a.bin', status: 'interrupted', total_bytes: 100,
      transferred_bytes: 40, error: null, protocol: 'sftp', asset_id: 'asset-1',
      asset_name: 'srv', part_path: '', rate_bps: 0, created_unix: 1, updated_unix: 2,
      target_fingerprint: targetFingerprint(before, { protocol: 'sftp', database: '' }),
      target_label: 'ssh test-a:22 @ops', attempt: 0, state_version: 2 }] }
  const [task] = await restorePersistedTransfers(null, deps)
  const prompts = []
  assert.equal(await resumeTransfer(task, { assetList: deps.assetList, deps,
    confirm: (m) => { prompts.push(m); return false } }), null)
  assert.match(prompts[0], /连接目标已变更/)
  assert.equal(downloads, 0)
  assert.equal(task.status, 'interrupted')
  const done = await resumeTransfer(task, { assetList: deps.assetList, deps, confirm: () => true })
  assert.equal(done.status, 'done')
  assert.equal(downloads, 1)
  assert.equal(task.targetFingerprint,
    targetFingerprint(after, { protocol: 'sftp', database: '' }))
  reset()
})
