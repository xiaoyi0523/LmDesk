// AI 融合中心浏览器预览模拟数据：形状与后端 ai_fusion_* 命令一一对应
// （crates/lm-ai orchestrator + src-tauri ai_fusion.rs），仅非 Tauri 环境
// 使用；桌面端走真命令。所有文案标注「浏览器模拟」，不冒充真实采集。
import { t as $t } from '../locales/index.js'

export const FUSION_MOCK_NOTE = () =>
  $t('浏览器模拟数据：以下为示例事故/证据/用量，桌面端显示真实采集结果')

const H = 3600e3
const now = () => Date.now()

function evidence() {
  const t = now()
  return [
    { id: 'ev-slow-1', source: 'audit', kind: 'slow_query', asset_id: '1',
      title: $t('慢查询 9 次超过 3 秒'), detail: $t('orders 表全表扫描，平均 4.2 秒（模拟）'),
      event_at_ms: t - 2 * H, sampled_at_ms: t - 2 * H, collected_at_ms: t,
      time_kind: 'history', source_ref: { source: 'audit', id: 'audit-101', asset_id: '1', at_ms: t - 2 * H },
      status: 'usable', hash: 'mock-hash-1', redaction_level: 'summary', ttl_ms: 86400e3, jump_ref: 'audit:audit-101' },
    { id: 'ev-conn-1', source: 'health', kind: 'connection', asset_id: '1',
      title: $t('连接延迟升至 540ms'), detail: $t('近 24 小时持续变慢（模拟）'),
      event_at_ms: t - 50 * 60e3, sampled_at_ms: t - 50 * 60e3, collected_at_ms: t,
      time_kind: 'history', source_ref: { source: 'health', id: 'health-7', asset_id: '1', at_ms: t - 50 * 60e3 },
      status: 'usable', hash: 'mock-hash-2', redaction_level: 'summary', ttl_ms: 86400e3, jump_ref: 'health:health-7' },
    { id: 'ev-disk-1', source: 'monitor', kind: 'disk', asset_id: '',
      title: $t('磁盘 / 已用 86%'), detail: $t('剩余 18.2 GB，日志目录增长最快（模拟）'),
      event_at_ms: t - 40 * 60e3, sampled_at_ms: t - 40 * 60e3, collected_at_ms: t,
      time_kind: 'snapshot', source_ref: { source: 'monitor', id: 'disk-root', asset_id: '', at_ms: t - 40 * 60e3 },
      status: 'usable', hash: 'mock-hash-3', redaction_level: 'summary', ttl_ms: 3600e3, jump_ref: 'monitor:disk' },
    { id: 'ev-task-1', source: 'automation', kind: 'task_failure', asset_id: '1',
      title: $t('备份任务失败'), detail: $t('订单库每日备份因磁盘空间不足失败（模拟）'),
      event_at_ms: t - 5 * H, sampled_at_ms: t - 5 * H, collected_at_ms: t,
      time_kind: 'history', source_ref: { source: 'automation', id: 'run-1', asset_id: '1', at_ms: t - 5 * H },
      status: 'usable', hash: 'mock-hash-4', redaction_level: 'summary', ttl_ms: 86400e3, jump_ref: 'automation:run-1' },
  ]
}

function incidents() {
  const t = now()
  return [
    { id: 'inc-slow-orders', fingerprint: 'slow:1:orders', scene: 'database',
      title: $t('「订单库」同一类查询反复慢'), detail: $t('SELECT 38 次里 9 次超过 3 秒，平均 4.2 秒（模拟）'),
      severity: 'critical', status: 'open', asset_id: '1', asset_name: $t('订单库 MySQL'),
      sources: ['audit', 'health'], evidence_refs: ['ev-slow-1', 'ev-conn-1'],
      first_seen_ms: t - 6 * H, last_seen_ms: t - 50 * 60e3, count: 9, cooldown_until_ms: 0 },
    { id: 'inc-disk-full', fingerprint: 'disk:/', scene: 'disk',
      title: $t('磁盘 / 预计约 16 天后写满'), detail: $t('现在已用 86%，日志目录每天约 +1.2 GB（模拟）'),
      severity: 'warning', status: 'open', asset_id: '', asset_name: $t('本机'),
      sources: ['monitor'], evidence_refs: ['ev-disk-1'],
      first_seen_ms: t - 26 * H, last_seen_ms: t - 40 * 60e3, count: 3, cooldown_until_ms: 0 },
    { id: 'inc-backup-fail', fingerprint: 'task:backup:1', scene: 'automation',
      title: $t('备份「订单库每日备份」失败'), detail: $t('磁盘空间不足，备份未完成（模拟）'),
      severity: 'warning', status: 'open', asset_id: '1', asset_name: $t('订单库 MySQL'),
      sources: ['automation'], evidence_refs: ['ev-task-1'],
      first_seen_ms: t - 5 * H, last_seen_ms: t - 5 * H, count: 1, cooldown_until_ms: 0 },
    { id: 'inc-redis-mem', fingerprint: 'redis:mem:3', scene: 'redis',
      title: $t('「缓存 Redis」内存接近上限'), detail: $t('已用 92%，大 key 集中在 session:*（模拟）'),
      severity: 'info', status: 'acknowledged', asset_id: '3', asset_name: $t('缓存 Redis'),
      sources: ['monitor'], evidence_refs: [],
      first_seen_ms: t - 2 * H, last_seen_ms: t - 30 * 60e3, count: 2, cooldown_until_ms: 0 },
  ]
}

