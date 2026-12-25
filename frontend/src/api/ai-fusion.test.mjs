import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildContext, buildProposal, contextLines, normalizeOverview,
  normalizeIncident, normalizeIncidentList, normalizeRun, normalizeDiagnosis,
  normalizeKnowledge, normalizeModelConsole, normalizePlanValidation,
  FUSION_COMMANDS, makeExcerpt, sanitizeEvidenceRefs, normalizeEvidence,
  requestSourceLocate, consumeSourceLocate,
} from './ai-fusion.js'
import { FUSION_MODULES, FUSION_GROUPS, pickAssetForModule }
  from '../components/ai-fusion/modules.js'

// 以下夹具按后端真实 JSON 形状写（crates/lm-ai orchestrator DTO +
// src-tauri ai_fusion 命令返回），不是前端臆测形状。

test('契约命令清单完整', () => {
  assert.deepEqual(FUSION_COMMANDS, [
    'ai_fusion_overview', 'ai_fusion_run_create', 'ai_fusion_run_list',
    'ai_fusion_run_get', 'ai_fusion_incident_list',
    'ai_fusion_knowledge_search', 'ai_fusion_knowledge_add',
    'ai_fusion_model_console', 'ai_fusion_diagnose',
    'ai_fusion_plan_validate', 'ai_fusion_plan_execute'])
})

test('buildContext 产出后端 ContextEnvelope 形状', () => {
  const ctx = buildContext({ scene: 'sql',
    asset: { id: 42, name: '订单库', type: 'MySQL' },
    selection: { table: 'orders', incident_id: 'inc-1' },
    evidenceRefs: ['ev-1'] })
  assert.equal(ctx.version, 1)
  assert.deepEqual(ctx.asset_ids, ['42'])
  assert.equal('asset_id' in ctx, false)
  // selection 只留后端结构体字段，incident_id 进 evidence_refs
  assert.deepEqual(ctx.selection, { table: 'orders' })
  // A03：evidence_refs 只保留类型化引用，裸 id/自由文本丢弃
  assert.deepEqual(ctx.evidence_refs, ['incident:inc-1'])
  assert.deepEqual(ctx.consent, { scope: 'read_only', allow_write: false,
    allow_model: true, data_scope: 'evidence' })
  assert.deepEqual(ctx.time_range, { from_ms: 0, to_ms: 0 })
  const lines = contextLines(ctx, { name: '订单库', type: 'MySQL' })
  assert.match(lines, /asset_ids: 42/)
  assert.match(lines, /incident:inc-1/)
  // 无选中时 selection 是空对象而不是 null；非法 scope 回退 read_only
  const bare = buildContext({ scope: 'read', selection: null })
  assert.deepEqual(bare.selection, {})
  assert.deepEqual(bare.asset_ids, [])
  assert.equal(bare.consent.scope, 'read_only')
  // read_only 不允许 allow_write（后端 validate 会拒绝）
  assert.equal(buildContext({ allowWrite: true }).consent.allow_write, false)
  assert.equal(buildContext({ scope: 'propose', allowWrite: true })
    .consent.allow_write, true)
})

const BACKEND_INCIDENT = {
  id: 'inc-1', fingerprint: 'fnv1a64:abc', scene: 'incident',
  asset_id: '42', asset_name: '订单库', severity: 'high',
  title: '订单库离线', detail: 'health offline', sources: ['health', 'feed'],
  evidence_refs: ['ev-health-42'], first_seen_ms: 1000, last_seen_ms: 2000,
  count: 3, status: 'open', cooldown_until_ms: 3000,
}

