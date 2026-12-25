import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  loadSkillsState, saveSkillsState, buildSkillsPrompt, activeSkillCount,
  addCustomSkill, removeCustomSkill, CAVEMAN_PROMPTS,
} from './agent-skills.js'

function fakeStorage() {
  const m = new Map()
  return { getItem: k => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) }
}

test('默认全关，不拼指令', () => {
  const s = loadSkillsState(fakeStorage())
  assert.equal(s.cavemanLevel, 'off')
  assert.equal(buildSkillsPrompt(s), '')
  assert.equal(activeSkillCount(s), 0)
})

test('caveman 三档各有指令且强度递增', () => {
  for (const lv of ['lite', 'full', 'ultra']) {
    const p = buildSkillsPrompt({ cavemanLevel: lv, custom: [] })
    assert.ok(p.includes(CAVEMAN_PROMPTS[lv].slice(0, 20)), lv)
    assert.ok(p.includes('先给结论'), lv)
  }
  assert.ok(CAVEMAN_PROMPTS.ultra.includes('压到极致'))
})

test('自定义 skill 增删、开关与重名拦截', () => {
  let { state, error } = addCustomSkill(loadSkillsState(fakeStorage()),
    { name: '只读巡检', prompt: '只查不改。' })
  assert.equal(error, '')
  assert.ok(buildSkillsPrompt(state).includes('只查不改'))
  assert.equal(activeSkillCount(state), 1)
  ;({ state, error } = addCustomSkill(state, { name: 'caveman', prompt: 'x' }))
  assert.equal(error, 'duplicate')
  state.custom[0].enabled = false
  assert.equal(buildSkillsPrompt(state), '')
  state = removeCustomSkill(state, state.custom[0].id)
  assert.equal(state.custom.length, 0)
})

test('状态落盘可恢复，脏数据被清洗', () => {
  const store = fakeStorage()
  saveSkillsState({ cavemanLevel: 'full', custom: [{ name: 'a', prompt: 'b' }, { name: '', prompt: '' }] }, store)
  const s = loadSkillsState(store)
  assert.equal(s.cavemanLevel, 'full')
  assert.equal(s.custom.length, 1)
  assert.equal(loadSkillsState({ getItem: () => '{bad' }).cavemanLevel, 'off')
  assert.equal(loadSkillsState({ getItem: () => '{"cavemanLevel":"max"}' }).cavemanLevel, 'off')
})