const budget = () => ({ daily_token_limit: 200000, per_run_token_limit: 20000,
  used_today: 46320, window_day: new Date().toISOString().slice(0, 10) })

let runSeq = 3
const runs = [
  { id: 'run-mock-1', title: $t('订单库慢查询诊断（模拟）'), status: 'completed',
    created_at_ms: now() - 3 * H, updated_at_ms: now() - 3 * H + 42000,
    context: { scene: 'database', asset_ids: ['1'], environment: '生产',
      selection: { db: 'order_db', table: 'orders' }, evidence_refs: ['ev-slow-1'],
      consent: { scope: 'read_only', allow_write: false, allow_model: true, data_scope: 'evidence' } },
    summary: { status: 'completed', started_at_ms: now() - 3 * H,
      finished_at_ms: now() - 3 * H + 42000, diagnosis_id: 'diag-mock-1', proposal_id: '',
      summary: $t('慢查询主因是 orders 缺少复合索引（模拟结论）'), evidence_count: 2,
      remaining_risks: [$t('加索引需评估写放大（模拟）')], verifications: [] },
    events: [
      { seq: 1, kind: 'collect', message: $t('采集证据 2 条（模拟）'), status: 'ok', ts_ms: now() - 3 * H, payload: {} },
      { seq: 2, kind: 'diagnose', message: $t('模型诊断完成（模拟）'), status: 'ok', ts_ms: now() - 3 * H + 30000, payload: {} },
      { seq: 3, kind: 'verify', message: $t('证据引用校验通过（模拟）'), status: 'ok', ts_ms: now() - 3 * H + 42000, payload: {} },
    ],
    evidence: [], diagnosis: null, proposal: null, next_seq: 4 },
  { id: 'run-mock-2', title: $t('磁盘增长诊断（模拟）'), status: 'waiting_approval',
    created_at_ms: now() - H, updated_at_ms: now() - H + 18000,
    context: { scene: 'disk', asset_ids: [], environment: '',
      selection: { path: '/var/log' }, evidence_refs: ['ev-disk-1'],
      consent: { scope: 'propose', allow_write: false, allow_model: true, data_scope: 'evidence' } },
    summary: { status: 'waiting_approval', started_at_ms: now() - H,
      finished_at_ms: 0, diagnosis_id: 'diag-mock-2', proposal_id: 'prop-mock-1',
      summary: $t('日志轮转未生效，建议清理 30 天前日志（模拟结论）'), evidence_count: 1,
      remaining_risks: [], verifications: [] },
    events: [
      { seq: 1, kind: 'collect', message: $t('采集证据 1 条（模拟）'), status: 'ok', ts_ms: now() - H, payload: {} },
      { seq: 2, kind: 'plan', message: $t('生成清理计划，等待审批（模拟）'), status: 'waiting', ts_ms: now() - H + 18000, payload: {} },
    ],
    evidence: [], diagnosis: null,
    proposal: { id: 'prop-mock-1', title: $t('清理过期日志（模拟）'), status: 'validated',
      steps: [
        { id: 'step-1', order: 1, title: $t('列出 30 天前日志文件（模拟）'), tool: 'shell',
          asset_id: '', resource_id: '', params: {}, params_hash: 'mock', risk: 'low',
          side_effect: 'read', expected_effect: $t('只读列举'), preconditions: [],
          verification: { kind: 'manual', description: '', tool: '', params: null, expected: '', timeout_ms: 0 }, rollback: '' },
        { id: 'step-2', order: 2, title: $t('删除确认过的过期日志（模拟）'), tool: 'shell',
          asset_id: '', resource_id: '', params: {}, params_hash: 'mock', risk: 'medium',
          side_effect: 'write', expected_effect: $t('释放约 12 GB（模拟）'), preconditions: [],
          verification: { kind: 'manual', description: '', tool: '', params: null, expected: '', timeout_ms: 0 }, rollback: $t('无（删除前先打包归档）') },
      ] },
    next_seq: 3 },
]

