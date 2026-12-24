// 磁盘占用分析状态保留回归：切 tab（组件卸载）后结果/进行中进度
// 不丢失，扫描不因卸载被取消或重复启动，结果正常落 store。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { diskScanState, runDiskScan, diskScanInflight,
  isScanStale, forgetDiskScan } from './disk-scan-store.js'

const local = { id: 'local', kind: 'local', name: '本机' }
const ssh = { id: 'ssh:1', kind: 'ssh', name: '服务器' }
const fakeScan = (root) => ({
  root, totalAllocated: 100, children: [{ name: 'a', path: root + '/a' }],
})

test('扫描完成后状态留在 store，切走回来不重置', async () => {
  forgetDiskScan('local')
  const st = diskScanState(local)
  assert.equal(st.scan, null)
  await runDiskScan(local, async () => fakeScan('/home'))
  // 模拟切 tab：组件卸载后重新取状态（同一 store）
  const back = diskScanState(local)
  assert.equal(back, st)
  assert.equal(back.scan.root, '/home')
  assert.equal(back.path, '/home')
  assert.equal(back.detail.name, 'a')
  assert.equal(back.scanning, false)
  assert.ok(back.scannedAt > 0)
})

test('分析进行中切走：进度保留、不重复启动、结果照常落 store', async () => {
  forgetDiskScan('ssh:1')
  let release
  let runs = 0
  const executor = (onProgress) => {
    runs++
    onProgress({ scanned: 1234, bytes: 5678 })
    return new Promise((resolve) => { release = () => resolve(fakeScan('/')) })
  }
  const p1 = runDiskScan(ssh, executor)
  const st = diskScanState(ssh)
  assert.equal(st.scanning, true)
  assert.deepEqual({ ...st.progress }, { scanned: 1234, bytes: 5678 })
  // 切回来组件再次尝试启动：应复用在途扫描，不重置进度
  const p2 = runDiskScan(ssh, executor)
  assert.equal(p2, p1)
  assert.equal(runs, 1)
  assert.equal(diskScanInflight(ssh), p1)
  release()
  const scan = await p1
  assert.equal(scan.root, '/')
  assert.equal(st.scanning, false)
  assert.equal(st.scan.root, '/')
  assert.equal(diskScanInflight(ssh), null)
})

test('扫描失败留错误信息，旧结果不被清掉', async () => {
  const st = diskScanState(ssh)
  await runDiskScan(ssh, async () => { throw new Error('无权限') })
  assert.equal(st.error, '无权限')
  assert.equal(st.scanning, false)
  assert.equal(st.scan.root, '/')
})

test('按源隔离，forget 后清缓存', async () => {
  assert.notEqual(diskScanState(local), diskScanState(ssh))
  assert.equal(diskScanState(local).scan.root, '/home')
  forgetDiskScan('local')
  assert.equal(diskScanState(local).scan, null)
})

test('过期判定：5 分钟内新鲜，超过提示过期', () => {
  const now = 1_000_000_000
  assert.equal(isScanStale({ scan: {}, scannedAt: now - 60_000 }, now), false)
  assert.equal(isScanStale({ scan: {}, scannedAt: now - 6 * 60_000 }, now), true)
  assert.equal(isScanStale({ scan: null, scannedAt: 0 }, now), false)
})

test('索引导航：根内判定、上一级、面包屑不越过扫描根', async () => {
  const { isPathWithin, parentWithinRoot, crumbsFor, applyDiskView,
    currentDiskView } = await import('./disk-scan-store.js')
  assert.equal(isPathWithin('/home/user', '/home/user/a/b'), true)
  assert.equal(isPathWithin('/home/user', '/home/user2'), false)
  assert.equal(isPathWithin('/', '/var/log'), true)
  assert.equal(isPathWithin('C:\\Users', 'C:\\Users\\a'), true)
  assert.equal(parentWithinRoot('/home/user', '/home/user/a/b'), '/home/user/a')
  assert.equal(parentWithinRoot('/home/user', '/home/user'), null)
  assert.equal(parentWithinRoot('/', '/var'), '/')
  assert.deepEqual(crumbsFor('/home/user', '/home/user/a/b').map((c) => c.path),
    ['/home/user', '/home/user/a', '/home/user/a/b'])
  assert.deepEqual(crumbsFor('/', '/var/log').map((c) => c.path),
    ['/', '/var', '/var/log'])
  // 下钻落 view、返回根目录回到 scan 本身，缓存留着复用
  forgetDiskScan('local')
  const st = diskScanState(local)
  await runDiskScan(local, async () => ({
    root: '/home', indexId: 'idx1', totalAllocated: 100, totalApparent: 110,
    scanned: 9, children: [{ name: 'a', path: '/home/a' }], categories: [],
  }))
  assert.equal(st.scanRoot, '/home')
  assert.equal(st.indexId, 'idx1')
  applyDiskView(st, { path: '/home/a', totalAllocated: 40, totalApparent: 44,
    fileCount: 3, children: [{ name: 'b', path: '/home/a/b' }], categories: [] })
  assert.equal(st.currentPath, '/home/a')
  assert.equal(currentDiskView(st).totalAllocated, 40)
  assert.equal(st.viewCache['/home/a'].fileCount, 3)
  applyDiskView(st, { path: '/home', totalAllocated: 100, totalApparent: 110,
    fileCount: 9, children: st.scan.children, categories: [] })
  assert.equal(st.view, null)
  assert.equal(currentDiskView(st).fileCount, 9)
})
