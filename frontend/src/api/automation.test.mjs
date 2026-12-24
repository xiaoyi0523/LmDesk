// node --test src/api/automation.test.mjs
// 自动化中心前端契约：35 动作注册表与 schedule-meta 对齐、DAG 校验、
// 运行中心派生、备份/告警/AI 草稿/团队导出本地回退口径。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  LOCAL_ACTION_REGISTRY, actionById, actionSupportsTarget, validateDagLocal,
  previewLocal, runCenterLocal, workerPlanLocal, backupVerifyLocal,
  alertEvalLocal, agentDraftLocal, failureAdviceLocal, teamExportLocal,
  modelDraftUnavailableLocal, automationModelDraft,
  stripSecrets, automationRegistry, AUTOMATION_COMMANDS,
  learningLocal, normalizeLearning, automationLearning,
  normalizeAlertRule, normalizeAlertSamples, normalizeAlertEvalResult,
  knownTargetsFromAssets, normalizeAgentDraft,
} from './automation.js'
import { ACTION_TYPES } from '../components/schedule/schedule-meta.js'

test('注册表 35 个动作：31 现行与 schedule-meta 对齐 + 4 旧版兼容', () => {
  assert.equal(LOCAL_ACTION_REGISTRY.length, 35)
  assert.equal(new Set(LOCAL_ACTION_REGISTRY.map(a => a.id)).size, 35)
  for (const meta of ACTION_TYPES) {
    const a = actionById(meta.v)
    assert.ok(a, meta.v)
    assert.equal(a.label, meta.label, meta.v)
    assert.equal(a.group, meta.group, meta.v)
    assert.equal(a.danger, !!meta.danger, meta.v)
    assert.deepEqual(a.params, meta.fields.map(f => f.k), meta.v)
    assert.equal(a.supported, true, meta.v)
  }
  for (const legacy of ['remind', 'script', 'backup', 'check']) {
    const a = actionById(legacy)
    assert.equal(a.supported, 'legacy', legacy)
    assert.ok(a.unsupportedReason && a.replacedBy, legacy)
  }
  for (const a of LOCAL_ACTION_REGISTRY) {
    assert.ok(a.targets.length && a.effect && a.params.length, a.id)
  }
})

test('目标兼容：any 动作全兼容，专属动作只认对应目标', () => {
  assert.equal(actionSupportsTarget(actionById('notify'), 'database'), true)
  assert.equal(actionSupportsTarget(actionById('sql'), 'database'), true)
  assert.equal(actionSupportsTarget(actionById('sql'), 'ssh'), false)
  assert.equal(actionSupportsTarget(actionById('redis_bigkeys'), 'redis'), true)
  assert.equal(actionSupportsTarget(null, 'local'), false)
})

test('DAG 校验：环/未知动作/审批并行/回滚引用/分层', () => {
  const ok = validateDagLocal({
    nodes: [
      { id: 'a', action: 'backup_db', target_type: 'database' },
      { id: 'b', action: 'notify' }, { id: 'c', action: 'report' },
      { id: 'd', action: 'approval' },
    ],
    edges: [{ from: 'a', to: 'b' }, { from: 'a', to: 'c' },
      { from: 'b', to: 'd' }, { from: 'c', to: 'd' }],
  })
  assert.equal(ok.ok, true, ok.errors.join())
  assert.deepEqual(ok.layers[1].sort(), ['b', 'c'])
  const cyclic = validateDagLocal({
    nodes: [{ id: 'a', action: 'notify' }, { id: 'b', action: 'report' }],
    edges: [{ from: 'a', to: 'b' }, { from: 'b', to: 'a' }],
  })
  assert.equal(cyclic.ok, false)
  const bad = validateDagLocal({
    nodes: [
      { id: 'a', action: 'nope' },
      { id: 'b', action: 'approval', parallel_group: 'g1', rollback: 'zzz' },
      { id: 'c', action: 'remind' },
      { id: 'd', action: 'sql', target_type: 'ssh' },
    ],
    edges: [{ from: 'a', to: 'ghost' }],
  })
  assert.equal(bad.ok, false)
  assert.ok(bad.errors.length >= 5, bad.errors.join(' | '))
})

test('影响预览：危险/不支持/目标不兼容如实标记', () => {
  const p = previewLocal({ nodes: [
    { id: 'a', action: 'cleanup_data', target_type: 'database' },
    { id: 'b', action: 'remind' },
    { id: 'c', action: 'health', target_type: 'ssh' },
  ] })
  assert.equal(p.dangers, 1)
  assert.equal(p.unsupported, 1)
  assert.equal(p.rows[2].targetOk, true)
})

