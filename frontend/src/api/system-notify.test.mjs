// 系统通知判定回归：总开关/分类/勿扰/前台/去重与 urgent 穿透。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { appSettings, SETTING_DEFAULTS } from './app-settings.js'
import { notifyDecision, quietActive, _resetNotifyDedupe,
  notifyProhibited, setNotifyProhibited,
  normalizeNotifyPermission } from './system-notify.js'

const reset = () => {
  Object.assign(appSettings, SETTING_DEFAULTS)
  _resetNotifyDedupe()
}
const at = (h, m = 0) => new Date(2026, 11, 25, h, m)

test('默认开：不在前台可发，分类关/总关不发', () => {
  reset()
  assert.equal(notifyDecision({ category: 'alert', now: at(12) }).send, true)
  appSettings['general/系统通知/告警'] = false
  assert.equal(notifyDecision({ category: 'alert', now: at(12) }).reason,
    'category-off')
  assert.equal(notifyDecision({ category: 'backup', now: at(12) }).send, true)
  appSettings['general/系统通知/启用系统通知'] = false
  assert.equal(notifyDecision({ category: 'backup', now: at(12) }).reason,
    'master-off')
})

test('勿扰时段跨夜：普通抑制、urgent 穿透', () => {
  reset()
  assert.equal(quietActive(at(23, 30)), true)
  assert.equal(quietActive(at(3)), true)
  assert.equal(quietActive(at(12)), false)
  assert.equal(notifyDecision({ category: 'transfer', now: at(1) }).reason,
    'quiet')
  assert.equal(notifyDecision({ category: 'alert', level: 'urgent',
    now: at(1) }).send, true)
  appSettings['general/基本/安静时段'] = false
  assert.equal(quietActive(at(1)), false)
})

test('窗口在前台只用 toast，urgent 除外；关该项则照发', () => {
  reset()
  assert.equal(notifyDecision({ category: 'update', focused: true,
    now: at(12) }).reason, 'focused')
  assert.equal(notifyDecision({ category: 'alert', level: 'urgent',
    focused: true, now: at(12) }).send, true)
  appSettings['general/系统通知/仅窗口不在前台时'] = false
  assert.equal(notifyDecision({ category: 'update', focused: true,
    now: at(12) }).send, true)
})

test('禁止系统通知：一键禁止全部、时长到期自动恢复', () => {
  reset()
  setNotifyProhibited(true, 'manual', at(12))
  assert.equal(notifyProhibited(at(12)), true)
  assert.equal(notifyDecision({ category: 'alert', level: 'urgent',
    now: at(12) }).reason, 'prohibited')
  setNotifyProhibited(true, '1h', at(12))
  assert.equal(notifyProhibited(at(12, 59)), true)
  assert.equal(notifyProhibited(at(13, 1)), false)
  assert.equal(notifyDecision({ category: 'alert', now: at(13, 1) }).send,
    true)
  setNotifyProhibited(true, 'today', at(12))
  assert.equal(notifyProhibited(at(23, 59)), true)
  setNotifyProhibited(false)
  assert.equal(notifyProhibited(at(12)), false)
})

test('权限结果归一：带 openedSettings 与旧字符串形态', () => {
  assert.deepEqual(
    normalizeNotifyPermission({ permission: 'denied', openedSettings: true }),
    { permission: 'denied', openedSettings: true })
  assert.deepEqual(normalizeNotifyPermission('granted'),
    { permission: 'granted', openedSettings: false })
  assert.deepEqual(normalizeNotifyPermission(null),
    { permission: 'unknown', openedSettings: false })
})