let kbSeq = 3
const knowledge = [
  { id: 'kb-mock-1', title: $t('orders 慢查询处理手册（模拟）'),
    body: $t('先看执行计划是否全表扫描，再评估复合索引 (user_id, created_at)；加索引避开大促窗口（模拟条目）。'),
    tags: ['MySQL', '慢查询'], project_id: '', environment: '生产', source: 'note',
    source_ref: 'asset:1', version: 2, verified: true,
    created_at_ms: now() - 7 * 24 * H, updated_at_ms: now() - 24 * H, expires_at_ms: 0 },
  { id: 'kb-mock-2', title: $t('磁盘写满应急顺序（模拟）'),
    body: $t('先清日志与临时文件，再看 Docker 镜像与备份保留策略，最后扩容（模拟条目）。'),
    tags: ['磁盘', '运维'], project_id: '', environment: '', source: 'note',
    source_ref: '', version: 1, verified: true,
    created_at_ms: now() - 5 * 24 * H, updated_at_ms: now() - 5 * 24 * H, expires_at_ms: 0 },
  { id: 'kb-mock-3', title: $t('Redis 大 key 拆分原则（模拟）'),
    body: $t('session 类大 key 按用户分片，设置 TTL 上限，拆分前先采样访问频率（模拟条目）。'),
    tags: ['Redis'], project_id: '', environment: '生产', source: 'note',
    source_ref: 'asset:3', version: 1, verified: false,
    created_at_ms: now() - 2 * 24 * H, updated_at_ms: now() - 2 * 24 * H, expires_at_ms: 0 },
]