test('normalizeOverview 读后端 incidents/runs_by_status/budget/scenes', () => {
  const o = normalizeOverview({
    generated_at_ms: 5000,
    incidents: { open: 2, critical: 1, raw_events_24h: 10,
      deduplicated_24h: 8, top: [BACKEND_INCIDENT] },
    runs_by_status: [{ status: 'completed', count: 4 },
      { status: 'failed', count: 1 }],
    knowledge_count: 7, models_configured: 2,
    budget: { daily_token_limit: 2000000, per_run_token_limit: 200000,
      used_today: 5000, window_day: '2026-12-25' },
    scenes: [{ scene: 'incident', tool_count: 6 }],
    tool_catalog_count: 36,
    availability_notes: ['连接库未解锁'],
  })
  assert.equal(o.hasData, true)
  assert.match(o.headline, /2 起未关闭事故/)
  assert.match(o.headline, /严重 1 起/)
  assert.equal(o.incidents.top[0].assetId, '42')
  assert.equal(o.incidents.top[0].count, 3)
  assert.deepEqual(o.runsByStatus,
    [{ status: 'completed', count: 4 }, { status: 'failed', count: 1 }])
  assert.equal(o.budget.remainingToday, 1995000)
  assert.deepEqual(o.scenes, [{ scene: 'incident', toolCount: 6 }])
  assert.deepEqual(o.availabilityNotes, ['连接库未解锁'])
  const empty = normalizeOverview({})
  assert.equal(empty.hasData, false)
  assert.equal(empty.headline, '')
  assert.deepEqual(empty.incidents.top, [])
})

test('normalizeIncident/List 读后端 Incident 与列表信封', () => {
  const inc = normalizeIncident(BACKEND_INCIDENT)
  assert.equal(inc.state, 'open')
  assert.equal(inc.startedAtMs, 1000)
  assert.equal(inc.updatedAtMs, 2000)
  assert.deepEqual(inc.sources, ['health', 'feed'])
  assert.deepEqual(inc.evidenceRefs, ['ev-health-42'])
  assert.equal(inc.evidence[0].isRefOnly, true)
  const list = normalizeIncidentList({ incidents: [BACKEND_INCIDENT],
    raw_events: 10, deduplicated: 8, cooldown_ms: 21600000,
    availability_notes: ['feed 不可用'], generated_at_ms: 5000 })
  assert.equal(list.items.length, 1)
  assert.equal(list.deduplicated, 8)
  assert.deepEqual(list.availabilityNotes, ['feed 不可用'])
})

const BACKEND_RUN = {
  id: 'run-1', title: 'incident 诊断',
  context: { version: 1, context_id: 'ctx-1', scene: 'incident',
    project_id: '', asset_ids: ['42'], environment: 'prod',
    selection: { table: 'orders' }, time_range: { from_ms: 0, to_ms: 0 },
    evidence_refs: ['incident:inc-1'],
    consent: { scope: 'read_only', allow_write: false, allow_model: true,
      data_scope: 'evidence' },
    snapshot_revision: '', created_at_ms: 1000 },
  status: 'completed', created_at_ms: 1000, updated_at_ms: 2000,
  events: [
    { seq: 1, run_id: 'run-1', ts_ms: 1000, kind: 'created',
      status: 'queued', message: 'run 已创建', payload: null },
    { seq: 2, run_id: 'run-1', ts_ms: 1500, kind: 'evidence',
      status: 'collecting', message: '采集证据 2 条',
      payload: { missing: ['没有健康检测记录'] } },
  ],
  evidence: [{
    id: 'ev-health-42', source: 'health', kind: 'offline', asset_id: '42',
    title: '资产离线', detail: 'status=offline', collected_at_ms: 1200,
    status: 'ok', hash: 'fnv1a64:x', redaction_level: 'redacted',
    ttl_ms: 0, jump_ref: '42',
  }],
  diagnosis: null, proposal: null,
  summary: { run_id: 'run-1', status: 'completed', started_at_ms: 1000,
    finished_at_ms: 2000, diagnosis_id: 'diag-1', proposal_id: '',
    evidence_count: 1, verifications: [], summary: '发现 1 条异常证据',
    remaining_risks: ['没有健康检测记录'] },
  next_seq: 3,
}

