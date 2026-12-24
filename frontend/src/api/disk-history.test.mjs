import { test } from 'node:test'
import assert from 'node:assert/strict'
import { scanSummary, saveScanHistory, loadScanHistory, compareScans,
  cleanupCandidates } from './disk-history.js'

const GB = 1e9
const scan = (children, total) => ({ root: '/home', engine: '并行遍历',
  totalAllocated: total, totalApparent: total, scanned: 10, children })
const child = (name, gb, level = 'safe') => ({ path: `/home/${name}`, name,
  allocated: gb * GB, level, category: '缓存', title: '缓存', isDir: true })

function memStore() {
  const m = new Map()
  return { getItem: (k) => m.get(k) ?? null,
    setItem: (k, v) => m.set(k, v), removeItem: (k) => m.delete(k) }
}

test('摘要只留 top 子项并排序；无 root 返回 null', () => {
  const s = scanSummary(scan([child('a', 1), child('b', 3)], 4 * GB), 100)
  assert.equal(s.children[0].name, 'b')
  assert.equal(s.at, 100)
  assert.equal(scanSummary({}), null)
})

test('持久化只保留最近两次、同扫描不重复入列', () => {
  const store = memStore()
  for (const at of [1, 2, 3])
    saveScanHistory('local', scanSummary(scan([], 0), at), store)
  assert.deepEqual(loadScanHistory('local', store).map((s) => s.at), [3, 2])
  saveScanHistory('local', scanSummary(scan([], 0), 3), store)
  assert.deepEqual(loadScanHistory('local', store).map((s) => s.at), [3, 2])
  assert.deepEqual(loadScanHistory('ssh:x', store), [])
})

test('对比：总量增减、增长排行、新增与消失', () => {
  const prev = scanSummary(scan(
    [child('cache', 2), child('old', 1)], 3 * GB), 100)
  const cur = scanSummary(scan(
    [child('cache', 5), child('new', 0.5, 'unknown')], 5.5 * GB), 200)
  const cmp = compareScans(prev, cur)
  assert.equal(cmp.totalDelta, 2.5 * GB)
  assert.equal(cmp.growth[0].name, 'cache')
  assert.equal(cmp.growth[0].delta, 3 * GB)
  assert.equal(cmp.growth[1].isNew, true)
  assert.equal(cmp.gone[0].name, 'old')
  assert.equal(compareScans(prev, { ...cur, root: '/var' }), null)
  assert.equal(compareScans(null, cur), null)
})

test('清理候选只列 safe 大项/增长项，forbidden/unknown 不入选', () => {
  const cur = scanSummary(scan([
    child('big-cache', 4, 'safe'),
    child('db', 9, 'forbidden'),
    child('mystery', 8, 'unknown'),
    child('tiny', 0.01, 'safe'),
  ], 21 * GB), 200)
  const cands = cleanupCandidates(cur,
    [{ path: '/home/tiny', delta: 0.2 * GB }])
  assert.deepEqual(cands.map((c) => c.name).sort(),
    ['big-cache', 'tiny'])
  assert.equal(cands.find((c) => c.name === 'tiny').reason, 'growth')
})

test('历史按数据源+根目录分开：扫别的目录不挤掉根目录对比', () => {
  const store = memStore()
  const atRoot = (root, at) => scanSummary(
    { root, engine: 'x', totalAllocated: at, totalApparent: at, scanned: 1, children: [] }, at)
  saveScanHistory('local', atRoot('/home', 1), store)
  saveScanHistory('local', atRoot('/home', 2), store)
  // 进入/扫描两个子目录，根目录 /home 的两次记录必须还在
  saveScanHistory('local', atRoot('/home/a', 3), store)
  saveScanHistory('local', atRoot('/home/b', 4), store)
  assert.deepEqual(loadScanHistory('local', '/home', store).map((s) => s.at), [2, 1])
  assert.deepEqual(loadScanHistory('local', '/home/a', store).map((s) => s.at), [3])
  // 同根第三次只淘汰自己根目录的最旧一条
  saveScanHistory('local', atRoot('/home', 5), store)
  assert.deepEqual(loadScanHistory('local', '/home', store).map((s) => s.at), [5, 2])
  assert.deepEqual(loadScanHistory('local', '/home/b', store).map((s) => s.at), [4])
  // 另一数据源互不影响
  assert.deepEqual(loadScanHistory('ssh:x', '/home', store), [])
})

test('旧格式历史（只按源数组）迁移时按根目录分组保留', () => {
  const store = memStore()
  const legacy = [
    { root: '/var', at: 2, totalAllocated: 2, children: [] },
    { root: '/home', at: 1, totalAllocated: 1, children: [] },
  ]
  store.setItem('lmdesk-disk-scan-history', JSON.stringify({ local: legacy }))
  assert.deepEqual(loadScanHistory('local', '/home', store).map((s) => s.at), [1])
  assert.deepEqual(loadScanHistory('local', '/var', store).map((s) => s.at), [2])
})