test('运行中心本地派生：最近/下一/错过/队列/审批/核对/失败/目标进度', () => {
  const now = 1_800_000_000
  const tasks = [
    { id: '1', name: '备份', enabled: true, last_run_at: now - 60,
      next_run_at: now + 3600, last_status: 'completed',
      payload: { spec: { targets: [{ label: '生产库' }] } } },
    { id: '2', name: '清理', enabled: true, last_run_at: now - 30,
      next_run_at: now - 10, last_status: 'awaiting_approval',
      payload: { spec: { targets: [{ label: '生产库' }] } } },
    { id: '3', name: '同步', enabled: true, last_run_at: now - 20,
      next_run_at: now + 60, last_status: 'partial',
      payload: { spec: { targets: [{ label: '备库' }] } } },
    { id: '4', name: '巡检', enabled: false, last_status: 'queued',
      payload: { spec: { targets: [] } } },
  ]
  const c = runCenterLocal(tasks, now)
  assert.equal(c.recent[0].id, '3')
  assert.deepEqual(c.missed.map(t => t.id), ['2'])
  assert.deepEqual(c.awaitingApproval.map(t => t.id), ['2'])
  assert.deepEqual(c.needsReconcile.map(t => t.id), ['3'])
  assert.deepEqual(c.failed.map(t => t.id), ['3'])
  assert.deepEqual(c.queue.map(t => t.id), ['4'])
  // R11：本地无采样如实 unsampled，同名 label 不合并、无成功状态
  assert.equal(c.targetProgress.length, 3)
  assert.ok(c.targetProgress.every(t => t.status === 'unsampled' && !t.sampled))
})

test('Worker 计划：三平台机制齐全且不承诺睡眠执行', () => {
  const w = workerPlanLocal()
  assert.deepEqual(w.plans.map(p => p.platform), ['macos', 'windows', 'linux'])
  assert.match(w.sleepNote, /不承诺睡眠/)
  assert.equal(workerPlanLocal('linux').plans.length, 1)
  // R09 两模式分开，未验证不宣称冷启动可用，不明文存主密码
  assert.deepEqual(w.modes.map(m => m.mode), ['tray_keepalive', 'standalone_worker'])
  assert.equal(w.modes[1].available, false)
  assert.equal(w.modes[1].cold_start_verified, false)
  assert.equal(w.status.unattended_ready, false)
  assert.equal(w.status.master_password_stored, false)
  assert.equal(w.status.store_lock, 'unknown')
  assert.ok(w.plans.every(p => p.installed === 'unknown'
    && p.cold_start_verified === false))
})

test('备份校验 R08：用户填写状态不是证据，本地回退如实 unknown', () => {
  // 审计复现：填 not-a-hash 也曾显示通过；现在一律 unknown 不判通过
  const forged = backupVerifyLocal({ backup_id: 'b1', exists: true,
    size_bytes: 10, checksum: 'not-a-hash', checksum_ok: true,
    encrypted: true, keep: 7, drill_ok: true, alert_channel: 'feed' })
  assert.equal(forged.ok, false)
  assert.equal(forged.status, 'unknown')
  assert.equal(forged.checks.find(c => c.key === 'checksum').state, 'unknown')
  assert.equal(forged.checks.find(c => c.key === 'exists').ok, false)
  assert.equal(forged.drill_executed, false)
  // keep 字段对齐：keep_count 为准、旧 keep 兼容读入
  assert.equal(forged.keep_count, 7)
  assert.equal(backupVerifyLocal({ keep_count: 3 }).keep_count, 3)
  assert.equal(backupVerifyLocal({}).checks
    .find(c => c.key === 'retention').state, 'failed')
})

test('告警评估：持续阈值才触发、恢复、静默与证据链', () => {
  const samples = [0, 30, 60, 90].map(at => ({ at, value: 95 }))
  const firing = alertEvalLocal({ threshold: 90, duration_sec: 60 }, samples)
  assert.equal(firing.state, 'firing')
  assert.equal(firing.firedAt, 60)
  assert.equal(firing.evidence.length, 4)
  const brief = alertEvalLocal({ threshold: 90, duration_sec: 60 },
    [{ at: 0, value: 95 }, { at: 30, value: 10 }])
  assert.equal(brief.state, 'ok')
  const recovered = alertEvalLocal({ threshold: 90, duration_sec: 0 },
    [{ at: 0, value: 95 }, { at: 30, value: 10 }])
  assert.equal(recovered.state, 'recovered')
  const silenced = alertEvalLocal(
    { threshold: 90, duration_sec: 0, silence_sec: 3600, acknowledged: true },
    [{ at: 0, value: 95 }, { at: 30, value: 96 }])
  assert.equal(silenced.shouldNotify, false)
})