function diagnosisFor(context) {
  const t = now()
  const ev = evidence()
  return {
    run: { id: `run-mock-${++runSeq}`, title: $t('模拟诊断'), status: 'completed',
      created_at_ms: t, updated_at_ms: t + 9000,
      context: context || { scene: 'incident', asset_ids: [], selection: {}, evidence_refs: [] },
      summary: { status: 'completed', started_at_ms: t, finished_at_ms: t + 9000,
        diagnosis_id: 'diag-mock-live', proposal_id: 'prop-mock-live',
        summary: $t('模拟诊断结论'), evidence_count: ev.length, remaining_risks: [], verifications: [] },
      events: [
        { seq: 1, kind: 'collect', message: $t('采集证据（模拟）'), status: 'ok', ts_ms: t, payload: {} },
        { seq: 2, kind: 'diagnose', message: $t('诊断完成（模拟）'), status: 'ok', ts_ms: t + 9000, payload: {} },
      ],
      evidence: ev, diagnosis: null, proposal: null, next_seq: 3 },
    diagnosis: { id: 'diag-mock-live', context_id: '',
      summary: $t('浏览器模拟诊断：慢查询与连接延迟同源，磁盘增长放大了备份失败；桌面端将基于真实证据诊断。'),
      facts: [
        { text: $t('orders 表 9 次慢查询超过 3 秒（模拟证据）'), evidence_ids: ['ev-slow-1'] },
        { text: $t('磁盘 / 已用 86%，剩余 18.2 GB（模拟证据）'), evidence_ids: ['ev-disk-1'] },
      ],
      hypotheses: [
        { text: $t('缺少复合索引导致全表扫描（模拟假设）'), evidence_ids: ['ev-slow-1'],
          verification: $t('对慢 SQL 跑 EXPLAIN 确认扫描行数') },
      ],
      recommendations: [
        { id: 'rec-1', title: $t('为 orders 评估复合索引（模拟建议）'),
          rationale: $t('先在预发验证执行计划'), evidence_ids: ['ev-slow-1'],
          risk: 'medium', action_kind: 'propose' },
        { id: 'rec-2', title: $t('清理 30 天前日志并修复轮转（模拟建议）'),
          rationale: $t('释放空间后重跑备份'), evidence_ids: ['ev-disk-1', 'ev-task-1'],
          risk: 'low', action_kind: 'propose' },
      ],
      missing_evidence: [$t('真实执行计划（浏览器模拟未采集）')],
      severity: 'warning', generated_by: 'mock', model_id: 'mock-model',
      created_at_ms: t },
    evidence: ev,
    outbound_preview: { text: $t('（模拟）脱敏后证据摘要，未真正发送模型'),
      original_bytes: 4096, sent_bytes: 1024, truncated: false,
      redactions: [{ kind: 'password', count: 1 }, { kind: 'ip', count: 2 }],
      data_scope: 'evidence', destination: 'mock' },
    fallback_reason: '',
    routing: { tier: 'strong', reason: $t('模拟路由'), max_output_tokens: 4000,
      timeout_ms: 60000, model_id: 'mock-model' },
    usage: { prompt_tokens: 3200, completion_tokens: 860, total_tokens: 4060, estimated: true },
    tools: [
      { name: 'db_explain', description: $t('查看执行计划（模拟）'), side_effect: 'read',
        requires_approval: false, scenes: ['database'] },
      { name: 'shell', description: $t('执行命令（模拟）'), side_effect: 'write',
        requires_approval: true, scenes: ['incident', 'disk'] },
    ],
    proposal: { id: 'prop-mock-live', title: $t('模拟修复计划'), status: 'validated',
      steps: [
        { id: 'step-1', order: 1, title: $t('只读复核执行计划（模拟）'), tool: 'db_explain',
          asset_id: '1', resource_id: '', params: {}, params_hash: 'mock', risk: 'low',
          side_effect: 'read', expected_effect: '', preconditions: [],
          verification: { kind: 'manual', description: '', tool: '', params: null, expected: '', timeout_ms: 0 }, rollback: '' },
        { id: 'step-2', order: 2, title: $t('清理过期日志（模拟，写操作）'), tool: 'shell',
          asset_id: '', resource_id: '', params: {}, params_hash: 'mock', risk: 'medium',
          side_effect: 'write', expected_effect: '', preconditions: [],
          verification: { kind: 'manual', description: '', tool: '', params: null, expected: '', timeout_ms: 0 }, rollback: '' },
      ] },
    coverage: [
      { source: 'audit', total: 128, returned: 40, truncated: true, error: '' },
      { source: 'monitor', total: 24, returned: 24, truncated: false, error: '' },
      { source: 'automation', total: 6, returned: 6, truncated: false, error: '' },
    ],
    window: { from_ms: t - 24 * H, to_ms: t },
    deduplicated: 17,
  }
}

const delay = () => new Promise((r) => setTimeout(r, 220))

