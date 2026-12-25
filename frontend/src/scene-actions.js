// 场景链动作构建（阶段 1）：数据库右键建自动化、连接右键、
// 自动化失败四按钮、AI 建议落点——各处共用同一组意图构建，
// 不再各拼各的。草稿恒停用未授权（sanitizeExternalDraft 再兜底），
// 命令/SQL/设计器变更恒 prefill 只填不执行。
import { t as $t } from './locales/index.js'
import { sanitizeExternalDraft } from './app-intent.js'
import { traceFromRun, mergeTrace, tracePromptSuffix } from './api/trace-chain.js'

export const targetOf = (asset, type = 'database') => ({
  type, asset_id: String(asset?.raw?.id ?? asset?.id ?? ''),
  label: asset?.name || '', host: asset?.host || '',
  port: asset?.port || 0, container: '',
})
export const draftIntent = (source, draft) => ({
  kind: 'open-automation-draft', mode: 'prefill', source, target: {},
  payload: { draft: sanitizeExternalDraft(draft) },
})
export const step = (id, name, action, config = {}, approval = false) =>
  ({ id, name, action, config, timeout_secs: 600, approval })

// ---------- 数据库右键建自动化 ----------
/** 表/库右键子菜单四项。ctx: {asset, db, table}。
 *  时间留空待选（schedule 空 cron），连接/库/表/动作预填。 */
export function dbAutomationDrafts({ asset, db = '', table = '' } = {}) {
  const where = table ? `${db}.${table}` : db
  const src = { module: 'database', label: $t("表右键：{0}", [where]) }
  const base = (name, steps, triggers = []) => draftIntent(src, {
    name, enabled: false, authorized: false,
    targets: [targetOf(asset)], steps, triggers,
    schedule: { cron: '' },
  })
  return [
    { key: 'backup-table', label: '定时备份这张表',
      intent: base($t("定时备份 {0}", [where]),
        [step('s1', '备份库/表', 'backup_db',
          { schema: db, tables: table ? [table] : [], dir: '', keep: 7,
            include_structure: true, include_data: true })]) },
    { key: 'backup-db', label: '定时备份这个库',
      intent: base($t("定时备份库 {0}", [db]),
        [step('s1', '备份库/表', 'backup_db',
          { schema: db, tables: [], dir: '', keep: 7,
            include_structure: true, include_data: true })]) },
    { key: 'archive-cleanup', label: '定时归档清理',
      intent: base($t("定时归档清理 {0}", [where]),
        [step('s1', '清理旧数据', 'cleanup_data',
          { table, where: '', batch_size: 1000, max_rows: 10000,
            allow_all: false }, true)]) },
    { key: 'growth-monitor', label: '表增长监控告警',
      intent: base($t("表增长监控 {0}", [where]),
        [step('s1', '一键巡检', 'patrol', { allow_offline: false })],
        [{ type: 'feed', config: { event: 'alert_firing' } }]) },
    { key: 'slow-patrol', label: '慢查询巡检',
      intent: base($t("慢查询巡检 {0}", [asset?.name || '']).trim(),
        [step('s1', '慢查询采集', 'slow_query', { limit: 50 })]) },
  ]
}
/** 连接右键：建备份任务草稿（库留空待选）。 */
export function connBackupDraftIntent(asset) {
  return draftIntent({ module: 'connection', label: $t("连接右键：{0}", [asset?.name || '']) }, {
    name: $t("定时备份 {0}", [asset?.name || '']).trim(), enabled: false,
    authorized: false, targets: [targetOf(asset)],
    steps: [step('s1', '备份库/表', 'backup_db',
      { schema: asset?.raw?.database || asset?.database || '', tables: [],
        dir: '', keep: 7, include_structure: true, include_data: true })],
    schedule: { cron: '' },
  })
}
/** 复制连接信息：完整连接串但密码脱敏不复制（恒定占位，不读真密码）。 */
export function connectionInfoText(asset) {
  const raw = asset?.raw || {}
  const kind = String(raw.kind || asset?.kind || asset?.type || '').toLowerCase()
  const host = asset?.host || raw.host || ''
  const port = asset?.port || raw.port || ''
  const user = asset?.user || raw.username || raw.user || ''
  const db = raw.database || asset?.database || ''
  const scheme = { mysql: 'mysql', mariadb: 'mysql', postgres: 'postgresql',
    postgresql: 'postgresql', redis: 'redis', mongo: 'mongodb',
    mongodb: 'mongodb', ssh: 'ssh', ftp: 'ftp', sftp: 'sftp',
    docker: 'docker', sql_server: 'sqlserver', clickhouse: 'clickhouse' }[kind] || kind
  const auth = user ? `${encodeURIComponent(user)}:***@` : ''
  const url = host
    ? `${scheme}://${auth}${host}${port ? ':' + port : ''}${db ? '/' + db : ''}`
    : ''
  const lines = [
    $t("名称：{0}", [asset?.name || '']),
    $t("类型：{0}", [asset?.type || kind]),
    host ? $t("主机：{0}{1}", [host, port ? ':' + port : '']) : '',
    user ? $t("用户：{0}", [user]) : '',
    db ? $t("数据库：{0}", [db]) : '',
    url ? $t("连接串（密码已脱敏）：{0}", [url]) : '',
  ].filter(Boolean)
  return lines.join('\n')
}
/** 连接 -> 监控源 id（与 monitor-store syncSources 同口径）。 */
export function monitorSourceIdForAsset(asset) {
  const kind = String(asset?.raw?.kind || asset?.kind || '').toLowerCase()
  if (kind === 'ssh' || (asset?.type === 'SSH' && kind !== 'ftp'))
    return 'ssh:' + asset.id
  if (kind === 'docker' || asset?.type === 'Docker')
    return 'docker:' + asset.id
  return null
}

