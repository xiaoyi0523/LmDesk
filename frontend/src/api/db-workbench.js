// 数据库工作台 API（路线图 DB01–DB15）：命令封装 + 纯逻辑辅助。
import { invoke } from './tauri.js'
import { guardedWrite } from './write-guard.js'
import { basePreview } from '../components/safety/safety.js'
import { t as $t } from '../locales/index.js'

// SAFE02/03/06：工作台写入口统一预览确认；无通用旧值快照的明示不可恢复
function wbGuard(asset, action, summary, run, extra = {}) {
  return guardedWrite({
    asset: asset || {}, entrypoint: 'table', action, title: action,
    detail: summary, riskAction: extra.riskAction || 'table_edit',
    preview: basePreview(asset || {}, {
      database: extra.database || asset?.database || '', table: extra.table || '',
      summary, changes: extra.changes || [],
      estimatedRows: extra.estimatedRows ?? null,
      deleteCount: extra.deleteCount ?? 0, filter: summary,
    }),
    recoverySupport: extra.recoverySupport || 'unsupported',
    snapshot: extra.snapshot || { kind: 'unsupported', recoverable: false,
      note: $t('该操作未保存通用快照，不可自动恢复') },
  }, run, { skipPreview: !!extra.skipPreview })
}

export const wbQueryStart = (asset, request) => invoke('wb_query_start', { asset, request })
export const wbQueryStatus = (taskId) => invoke('wb_query_status', { taskId })
export const wbQueryStop = (taskId) => invoke('wb_query_stop', { taskId })
export const wbQueryAbandon = (taskId) => invoke('wb_query_abandon', { taskId })
export const wbQueryExportResult = (taskId, outcomeIndex, format, path) =>
  invoke('wb_query_export_result', { taskId, outcomeIndex, format, path })
export const wbTxAction = (asset, tabId, action) => invoke('wb_tx_action', { asset, tabId, action })
export const wbTxState = (tabId) => invoke('wb_tx_state', { tabId })
export const wbSessionClose = (tabId, force) => invoke('wb_session_close', { tabId, force: !!force })
export const wbTableFilter = (asset, schema, table, conditions, sorts, tiebreakers, page, pageSize, cursor = null) =>
  invoke('wb_table_filter', { asset, schema: schema || null, table, conditions, sorts, tiebreakers, page, pageSize, cursor })
export const wbFilterPresetsList = () => invoke('wb_filter_presets_list')
export const wbFilterPresetSave = (preset) => invoke('wb_filter_preset_save', { preset })
export const wbFilterPresetDelete = (id) => invoke('wb_filter_preset_delete', { id })
export const wbDraftsList = () => invoke('wb_drafts_list')
export const wbDraftSave = (draft) => invoke('wb_draft_save', { draft })
export const wbDraftDelete = (id) => invoke('wb_draft_delete', { id })
export const wbSnippetsList = () => invoke('wb_snippets_list')
export const wbSnippetSave = (snippet) => invoke('wb_snippet_save', { snippet })
export const wbSnippetDelete = (id) => invoke('wb_snippet_delete', { id })
export const wbTemplateParams = (sql) => invoke('wb_template_params', { sql })
export const wbExplain = (asset, sql, analyze) => invoke('wb_explain', { asset, sql, analyze: !!analyze })
export const wbExplainCompare = (asset, sqlBefore, sqlAfter, analyze) =>
  invoke('wb_explain_compare', { asset, sqlBefore, sqlAfter, analyze: !!analyze })
export const wbXlsxPreview = (path) => invoke('wb_xlsx_preview', { path })
export const wbXlsxImport = (asset, path, sheetName, headerRow, mappings, schema, table, apply, opts = {}) => {
  const run = () => invoke('wb_xlsx_import', { asset, path, sheetName, headerRow, mappings, schema: schema || null, table, apply: !!apply })
  return apply ? wbGuard(asset, '导入 XLSX', $t('从 {0} 导入到表 {1}', [path, table]), run,
    { database: schema, table, skipPreview: opts.skipPreview }) : run()
}
export const wbXlsxExport = (sheetName, columns, rows, textColumns, dateColumns, path) =>
  invoke('wb_xlsx_export', { sheetName, columns, rows, textColumns, dateColumns, path })
export const wbDictionaryExport = (asset, schema, format, path) =>
  invoke('wb_dictionary_export', { asset, schema: schema || null, format, path })
