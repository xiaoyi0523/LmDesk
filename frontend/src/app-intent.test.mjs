import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  INTENT_KINDS, INTENT_MODES, PENDING_INTENT_KEY, createIntent,
  hashForIntent, setPendingIntent, takePendingIntent, pendingIntents,
  setPendingDraft, takePendingDraft, sanitizeExternalDraft,
  createIntentRouter, resetIntentConsumed, recordIntentSource,
  lastIntentSource, clearIntentSource,
} from './app-intent.js'

const memStorage = () => {
  const m = new Map()
  return {
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => m.set(k, String(v)),
    removeItem: (k) => m.delete(k),
    _map: m,
  }
}
const base = (over = {}) => ({
  kind: 'open-terminal', mode: 'prefill',
  source: { module: 'monitor', label: '监控告警', returnHash: '#/monitor/local/disk' },
  target: { assetId: 'a1' }, payload: { command: 'df -h' }, ...over,
})

test('意图协议：16 种 kind、三级 mode、AI 不自授权', () => {
  assert.equal(INTENT_KINDS.length, 16)
  assert.deepEqual(INTENT_MODES, ['prefill', 'execute', 'confirm-execute'])
  for (const kind of INTENT_KINDS)
    assert.equal(createIntent({ kind }).kind, kind)
  assert.throws(() => createIntent({ kind: 'nope' }), /未知意图/)
  assert.throws(() => createIntent({ kind: 'open-conn', mode: 'run' }), /未知意图/)
  // AI 发 execute 强制降 prefill；confirm-execute 保留（用户确认）
  assert.equal(createIntent(base({ mode: 'execute',
    source: { module: 'ai', label: 'AI' } })).mode, 'prefill')
  assert.equal(createIntent(base({ mode: 'confirm-execute',
    source: { module: 'agent', label: 'AI' } })).mode, 'confirm-execute')
  // assetId 统一字符串（数字/字符串混杂收口）
  assert.equal(createIntent(base({ target: { assetId: 7 } })).target.assetId, '7')
})

test('hash 同步：敏感 payload 不进 hash', () => {
  const term = createIntent(base())
  assert.equal(hashForIntent(term), '#/conn/a1')
  assert.ok(!hashForIntent(term).includes('df'))
  const table = createIntent({ kind: 'open-table',
    target: { assetId: 'a1', db: 'shop', table: 'orders' },
    payload: { sql: 'DELETE FROM orders' } })
  assert.equal(hashForIntent(table), '#/conn/a1/data/shop/orders')
  const draft = createIntent({ kind: 'open-automation-draft',
    target: { taskId: 't1' }, payload: { draft: { name: 'x' } } })
  assert.equal(hashForIntent(draft), '#/schedule/t1')
  assert.equal(hashForIntent(createIntent({ kind: 'open-tunnel' })), null)
  assert.equal(hashForIntent(createIntent({ kind: 'open-monitor',
    target: { monitorSourceId: 'ssh:9', monitorTab: 'disk' } })),
    '#/monitor/ssh%3A9/disk')
})

test('pending 通道：统一 key、按 assetId+kind 匹配、取走即删、多条不互覆', () => {
  const storage = memStorage()
  const now = Date.now()
  setPendingIntent(createIntent(base({ id: 'i1', createdAt: now })), { storage, now })
  setPendingIntent(createIntent({ id: 'i2', kind: 'open-query',
    target: { assetId: 'a2' }, payload: { sql: 'select 1' }, createdAt: now }),
    { storage, now })
  assert.ok(storage._map.has(PENDING_INTENT_KEY))
  assert.equal(pendingIntents({ storage, now }).length, 2)
  // 目标不匹配不取走
  assert.equal(takePendingIntent({ assetId: 'a2', kinds: ['open-terminal'] },
    { storage, now }), null)
  const hit = takePendingIntent({ assetId: 'a1', kinds: ['open-terminal'] },
    { storage, now })
  assert.equal(hit.id, 'i1')
  assert.equal(hit.payload.command, 'df -h')
  // 取走即删，重复取为空；另一条还在
  assert.equal(takePendingIntent({ assetId: 'a1', kinds: ['open-terminal'] },
    { storage, now }), null)
  assert.equal(pendingIntents({ storage, now }).length, 1)
})