test('normalizeRun 读 context.scene/asset_ids，summary 对象不拼 [object Object]', () => {
  const run = normalizeRun(BACKEND_RUN)
  assert.equal(run.scene, 'incident')
  assert.deepEqual(run.assetIds, ['42'])
  assert.equal(run.assetId, '42')
  assert.equal(run.summary, '发现 1 条异常证据')
  assert.deepEqual(run.summaryInfo.remainingRisks, ['没有健康检测记录'])
  assert.equal(run.steps[1].title, '采集证据 2 条')
  assert.equal(run.steps[1].detail, '没有健康检测记录')
  assert.equal(run.evidence[0].jumpRef, '42')
  assert.equal(run.evidence[0].source, 'health')
  // ai_fusion_run_get 信封 {run, incremental_events} 解包
  const got = normalizeRun({ run: BACKEND_RUN,
    incremental_events: [BACKEND_RUN.events[1]] })
  assert.equal(got.id, 'run-1')
  assert.equal(got.incrementalEvents.length, 1)
  assert.equal(got.incrementalEvents[0].seq, 2)
  const noIncremental = normalizeRun({ run: BACKEND_RUN,
    incremental_events: null })
  assert.equal(noIncremental.incrementalEvents, null)
})

test('normalizeDiagnosis 读 {run,diagnosis,evidence,outbound_preview,…} 信封', () => {
  const d = normalizeDiagnosis({
    run: BACKEND_RUN,
    diagnosis: {
      id: 'diag-1', context_id: 'ctx-1', summary: '订单库离线',
      facts: [{ text: '1 个资产离线', evidence_ids: ['ev-health-42'] }],
      hypotheses: [{ text: '可能与变更有关', evidence_ids: ['ev-health-42'],
        verification: '核对变更审计' }],
      recommendations: [{ id: 'rec-health', title: '分层诊断',
        rationale: '区分网络与鉴权', evidence_ids: ['ev-health-42'],
        risk: 'low', action_kind: 'inspect' }],
      missing_evidence: ['没有健康检测记录'], severity: 'high',
      generated_by: 'rule', model_id: '', created_at_ms: 2000,
    },
    evidence: BACKEND_RUN.evidence,
    routing: { tier: 'rule', reason: '未配置可用模型，规则兜底',
      max_output_tokens: 0, timeout_ms: 0, model_id: '' },
    outbound_preview: { text: '[ev-health-42] 资产离线', original_bytes: 100,
      sent_bytes: 90, truncated: false,
      redactions: [{ kind: 'email', count: 1 }],
      data_scope: 'evidence', destination: 'rule' },
    usage: null, fallback_reason: '未配置可用模型，规则兜底',
    tools: [{ name: 'asset_health', description: '健康', scenes: ['incident'],
      side_effect: 'read', requires_approval: false }],
  })
  assert.equal(d.runId, 'run-1')
  assert.equal(d.summary, '订单库离线')
  assert.equal(d.severity, 'high')
  assert.deepEqual(d.facts, [{ text: '1 个资产离线',
    evidenceIds: ['ev-health-42'] }])
  assert.equal(d.hypotheses[0].verification, '核对变更审计')
  assert.equal(d.recommendations[0].actionKind, 'inspect')
  assert.deepEqual(d.missingEvidence, ['没有健康检测记录'])
  assert.deepEqual(d.missing, d.missingEvidence)
  assert.equal(d.isFallback, true)
  assert.equal(d.fallbackReason, '未配置可用模型，规则兜底')
  assert.equal(d.evidence[0].status, 'ok')
  assert.equal(d.evidence[0].collectedAtMs, 1200)
  assert.equal(d.outboundPreview.destination, 'rule')
  assert.deepEqual(d.outboundPreview.redactions, [{ kind: 'email', count: 1 }])
  assert.equal(d.routing.tier, 'rule')
  assert.equal(d.usage, null)
  assert.equal(d.tools[0].name, 'asset_health')
})

test('normalizeKnowledge 读 body 而非 content', () => {
  const items = normalizeKnowledge([{
    id: 'kb-1', title: '慢查询处理', body: '先看执行计划', tags: ['mysql'],
    project_id: '', environment: 'prod', source: 'runbook',
    source_ref: 'asset:42', version: 2, verified: true,
    created_at_ms: 1000, updated_at_ms: 2000, expires_at_ms: 0,
  }])
  assert.equal(items[0].body, '先看执行计划')
  assert.equal(items[0].content, '先看执行计划')
  assert.equal(items[0].verified, true)
  assert.equal(items[0].sourceRef, 'asset:42')
})

