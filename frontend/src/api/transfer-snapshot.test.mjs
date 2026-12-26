// node --test src/api/transfer-snapshot.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createTransferSnapshot, uploadSnapshot, downloadSnapshots,
  withRowPaths, createDirRequestTracker,
  joinRemotePath, joinLocalPath, parentRemotePath,
} from './transfer-snapshot.js'

test('join/parent 与 fileops 语义一致', () => {
  assert.equal(joinRemotePath('/', 'a.txt'), '/a.txt')
  assert.equal(joinRemotePath('/home/u/', 'a.txt'), '/home/u/a.txt')
  assert.equal(joinRemotePath('', 'a.txt'), '/a.txt')
  assert.equal(joinLocalPath('/tmp/dl/', 'a.txt'), '/tmp/dl/a.txt')
  assert.equal(joinLocalPath('C:\\dl', 'a.txt'), 'C:\\dl\\a.txt')
  assert.equal(joinLocalPath('', 'a.txt'), 'a.txt')
  assert.equal(parentRemotePath('/home/u/docs'), '/home/u')
  assert.equal(parentRemotePath('/home'), '/')
  assert.equal(parentRemotePath('/'), '/')
})

test('P1-1 上传快照：目标固定为创建时目录，之后切目录不影响', () => {
  let filePath = '/home/u/docs'
  const snap = uploadSnapshot({
    assetId: 7, assetName: '服务器', protocol: 'sftp',
    localPath: '/tmp/report.pdf', remoteDir: filePath,
  })
  filePath = '/etc' // 用户随后切换目录
  assert.equal(filePath, '/etc')
  assert.equal(snap.remotePath, '/home/u/docs/report.pdf')
  assert.equal(snap.targetPath, '/home/u/docs/report.pdf')
  assert.equal(snap.sourcePath, '/tmp/report.pdf')
  assert.equal(snap.remoteDir, '/home/u/docs')
  assert.equal(snap.assetId, '7')
  assert.ok(Object.isFrozen(snap))
  assert.throws(() => { snap.remotePath = '/etc/report.pdf' }, TypeError)
})

test('P1-1 批量下载：一次性生成全部路径，逐个执行期间切目录/连接不影响', () => {
  let filePath = '/var/log'
  let assetId = 'a1'
  const items = [
    { name: 'app.log', dir: false, bytes: 10 },
    { name: 'archive', dir: true, bytes: 0 },
    { name: 'sub.txt', dir: false, path: '/var/log/sub.txt' },
  ]
  const plans = downloadSnapshots(items, {
    assetId, assetName: '服务器', localDir: '/tmp/dl', remoteDir: filePath,
  })
  // 模拟第一个任务执行期间用户切目录、切连接，后续任务仍用快照
  filePath = '/root'; assetId = 'a2'
  assert.equal(filePath, '/root'); assert.equal(assetId, 'a2')
  assert.deepEqual(plans.map(p => p.snapshot.remotePath),
    ['/var/log/app.log', '/var/log/archive', '/var/log/sub.txt'])
  assert.deepEqual(plans.map(p => p.snapshot.localPath),
    ['/tmp/dl/app.log', '/tmp/dl/archive', '/tmp/dl/sub.txt'])
  assert.deepEqual(plans.map(p => p.snapshot.targetPath),
    ['/tmp/dl/app.log', '/tmp/dl/archive', '/tmp/dl/sub.txt'])
  assert.deepEqual(plans.map(p => p.snapshot.protocol),
    ['sftp', 'sftp-dir', 'sftp'])
  assert.ok(plans.every(p => p.snapshot.assetId === 'a1'))
  assert.ok(plans.every(p => Object.isFrozen(p.snapshot)))
})

test('P1-1 下载优先用文件行所属完整路径，不按当前目录重拼', () => {
  const plans = downloadSnapshots(
    [{ name: 'x.txt', dir: false, path: '/old/dir/x.txt', dirPath: '/old/dir' }],
    { localDir: '/tmp', remoteDir: '/new/dir' })
  assert.equal(plans[0].snapshot.remotePath, '/old/dir/x.txt')
  assert.equal(plans[0].snapshot.sourcePath, '/old/dir/x.txt')
})

