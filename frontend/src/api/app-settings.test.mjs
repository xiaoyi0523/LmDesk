// node --test src/api/app-settings.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

const { store, events } = installBrowserStubs()
const {
  SETTING_DEFAULTS, appSettings, getAppSetting, settingBool, settingNum,
  setAppSetting, loadAppSettings, settingsLoaded, onSettingsChange, fontStack,
} = await import('./app-settings.js')

test('默认值：键形如 页/分区/名称，关键默认齐全', () => {
  for (const k of Object.keys(SETTING_DEFAULTS))
    assert.match(k, /^[^/]+\/[^/]+\/.+$/, k)
  assert.equal(SETTING_DEFAULTS['general/基本/语言'], 'zh-CN') // 稳定 id（审计四-2）
  assert.equal(SETTING_DEFAULTS['database/查询/单次查询行数上限'], '1000')
  assert.equal(getAppSetting('appearance/界面/整体缩放'), '100%')
  assert.equal(getAppSetting('不存在/的/键'), undefined)
})

test('settingBool / settingNum 容忍字符串形态', () => {
  setAppSetting('general/基本/滚轮缩放', 'true', { persist: false })
  assert.equal(settingBool('general/基本/滚轮缩放'), true)
  setAppSetting('general/基本/滚轮缩放', false, { persist: false })
  assert.equal(settingBool('general/基本/滚轮缩放'), false)
  assert.equal(settingNum('database/查询/单次查询行数上限', 500), 1000)
  setAppSetting('database/查询/单次查询行数上限', '不是数字', { persist: false })
  assert.equal(settingNum('database/查询/单次查询行数上限', 500), 500)
  setAppSetting('database/查询/单次查询行数上限',
    SETTING_DEFAULTS['database/查询/单次查询行数上限'], { persist: false })
})

test('setAppSetting：更新状态、写镜像、通知监听者与事件', () => {
  const seen = []
  const off = onSettingsChange((key) => seen.push(key))
  events.length = 0
  // 旧中文标签写入时归一为稳定 id（审计四-2/18）
  setAppSetting('general/基本/提示消息位置', '左下', { persist: false })
  assert.equal(appSettings['general/基本/提示消息位置'], 'bottom-left')
  const blob = JSON.parse(store.get('lmdesk-settings')).data // 统一存储层信封
  assert.equal(blob['setting:general/基本/提示消息位置'], 'bottom-left')
  assert.deepEqual(seen, ['general/基本/提示消息位置'])
  assert.equal(events.at(-1).type, 'lmdesk:settings-changed')
  assert.equal(events.at(-1).detail.key, 'general/基本/提示消息位置')
  off()
  setAppSetting('general/基本/提示消息位置', 'bottom', { persist: false })
  assert.equal(seen.length, 1)
})

test('锁屏密码绝不进 localStorage 镜像', () => {
  store.set('lmdesk-settings', JSON.stringify({
    'setting:general/锁屏设置/锁屏密码': '旧镜像里的密码',
  }))
  setAppSetting('general/锁屏设置/锁屏密码', '新密码', { persist: false })
  const blob = JSON.parse(store.get('lmdesk-settings')).data // 统一存储层信封
  assert.ok(!('setting:general/锁屏设置/锁屏密码' in blob))
  assert.ok(!JSON.stringify(blob).includes('新密码'))
  delete appSettings['general/锁屏设置/锁屏密码']
})

test('SMTP 密码绝不进 localStorage 镜像，邮件统一配置默认齐全', () => {
  assert.equal(SETTING_DEFAULTS['general/邮件通知/SMTP 端口'], '465')
  assert.equal(SETTING_DEFAULTS['general/邮件通知/加密方式'], 'ssl')
  assert.ok(!('general/邮件通知/SMTP 密码' in SETTING_DEFAULTS))
  setAppSetting('general/邮件通知/SMTP 密码', 'smtp-secret', { persist: false })
  const blob = JSON.parse(store.get('lmdesk-settings')).data // 统一存储层信封
  assert.ok(!('setting:general/邮件通知/SMTP 密码' in blob))
  assert.ok(!JSON.stringify(blob).includes('smtp-secret'))
  delete appSettings['general/邮件通知/SMTP 密码']
})

test('loadAppSettings：镜像覆盖默认，未知键不灌入', async () => {
  store.set('lmdesk-settings', JSON.stringify({
    'setting:general/基本/语言': 'English',
    'setting:未知/分区/键': 'x',
  }))
  await loadAppSettings()
  assert.equal(getAppSetting('general/基本/语言'), 'en-US') // 旧值 English 归一为 id
  assert.ok(!('未知/分区/键' in appSettings))
  assert.equal(settingsLoaded(), true)
  setAppSetting('general/基本/语言', 'zh-CN', { persist: false })
})

test('fontStack：已知字体展开，未知原样，空回退 system-ui', () => {
  assert.match(fontStack('system-ui'), /PingFang SC/)
  assert.match(fontStack('JetBrainsMono'), /JetBrains Mono/)
  assert.equal(fontStack('My Font'), 'My Font')
  assert.equal(fontStack(''), fontStack('system-ui'))
  assert.equal(fontStack(undefined), fontStack('system-ui'))
})
