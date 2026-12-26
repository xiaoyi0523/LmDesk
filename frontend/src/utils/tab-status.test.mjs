import { test } from 'node:test'
import assert from 'node:assert/strict'
import { publishTabStatus, statusOfTab, clearTabStatus, tabBadges,
  transferSummary, envTone, publishExecContext, contextOfTab }
  from './tab-status.js'
import { classifyDataState, DATA_STATES } from './data-state.js'
import { trapTabTarget, shouldConfirmOnEnter, initialFocusTarget }
  from './dialog-focus.js'

test('tab-status 发布/隔离/清除', () => {
  publishTabStatus(1, { dirty: true })
  publishTabStatus(2, { running: true })
  assert.equal(statusOfTab(1).dirty, true)
  assert.equal(statusOfTab(1).running, false)
  publishExecContext(1, { database: 'orders' })
  assert.equal(contextOfTab(1).database, 'orders')
  clearTabStatus(1)
  assert.equal(statusOfTab(1).dirty, false)
  assert.equal(contextOfTab(1), null)
})

test('tabBadges 六种标识与优先级', () => {
  const badges = tabBadges({ dirty: true, running: true, startedAt: 0,
    sshDisconnected: true, failed: true, readonly: true },
    { pct: 42 }, 5000)
  assert.deepEqual(badges.map(b => b.key),
    ['ssh-off', 'failed', 'running', 'transfer', 'dirty', 'readonly'])
  assert.equal(tabBadges({}, null).length, 0)
})

test('transferSummary 按连接汇总', () => {
  const tasks = [
    { assetId: 1, status: 'running', total: 100, transferred: 25 },
    { assetId: 1, status: 'done', total: 100, transferred: 100 },
    { assetId: 2, status: 'running', total: 10, transferred: 5 }]
  assert.equal(transferSummary(tasks, 1).pct, 25)
  assert.equal(transferSummary(tasks, 9), null)
})

test('envTone 环境色', () => {
  assert.equal(envTone('生产环境'), 'prod')
  assert.equal(envTone('测试'), 'test')
  assert.equal(envTone('开发'), 'dev')
  assert.equal(envTone(''), 'neutral')
})

test('classifyDataState 七种状态', () => {
  assert.equal(Object.keys(DATA_STATES).length, 7)
  assert.equal(classifyDataState({ loading: true }), 'loading')
  assert.equal(classifyDataState({ count: 3 }), 'ready')
  assert.equal(classifyDataState({ count: 0 }), 'empty')
  assert.equal(classifyDataState({ count: 0, query: 'x' }), 'no-result')
  assert.equal(classifyDataState({ error: 'connect timeout' }),
    'conn-failed')
  assert.equal(classifyDataState({ error: 'permission denied' }),
    'forbidden')
  // 有旧数据刷新失败 = 过期，不装暂无数据
  assert.equal(classifyDataState({ count: 5, error: 'timeout' }), 'stale')
  assert.equal(classifyDataState({ count: 5, stale: true }), 'stale')
})

test('dialog-focus 圈定与 Enter 口径', () => {
  const a = { id: 'a' }, b = { id: 'b' }
  const root = { querySelectorAll: () => [a, b],
    querySelector: () => null }
  // offsetParent 过滤在无 DOM 时靠 activeElement 比较，单测直接验逻辑分支
  a.offsetParent = {}; b.offsetParent = {}
  assert.equal(trapTabTarget(root, b, false), a)
  assert.equal(trapTabTarget(root, a, true), b)
  assert.equal(trapTabTarget(root, a, false), null)
  assert.equal(shouldConfirmOnEnter({ key: 'Enter', target: {} }), true)
  assert.equal(shouldConfirmOnEnter(
    { key: 'Enter', target: { tagName: 'TEXTAREA' } }), false)
  assert.equal(shouldConfirmOnEnter(
    { key: 'Enter', isComposing: true, target: {} }), false)
  assert.equal(initialFocusTarget({ querySelector: () => null,
    querySelectorAll: () => [] }), null)
})
