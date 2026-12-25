// node --test src/api/db-advanced-tab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  advancedTabId, openDbAdvancedTab, getDbAdvancedPayload,
  clearDbAdvancedPayload, setDbAdvancedTabOpener,
} from './db-advanced-tab.js'

test('advancedTabId 按资产区分', () => {
  assert.equal(advancedTabId('a1'), 'db-advanced:a1')
  assert.notEqual(advancedTabId('a1'), advancedTabId('a2'))
})

test('open 登记 payload 并通知 opener，clear 后取不到', () => {
  let opened = null
  setDbAdvancedTabOpener((p) => { opened = p })
  const ok = openDbAdvancedTab({ asset: { id: 'a1', name: '库' }, section: 'builder' })
  assert.equal(ok, true)
  assert.equal(opened.tabId, 'db-advanced:a1')
  assert.equal(getDbAdvancedPayload('db-advanced:a1').section, 'builder')
  clearDbAdvancedPayload('db-advanced:a1')
  assert.equal(getDbAdvancedPayload('db-advanced:a1'), null)
  setDbAdvancedTabOpener(null)
})