test('normalizeModelConsole 读 routing/budget/outbound_policy/usage', () => {
  const mc = normalizeModelConsole({
    models: [{ id: 'm1', name: '主力', base_url: 'https://api.example.com',
      model: 'gpt-x', temperature: null, max_tokens: null, stream: true,
      has_api_key: true, context_window: 128000,
      custom_header_names: [], proxy_set: false, proxy_display: '' }],
    models_note: '',
    routing: [{ task_kind: 'diagnose', complexity: 80, evidence_count: 20,
      tier: 'strong', reason: '复杂推理走强模型', max_output_tokens: 4096,
      timeout_ms: 120000, model_id: 'm1' }],
    budget: { daily_token_limit: 2000000, per_run_token_limit: 200000,
      used_today: 5000, window_day: '2026-12-25' },
    budget_window: 'UTC 自然日',
    usage: { today_tokens: 5000, today_calls: 3,
      today_by_model: [{ model_id: 'm1', tokens: 5000, calls: 3 }],
      last_7d_tokens: 20000, last_7d_calls: 9 },
    outbound_policy: { redaction: '密钥键值/IPv4/邮箱',
      max_bytes: 32768, secret_policy: '秘密只以引用出现，永不发送模型',
      preview_command: 'ai_fusion_outbound_preview' },
    tool_catalog_count: 36, scenes: ['incident', 'sql'],
  })
  assert.equal(mc.models[0].hasApiKey, true)
  assert.equal(mc.models[0].provider, 'https://api.example.com')
  assert.equal(mc.routing[0].tier, 'strong')
  assert.equal(mc.routing[0].modelId, 'm1')
  assert.equal(mc.budget.remainingToday, 1995000)
  assert.equal(mc.usage.todayTokens, 5000)
  assert.equal(mc.usage.todayByModel[0].calls, 3)
  assert.ok(mc.usageRows.some(r => r.key === '今日剩余' && r.value === 1995000))
  assert.equal(mc.outboundPolicy.maxBytes, 32768)
  assert.ok(mc.privacy.some(x => x.includes('秘密只以引用')))
  assert.ok(mc.dataScope.some(x => x.includes('32768')))
})

test('buildProposal 把计划文本组装成后端 Proposal 结构', () => {
  const ctx = buildContext({ scene: 'docker', assetIds: ['a1'],
    scope: 'propose' })
  // Proposal 形状原样归一，asset_id 缺失时用上下文首个资产绑定
  const p = buildProposal({ title: '检查容器', steps: [{
    title: '健康快照', tool: 'docker_health_snapshot', resource_id: 'c1',
    params: { container_id: 'c1' }, side_effect: 'read',
    verification: { kind: 'manual', description: '确认健康状态' } }] },
  '', ctx)
  assert.equal(p.title, '检查容器')
  assert.equal(p.status, 'draft')
  assert.equal(p.steps[0].id, 'step-1')
  assert.equal(p.steps[0].asset_id, 'a1')
  assert.equal(p.steps[0].verification.description, '确认健康状态')
  // 通用 {scene,steps:[{action,args}]} 形状
  const generic = buildProposal({ scene: 'docker',
    steps: [{ action: '重启容器', args: { name: 'web' },
      side_effect: 'write', rollback: '恢复旧镜像' }] }, '', ctx)
  assert.equal(generic.steps[0].title, '重启容器')
  assert.deepEqual(generic.steps[0].params, { name: 'web' })
  assert.equal(generic.steps[0].rollback, '恢复旧镜像')
  // 纯文本逐行一步，只读 + 人工验证，不臆造工具
  const text = buildProposal(null, '检查磁盘\n清理日志', ctx)
  assert.equal(text.steps.length, 2)
  assert.equal(text.steps[1].title, '清理日志')
  assert.equal(text.steps[0].tool, '')
  assert.equal(text.steps[0].side_effect, 'read')
  assert.equal(text.steps[0].verification.kind, 'manual')
  // planText 是 JSON 字符串时也能解析
  const fromText = buildProposal(null,
    JSON.stringify({ title: 't', steps: [{ title: 's' }] }), ctx)
  assert.equal(fromText.title, 't')
  assert.equal(fromText.steps.length, 1)
})