test('createTransferSnapshot：方向决定源/目标，缺省名取路径尾段', () => {
  const up = createTransferSnapshot({
    direction: 'upload', localPath: '/a/b.zip', remotePath: '/srv/b.zip' })
  assert.equal(up.name, 'b.zip')
  assert.equal(up.sourcePath, '/a/b.zip')
  assert.equal(up.targetPath, '/srv/b.zip')
  const down = createTransferSnapshot({
    direction: 'download', localPath: '/a/b.zip', remotePath: '/srv/b.zip' })
  assert.equal(down.sourcePath, '/srv/b.zip')
  assert.equal(down.targetPath, '/a/b.zip')
})

test('P1-5 文件行保存所属完整路径，.. 指向父目录', () => {
  const rows = withRowPaths(
    [{ name: '..', dir: true }, { name: 'a.txt', dir: false },
     { name: 'sub', dir: true }], '/home/u/docs')
  assert.deepEqual(rows.map(r => r.path),
    ['/home/u', '/home/u/docs/a.txt', '/home/u/docs/sub'])
  assert.ok(rows.every(r => r.dirPath === '/home/u/docs'))
  const root = withRowPaths([{ name: '..', dir: true }], '/')
  assert.equal(root[0].path, '/')
})

test('P1-5 目录序号：旧请求晚返回被丢弃，连接/路径双重核对', () => {
  const tracker = createDirRequestTracker()
  const first = tracker.begin('asset-1', '/home/u')
  const second = tracker.begin('asset-1', '/etc')
  // 旧响应晚到：序号已过期
  assert.equal(tracker.isCurrent(first, { assetKey: 'asset-1', path: '/home/u' }), false)
  // 最新响应且连接+路径一致：接受
  assert.equal(tracker.isCurrent(second, { assetKey: 'asset-1', path: '/etc' }), true)
  // 路径已切走（响应与当前目录不一致）：丢弃
  assert.equal(tracker.isCurrent(second, { assetKey: 'asset-1', path: '/var' }), false)
  // 连接已切换：丢弃
  assert.equal(tracker.isCurrent(second, { assetKey: 'asset-2', path: '/etc' }), false)
  // 刷新同目录：新序号使同路径旧响应过期
  const third = tracker.begin('asset-1', '/etc')
  assert.equal(tracker.isCurrent(second, { assetKey: 'asset-1', path: '/etc' }), false)
  assert.equal(tracker.isCurrent(third, { assetKey: 'asset-1', path: '/etc' }), true)
  tracker.invalidate()
  assert.equal(tracker.isCurrent(third, { assetKey: 'asset-1', path: '/etc' }), false)
  assert.equal(tracker.isCurrent(null, { assetKey: 'asset-1', path: '/etc' }), false)
})

test('第3批快照带冲突策略，改目标生成新冻结快照且清冲突标记', async () => {
  const { retargetSnapshot } = await import('./transfer-snapshot.js')
  const snap = uploadSnapshot({ localPath: '/tmp/a.txt', remoteDir: '/srv',
    conflictPolicy: 'rename', conflictExists: true,
    targetName: 'a (1).txt', sourceBytes: 10, targetBytes: 9 })
  assert.equal(snap.remotePath, '/srv/a (1).txt')
  assert.equal(snap.conflictPolicy, 'rename')
  assert.equal(snap.conflictExists, true)
  const moved = retargetSnapshot(snap, '/data/a.txt')
  assert.equal(moved.remotePath, '/data/a.txt')
  assert.equal(moved.sourcePath, '/tmp/a.txt')
  assert.equal(moved.conflictExists, false)
  assert.ok(Object.isFrozen(moved))
  assert.equal(snap.remotePath, '/srv/a (1).txt') // 原快照不变
})
