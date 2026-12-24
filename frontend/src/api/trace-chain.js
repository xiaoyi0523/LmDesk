// 工作流生态可追溯（审计五第三节-2）：告警→诊断→AI 解释→自动化
// 草稿→运行复盘链路上，每一步都携带同一份来源引用（trace），
// 落点据此能点回原始 incident / run / asset / 任务 revision，
// 而不是只有跨页跳转和本地状态提示。
// trace 形状（全部可选，缺失即不生成对应链接，绝不编造 id）：
// { incidentId, ruleId, runId, taskId, taskName, assetId, assetName,
//   sourceId, revision, origin }  revision = 任务/规则版本标识
//   （后端给出什么存什么：数字、hash、时间戳均可，展示时原样带出）。

import { t as $t } from '../locales/index.js'
const str = (v) => (v == null || v === '' ? '' : String(v))

/** 归一化来源引用：只保留已知字段、统一成字符串，空字段剔除。 */
export function normalizeTrace(input = {}) {
  if (!input || typeof input !== 'object') return null
  const t = {
    incidentId: str(input.incidentId ?? input.incident_id),
    ruleId: str(input.ruleId ?? input.rule_id),
    runId: str(input.runId ?? input.run_id),
    taskId: str(input.taskId ?? input.task_id),
    taskName: str(input.taskName ?? input.task_name),
    assetId: str(input.assetId ?? input.asset_id ?? input.ssh_asset_id),
    assetName: str(input.assetName ?? input.asset_name ?? input.source_name),
    sourceId: str(input.sourceId ?? input.source_id),
    revision: str(input.revision ?? input.task_revision ?? input.version),
    origin: str(input.origin),
  }
  for (const k of Object.keys(t)) if (!t[k]) delete t[k]
  return Object.keys(t).length ? t : null
}

/** 告警 incident -> trace（告警是链路起点）。 */
export function traceFromIncident(incident) {
  if (!incident) return null
  return normalizeTrace({
    incidentId: incident.id,
    ruleId: incident.rule_id,
    assetId: incident.ssh_asset_id || '',
    assetName: incident.source_name,
    sourceId: incident.source_id,
    revision: incident.rule_revision ?? incident.revision,
    origin: 'alert',
  })
}

/** 自动化运行记录 -> trace（运行复盘点回原始 run/任务/资产）。
 *  run 形状兼容运行中心与 feed：{id/run_id, task_id, task_name,
 *  revision/task_revision, asset_id, target_label}。 */
export function traceFromRun(run) {
  if (!run) return null
  return normalizeTrace({
    runId: run.id ?? run.run_id,
    taskId: run.task_id,
    taskName: run.task_name,
    assetId: run.asset_id ?? run.target_asset_id,
    assetName: run.asset_name ?? run.target_label,
    revision: run.revision ?? run.task_revision ?? run.spec_revision,
    origin: 'run',
  })
}

/** 合并两段 trace（后段补前段缺失字段，同名字段以后段为准——
 *  如草稿生成运行后 runId 应更新、incidentId 应保留）。 */
export function mergeTrace(base, extra) {
  const a = normalizeTrace(base) || {}
  const b = normalizeTrace(extra) || {}
  const merged = { ...a, ...b }
  return Object.keys(merged).length ? merged : null
}

/** revision 展示文本：有则「rev xxx」，没有明确说未记录，不假装有版本。 */
export function revisionLabel(trace) {
  const rev = normalizeTrace(trace)?.revision
  return rev ? `rev ${rev}` : ''
}

/** trace -> 可点击回溯链接清单（每条带可直接 dispatch 的场景意图）。
 *  只生成 id 真实存在的链接：run->运行中心、asset->连接、
 *  source->监控、task->自动化任务。label 为中文源串（走 i18n）。 */
