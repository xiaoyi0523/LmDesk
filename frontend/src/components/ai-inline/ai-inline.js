// 原位 AI 中枢前端入口：动作注册表 + 悬浮弹窗状态。
// 各模块只注册/调用动作，证据、脱敏、预算、运行记录走 ai_fusion 中枢。
import { reactive } from 'vue'
import * as rules from './ai-rules.js'
import * as p1 from './ai-p1-rules.js'
import { buildContext, fusionDiagnose, errText, makeExcerpt } from '../../api/ai-fusion.js'
import { inTauriEnv } from '../../api/invoke.js'
import { t as $t } from '../../locales/index.js'

export const inspector = reactive({
  open: false, title: '', objectName: '', findings: [], evidence: [],
  draft: null, prefill: null, busy: false, modelNote: '', applyLabel: '',
  onApply: null, checked: {}, anchor: null,
})

// 悬浮弹窗锚点：选区矩形优先，其次最近一次触发点坐标
let lastPointer = null
if (typeof document !== 'undefined') {
  document.addEventListener('pointerdown', e => {
    lastPointer = { left: e.clientX, top: e.clientY, right: e.clientX, bottom: e.clientY }
  }, true)
}
function captureAnchor(explicit) {
  if (explicit?.clientX != null)
    return { left: explicit.clientX, top: explicit.clientY,
      right: explicit.clientX, bottom: explicit.clientY }
  if (explicit?.left != null)
    return { right: explicit.left, bottom: explicit.top, ...explicit }
  const sel = typeof getSelection !== 'undefined' ? getSelection() : null
  if (sel && !sel.isCollapsed && sel.rangeCount) {
    const r = sel.getRangeAt(0).getBoundingClientRect()
    if (r.width || r.height)
      return { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
  }
  return lastPointer || { left: innerWidth / 2 - 190, top: 80,
    right: innerWidth / 2 + 190, bottom: 80 }
}

export function closeInspector() { inspector.open = false }

// payload: {title, objectName, scene, asset, selection, evidence:[{label,value}],
//   result:{findings,draft,prefill}, applyLabel, onApply(draftAfter), askModel}
// A04：请求代号，切换对象后旧诊断结果丢弃不落新对象
let inspectorGen = 0
export async function openInspector(payload = {}) {
  const gen = ++inspectorGen
  const result = payload.result || { findings: [] }
  Object.assign(inspector, {
    open: true, title: payload.title || 'AI', objectName: payload.objectName || '',
    findings: result.findings || [], evidence: payload.evidence || [],
    draft: result.draft || null, prefill: result.prefill || null,
    busy: false, modelNote: '', applyLabel: payload.applyLabel || '',
    onApply: payload.onApply || null, checked: {},
    anchor: captureAnchor(payload.anchor || payload.event),
  })
  if (payload.askModel === false) return
  if (payload.allowModel === false) {
    inspector.modelNote = $t('已禁止发送模型：规则层结果'); return
  }
  if (!inTauriEnv()) { inspector.modelNote = $t('浏览器预览：规则层结果'); return }
  inspector.busy = true
  try {
    // A03：选区按同意范围构造摘录（字符串选区截断为 excerpt，
    // 证据条目拼成短摘录），错误摘要不再塞进 evidence_refs；
    // 本地规则草稿与模型实际读到的摘录在界面明示区分。
    const evidenceText = (payload.evidence || [])
      .map(e => `${e.label}: ${String(e.value ?? '')}`).join('\n')
    const selection = typeof payload.selection === 'string'
      ? makeExcerpt(payload.selection,
          payload.scene === 'terminal' ? 'terminal' : 'sql')
      : (payload.selection || (evidenceText
          ? makeExcerpt(evidenceText, 'error') : null))
    const context = buildContext({
      scene: payload.scene || 'incident', asset: payload.asset || null,
      selection, scope: 'read_only',
      timeRange: payload.timeRange || null,
      allowModel: payload.allowModel !== false,
      dataScope: payload.dataScope || 'evidence',
      evidenceRefs: payload.evidenceRefs || [],
    })
    const res = await fusionDiagnose({ context })
    if (gen !== inspectorGen) return // 已切换对象，丢弃过期结果
    const diag = res?.diagnosis || res
    const summary = diag?.summary || diag?.conclusion || ''
    if (summary) inspector.findings = [...inspector.findings,
      { level: 'info', text: summary }]
    if (res?.fallback_reason) inspector.modelNote = $t('无模型：规则层结果')
  } catch (e) {
    if (gen === inspectorGen)
      inspector.modelNote = $t('模型未返回：{0}（规则层结果）', [errText(e).slice(0, 120)])
  } finally { if (gen === inspectorGen) inspector.busy = false }
}

// 动作注册表：id / 适用对象 / 形态 / 风险 / 规则实现
export const AI_ACTIONS = [
  { id: 'sql.explain', kind: 'sql', label: '解释', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.explainSql(c.text) },
  { id: 'sql.fix', kind: 'sql', label: '修复', icon: 'mdi-auto-fix', risk: 'draft', run: c => rules.fixSql(c.text, c.error) },
  { id: 'sql.optimize', kind: 'sql', label: '优化', icon: 'mdi-auto-fix', risk: 'draft', run: c => rules.optimizeSql(c.text) },
  { id: 'sql.plan-compare', kind: 'sql', label: '比较执行计划', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.comparePlans(c.before, c.after) },
  { id: 'result.profile', kind: 'result', label: '列画像', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.columnProfile(c.values, c.name) },
  { id: 'result.sensitive', kind: 'result', label: '敏感列', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.sensitiveColumns(c.columns) },
  { id: 'terminal.analyze', kind: 'terminal', label: '分析原因', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.classifyError(c.text) },
  { id: 'docker.diagnose', kind: 'docker', label: '诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.dockerExit(c.container) },
  { id: 'docker.compose', kind: 'docker', label: '配置审查', icon: 'mdi-auto-fix', risk: 'read', run: c => rules.composeReview(c.text) },
  { id: 'disk.risk', kind: 'disk', label: '清理风险', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.diskRisk(c.path, c.sizeText) },
  { id: 'task.fix', kind: 'task', label: '修复草稿', icon: 'mdi-auto-fix', risk: 'draft', run: c => rules.taskFailure(c.text) },
  { id: 'redis.key', kind: 'redis', label: '解读', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.redisKeyExplain(c.meta) },
  { id: 'conn.diagnose', kind: 'conn', label: '诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.connFailure(c.text) },
  { id: 'designer.field', kind: 'designer', label: '字段建议', icon: 'mdi-auto-fix', risk: 'draft', run: c => p1.fieldAdvice(c.column, c) },
  { id: 'designer.impact', kind: 'designer', label: '变更影响', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.designImpact(c.original, c.current, c.statements, c.warnings) },
  { id: 'er.table', kind: 'er', label: '关系解读', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.erTable(c.table, c.tables, c.relations) },
  { id: 'er.join', kind: 'er', label: '生成 JOIN 草稿', icon: 'mdi-auto-fix', risk: 'draft', run: c => p1.erJoin(c.a, c.b, c.relations) },
  { id: 'problem.fix', kind: 'problem', label: '修复草稿', icon: 'mdi-auto-fix', risk: 'draft', run: c => p1.problemFix(c.sql, c.problem) },
  { id: 'deps.node', kind: 'deps', label: '依赖解读', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.depNode(c.name, c.depLayers, c.impactLayers, c.brokenRefs) },
  { id: 'git.summary', kind: 'git', label: '变更摘要', icon: 'mdi-creation-outline', risk: 'draft', run: c => p1.gitSummary(c.files, c.diffText) },
  { id: 'redis.bigkey', kind: 'redis', label: '大 key 动作', icon: 'mdi-auto-fix', risk: 'draft', run: c => p1.bigKeyRow(c.row) },
  { id: 'doc.query', kind: 'doc', label: '查询解释', icon: 'mdi-creation-outline', risk: 'draft', run: c => p1.docQuery(c.queryKind, c.text) },
  { id: 'file.explain', kind: 'file', label: '解读', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.fileExplain(c.file, c.dir) },
  { id: 'transfer.failure', kind: 'transfer', label: '失败原因', icon: 'mdi-creation-outline', risk: 'draft', run: c => p1.transferFailure(c.task) },
  { id: 'sync.diff', kind: 'sync', label: '同步差异', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.syncDiff(c.summary, c.items) },
  { id: 'monitor.range', kind: 'monitor', label: '时间段诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.monitorRange(c.points, c.events) },
  { id: 'monitor.process', kind: 'monitor', label: '进程诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.processExplain(c.process) },
  { id: 'monitor.port', kind: 'monitor', label: '端口诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.portExplain(c.port) },
  { id: 'monitor.alert', kind: 'monitor', label: '告警诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.alertExplain(c.incident) },
  { id: 'home.card', kind: 'home', label: '诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.homeCard(c.item) },
  { id: 'search.status', kind: 'search', label: '现在什么状态', icon: 'mdi-creation-outline', risk: 'read', run: c => p1.searchStatus(c.item) },
{ id: 'terminal.frame', kind: 'frame', label: '编码/协议解读', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.frameInterpret(c.text, c.charset) },
{ id: 'tunnel.diagnose', kind: 'tunnel', label: '诊断', icon: 'mdi-creation-outline', risk: 'draft', run: c => rules.tunnelDiagnose(c.status, c.tunnel) },
{ id: 'transfer.speed', kind: 'transfer', label: '速度解读', icon: 'mdi-creation-outline', risk: 'draft', run: c => rules.transferSpeed(c.task, c.peers) },
{ id: 'task-center.diagnose', kind: 'task-center', label: '失败诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.taskCenterDiagnose(c.task) },
{ id: 'model.connectivity', kind: 'model', label: '连通性诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.modelConnectivity(c.model, c.test) },
{ id: 'usage.interpret', kind: 'usage', label: '用量解读', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.usageInterpret(c.usage, c.budget) },
{ id: 'mcp.permission', kind: 'mcp', label: '权限解读', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.mcpPermission(c.tool, c.server) },
{ id: 'mcp.exposure', kind: 'mcp', label: '权限解读', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.mcpExposure(c.state, c.logs) },
{ id: 'crash.classify', kind: 'crash', label: '崩溃分类', icon: 'mdi-creation-outline', risk: 'draft', run: c => rules.crashClassify(c.text, c.name) },
{ id: 'update.summary', kind: 'update', label: '变更摘要', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.updateSummary(c.notes, c.usedTypes) },
  { id: 'generic.analyze', kind: 'generic', label: '分析', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.classifyError(c.text) },
]
export const actionsFor = kind => AI_ACTIONS.filter(a => a.kind === kind)
export const actionById = id => AI_ACTIONS.find(a => a.id === id)

export function runAiAction(id, ctx = {}) {
  const action = actionById(id)
  if (!action) return
  const result = action.run(ctx)
  if (ctx.prefillText) {
    result.prefill = { text: ctx.prefillText, label: ctx.prefillLabel || $t('预填'),
      danger: rules.dangerousParts(ctx.prefillText) }
  }
  return openInspector({
    title: ctx.title || action.label, objectName: ctx.objectName || '',
    scene: ctx.scene, asset: ctx.asset, selection: ctx.selection,
    evidence: ctx.evidence || [], result,
    applyLabel: ctx.applyLabel, onApply: ctx.onApply,
    askModel: ctx.askModel, allowModel: ctx.allowModel,
    dataScope: ctx.dataScope, timeRange: ctx.timeRange,
    evidenceRefs: ctx.evidenceRefs,
    anchor: ctx.anchor, event: ctx.event,
  })
}

// SQL 报错条修复：草稿应用只填回编辑器，不运行
export function aiFixSql({ sql, error, asset, objectName, apply, anchor, event }) {
  return runAiAction('sql.fix', { text: sql, error, asset, objectName,
    selection: sql, evidence: error ? [{ label: $t('报错'), value: error }] : [],
    applyLabel: $t('填回编辑器'), onApply: apply, anchor, event })
}

export function createSelectionBar() {
  const bar = reactive({ x: 0, y: 0, text: '' })
  return {
    bar,
    show(e, text) {
      const t = String(text || '').trim()
      if (!t) { bar.text = ''; return }
      bar.text = t
      bar.x = Math.max(8, Math.min(e.clientX, innerWidth - 240))
      bar.y = Math.max(8, e.clientY - 44)
    },
    hide() { bar.text = '' },
  }
}
