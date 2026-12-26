// node --test src/tab-instances.test.mjs
// P1-6：标签实例代次——切换不换 key、关闭释放、重开不复用。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { stampTabInstance, releaseTabInstance, tabInstanceKey } from './tab-instances.js'
import { classifyVaultState } from './vault-state.js'

test('同一标签重复盖章 key 不变（首页/工作区切换保留实例）', () => {
  const t = stampTabInstance({ assetId: 'a1' })
  const k = tabInstanceKey(t)
  stampTabInstance(t) // 激活/切换时再盖不换代次
  assert.equal(tabInstanceKey(t), k)
})

test('关闭释放后重开同一连接领新代次，不复用已关闭实例', () => {
  const t = stampTabInstance({ assetId: 'a2' })
  const closedKey = tabInstanceKey(t)
  releaseTabInstance(t)
  assert.equal(t.inst, null)
  const reopened = stampTabInstance({ assetId: 'a2' })
  assert.notEqual(tabInstanceKey(reopened), closedKey)
  // 同一对象被重新打开也领新代次
  releaseTabInstance(reopened)
  stampTabInstance(reopened)
  assert.notEqual(tabInstanceKey(reopened), closedKey)
})

test('不同标签代次互不相同', () => {
  const a = stampTabInstance({ assetId: 'x' })
  const b = stampTabInstance({ assetId: 'y' })
  assert.notEqual(tabInstanceKey(a), tabInstanceKey(b))
  assert.ok(tabInstanceKey(a).startsWith('tab:x:'))
})

test('连接库状态分类：未创建/未解锁/读取失败互不混淆', () => {
  assert.equal(classifyVaultState({ listOk: true, statusOk: false }), 'ready')
  assert.equal(classifyVaultState({ listOk: false, statusOk: true, exists: false }), 'create')
  assert.equal(classifyVaultState({ listOk: false, statusOk: true, exists: true }), 'unlock')
  // 列表与状态同时失败 -> 读取失败，绝不进创建流程
  assert.equal(classifyVaultState({ listOk: false, statusOk: false, exists: false }), 'error')
  assert.equal(classifyVaultState({ listOk: false, statusOk: false, exists: true }), 'error')
  assert.equal(classifyVaultState(), 'error')
})
