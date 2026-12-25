import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mockFusionCall } from './ai-fusion.js'
import { mockWorkerCall } from './worker.js'

test('融合中心模拟总览/事故带标注', async () => {
  const ov = await mockFusionCall('ai_fusion_overview')
  assert.equal(ov.incidents.open, 3)
  assert.ok(ov.availability_notes[0].includes('模拟'))
  const list = await mockFusionCall('ai_fusion_incident_list')
  assert.ok(list.incidents.length >= 3)
  assert.ok(list.incidents[0].evidence_refs.length)
})

test('融合中心模拟诊断/运行/知识/模型', async () => {
  const diag = await mockFusionCall('ai_fusion_diagnose', { context: null })
  assert.ok(diag.diagnosis.facts.length)
  assert.ok(diag.evidence.length)
  const runs = await mockFusionCall('ai_fusion_run_list', { limit: 50 })
  assert.ok(runs.items.length >= 2)
  const kb = await mockFusionCall('ai_fusion_knowledge_search', { query: 'Redis' })
  assert.equal(kb.items.length, 1)
  const added = await mockFusionCall('ai_fusion_knowledge_add',
    { entry: { title: '新条目', body: '正文', tags: [] } })
  assert.ok(added.id.startsWith('kb-mock-'))
  const console_ = await mockFusionCall('ai_fusion_model_console')
  assert.equal(console_.models.length, 2)
  assert.ok(console_.models_note.includes('模拟'))
})

test('融合中心模拟计划校验/执行不真执行', async () => {
  const v = await mockFusionCall('ai_fusion_plan_validate',
    { proposal: { steps: [{ side_effect: 'write' }] } })
  assert.equal(v.valid, true)
  assert.equal(v.requires_approval, true)
  const ex = await mockFusionCall('ai_fusion_plan_execute',
    { runId: 'run-mock-2', confirmedStepIds: ['step-2'] })
  assert.equal(ex.mock, true)
  assert.deepEqual(ex.executed_steps, [])
  assert.equal(await mockFusionCall('unknown_cmd'), null)
})

test('Worker 模拟状态/结果/授权流转', async () => {
  const st = await mockWorkerCall('worker_status')
  assert.ok(st.tasks.length >= 3)
  assert.ok(st.install.installed)
  const res = await mockWorkerCall('worker_results')
  assert.ok(res.results.length >= 3)
  const auth = await mockWorkerCall('worker_authorize',
    { taskId: 'task-disk-clean', expiresDays: 30 })
  assert.ok(auth.expires_at_ms > Date.now())
  const plan = await mockWorkerCall('worker_remote_plan', {})
  assert.ok(plan.steps.length)
  assert.ok(plan.deploy_note.includes('模拟'))
})