test('AI 草稿：结构化草稿+预览，不自动授权不直接执行', () => {
  const d = agentDraftLocal('每晚备份数据库，完了通知我')
  assert.equal(d.authorized, false)
  assert.equal(d.autoExecute, false)
  assert.equal(d.draft.enabled, false)
  assert.deepEqual(d.draft.nodes.map(n => n.action), ['backup_db', 'notify'])
  assert.equal(d.draft.edges.length, 1)
  const advice = failureAdviceLocal('connection timeout，结果未知')
  assert.equal(advice.autoFix, false)
  assert.ok(advice.advice.length >= 2)
})

test('团队导出：密钥剥离为 SecretRef、连接重映射、导入不继承授权', () => {
  const bundle = teamExportLocal({ version: 3, name: '模板',
    payload: { spec: { targets: [{ label: '生产库' }],
      steps: [{ action: 'url', config: { bearer_token: 's3cret-value' } }] } } })
  const text = JSON.stringify(bundle)
  assert.ok(!text.includes('s3cret-value'))
  assert.match(text, /secretRef/)
  assert.equal(bundle.version, 3)
  assert.equal(bundle.connectionRemap[0].required, true)
  assert.equal(bundle.permissions.inheritPreauthorized, false)
  assert.deepEqual(stripSecrets({ password: 'x', keep: 'y' }).keep, 'y')
})

test('命令名约定与本地回退（无 Tauri 环境）', async () => {
  assert.deepEqual(Object.values(AUTOMATION_COMMANDS), [
    'automation_registry', 'automation_validate_dag', 'automation_preview',
    'automation_run_center', 'automation_worker_plan', 'automation_backup_verify',
    'automation_alert_eval', 'automation_agent_draft', 'automation_model_draft',
    'automation_team_export', 'automation_learning'])
  const r = await automationRegistry()
  assert.equal(r.source, 'local')
  assert.equal(r.actions.length, 35)
})

test('动态学习本地回退：由任务清单派生、标注 source 与低置信、不编造趋势', async () => {
  const now = 1_800_000_000
  const d = learningLocal([
    { id: '1', name: '备份', enabled: true, last_run_at: now - 60,
      next_run_at: now - 10, last_status: 'failed',
      payload: { spec: { steps: [{ retry_count: 0, timeout_secs: 600 }] } } },
    { id: '2', name: '巡检', enabled: true, last_run_at: now - 60,
      next_run_at: now + 3600, last_status: 'completed',
      payload: { spec: { steps: [] } } },
    { id: '3', name: '新任务', enabled: true, payload: { spec: { steps: [] } } },
  ], now)
  assert.equal(d.source, 'local')
  assert.equal(d.quiet.active, false)
  assert.equal(d.calibration.accuracy, null)
  const [a, b, c] = d.tasks
  assert.equal(a.learning.success_rate, 0)
  assert.equal(a.learning.avg_duration_secs, null)
  assert.equal(a.learning.duration_trend_per_day, null)
  assert.deepEqual(a.learning.failure_modes, [{ kind: 'failed', count: 1, share: 1 }])
  assert.equal(a.prediction.risk_level, 'high')
  assert.ok(a.prediction.basis.length >= 2 && a.prediction.confidence <= 0.4)
  assert.deepEqual(a.suggestions.map(x => x.patch.field), ['retry_count', 'miss'])
  for (const x of a.suggestions) {
    assert.ok('value' in x.patch && x.patch.desc && x.title && x.reason)
  }
  assert.equal(b.learning.success_rate, 1)
  assert.equal(b.prediction.risk_level, 'low')
  assert.equal(c.learning.runs, 0)
  assert.equal(c.learning.success_rate, null)
  assert.equal(c.prediction.risk_level, 'unknown')
  const r = await automationLearning([])
  assert.equal(r.source, 'local')
  assert.deepEqual(r.data.tasks, [])
})

