import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildContext, contextLines, normalizeOverview, normalizeIncident,
  normalizeRun, normalizeDiagnosis, normalizeKnowledge,
  normalizeModelConsole, normalizePlanValidation, FUSION_COMMANDS,
} from './ai-fusion.js'
import { FUSION_MODULES, FUSION_GROUPS, pickAssetForModule }
  from '../components/ai-fusion/modules.js'

test('契约命令清单完整', () => {
  assert.deepEqual(FUSION_COMMANDS, [
    'ai_fusion_overview', 'ai_fusion_run_create', 'ai_fusion_run_list',
    'ai_fusion_run_get', 'ai_fusion_incident_list',
    'ai_fusion_knowledge_search', 'ai_fusion_knowledge_add',
    'ai_fusion_model_console', 'ai_fusion_diagnose',
    'ai_fusion_plan_validate'])
})

test('类型化上下文带 asset_id/selection/scene 且默认只读', () => {
  const ctx = buildContext({ scene: 'sql-optimize',
    asset: { id: 42, name: '订单库', type: 'MySQL' },
    selection: { table: 'orders' }, evidenceRefs: ['ev-1'] })
  assert.equal(ctx.asset_id, '42')
  assert.equal(ctx.scene, 'sql-optimize')
  assert.deepEqual(ctx.selection, { table: 'orders' })
  assert.equal(ctx.consent.allow_write, false)
  const lines = contextLines(ctx)
  assert.match(lines, /asset_id: 42/)
  assert.match(lines, /scene: sql-optimize/)
})

test('早报归一容错 snake/camel 与空数据', () => {
  const o = normalizeOverview({ generated_at_ms: 1, headline: 'h',
    attention: [{ id: 'a', title: 't', asset_id: 7 }],
    stats: { incidents_open: 2, nested: { x: 1 } } })
  assert.equal(o.attention[0].assetId, 7)
  assert.deepEqual(o.stats, [{ key: 'incidents_open', value: 2 }])
  const empty = normalizeOverview({})
  assert.deepEqual(empty.attention, [])
  assert.equal(empty.headline, '')
})

test('事故/运行/诊断归一保留时间线与证据', () => {
  const inc = normalizeIncident({ id: 'i1', title: '慢',
    timeline: [{ ts_ms: 5, title: '告警' }],
    evidence: [{ id: 'ev1', title: '慢查询' }, 'ev2'] })
  assert.equal(inc.timeline[0].tsMs, 5)
  assert.equal(inc.evidence[1].id, 'ev2')
  const run = normalizeRun({ run_id: 'r1', status: 'completed',
    steps: [{ title: '采集', status: 'ok' }] })
  assert.equal(run.id, 'r1')
  assert.equal(run.steps[0].title, '采集')
  const d = normalizeDiagnosis({ summary: 's', facts: ['f'],
    hypotheses: [{ title: 'h' }], recommendations: ['r'] })
  assert.deepEqual(d.hypotheses, ['h'])
})

test('知识库/模型控制台/计划校验归一', () => {
  assert.equal(normalizeKnowledge({ items: [{ id: 'k', title: 't' }] })[0].id, 'k')
  const mc = normalizeModelConsole({ models: [{ name: 'm', enabled: true }],
    usage: { tokens: 10 }, data_scope: ['只读'], privacy: { redact: true } })
  assert.equal(mc.models[0].enabled, true)
  assert.deepEqual(mc.dataScope, ['只读'])
  assert.match(mc.privacy[0], /redact/)
  const pv = normalizePlanValidation({ valid: false, errors: ['缺目标'] })
  assert.equal(pv.valid, false)
  assert.deepEqual(pv.errors, ['缺目标'])
})

test('34 项模块目录：编号连续、分组齐全、每项有入口', () => {
  assert.equal(FUSION_MODULES.length, 34)
  assert.deepEqual(FUSION_MODULES.map(m => m.no),
    Array.from({ length: 34 }, (_, i) => i + 1))
  assert.deepEqual(FUSION_GROUPS.map(g => g.key),
    ['home', 'db', 'host', 'file', 'docker', 'disk', 'auto', 'eco'])
  for (const m of FUSION_MODULES) {
    assert.ok(FUSION_GROUPS.some(g => g.key === m.group), m.title)
    assert.ok(m.jump || m.ask, m.title)
    assert.ok(m.ask && m.scene && m.icon, m.title)
  }
  const counts = Object.fromEntries(FUSION_GROUPS.map(g =>
    [g.key, FUSION_MODULES.filter(m => m.group === g.key).length]))
  assert.deepEqual(counts,
    { home: 4, db: 9, host: 3, file: 2, docker: 3, disk: 4, auto: 4, eco: 5 })
})

test('模块目标连接按类型匹配，优先已选', () => {
  const assets = [{ id: 1, type: 'SSH', name: '机' },
    { id: 2, type: 'MySQL', name: '库' }]
  const sql = FUSION_MODULES.find(m => m.no === 7)
  assert.equal(pickAssetForModule(sql, assets, assets[0]).id, 2)
  assert.equal(pickAssetForModule(sql, assets, assets[1]).id, 2)
  const docker = FUSION_MODULES.find(m => m.no === 19)
  assert.equal(pickAssetForModule(docker, assets, null), null)
})