test('pending 过期：60 秒后不返回且被清理', () => {
  const storage = memStorage()
  const now = Date.now()
  setPendingIntent(createIntent(base({ id: 'old', createdAt: now - 61000 })),
    { storage, now })
  assert.equal(takePendingIntent({ assetId: 'a1' }, { storage, now }), null)
  assert.equal(pendingIntents({ storage, now }).length, 0)
  assert.equal(storage._map.has(PENDING_INTENT_KEY), false)
})

test('路由器三通道：已挂载回执 / 未挂载 pending+打开 / 打开后挂载', () => {
  resetIntentConsumed()
  // 已挂载：emit 回执 true，不写 pending
  const s1 = memStorage(); const hashes = []
  const r1 = createIntentRouter({ storage: s1, emit: () => true,
    setHash: (h) => hashes.push(h), toast: () => {} })
  const out1 = r1.dispatch(base({ id: 'm1' }))
  assert.equal(out1.status, 'mounted')
  assert.equal(pendingIntents({ storage: s1 }).length, 0)
  assert.deepEqual(hashes, ['#/conn/a1'])
  // 重复消费：同 id 再发被去重
  assert.equal(r1.dispatch(base({ id: 'm1' })).status, 'duplicate')

  // 未挂载：写 pending 并打开目标，视图挂载后 consumePending 取走
  const s2 = memStorage(); let opened = null; let timerFn = null
  const r2 = createIntentRouter({ storage: s2, emit: () => false,
    openTarget: (i) => { opened = i }, toast: () => {},
    setTimer: (fn) => { timerFn = fn } })
  const out2 = r2.dispatch(base({ id: 'p1' }))
  assert.equal(out2.status, 'pending')
  assert.equal(opened.id, 'p1')
  assert.equal(pendingIntents({ storage: s2 }).length, 1)
  let handled = null
  const got = r2.consumePending({ assetId: 'a1', kinds: ['open-terminal'] },
    (i) => { handled = i })
  assert.equal(got.id, 'p1')
  assert.equal(handled.payload.command, 'df -h')
  assert.equal(pendingIntents({ storage: s2 }).length, 0)
  // 已消费后超时回调不再提示
  let toasts = 0
  const r2b = createIntentRouter({ storage: s2, emit: () => false,
    toast: () => { toasts++ }, setTimer: (fn) => { timerFn = fn } })
  r2b.dispatch(base({ id: 'p2' }))
  r2b.consumePending({ assetId: 'a1' }, () => {})
  timerFn()
  assert.equal(toasts, 0)

  // 打开目标后视图同步挂载：第二次 emit 回执，pending 被删
  const s3 = memStorage(); let mounted = false
  const r3 = createIntentRouter({ storage: s3,
    emit: () => mounted, openTarget: () => { mounted = true },
    toast: () => {} })
  assert.equal(r3.dispatch(base({ id: 'm2' })).status, 'mounted-after-open')
  assert.equal(pendingIntents({ storage: s3 }).length, 0)
})

