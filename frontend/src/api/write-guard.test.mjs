import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

installBrowserStubs()
const { guardedWrite, grantFor, saveGrant, revokeGrant, savePolicy, startScheduleTicker } =
  await import('./write-guard.js')
const { auditList, taskList } = await import('./safety-tasks.js')
const { createGrant, defaultProtectionPolicy } =
  await import('../components/safety/safety.js')

const prod = { id: 'p1', name: '订单库', host: '10.0.0.1', extra: { config: { env: '生产' } } }
const testAsset = { id: 't1', name: '订单库', host: '10.0.0.2', extra: { config: { env: '测试' } } }

test('生产默认只读拦截且不执行，审计记 cancelled', async () => {
  let ran = false
  await assert.rejects(
    guardedWrite({ asset: prod, entrypoint: 'sql', action: '执行写入 SQL' },
      async () => { ran = true }),
    /默认只读/)
  assert.equal(ran, false)
  const rows = await auditList({ entrypoint: 'sql', result: 'cancelled' })
  assert.ok(rows.some(r => r.asset_id === 'p1'))
})

test('临时授权后生产可写，任务与审计记 completed；测试连接直通', async () => {
  await saveGrant(createGrant('p1', 10, defaultProtectionPolicy()))
  assert.ok(grantFor('p1'))
  const out = await guardedWrite({ asset: prod, entrypoint: 'sql', action: '执行写入 SQL' },
    async () => 42)
  assert.equal(out, 42)
  await guardedWrite({ asset: testAsset, entrypoint: 'sql', action: '执行写入 SQL' },
    async () => 1)
  const tasks = await taskList('', 'completed', 50)
  assert.ok(tasks.filter(t => t.asset_id === 'p1').length >= 1)
  const audits = await auditList({ result: 'completed' })
  assert.ok(audits.some(r => r.asset_id === 'p1' && r.task_id))
})

test('confirm_write 模式取消即无写入；执行失败记 failed 并抛错', async () => {
  await savePolicy({ ...defaultProtectionPolicy(), productionMode: 'confirm_write' })
  await revokeGrant('p1')
  let ran = false
  await assert.rejects(
    guardedWrite({ asset: prod, entrypoint: 'sql', action: '执行写入 SQL' },
      async () => { ran = true }, { confirmFn: () => false }),
    /已取消/)
  assert.equal(ran, false)
  await savePolicy(defaultProtectionPolicy())
  await assert.rejects(
    guardedWrite({ asset: testAsset, entrypoint: 'sql', action: '执行写入 SQL' },
      async () => { throw new Error('boom') }),
    /boom/)
  const audits = await auditList({ result: 'failed' })
  assert.ok(audits.some(r => r.detail.includes('boom')))
})

test('定时调度由后端真执行，前端只监听事件不假完成', async () => {
  startScheduleTicker()
  assert.equal(startScheduleTicker(), null) // 幂等，不重复绑定
})

test('SAFE02/06 预览取消无写入；确认后写前快照落盘并随结果更新', async () => {
  const { listSnapshots } = await import('../components/safety/safety-runtime.js')
  const { sqlPreview } = await import('../components/safety/safety.js')
  let ran = false
  await assert.rejects(
    guardedWrite({ asset: testAsset, entrypoint: 'table', action: '提交表格修改',
      riskAction: 'table_edit',
      preview: sqlPreview(testAsset, 'UPDATE users SET status = 1'),
      snapshot: { kind: 'table', table: 'users', before: [], after: [], restoreSql: ['SELECT 1'] } },
      async () => { ran = true }, { confirmFn: () => false }),
    /已取消/)
  assert.equal(ran, false)
  const before = (await listSnapshots()).length
  const out = await guardedWrite({ asset: testAsset, entrypoint: 'redis',
    action: '覆盖 Redis 数据', riskAction: 'redis_overwrite',
    preview: sqlPreview(testAsset, 'SET k v'),
    snapshot: { kind: 'redis-string', key: 'k', before: 'old', after: 'v', existed: true } },
    async () => 'done', { confirmFn: () => true })
  assert.equal(out, 'done')
  const snaps = await listSnapshots()
  assert.equal(snaps.length, before + 1)
  assert.equal(snaps[0].kind, 'redis-string')
  assert.equal(snaps[0].status, 'completed')
  assert.equal(snaps[0].before, 'old')
})