/** 浏览器预览模拟命令分发；未知命令返回 null 由调用方如实报错。 */
export async function mockFusionCall(cmd, args = {}) {
  await delay()
  const t = now()
  switch (cmd) {
    case 'ai_fusion_overview': {
      const items = incidents()
      return { generated_at_ms: t,
        incidents: { open: 3, critical: 1, raw_events_24h: 158,
          deduplicated_24h: 141, top: items.slice(0, 3) },
        runs_by_status: [
          { status: 'completed', count: 12 },
          { status: 'waiting_approval', count: 1 },
          { status: 'failed', count: 2 },
        ],
        knowledge_count: knowledge.length, models_configured: 2,
        tool_catalog_count: 36, budget: budget(),
        scenes: [
          { scene: 'database', tool_count: 9 }, { scene: 'incident', tool_count: 7 },
          { scene: 'disk', tool_count: 5 }, { scene: 'automation', tool_count: 6 },
          { scene: 'docker', tool_count: 4 }, { scene: 'terminal', tool_count: 5 },
        ],
        availability_notes: [FUSION_MOCK_NOTE()] }
    }
    case 'ai_fusion_incident_list':
      return { incidents: incidents(), raw_events: 158, deduplicated: 141,
        cooldown_ms: 1800e3, generated_at_ms: t,
        availability_notes: [FUSION_MOCK_NOTE()] }
    case 'ai_fusion_diagnose':
      return diagnosisFor(args.context)
    case 'ai_fusion_run_create': {
      const run = { id: `run-mock-${++runSeq}`,
        title: args.title || $t('模拟运行记录'), status: 'created',
        created_at_ms: t, updated_at_ms: t,
        context: args.context || { scene: 'incident', asset_ids: [], selection: {}, evidence_refs: [] },
        summary: { status: 'created', started_at_ms: t, finished_at_ms: 0,
          diagnosis_id: '', proposal_id: '', summary: $t('浏览器模拟创建，未真正执行'),
          evidence_count: 0, remaining_risks: [], verifications: [] },
        events: [{ seq: 1, kind: 'create', message: $t('创建运行记录（模拟）'),
          status: 'ok', ts_ms: t, payload: {} }],
        evidence: [], diagnosis: null, proposal: null, next_seq: 2 }
      runs.unshift(run)
      return run
    }
    case 'ai_fusion_run_list': {
      const items = args.status ? runs.filter((r) => r.status === args.status) : runs
      return { items: items.slice(0, args.limit || 50) }
    }
    case 'ai_fusion_run_get': {
      const run = runs.find((r) => r.id === String(args.runId)) || runs[0]
      return { ...run, evidence: evidence() }
    }
    case 'ai_fusion_knowledge_search': {
      const q = String(args.query || '').trim().toLowerCase()
      const items = !q ? knowledge : knowledge.filter((k) =>
        (k.title + k.body + k.tags.join(' ')).toLowerCase().includes(q))
      return { items: items.slice(0, args.limit || 30) }
    }
    case 'ai_fusion_knowledge_add': {
      const entry = { ...(args.entry || {}), id: `kb-mock-${++kbSeq}`,
        version: 1, verified: false, created_at_ms: t, updated_at_ms: t }
      knowledge.unshift(entry)
      return entry
    }
    case 'ai_fusion_model_console':
      return {
        models: [
          { id: 'mock-strong', name: $t('模拟强模型'), model: 'mock-strong-1',
            base_url: 'https://example.invalid/v1', has_api_key: true,
            stream: true, max_tokens: 8192, context_window: 128000 },
          { id: 'mock-light', name: $t('模拟轻模型'), model: 'mock-light-1',
            base_url: 'https://example.invalid/v1', has_api_key: true,
            stream: true, max_tokens: 4096, context_window: 64000 },
        ],
        models_note: FUSION_MOCK_NOTE(),
        routing: [
          { task_kind: 'classify', complexity: 1, evidence_count: 2, tier: 'light',
            reason: $t('模拟路由：分类走轻模型'), max_output_tokens: 800,
            timeout_ms: 20000, model_id: 'mock-light-1' },
          { task_kind: 'diagnose', complexity: 4, evidence_count: 12, tier: 'strong',
            reason: $t('模拟路由：复杂诊断走强模型'), max_output_tokens: 4000,
            timeout_ms: 60000, model_id: 'mock-strong-1' },
        ],
        budget: budget(), budget_window: 'day',
        usage: { today_tokens: 46320, today_calls: 18,
          today_by_model: [
            { model_id: 'mock-strong-1', tokens: 38120, calls: 9 },
            { model_id: 'mock-light-1', tokens: 8200, calls: 9 },
          ],
          last_7d_tokens: 284500, last_7d_calls: 126 },
        outbound_policy: { redaction: $t('密码/令牌/IP 脱敏后发送（模拟）'),
          max_bytes: 65536, secret_policy: $t('密钥永不出站（模拟）'),
          preview_command: 'ai_fusion_outbound_preview' },
        tool_catalog_count: 36,
        scenes: ['database', 'incident', 'disk', 'automation', 'docker', 'terminal'],
      }
    case 'ai_fusion_plan_validate': {
      const steps = args.proposal?.steps || []
      const write = steps.some((s) => s.side_effect === 'write'
        || s.side_effect === 'destructive')
      return { valid: steps.length > 0,
        issues: steps.length ? [] : [$t('计划没有步骤（模拟校验）')],
        warnings: [$t('浏览器模拟校验，未真正核对目标状态')],
        requires_approval: write, max_risk: write ? 'medium' : 'low',
        proposal: args.proposal || null }
    }
    case 'ai_fusion_plan_execute':
      return { ok: true, mock: true, run_id: String(args.runId || ''),
        status: 'completed',
        message: $t('浏览器模拟执行：未真正执行任何步骤，桌面端审批后真执行'),
        executed_steps: [], skipped_steps: args.confirmedStepIds || [] }
    default:
      return null
  }
}
