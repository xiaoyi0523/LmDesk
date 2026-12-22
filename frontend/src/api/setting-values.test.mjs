// 设置枚举稳定 id（审计四-2/18）：中文标签/英文译文/旧值都归一为 id
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { normalizeSettingValue, autoLockMinutes, autoLockId } from './setting-values.js'

test('自动锁屏：译文不再当值，English 下同样生效', () => {
  assert.equal(normalizeSettingValue('general/锁屏设置/自动锁屏', '5 分钟'), '5')
  assert.equal(normalizeSettingValue('general/锁屏设置/自动锁屏', '5 minutes'), '5')
  assert.equal(normalizeSettingValue('general/锁屏设置/自动锁屏', '1 小时'), '60')
  assert.equal(normalizeSettingValue('general/锁屏设置/自动锁屏', '关闭'), 'off')
  assert.equal(autoLockMinutes('15'), 15)
  assert.equal(autoLockMinutes('off'), 0)
  assert.equal(autoLockId(30), '30')
  assert.equal(autoLockId(0), 'off')
})

test('语言/通道/密度/布局/列/隔离级别归一', () => {
  assert.equal(normalizeSettingValue('general/基本/语言', 'English'), 'en-US')
  assert.equal(normalizeSettingValue('general/基本/语言', '简体中文'), 'zh-CN')
  assert.equal(normalizeSettingValue('general/基本/更新通道', '测试通道'), 'beta')
  assert.equal(normalizeSettingValue('general/基本/更新通道', 'Beta'), 'beta')
  assert.equal(normalizeSettingValue('appearance/界面/连接列表密度', '紧凑'), 'compact')
  assert.equal(normalizeSettingValue(
    'appearance-terminal/文件列表显示/文件列表布局', '上下布局'), 'bottom')
  assert.equal(normalizeSettingValue(
    'appearance-terminal/文件列表显示/远程文件显示列', '名称,大小'), 'name,size')
  assert.equal(normalizeSettingValue(
    'database/连接/默认事务隔离级别', '读已提交'), 'read-committed')
})

test('未知值返回 undefined（调用方回退默认）', () => {
  assert.equal(normalizeSettingValue('general/基本/语言', 'Français'), undefined)
  assert.equal(normalizeSettingValue('不存在/的/键', 'x'), 'x')
})
