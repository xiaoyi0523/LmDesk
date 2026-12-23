// 语言包按需加载回归：中文恒等不打包、英文动态加载后才翻译、切换往返。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { t, loadLocale, setLocale, currentLocale } from './index.js'

test('中文：源串直出 + {0} 插值 + 改写条目 + 字面花括号不动', () => {
  assert.equal(currentLocale(), 'zh-CN')
  assert.equal(t('关闭'), '关闭')
  assert.equal(t('已选择: {0} 个', [3]), '已选择: 3 个')
  assert.equal(t('请输入创建时设置的主密码'), '请输入创建时设置的主密码（不是锁屏密码）')
  assert.equal(t('官方邮箱: support@lmdesk.cn'), '官方邮箱: support@lmdesk.cn')
  assert.equal(t('填 JSON 对象，如 {"name":"张三"}'), '填 JSON 对象，如 {"name":"张三"}')
  assert.equal(t('未收录的用户数据 {0}', ['x']), '未收录的用户数据 x')
  assert.equal(t(null), '')
})

test('英文：loadLocale 后翻译与插值，切回中文恢复源串', async () => {
  await loadLocale('en-US')
  assert.equal(await setLocale('en-US'), 'en-US')
  assert.equal(t('关闭'), 'Close')
  assert.match(t('已选择: {0} 个', [3]), /3/)
  assert.equal(t('未收录的用户数据 {0}', ['x']), '未收录的用户数据 x')
  assert.equal(await setLocale('zh-CN'), 'zh-CN')
  assert.equal(t('关闭'), '关闭')
})

test('非法语言回退中文，重复加载复用', async () => {
  assert.equal(await loadLocale('en-US'), 'en-US')
  assert.equal(await setLocale('fr-FR'), 'zh-CN')
})
