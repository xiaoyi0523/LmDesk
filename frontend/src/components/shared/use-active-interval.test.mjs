// node --test src/components/shared/use-active-interval.test.mjs
// P11 纯判定：挂载+激活+可见+开关全真才轮询。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { shouldPoll } from './use-active-interval.js'

test('P11 shouldPoll 真值表', () => {
  const base = { mounted: true, active: true, hidden: false, enabled: true }
  assert.equal(shouldPoll(base), true)
  assert.equal(shouldPoll({ ...base, mounted: false }), false)
  assert.equal(shouldPoll({ ...base, active: false }), false) // KeepAlive 停用页
  assert.equal(shouldPoll({ ...base, hidden: true }), false) // 应用切后台
  assert.equal(shouldPoll({ ...base, enabled: false }), false) // 业务开关关
})
