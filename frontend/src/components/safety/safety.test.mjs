import { test } from 'node:test'
import assert from 'node:assert/strict'
import { evaluateWrite, createGrant, defaultProtectionPolicy, targetLabel,
  previewStale, estimatedRowsLabel, previewNeedsReconfirm, confirmSpec,
  maskForExit, defaultPrivacyPolicy, guardSaveMasked, recoveryPlan } from './safety.js'

test('SAFE01 生产默认只读、临时授权到期回收、同名目标可区分', () => {
  const policy = defaultProtectionPolicy()
  assert.equal(evaluateWrite({ env: '生产', policy, assetId: 'a', now: 0 }), 'blocked_readonly')
  assert.equal(evaluateWrite({ env: '测试', policy, assetId: 'b', now: 0 }), 'allowed')
  const grant = createGrant('a', 10, policy, 0)
  assert.equal(evaluateWrite({ env: '生产', policy, grant, assetId: 'a', now: 1000 }), 'allowed_by_grant')
  assert.equal(evaluateWrite({ env: '生产', policy, grant, assetId: 'a', now: 601000 }), 'blocked_grant_expired')
  assert.equal(evaluateWrite({ env: '生产', policy, grant, assetId: 'b', now: 1000 }), 'blocked_readonly')
  assert.equal(evaluateWrite({ env: '生产', explicitReadonly: true, policy, grant, assetId: 'a', now: 1000 }), 'blocked_readonly')
  assert.throws(() => createGrant('a', 999, policy))
  assert.notEqual(targetLabel({ name: '订单库', env: '生产', host: '10.0.0.1' }, 'app'),
    targetLabel({ name: '订单库', env: '测试', host: '10.0.0.2' }, 'app'))
})

test('SAFE02 未知行数不显示零、改筛选失效、超阈值再确认', () => {
  const p = { assetId: 'a', assetName: '订单库', env: '生产', database: 'app', schema: '',
    table: 'orders', changes: [{ field: 'status', before: '待支付', after: '已取消' }],
    deleteCount: 3, estimatedRows: null, filter: 'id>10' }
  assert.equal(estimatedRowsLabel(p), '预计影响行数未知')
  assert.equal(previewNeedsReconfirm(p, defaultProtectionPolicy()), true)
  assert.equal(previewStale(p, { ...p, filter: 'id>20' }), true)
  assert.equal(previewStale(p, { ...p }), false)
  assert.equal(previewNeedsReconfirm({ ...p, estimatedRows: 5000, deleteCount: 0 },
    defaultProtectionPolicy()), true)
})

test('SAFE03 各入口统一确认规格、默认不勾选', () => {
  for (const a of ['sql_write', 'table_edit', 'sync', 'redis_overwrite', 'file_replace',
    'container_delete', 'ai_tool']) {
    const s = confirmSpec(a, '生产', '[生产] 订单库')
    assert.equal(s.defaultChecked, false); assert.equal(s.cancelMeansNoWrite, true)
  }
  assert.equal(confirmSpec('container_delete', '生产', 'x').requireTypedConfirm, true)
})

test('SAFE05 四出口脱敏与保存拦截', () => {
  const policy = defaultPrivacyPolicy()
  // 屏幕默认关：用户看自己的数据不脱敏；显式开启才掩码
  assert.equal(policy.screen, false)
  assert.equal(maskForExit('phone', '13812345678', 'screen', policy), '13812345678')
  assert.equal(maskForExit('phone', '13812345678', 'screen', { ...policy, screen: true }), '***')
  assert.equal(maskForExit('phone', '13812345678', 'copy', policy), '***')
  assert.equal(maskForExit('phone', '13812345678', 'ai', policy), '***')
  assert.equal(maskForExit('phone', '13812345678', 'export', policy), '***')
  assert.throws(() => guardSaveMasked('phone', '13812345678', '138****5678'))
})

test('SAFE06 恢复冲突与不支持回滚', () => {
  const snap = [{ primaryKey: { id: '1' }, values: { status: '待支付' } }]
  assert.equal(recoveryPlan('snapshot_restore', snap, { status: '已取消' }, { status: '已取消' }).canRestore, true)
  const c = recoveryPlan('snapshot_restore', snap, { status: '已取消' }, { status: '已退款' })
  assert.equal(c.canRestore, false); assert.deepEqual(c.conflicts, ['status'])
  assert.equal(recoveryPlan('unsupported', snap, {}, {}).canRestore, false)
})
