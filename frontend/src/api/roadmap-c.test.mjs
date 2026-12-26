import { test } from 'node:test'
import assert from 'node:assert/strict'

// localStorage 替身（node 环境）
globalThis.localStorage = {
  store: {},
  getItem(k) { return this.store[k] ?? null },
  setItem(k, v) { this.store[k] = v },
}
globalThis.window = globalThis

const { loadTransferSettings, saveTransferSettings, summarizeSyncPlan, groupTopology } =
  await import('./roadmap-c.js')

test('传输设置默认值与钳制', () => {
  assert.deepEqual(loadTransferSettings(), { maxAutoRetries: 3, bandwidthMbps: 0,
    concurrency: 2, conflictPolicy: 'overwrite', conflictPolicyRemember: false })
  const saved = saveTransferSettings({ maxAutoRetries: 99, bandwidthMbps: -1,
    concurrency: 0, conflictPolicy: 'rename', conflictPolicyRemember: true })
  assert.deepEqual(saved, { maxAutoRetries: 10, bandwidthMbps: 0, concurrency: 1,
    conflictPolicy: 'rename', conflictPolicyRemember: true })
  assert.deepEqual(loadTransferSettings(), saved)
  // 非法策略回退覆盖
  assert.equal(saveTransferSettings({ conflictPolicy: 'bogus' }).conflictPolicy,
    'overwrite')
})

test('同步计划汇总', () => {
  const plan = { items: [
    { action: 'add' }, { action: 'add' }, { action: 'conflict' },
    { action: 'skip' }, { action: 'delete' }, { action: 'overwrite' },
  ] }
  assert.deepEqual(summarizeSyncPlan(plan),
    { add: 2, overwrite: 1, delete: 1, conflict: 1, skip: 1 })
  assert.deepEqual(summarizeSyncPlan(null),
    { add: 0, overwrite: 0, delete: 0, conflict: 0, skip: 0 })
})

test('拓扑节点分组', () => {
  const groups = groupTopology({ nodes: [
    { id: 'c1', kind: 'container' }, { id: 'v1', kind: 'volume' }, { id: 'c2', kind: 'container' },
  ] })
  assert.equal(groups.container.length, 2)
  assert.equal(groups.volume.length, 1)
})