export function traceLinks(trace) {
  const t = normalizeTrace(trace)
  if (!t) return []
  const links = []
  const source = { module: 'trace', label: '来源回溯', trace: t }
  if (t.runId || t.taskId)
    links.push({ key: 'run', label: '原始运行',
      detail: [t.taskName, t.runId && `#${t.runId}`, revisionLabel(t)]
        .filter(Boolean).join(' · '),
      intent: { kind: 'open-run', mode: 'execute', source,
        target: { taskId: t.taskId || '', runId: t.runId || '' },
        payload: { trace: t } } })
  if (t.assetId)
    links.push({ key: 'asset', label: '原始连接',
      detail: t.assetName || t.assetId,
      intent: { kind: 'open-conn', mode: 'execute', source,
        target: { assetId: t.assetId }, payload: { trace: t } } })
  if (t.sourceId)
    links.push({ key: 'monitor', label: '监控来源',
      detail: t.assetName || t.sourceId,
      intent: { kind: 'open-monitor', mode: 'execute', source,
        target: { monitorSourceId: t.sourceId, monitorTab: 'overview' },
        payload: { trace: t } } })
  if (t.incidentId)
    links.push({ key: 'incident', label: '原始告警',
      detail: t.ruleId ? `${t.incidentId} · ${t.ruleId}` : t.incidentId,
      // 告警中心无独立 hash 落点：跳监控总览并带 incidentId，
      // 告警面板据 payload 高亮；不编造不存在的页面。
      intent: { kind: 'open-monitor', mode: 'execute', source,
        target: { monitorSourceId: t.sourceId || 'local',
          monitorTab: 'overview' },
        payload: { trace: t, highlightIncident: t.incidentId } } })
  return links
}

/** 五步链路视图模型：每步 {key,label,done,trace,links}。
 *  输入各步已有产物（缺失步 done=false、links 为空，如实展示未走完）。 */
export function chainSteps({ incident = null, diagnosis = null,
  ai = null, draft = null, run = null } = {}) {
  const base = traceFromIncident(incident)
  const step = (key, label, artifact, extra) => {
    const trace = mergeTrace(base, extra)
    return { key, label, done: !!artifact, trace,
      revision: revisionLabel(trace), links: traceLinks(trace) }
  }
  return [
    step('alert', '告警', incident, null),
    step('diagnosis', '诊断证据', diagnosis,
      diagnosis?.trace || (diagnosis ? { origin: 'diagnosis' } : null)),
    step('ai', 'AI 解释', ai,
      ai?.trace || (ai ? { origin: 'ai' } : null)),
    step('draft', '自动化草稿', draft,
      draft?.trace || (draft
        ? { taskId: draft.task_id ?? draft.id, taskName: draft.name,
            revision: draft.revision, origin: 'draft' } : null)),
    step('run', '运行复盘', run, traceFromRun(run)),
  ]
}

/** 把 trace 钉进自动化草稿（草稿保存/启用后仍可回溯到原始告警）。
 *  返回新对象，不改原草稿；草稿本身仍是停用未授权（由调用方保证）。 */
export function attachTraceToDraft(draft, trace) {
  if (!draft || typeof draft !== 'object') return draft
  const t = normalizeTrace(trace)
  if (!t) return draft
  return { ...draft, trace: mergeTrace(draft.trace, t) }
}

/** AI 提问文本尾部附来源引用行：模型解释与原始告警/run 可对账。 */
export function tracePromptSuffix(trace) {
  const t = normalizeTrace(trace)
  if (!t) return ''
  const parts = [
    t.incidentId && $t("告警 {0}", [t.incidentId]),
    t.runId && $t("运行 #{0}", [t.runId]),
    t.taskId && $t("任务 {0}", [t.taskName || t.taskId]),
    t.assetName && $t("连接 {0}", [t.assetName]),
    revisionLabel(t),
  ].filter(Boolean)
  return parts.length ? $t("\n来源引用：{0}", [parts.join(' · ')]) : ''
}
