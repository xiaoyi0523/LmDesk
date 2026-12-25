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
  // D07：元组整体 JSON 编码，值内控制字符不会跨列移位碰撞
  return JSON.stringify(pk)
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

// ---- D01–D04/D08 契约纯逻辑（单测覆盖） ----

/**
 * D01 备份范围：空表 = []（整库），显式 include_structure/include_data。
 * 结构与数据都不选直接抛错，不让后端默认 true 扩大导出范围。
 */
export function buildBackupScope(tablesText, structure, data) {
  if (!structure && !data) throw new Error($t('备份范围至少包含结构或数据之一'))
  const tables = String(tablesText || '').split(',').map((s) => s.trim()).filter(Boolean)
  return { tables, include_structure: !!structure, include_data: !!data }
}

/** D01/D02 备份计划：保留份数走 keep；已有计划带 id+version 乐观并发。 */
export function buildBackupPlan({ existing, assetId, assetName, schema, scope, dir, intervalHours, retain }) {
  const keep = Math.max(0, Math.floor(Number(retain) || 0))
  return {
    id: existing?.id || '',
    asset_id: assetId || '',
    asset_name: assetName || '',
    schema: schema || null,
    scope,
    dir,
    interval_hours: Math.max(0, Math.floor(Number(intervalHours) || 0)),
    keep,
    last_run_at: existing?.last_run_at ?? null,
    enabled: true,
    version: existing?.version ?? 0,
  }
}

/**
 * D03 XLSX 映射：与 Rust XlsxColumnMapping 对齐
 * （source_index/source_name、target、target_type 枚举、null_token）。
 * 界面类型 integer/boolean 在此翻译为后端 number/bool。
 */
export function buildXlsxMappings(mappings) {
  const typeMap = { text: 'text', integer: 'number', number: 'number', date: 'date', boolean: 'bool', bool: 'bool' }
  return (mappings || [])
    .filter((m) => String(m.target_column ?? m.target ?? '').trim())
    .map((m) => ({
      source_index: Number.isInteger(m.source_index) ? m.source_index : null,
      source_name: m.source_name || m.source_column || null,
      target: String(m.target_column ?? m.target).trim(),
      target_type: typeMap[m.target_type] || 'text',
      nullable: m.nullable !== false,
      null_token: m.null_marker ?? m.null_token ?? 'NULL',
      keep_empty_string: !!m.keep_empty_string,
    }))
}

/**
 * D03 导入结果归一化：后端返回 { mapped: {rows, errors, skipped_empty}, inserted }。
 * 预览行数与实写行数分开，坏行读 mapped.errors，成功后渲染不抛错。
 */
export function normalizeXlsxReport(result, apply) {
  const mapped = result?.mapped || {}
  const errors = Array.isArray(mapped.errors) ? mapped.errors : []
  return {
    applied: !!apply,
    previewRows: Array.isArray(mapped.rows) ? mapped.rows.length : 0,
    inserted: Number(result?.inserted) || 0,
    skippedEmpty: Number(mapped.skipped_empty) || 0,
    errors,
    badRows: new Set(errors.map((e) => `${e.sheet}#${e.row}`)).size,
  }
}

/** D04 迁移计划是否需人工确认降级：以 executable 为准（列级 needs_decision 汇总）。 */
export function migrateNeedsDecision(plan) {
  if (!plan) return false
  if (plan.executable === false) return true
  return (plan.columns || []).some((c) => c.needs_decision)
}

/** D04 预览绑定键：双端身份+表+模式任一变化都使旧预览失效。 */
export function migrateBindingKey({ sourceId, sourceSchema, table, targetId, targetSchema, replace }) {
  return [sourceId || '', sourceSchema || '', String(table || '').trim(),
    targetId || '', targetSchema || '', replace ? 'replace' : 'create'].join('\u001f')
}

/** D04 迁移结果归一化：读 verify.matched/notes 与真实计数。 */
export function normalizeMigrateResult(result) {
  const verify = result?.verify || {}
  return {
    copiedRows: Number(result?.copied_rows) || 0,
    sourceRows: Number(verify.source_rows) || 0,
    targetRows: Number(verify.target_rows) || 0,
    matched: verify.matched === true,
    notes: Array.isArray(verify.notes) ? verify.notes : [],
    stagingTable: result?.staging_table || null,
    rollbackTable: result?.rollback_table || null,
    switched: result?.switched === true,
  }
}

/**
 * D08 恢复结果分项展示：执行完成 / 数据核对 / 是否原子 / 补偿副本
 * 分别成行，核验异常不被 message 吞掉。
 */
export function restoreResultLines(result) {
  if (!result) return []
  const verify = result.verify || {}
  const lines = [
    { kind: 'done', text: $t('恢复执行完成') },
    verify.matched
      ? { kind: 'ok', text: $t('数据核对一致') }
      : { kind: 'err', text: $t('数据核对不一致，请看下方差异') },
    result.atomic
      ? { kind: 'ok', text: $t('单事务原子恢复') }
      : { kind: 'warn', text: $t('非原子恢复（该引擎不支持事务回滚）') },
  ]
  if (result.pre_backup_path) {
    lines.push({ kind: 'ok', text: $t('恢复前补偿备份：{0}', [result.pre_backup_path]) })
  } else if (result.pre_backup_error) {
    lines.push({ kind: 'warn', text: $t('无恢复前补偿备份：{0}', [result.pre_backup_error]) })
  }
  for (const note of verify.notes || []) lines.push({ kind: 'err', text: note })
  for (const [table, expected, actual] of verify.table_rows || []) {
    if (expected !== actual) {
      lines.push({ kind: 'err', text: $t('表 {0} 行数：备份 {1} / 恢复后 {2}', [table, expected, actual]) })
    }
  }
  return lines
}

/** D08 清单行展示：字段为 kind/bytes，缺失如实占位不出现 NaN。 */
export function manifestDisplay(manifest) {
  const bytes = Number(manifest?.bytes)
  return {
    engine: manifest?.kind || '—',
    sizeKb: Number.isFinite(bytes) ? (bytes / 1024).toFixed(1) : '—',
    checksum: String(manifest?.checksum || '').slice(0, 8) || '—',
    manual: manifest?.manual !== false,
    planId: manifest?.plan_id || null,
  }
}
