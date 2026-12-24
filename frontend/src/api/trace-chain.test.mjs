import { test } from 'node:test'
import assert from 'node:assert/strict'
import { normalizeTrace, traceFromIncident, traceFromRun, mergeTrace,
  traceLinks, chainSteps, attachTraceToDraft, tracePromptSuffix,
  revisionLabel } from './trace-chain.js'

const incident = { id: 'r1|ssh:a1|cpu', rule_id: 'r1', ssh_asset_id: 'a1',
  source_id: 'ssh:a1', source_name: '生产机', rule_revision: '3' }

test('trace 归一化剔空字段、无有效字段返回 null', () => {
  assert.equal(normalizeTrace({}), null)
  assert.equal(normalizeTrace(null), null)
  assert.deepEqual(normalizeTrace({ run_id: 42, assetId: '' }),
    { runId: '42' })
})

test('告警 trace 带 incident/rule/asset/revision', () => {
  const t = traceFromIncident(incident)
  assert.equal(t.incidentId, 'r1|ssh:a1|cpu')
  assert.equal(t.assetId, 'a1')
  assert.equal(revisionLabel(t), 'rev 3')
  assert.equal(revisionLabel({}), '')
})

test('traceLinks 只生成 id 真实存在的回溯链接且意图可派发', () => {
  const links = traceLinks(traceFromIncident(incident))
  const keys = links.map((l) => l.key)
  assert.deepEqual(keys, ['asset', 'monitor', 'incident'])
  assert.equal(links[0].intent.kind, 'open-conn')
  assert.equal(links[0].intent.target.assetId, 'a1')
  assert.equal(links[2].intent.payload.highlightIncident, incident.id)
  assert.deepEqual(traceLinks(null), [])
  assert.deepEqual(traceLinks({ origin: 'ai' }), [])
})

test('运行 trace 链接点回原始 run 并展示 revision', () => {
  const t = traceFromRun({ id: 'run-9', task_id: 't1', task_name: '巡检',
    revision: 'abc123', asset_id: 'a1' })
  const [run] = traceLinks(t)
  assert.equal(run.key, 'run')
  assert.equal(run.intent.kind, 'open-run')
  assert.equal(run.intent.target.runId, 'run-9')
  assert.match(run.detail, /rev abc123/)
})

test('mergeTrace 后段更新 runId、保留 incidentId', () => {
  const merged = mergeTrace(traceFromIncident(incident),
    traceFromRun({ id: 'run-1', task_id: 't1' }))
  assert.equal(merged.incidentId, incident.id)
  assert.equal(merged.runId, 'run-1')
})

test('chainSteps 五步齐全、未走完步如实 done=false', () => {
  const steps = chainSteps({ incident,
    draft: { id: 't1', name: '巡检草稿', revision: '2' } })
  assert.deepEqual(steps.map((s) => s.key),
    ['alert', 'diagnosis', 'ai', 'draft', 'run'])
  assert.equal(steps[0].done, true)
  assert.equal(steps[1].done, false)
  assert.equal(steps[3].done, true)
  assert.equal(steps[3].trace.incidentId, incident.id)
  assert.equal(steps[3].revision, 'rev 2')
  assert.equal(steps[4].done, false)
})

test('草稿钉 trace 不改原对象；AI 后缀带来源引用', () => {
  const draft = { name: 'x', enabled: false }
  const out = attachTraceToDraft(draft, traceFromIncident(incident))
  assert.equal(draft.trace, undefined)
  assert.equal(out.trace.incidentId, incident.id)
  assert.match(tracePromptSuffix(out.trace), /来源引用：告警/)
  assert.equal(tracePromptSuffix(null), '')
})
