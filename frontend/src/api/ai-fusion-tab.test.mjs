// node --test src/api/ai-fusion-tab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  AI_FUSION_TAB_ID, openAiFusionTab, getAiFusionPayload,
  clearAiFusionPayload, setAiFusionTabOpener,
} from './ai-fusion-tab.js'

test('open 登记 payload 并通知 opener，clear 后取不到', () => {
  let opened = null
  setAiFusionTabOpener((p) => { opened = p })
  const ok = openAiFusionTab({ initialTab: 'incidents' })
  assert.equal(ok, true)
  assert.equal(opened.tabId, AI_FUSION_TAB_ID)
  assert.equal(getAiFusionPayload(AI_FUSION_TAB_ID).initialTab, 'incidents')
  clearAiFusionPayload(AI_FUSION_TAB_ID)
  assert.equal(getAiFusionPayload(AI_FUSION_TAB_ID), null)
  setAiFusionTabOpener(null)
})