export const wbMigratePlan = (source, schema, table, target, targetSchema) =>
  invoke('wb_migrate_plan', { source, schema: schema || null, table, target, targetSchema: targetSchema || null })
export const wbMigrateExecute = (source, schema, table, target, targetSchema, replace, confirmDecisions, opts = {}) =>
  wbGuard(target, '跨库迁移',
    $t('迁移表 {0} 到目标连接{1}', [table, replace ? $t('（整表覆盖，默认不选）') : '']),
    () => invoke('wb_migrate_execute', {
      source, schema: schema || null, table, target, targetSchema: targetSchema || null,
      replace: !!replace, confirmDecisions: !!confirmDecisions,
    }), { database: targetSchema, table, riskAction: 'sync',
      deleteCount: replace ? null : 0, skipPreview: opts.skipPreview })
export const wbTestdataPreview = (asset, schema, table, count, seed, rules) =>
  invoke('wb_testdata_preview', { asset, schema: schema || null, table, count, seed, rules })
export const wbTestdataApply = (asset, schema, table, count, seed, rules, opts = {}) =>
  wbGuard(asset, '生成测试数据', $t('向表 {0} 生成 {1} 行测试数据', [table, count]),
    () => invoke('wb_testdata_apply', { asset, schema: schema || null, table, count, seed, rules }),
    { database: schema, table, estimatedRows: count, skipPreview: opts.skipPreview })
export const wbTestdataCleanup = (asset, cleanupSql, opts = {}) =>
  wbGuard(asset, '清理测试数据', $t('执行清理 SQL：{0}', [String(cleanupSql).slice(0, 200)]),
    () => invoke('wb_testdata_cleanup', { asset, cleanupSql }),
    { riskAction: 'delete_rows', deleteCount: null, skipPreview: opts.skipPreview })
export const wbBatchEditPreview = (asset, schema, table, changeset) =>
  invoke('wb_batch_edit_preview', { asset, schema: schema || null, table, changeset })
export const wbBatchEditApply = (asset, schema, table, changeset, opts = {}) => {
  const rows = changeset?.rows || []
  const changes = rows.flatMap(r => (r.changes || []).map(c => ({
    field: c.column, before: c.old_value ?? null, after: c.new_value ?? null })))
  return wbGuard(asset, '提交表格修改',
    $t('批量编辑表 {0}：{1} 行、{2} 处修改', [table, rows.length, changes.length]),
    () => invoke('wb_batch_edit_apply', { asset, schema: schema || null, table, changeset }),
    { database: schema, table, changes, estimatedRows: rows.length,
      recoverySupport: 'snapshot_restore',
      snapshot: { kind: 'table-changeset', table, database: schema || '',
        before: rows, after: changes, changeset, recoverable: true },
      skipPreview: opts.skipPreview })
}
export const wbBackupCreate = (asset, schema, scope, dir) =>
  invoke('wb_backup_create', { asset, schema: schema || null, scope, dir })
export const wbBackupList = (dir) => invoke('wb_backup_list', { dir })
export const wbBackupRestore = (asset, dir, manifestId, opts = {}) =>
  wbGuard(asset, '恢复业务库备份', $t('从 {0} 恢复备份 {1}（覆盖当前数据）', [dir, manifestId]),
    () => invoke('wb_backup_restore', { asset, dir, manifestId }),
    { riskAction: 'sync', deleteCount: null, skipPreview: opts.skipPreview })
export const wbBackupPlansList = () => invoke('wb_backup_plans_list')
export const wbBackupPlanSave = (plan) => invoke('wb_backup_plan_save', { plan })
export const wbBackupPlanDelete = (id) => invoke('wb_backup_plan_delete', { id })
export const wbBackupRunDue = () => invoke('wb_backup_run_due')
export const wbStoreBackupPreview = (path, password) => invoke('wb_store_backup_preview', { path, password })
export const wbStoreRestore = (path, password, opts = {}) =>
  wbGuard({}, '恢复连接库', $t('从 {0} 恢复本地连接库（替换当前连接与设置）', [path]),
    () => invoke('wb_store_restore', { path, password }),
    { riskAction: 'file_replace', skipPreview: opts.skipPreview })

// ---- 纯逻辑（单测覆盖） ----