test('normalizePlanValidation 读 {valid,issues,warnings,requires_approval}', () => {
  const pv = normalizePlanValidation({ valid: false,
    issues: ['计划没有步骤'], warnings: ['步骤 step-1 参数哈希已冻结绑定'],
    requires_approval: true, max_risk: 'high',
    proposal: { id: 'proposal-1', steps: [] } })
  assert.equal(pv.valid, false)
  assert.deepEqual(pv.errors, ['计划没有步骤'])
  assert.equal(pv.requiresApproval, true)
  assert.equal(pv.maxRisk, 'high')
  assert.equal(pv.proposal.id, 'proposal-1')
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

test('A03 选区字符串按摘录截断，错误摘要不进 evidence_refs', () => {
  const longSql = 'SELECT ' + 'x'.repeat(5000)
  const ctx = buildContext({ scene: 'sql', selection: longSql,
    evidenceRefs: ['报错: syntax error near SELECT', 'task:t-1'] })
  assert.equal(ctx.selection.excerpt.length, 2000)
  assert.equal(ctx.selection.excerpt_kind, 'sql')
  assert.deepEqual(ctx.evidence_refs, ['task:t-1'])
  assert.equal(makeExcerpt('  '), null)
  assert.deepEqual(sanitizeEvidenceRefs(['a:1', '自由 文本', 'b:2', 'a:1']),
    ['a:1', 'b:2'])
  // 历史范围传递（A03 入口不再缺 timeRange）
  const ranged = buildContext({ timeRange: { fromMs: 1000, toMs: 2000 },
    allowModel: false })
  assert.deepEqual(ranged.time_range, { from_ms: 1000, to_ms: 2000 })
  assert.equal(ranged.consent.allow_model, false)
  assert.match(contextLines(ranged), /time_range_ms: 1000\.\.2000/)
})

test('A01/A02/A04 证据三时间、源引用与覆盖率归一化', () => {
  const e = normalizeEvidence({
    id: 'ev-audit-log123', source: 'audit', kind: 'failure',
    asset_id: 'a1', title: '失败', detail: 'd',
    event_at_ms: 1000, sampled_at_ms: 0, collected_at_ms: 9000,
    time_kind: 'historical', status: 'ok',
    source_ref: { source: 'audit', id: 'log123', asset_id: 'a1', at_ms: 1000 },
    jump_ref: 'log123',
  })
  assert.equal(e.eventAtMs, 1000)
  assert.equal(e.collectedAtMs, 9000)
  assert.equal(e.timeKind, 'historical')
  assert.deepEqual(e.sourceRef,
    { source: 'audit', id: 'log123', assetId: 'a1', atMs: 1000 })
  const diag = normalizeDiagnosis({
    diagnosis: { summary: 's', facts: [], hypotheses: [],
      recommendations: [], missing_evidence: [] },
    evidence: [], coverage: [
      { source: 'audit', total: 501, returned: 20, truncated: true, error: '' },
      { source: 'task', total: 0, returned: 0, truncated: false, error: 'boom' },
    ],
    window: { from_ms: 100, to_ms: 200 },
  })
  assert.equal(diag.coverage[0].truncated, true)
  assert.equal(diag.coverage[1].error, 'boom')
  assert.deepEqual(diag.window, { fromMs: 100, toMs: 200 })
})

test('A04 源定位请求带行 ID 且只消费一次', () => {
  assert.equal(requestSourceLocate({ source: 'task', id: 'task456',
    assetId: 'a1', atMs: 5 }), true)
  assert.equal(consumeSourceLocate('audit'), null)
  assert.deepEqual(consumeSourceLocate('task'),
    { source: 'task', id: 'task456', assetId: 'a1', atMs: 5 })
  assert.equal(consumeSourceLocate('task'), null)
  assert.equal(requestSourceLocate({ source: 'task' }), false)
})