// ---------- 慢查询/统计异常下一步 ----------
/** ctx: {asset, db, table, sql, columns, error, statsText}。
 *  建索引走 open-designer 预填索引变更（不自动保存执行）。 */
export function slowQueryActions({ asset, db = '', table = '', sql = '',
  columns = [], statsText = '', evidence = '' } = {}) {
  statsText = statsText || evidence
  // 表名/列从 SQL 提取（提取不到如实留空，设计器里由用户补）
  if (!table && sql) {
    const m = String(sql).match(/\bfrom\s+[`"[]?([\w.]+)/i)
    if (m) { const parts = m[1].split('.'); table = parts[parts.length - 1]
      if (!db && parts.length > 1) db = parts[parts.length - 2] }
  }
  if (!columns.length && sql) {
    const wm = String(sql).match(/\bwhere\s+[`"[]?(\w+)/i)
    if (wm) columns = [wm[1]]
  }
  const assetId = String(asset?.raw?.id ?? asset?.id ?? '')
  const src = { module: 'slow-query', label: $t("慢查询：{0}", [table || db]) }
  const idxName = `idx_${table || 'table'}_${(columns[0] || 'col')}`
    .replace(/[^A-Za-z0-9_]/g, '_')
  return [
    { key: 'add-index', label: '建索引',
      intent: { kind: 'open-designer', mode: 'prefill', source: src,
        target: { assetId, db, table },
        payload: { prefill: { indexes: columns.length
          ? [{ name: idxName, columns: [...columns], unique: false }] : [] } } } },
    { key: 'ask-ai', label: '问 AI',
      intent: { kind: 'ask-ai', mode: 'prefill', source: src,
        target: { assetId, db, table },
        payload: { context: { asset_id: assetId, asset_name: asset?.name || '',
            selection: { db, table },
            evidence: [{ id: 'slow-query', kind: 'slow_query',
              title: $t('慢查询样本'), detail: (statsText || sql || '').slice(0, 500),
              source_ref: assetId }] },
          text: [
          '帮我分析这条慢查询/表统计异常，给出索引与改写建议（只建议，不直接执行）：',
          $t("连接：{0}，库：{1}，表：{2}", [asset?.name || '', db, table]),
          sql ? `SQL：${sql}` : '',
          statsText ? $t("统计：{0}", [statsText]) : '',
          ].filter(Boolean).join('\n') } } },
    { key: 'patrol', label: '建巡检任务',
      intent: dbAutomationDrafts({ asset, db, table })
        .find(d => d.key === 'slow-patrol').intent },
  ]
}

// ---------- 自动化失败四按钮（首页失败卡 + 运行中心共用） ----------
/** run: {id(runId), task_id, task_name, status, error, target_label,
 *  steps}; recentRuns: 最近三次（含本次）[{status,error,finished_at}]。
 *  重试恒 confirm-execute 且只重试失败目标（后端 schedule_retry_failed
 *  按 run_detail 失败目标过滤，识别不了明确报错不整任务重跑）。 */
export function failureActions(run, recentRuns = []) {
  const src = { module: 'automation-failure', label: $t("失败：{0}", [run?.task_name || '']),
    trace: mergeTrace(run?.trace, traceFromRun(run)) }
  const target = { taskId: run?.task_id || '', runId: run?.id || '' }
  const failedTargets = [...new Set((run?.steps || []).flatMap(st =>
    (st.targets || []).filter(t => ['failed', 'timeout'].includes(t.status))
      .map(t => `${st.name || st.action} → ${t.target}`)))]
  const recentText = (recentRuns || []).slice(0, 3).map((r, i) =>
    $t("第{0}次：{1}{2}", [i + 1, r.status, r.error ? `（${String(r.error).slice(0, 200)}）` : ''])
    ).join('\n')
  return [
    { key: 'retry', label: '重试失败目标',
      intent: { kind: 'retry-run', mode: 'confirm-execute', source: src,
        target, payload: { failedTargets, taskName: run?.task_name || '' } } },
    { key: 'log', label: '看日志',
      intent: { kind: 'open-run', mode: 'execute', source: src, target,
        payload: {} } },
    { key: 'ask-ai', label: '问 AI 分析',
      intent: { kind: 'ask-ai', mode: 'prefill', source: src, target,
        payload: { context: { selection: { task_id: run?.task_id || '',
              run_id: run?.id || '' },
            time_range: run?.started_at ? { from_ms: run.started_at * (run.started_at > 1e12 ? 1 : 1000),
              to_ms: run.finished_at ? run.finished_at * (run.finished_at > 1e12 ? 1 : 1000) : null } : null,
            evidence: [{ id: `run-${run?.id || 'unknown'}`, kind: 'log',
              title: $t('自动化运行失败'), detail: String(run?.error || '').slice(0, 500),
              source_ref: run?.id || '' }] },
          text: [
          '帮我分析这个自动化任务为什么失败，并给出修复建议（只建议，不直接改任务或重试）：',
          $t("任务：{0}（{1}）", [run?.task_name || '', run?.task_id || '']),
          $t("失败目标：{0}", [failedTargets.join('、') || run?.target_label || '未识别']),
          $t("错误：{0}", [run?.error || '（无错误文本，看运行日志）']),
          recentText ? $t("最近三次运行：\n{0}", [recentText]) : '',
          ].filter(Boolean).join('\n') + tracePromptSuffix(src.trace) } } },
    { key: 'edit', label: '改任务',
      intent: { kind: 'open-run', mode: 'execute', source: src,
        target: { taskId: run?.task_id || '' },
        payload: { editTask: true } } },
  ]
}
/** 首页 feed 失败卡 -> run 形状（后端 feed item 带 task/run 引用时）。 */
export function runFromFeedItem(item) {
  const q = item?.quick || {}
  return {
    id: item?.run_id || q.run_id || '',
    task_id: item?.task_id || q.payload || item?.action?.target || '',
    task_name: item?.task_name || item?.title || '',
    status: 'failed', error: item?.body || '', steps: item?.steps || [],
  }
}

// ---------- AI 建议落点 ----------
/** Agent 结构化建议 -> 意图。suggestion:
 *  {kind:'designer'|'automation'|'query'|'terminal', asset_id, db, table,
 *   sql, command, draft, title}。AI 来源恒 prefill（路由器再强制降级）。 */
export function suggestionIntent(suggestion = {}, localTerminalId = '') {
  const src = { module: 'agent', label: suggestion.title || 'AI 建议' }
  const assetId = suggestion.asset_id != null
    ? String(suggestion.asset_id) : undefined
  switch (suggestion.kind) {
    case 'designer':
      return { kind: 'open-designer', mode: 'prefill', source: src,
        target: { assetId, db: suggestion.db || suggestion.schema || '',
          schema: suggestion.schema || suggestion.db || '',
          table: suggestion.table || '' },
        payload: { prefill: { indexes: suggestion.indexes
          || suggestion.draft?.indexes || [] } } }
    case 'automation':
      return { kind: 'open-automation-draft', mode: 'prefill', source: src,
        target: {},
        payload: { draft: sanitizeExternalDraft(suggestion.draft || {}) } }
    case 'query':
      return { kind: 'open-query', mode: 'prefill', source: src,
        target: { assetId, db: suggestion.db || '', table: suggestion.table || '' },
        payload: { sql: suggestion.sql || '' } }
    case 'terminal':
      return { kind: 'open-terminal', mode: 'prefill', source: src,
        target: { assetId: assetId || localTerminalId || undefined },
        payload: { command: suggestion.command || '' } }
    default:
      return null
  }
}
export const SUGGESTION_LABEL = {
  designer: '在设计器打开', automation: '生成自动化草稿',
  query: '在查询页打开', terminal: '在终端打开',
}
/** 工具卡 -> 建议动作（open_designer/create_automation_draft/
 *  open_terminal_prefill 三个落点工具的 args/card 归一）。 */
export function suggestionFromTool(tool, args = {}, card = {}) {
  const a = { ...args, ...(card?.suggestion || {}) }
  if (tool === 'open_designer')
    return { kind: 'designer', asset_id: a.asset_id, db: a.schema || a.db,
      schema: a.schema, table: a.table, indexes: a.indexes || [],
      reason: a.reason || '',
      title: a.title || 'AI 建议：表结构变更' }
  if (tool === 'create_automation_draft')
    return { kind: 'automation', draft: a.draft || a,
      title: a.title || a.name || 'AI 建议：自动化草稿' }
  if (tool === 'open_terminal_prefill')
    return { kind: 'terminal', asset_id: a.asset_id,
      command: a.command, title: a.title || 'AI 建议：终端命令' }
  if (tool === 'open_query_prefill')
    return { kind: 'query', asset_id: a.asset_id, db: a.schema || a.db,
      table: a.table, sql: a.sql, title: a.title || 'AI 建议：查询' }
  return null
}