let tabSeq = 0
/** 新建查询标签状态：各自保存 SQL/目标库/光标/结果/执行状态（DB04）。 */
export function createQueryTab(asset, database = '') {
  tabSeq += 1
  return {
    id: `wb-tab-${Date.now()}-${tabSeq}`,
    title: $t("查询 {0}", [tabSeq]),
    assetId: asset?.id || '',
    assetName: asset?.name || '',
    kind: asset?.kind || asset?.type || '',
    database,
    sql: '',
    cursor: 0,
    taskId: null,
    taskState: null,
    outcomes: [],
    activeOutcome: 0,
    message: '',
    tx: { autocommit: true, in_transaction: false, savepoints: [], pending_statements: 0 },
    dirty: false,
  }
}

export const TASK_STATE_LABELS = {
  queued: '排队中',
  running: '运行中',
  stop_requested: '已请求停止',
  server_terminated: '服务端已终止',
  unknown: '状态未知',
  completed: '已完成',
  failed: '执行失败',
  cancelled: '已取消',
}

export const isTaskTerminal = (state) =>
  ['server_terminated', 'unknown', 'completed', 'failed', 'cancelled'].includes(state)

/** 草稿对象（DB06：标明原连接，恢复不自动执行）。 */
export function tabToDraft(tab) {
  return {
    id: tab.id,
    asset_id: tab.assetId,
    asset_name: tab.assetName,
    kind: tab.kind,
    database: tab.database || null,
    title: tab.title,
    sql: tab.sql,
    cursor: tab.cursor || 0,
    updated_at: Math.floor(Date.now() / 1000),
    dirty: true,
  }
}

export function draftToTab(draft) {
  const tab = createQueryTab(
    { id: draft.asset_id, name: draft.asset_name, kind: draft.kind },
    draft.database || '',
  )
  tab.id = draft.id
  tab.title = draft.title || tab.title
  tab.sql = draft.sql || ''
  tab.cursor = draft.cursor || 0
  tab.dirty = true
  tab.restored = true
  return tab
}

/** 解析批量粘贴文本（TSV 优先，CSV 引号规则）— 与后端 parse_paste 同口径。 */
export function parsePaste(text) {
  const delimiter = text.includes('\t') ? '\t' : ','
  const rows = []
  let row = []
  let field = ''
  let inQuotes = false
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (inQuotes) {
      if (c === '"') {
        if (text[i + 1] === '"') { field += '"'; i++ } else inQuotes = false
      } else field += c
    } else if (c === '"' && field === '') inQuotes = true
    else if (c === delimiter) { row.push(field); field = '' }
    else if (c === '\n' || c === '\r') {
      if (c === '\r' && text[i + 1] === '\n') i++
      row.push(field); field = ''
      rows.push(row); row = []
    } else field += c
  }
  if (field !== '' || row.length) { row.push(field); rows.push(row) }
  while (rows.length && rows[rows.length - 1].every((f) => f === '')) rows.pop()
  return rows
}

/**
 * 变更集记录（DB15 前端镜像，与后端 ChangeSet 同规则）：
 * 按主键定位、保留最初旧值、改回原值移除。
 */
export function recordChange(changeset, pk, column, oldValue, newValue) {
  const key = pkKey(pk)
  let row = changeset.rows.find((r) => pkKey(r.pk) === key)
  if (!row) {
    row = { pk, changes: [], status: 'pending', message: null }
    changeset.rows.push(row)
  }
  const existing = row.changes.find((c) => c.column === column)
  if (existing) {
    if (existing.old_value === newValue) row.changes = row.changes.filter((c) => c.column !== column)
    else existing.new_value = newValue
  } else if (oldValue !== newValue) {
    row.changes.push({ column, old_value: oldValue, new_value: newValue })
  }
  changeset.rows = changeset.rows.filter((r) => r.changes.length)
  return changeset
}

export function pkKey(pk) {
  return pk.map(([k, v]) => `${k}=${JSON.stringify(v)}`).join('\u001f')
}

export function revertRow(changeset, pk) {
  const key = pkKey(pk)
  changeset.rows = changeset.rows.filter((r) => pkKey(r.pk) !== key)
  return changeset
}

/** 筛选条件值文本 -> JSON 值（数字/布尔/NULL 推断，其余文本）。 */
export function parseFilterValue(text) {
  const t = String(text ?? '').trim()
  if (t === '') return null
  if (/^-?\d+$/.test(t)) return Number(t)
  if (/^-?\d*\.\d+$/.test(t)) return Number(t)
  if (t === 'true') return true
  if (t === 'false') return false
  return t
}
