import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildAiContext, normalizeAiContext, contextFromIntent,
  storeAiAsk, takeAiAsk, aiContextSummary } from './ai-context.js'

test('旧文本形状兼容迁移且不按名称猜 asset_id', () => {
  const ctx = normalizeAiContext({ text: '为什么报错', scene: 'general',
    assetName: '生产库', at: 1000 })
  assert.equal(ctx.text, '为什么报错')
  assert.equal(ctx.asset_name, '生产库')
  assert.equal(ctx.asset_id, '')
  assert.equal(ctx.consent.allow_write, false)
})

test('类型化信封保留选中对象/时间/证据且写权限恒关', () => {
  const ctx = buildAiContext({ text: '分析', assetId: 42, assetName: 'db1',
    selection: { db: 'shop', table: 'orders', taskId: 't1', bogus: 'x' },
    timeRange: { fromMs: 2000, toMs: 1000 },
    evidence: [{ id: 'e1', kind: 'slow_query', title: '慢查询', detail: 'avg 900ms' }],
    consent: { scope: 'read_only', allow_write: true } })
  assert.equal(ctx.asset_id, '42')
  assert.deepEqual(ctx.selection, { db: 'shop', table: 'orders', task_id: 't1' })
  assert.deepEqual(ctx.time_range, { from_ms: 1000, to_ms: 2000 })
  assert.equal(ctx.evidence[0].id, 'e1')
  assert.equal(ctx.consent.scope, 'read_only')
  assert.equal(ctx.consent.allow_write, false)
  assert.match(aiContextSummary(ctx), /asset_id=42/)
  assert.match(aiContextSummary(ctx), /table=orders/)
})

test('意图转上下文带 target 选中对象', () => {
  const ctx = contextFromIntent({ kind: 'ask-ai',
    source: { module: 'slow-query' },
    target: { assetId: 'a9', db: 'shop', table: 'orders' },
    payload: { text: '分析慢查询',
      evidence: [{ id: 's1', kind: 'slow_query', title: '样本' }] } },
    { id: 'a9', name: '生产库', type: 'mysql' })
  assert.equal(ctx.asset_id, 'a9')
  assert.equal(ctx.asset_name, '生产库')
  assert.equal(ctx.selection.table, 'orders')
  assert.equal(ctx.scene, 'slow-query')
})

test('store/take 往返且过期不返回', () => {
  const map = new Map()
  const storage = { getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, v), removeItem: (k) => map.delete(k) }
  storeAiAsk({ text: 'hi', assetId: 'a1', at: 1000 }, { storage })
  assert.equal(takeAiAsk({ storage, now: 2000 }).asset_id, 'a1')
  storeAiAsk({ text: 'hi', at: 1000 }, { storage })
  assert.equal(takeAiAsk({ storage, now: 1000 + 6 * 60 * 1000 }), null)
})

test('修订号随证据内容变化', () => {
  const a = buildAiContext({ assetId: 'a1', evidence: [{ id: 'e', title: 'x' }] })
  const b = buildAiContext({ assetId: 'a1', evidence: [{ id: 'e', title: 'y' }] })
  assert.notEqual(a.snapshot_revision, b.snapshot_revision)
})
