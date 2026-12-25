// 原位 AI 中枢前端入口：动作注册表 + 检查器状态。
// 各模块只注册/调用动作，证据、脱敏、预算、运行记录走 ai_fusion 中枢。
import { reactive } from 'vue'
import * as rules from './ai-rules.js'
import { buildContext, fusionDiagnose, errText } from '../../api/ai-fusion.js'
import { inTauriEnv } from '../../api/invoke.js'
import { t as $t } from '../../locales/index.js'

export const inspector = reactive({
  open: false, title: '', objectName: '', findings: [], evidence: [],
  draft: null, prefill: null, busy: false, modelNote: '', applyLabel: '',
  onApply: null, checked: {},
})

export function closeInspector() { inspector.open = false }

// payload: {title, objectName, scene, asset, selection, evidence:[{label,value}],
//   result:{findings,draft,prefill}, applyLabel, onApply(draftAfter), askModel}
export async function openInspector(payload = {}) {
  const result = payload.result || { findings: [] }
  Object.assign(inspector, {
    open: true, title: payload.title || 'AI', objectName: payload.objectName || '',
    findings: result.findings || [], evidence: payload.evidence || [],
    draft: result.draft || null, prefill: result.prefill || null,
    busy: false, modelNote: '', applyLabel: payload.applyLabel || '',
    onApply: payload.onApply || null, checked: {},
  })
  if (payload.askModel === false) return
  if (!inTauriEnv()) { inspector.modelNote = $t('浏览器预览：规则层结果'); return }
  inspector.busy = true
  try {
    const context = buildContext({
      scene: payload.scene || 'incident', asset: payload.asset || null,
      selection: payload.selection || null, scope: 'read_only',
      evidenceRefs: (payload.evidence || []).map(e => `${e.label}:${String(e.value).slice(0, 120)}`),
    })
    const res = await fusionDiagnose({ context })
    const diag = res?.diagnosis || res
    const summary = diag?.summary || diag?.conclusion || ''
    if (summary) inspector.findings = [...inspector.findings,
      { level: 'info', text: summary }]
    if (res?.fallback_reason) inspector.modelNote = $t('无模型：规则层结果')
  } catch (e) {
    inspector.modelNote = $t('模型未返回：{0}（规则层结果）', [errText(e).slice(0, 120)])
  } finally { inspector.busy = false }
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
  { id: 'redis.key', kind: 'redis', label: '解读', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.redisKey(c.meta) },
  { id: 'conn.diagnose', kind: 'conn', label: '诊断', icon: 'mdi-creation-outline', risk: 'read', run: c => rules.connFailure(c.text) },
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
    askModel: ctx.askModel,
  })
}

// SQL 报错条修复：草稿应用只填回编辑器，不运行
export function aiFixSql({ sql, error, asset, objectName, apply }) {
  return runAiAction('sql.fix', { text: sql, error, asset, objectName,
    selection: sql, evidence: error ? [{ label: $t('报错'), value: error }] : [],
    applyLabel: $t('填回编辑器'), onApply: apply })
}