test('动态学习后端形状归一：缺字段补空、patch 结构保留', () => {
  const d = normalizeLearning({ source: 'backend', tasks: [
    { id: '9', name: '同步',
      learning: { runs: 12, success_rate: 0.75, avg_duration_secs: 90,
        failure_modes: [{ kind: 'timeout', count: 2, share: 0.67 }] },
      prediction: { risk_level: 'medium', risk_score: 0.5, basis: ['依据一'],
        confidence: 0.7 },
      suggestions: [{ id: 's1', kind: 'timeout', title: '调大超时',
        patch: { field: 'timeout_secs', value: 900, desc: '超时调到 900 秒' } }] },
    { id: '10' },
  ], calibration: { verified: 4, hits: 3, accuracy: 0.75 },
    quiet: { active: true, text: '安静时段中' } }, 'backend')
  assert.equal(d.source, 'backend')
  assert.equal(d.tasks[0].suggestions[0].patch.value, 900)
  assert.equal(d.tasks[1].learning.success_rate, null)
  assert.equal(d.tasks[1].prediction.risk_level, 'unknown')
  assert.equal(d.quiet.active, true)
  assert.equal(normalizeLearning({ nope: true }), null)
})

test('阶段0 告警字段 canonical：mem/duration_sec 迁移，后端形状归一', () => {
  const rule = normalizeAlertRule({ metric: 'mem', threshold: '90',
    duration_sec: 60, silence_sec: 30 })
  assert.equal(rule.metric, 'memory')
  assert.equal(rule.duration_secs, 60)
  assert.equal(rule.silence_secs, 30)
  assert.equal(rule.id, 'manual-eval')
  assert.equal(rule.asset_id, '*')
  assert.equal(rule.op, 'ge')
  const samples = normalizeAlertSamples([{ at: 1, value: '95' }], rule)
  assert.deepEqual(samples, [{ asset_id: '*', metric: 'memory', value: 95, at: 1 }])
  const local = alertEvalLocal({ metric: 'mem', threshold: 90, duration_sec: 0 },
    [{ at: 1, value: 95 }, { at: 2, value: 96 }])
  assert.equal(local.state, 'firing')
  assert.equal(local.rule.metric, 'memory')
  assert.equal(local.rule.duration_secs, 0)
  const merged = normalizeAlertEvalResult(
    { events: [{ kind: 'fired' }], firing: true }, rule, samples)
  assert.equal(merged.state, 'firing')
  assert.equal(merged.shouldNotify, true)
})

test('阶段0 AI 草稿 known_targets 真传与形状对齐', async () => {
  const targets = knownTargetsFromAssets([
    { id: 7, name: '生产库', type: 'MySQL', raw: { id: 'a7', kind: 'mysql' } },
    { id: 8, name: '跳板机', type: 'SSH' },
    { id: 9, name: '缓存', type: 'Redis' },
  ])
  assert.deepEqual(targets, [
    { asset_id: 'a7', name: '生产库', kind: 'db' },
    { asset_id: '8', name: '跳板机', kind: 'ssh' },
    { asset_id: '9', name: '缓存', kind: 'redis' },
  ])
  // 后端新形状直通（强制停用未授权）
  const fresh = normalizeAgentDraft({ draft: { name: 'x', schedule: '每天',
    nodes: [{ id: 'n1', action: 'backup_db' }], edges: [], enabled: true },
    authorized: true }, 'x')
  assert.equal(fresh.draft.enabled, false)
  assert.equal(fresh.authorized, false)
  // 旧扁平形状归一为前端期望
  const flat = normalizeAgentDraft({ action: 'backup_db', cron: '0 3 * * *',
    target_asset_id: 'a7', target_label: '生产库(db)',
    missing: ['保留天数'], ambiguities: [] }, '每晚备份生产库')
  assert.equal(flat.draft.nodes[0].action, 'backup_db')
  assert.equal(flat.draft.nodes[0].target_asset_id, 'a7')
  assert.deepEqual(flat.missing, ['保留天数'])
  // 本地回退按连接名匹配目标
  const local = agentDraftLocal('每晚备份生产库',
    [{ id: 'a7', name: '生产库', type: 'MySQL' }])
  assert.equal(local.draft.target_asset_id, 'a7')
  // R13 规则路明示来源，模型路失败保留草稿不冒充
  assert.equal(local.source, 'rules')
  assert.match(local.note, /本地规则快速起草/)
  const kept = modelDraftUnavailableLocal('每晚备份生产库', '模型超时')
  assert.equal(kept.source, 'model')
  assert.equal(kept.preserved, true)
  assert.equal(kept.draft.enabled, false)
  assert.equal(kept.draft.original_text, '每晚备份生产库')
  assert.match(kept.error, /超时/)
  const viaApi = await automationModelDraft('每晚备份生产库', [])
  assert.equal(viaApi.data.source, 'model')
  assert.equal(viaApi.data.preserved, true)
  assert.equal(viaApi.data.draft.enabled, false)
})