test('路由器兜底：目标不存在 / 过期 / 超时提示 / 来源返回', () => {
  resetIntentConsumed()
  const toasts = []; const hashes = []
  const r = createIntentRouter({ storage: memStorage(), emit: () => true,
    assetExists: (id) => id !== 'gone',
    setHash: (h) => hashes.push(h), toast: (t) => toasts.push(t) })
  const miss = r.dispatch(base({ id: 'x1', target: { assetId: 'gone' } }))
  assert.equal(miss.status, 'missing-target')
  assert.ok(toasts.some((t) => t.includes('不存在')))
  assert.ok(hashes.includes('#/list'))

  const expired = r.dispatch(base({ id: 'x2', createdAt: Date.now() - 61000 }))
  assert.equal(expired.status, 'expired')

  // 超时：pending 无人消费，定时器触发后提示并清 pending
  const s = memStorage(); const t2 = []; let timerFn = null
  const now = Date.now()
  const r2 = createIntentRouter({ storage: s, emit: () => false,
    now: () => now, toast: (t) => t2.push(t),
    setTimer: (fn) => { timerFn = fn } })
  r2.dispatch(base({ id: 'x3', createdAt: now }))
  timerFn()
  assert.ok(t2.some((t) => t.includes('超时')))
  assert.equal(pendingIntents({ storage: s, now }).length, 0)

  // 来源返回
  const intent = createIntent(base())
  assert.equal(r.returnToSource(intent), true)
  assert.ok(hashes.includes('#/monitor/local/disk'))
})

test('consumeMounted：匹配才回执、重复不二次处理', () => {
  resetIntentConsumed()
  const r = createIntentRouter({ storage: memStorage(), toast: () => {} })
  const intent = createIntent(base({ id: 'c1' }))
  let n = 0
  assert.equal(r.consumeMounted(intent, { assetId: 'other' }, () => { n++ }), false)
  assert.equal(r.consumeMounted(intent, { assetId: 'a1' }, () => { n++ }), true)
  assert.equal(r.consumeMounted(intent, { assetId: 'a1' }, () => { n++ }), false)
  assert.equal(n, 1)
})

test('pending-draft：草稿停用未授权、剥预授权、过期不返回', () => {
  const storage = memStorage()
  const now = Date.now()
  const draft = { name: '备份', enabled: true, authorized: true,
    payload: { spec: { steps: [{ action: 'sql',
      config: { sql: 'delete', preauthorized: true } }] } } }
  assert.equal(setPendingDraft(draft, { storage, now }), true)
  const got = takePendingDraft({ storage, now })
  assert.equal(got.enabled, false)
  assert.equal(got.authorized, false)
  assert.equal(got.payload.spec.steps[0].config.preauthorized, undefined)
  assert.equal(takePendingDraft({ storage, now }), null)
  setPendingDraft(draft, { storage, now: now - 61000 })
  assert.equal(takePendingDraft({ storage, now }), null)
  assert.equal(sanitizeExternalDraft(null), null)
})

test('阶段2/3：设置深链 hash、来源轨迹、confirm-execute 审计钩子', () => {
  const setting = createIntent({ kind: 'open-settings',
    target: { settingPage: 'general', settingRow: '安静时段' } })
  assert.equal(hashForIntent(setting),
    '#/setting/general/' + encodeURIComponent('安静时段'))
  const storage = memStorage()
  const now = Date.now()
  recordIntentSource(createIntent(base({ createdAt: now })),
    { storage, now, currentHash: '#/home' })
  const src = lastIntentSource({ storage, now })
  assert.equal(src.label, '监控告警')
  assert.equal(src.returnHash, '#/monitor/local/disk')
  assert.equal(lastIntentSource({ storage, now: now + 11 * 60 * 1000 }), null)
  clearIntentSource({ storage })
  assert.equal(lastIntentSource({ storage, now }), null)
  // confirm-execute 派发触发审计钩子（带 source），prefill 不触发
  resetIntentConsumed()
  const audited = []
  const router = createIntentRouter({ storage, emit: () => true,
    assetExists: () => true,
    onConfirmExecute: (i) => audited.push(i.source.module) })
  router.dispatch({ kind: 'retry-run', mode: 'confirm-execute',
    source: { module: 'automation-failure', label: '失败' },
    target: { taskId: 't1' } })
  router.dispatch({ kind: 'open-terminal', mode: 'prefill',
    source: { module: 'monitor', label: '告警' },
    target: { assetId: 'a1' }, payload: { command: 'df -h' } })
  assert.deepEqual(audited, ['automation-failure'])
})
