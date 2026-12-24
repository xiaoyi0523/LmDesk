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
