// node --test src/composables/composables.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ref } from 'vue'
import { useAsyncRequest, isTimeoutError } from './use-async-request.js'
import { useQueryExecution } from './use-query-execution.js'
import { useQueryResults, resultToCsv } from './use-query-results.js'
import { saveQueryDraft, loadQueryDraft } from './use-query-draft.js'
import { useFileNavigation } from './use-file-navigation.js'
import {
  serializeTabs, nextTabAfterClose, planTabRestore,
} from './use-tab-lifecycle.js'
import { createStorage } from '../utils/storage.js'

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

test('async：迟到响应丢弃，当前结果保留', async () => {
  const req = useAsyncRequest()
  const slow = req.run(async () => { await sleep(30); return '旧' })
  const fast = req.run(async () => '新')
  assert.deepEqual(await fast, { stale: false, value: '新', token: (await fast).token })
  assert.equal((await slow).stale, true)
})

test('async：迟到错误吞掉转 stale，当前错误抛出', async () => {
  const req = useAsyncRequest()
  const slow = req.run(async () => { await sleep(20); throw new Error('旧错') })
  const fast = req.run(async () => { throw new Error('新错') })
  await assert.rejects(fast, /新错/)
  assert.equal((await slow).stale, true)
})

test('async：超时抛 TIMEOUT 并 abort', async () => {
  const req = useAsyncRequest({ timeoutMs: 15 })
  let aborted = false
  await assert.rejects(
    req.run((token) => new Promise(() => {
      token.signal?.addEventListener('abort', () => { aborted = true })
    })),
    (e) => isTimeoutError(e),
  )
  assert.equal(aborted, true)
})

test('async：防抖只跑最后一次，被合并调用 resolve stale', async () => {
  const req = useAsyncRequest({ debounceMs: 20 })
  let runs = 0
  const a = req.debounced(async () => { runs++; return 'a' })
  const b = req.debounced(async () => { runs++; return 'b' })
  assert.equal((await a).stale, true)
  assert.equal((await b).value, 'b')
  assert.equal(runs, 1)
})

test('async：invalidate 使在途 token 失效', async () => {
  const req = useAsyncRequest()
  const token = req.begin()
  assert.equal(token.stale(), false)
  req.invalidate()
  assert.equal(token.stale(), true)
  assert.equal(req.pending.value, false)
})

test('query-execution：顺序/取消/meta 绑定', async () => {
  const q = useQueryExecution({ assetName: () => '连接甲', dbLabel: () => '库乙' })
  const slow = q.execute('SELECT 1', async () => { await sleep(25); return '旧' })
  const fast = await q.execute('SELECT 2', async () => '新')
  assert.equal(fast.value, '新')
  assert.equal(fast.meta.sql, 'SELECT 2')
  assert.equal(fast.meta.asset, '连接甲')
  assert.equal((await slow).stale, true)
  assert.equal(q.queryRunning.value, false)
  const t = q.beginQuery('SELECT 3')
  q.cancelQuery()
  assert.equal(t.stale(), true)
  assert.equal(q.queryRunning.value, false)
})

test('query-results：多结果集/pin/分页/导出/淘汰', () => {
  const r = useQueryResults({ pageSize: 2, maxResults: 3 })
  const a = r.addResult({ title: '甲', columns: ['id', 'name'], rows: [[1, 'a,b'], [2, 'c'], [3, null]] })
  r.setPinned(a.id, true)
  const b = r.addResult({ title: '乙', columns: ['x'], rows: [[9]] })
  r.addResult({ title: '丙', columns: ['x'], rows: [] })
  r.addResult({ title: '丁', columns: ['x'], rows: [] })
  assert.equal(r.results.value.length, 3)
  assert.ok(r.results.value.some((x) => x.id === a.id)) // pin 不淘汰
  assert.ok(!r.results.value.some((x) => x.id === b.id)) // 最旧未 pin 淘汰
  assert.equal(r.closeResult(a.id), false) // pin 关闭需 force
  assert.equal(r.closeResult(a.id, { force: true }), true)
  const c = r.addResult({ columns: ['id'], rows: [[1], [2], [3]] })
  assert.deepEqual(r.pageOf(c, 99), { rows: [[3]], page: 2, totalPages: 2, total: 3 })
  assert.equal(resultToCsv({ columns: ['id', 'name'], rows: [[1, 'a,b']] }),
    'id,name\n1,"a,b"')
  assert.match(r.exportResult(c.id, 'json'), /"id": 1/)
  r.clearUnpinned()
  assert.equal(r.results.value.length, 0)
})

test('query-draft：按连接/库/编辑器隔离保存恢复，空清除', () => {
  const map = new Map()
  const backend = {
    map, get length() { return map.size },
    key: (i) => [...map.keys()][i] ?? null,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
  }
  const s = createStorage({ backend })
  saveQueryDraft(s, { assetId: 'a', db: 'db1', editor: 'main', text: 'SELECT 1' })
  assert.equal(loadQueryDraft(s, { assetId: 'a', db: 'db1', editor: 'main' }), 'SELECT 1')
  assert.equal(loadQueryDraft(s, { assetId: 'b', db: 'db1', editor: 'main' }), '')
  assert.equal(loadQueryDraft(s, { assetId: 'a', db: 'db2', editor: 'main' }), '')
  saveQueryDraft(s, { assetId: 'a', db: 'db1', editor: 'main', text: '' })
  assert.equal(loadQueryDraft(s, { assetId: 'a', db: 'db1', editor: 'main' }), '')
})

test('file-navigation：前进/后退/最近路径/迟到丢弃', async () => {
  const nav = useFileNavigation()
  await nav.navigate('/a', async () => {})
  await nav.navigate('/b', async () => {})
  assert.equal(nav.currentPath.value, '/b')
  assert.equal(nav.canBack.value, true)
  await nav.goBack(async () => {})
  assert.equal(nav.currentPath.value, '/a')
  assert.equal(nav.canForward.value, true)
  await nav.goForward(async () => {})
  assert.equal(nav.currentPath.value, '/b')
  assert.deepEqual(nav.recentPaths.value.slice(0, 2), ['/b', '/a'])
  const slow = nav.navigate('/slow', async () => { await sleep(25) })
  const fast = nav.navigate('/fast', async () => {})
  await fast
  assert.equal((await slow).stale, true)
  assert.equal(nav.currentPath.value, '/fast')
})

test('tab-lifecycle：序列化排除特殊标签/关闭回落/恢复计划', () => {
  const tabs = [
    { assetId: 'a' },
    { assetId: 'adv', kind: 'db-advanced', returnAssetId: 'a' },
    { assetId: 'b' },
  ]
  assert.deepEqual(serializeTabs(tabs, tabs[1]), { ids: ['a', 'b'], active: 'a' })
  assert.equal(nextTabAfterClose(tabs, tabs[1]).assetId, 'a')
  assert.equal(nextTabAfterClose(tabs, tabs[2]).assetId, 'adv')
  const plan = planTabRestore(
    { ids: ['b', 'gone', 'a'] },
    [{ id: 'a' }, { id: 'b' }],
    [{ assetId: 'a' }],
  )
  assert.deepEqual(plan.map((x) => x.id), ['b'])
  void ref
})
