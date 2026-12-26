// 查询工作台：把第 1 批数据层接成页面可用的整套状态——
// 多结果集标签、固定、参数面板、草稿恢复条、未保存标识。
// MySQL 与通用数据库查询页共用；视图只负责把 run 的结果集喂进来。
import { ref, computed, watch, markRaw } from 'vue'
import { useQueryResults } from './use-query-results.js'
import { extractQueryParams, bindQueryParams } from '../utils/query-params.js'
import { storage as defaultStorage } from '../utils/storage.js'
import { publishTabStatus, publishExecContext } from '../utils/tab-status.js'

const isHistory = (v) => !!v && typeof v === 'object' && !Array.isArray(v)
export const sqlSummary = (sql, max = 42) => {
  const s = String(sql || '').replace(/\s+/g, ' ').trim()
  return s.length > max ? s.slice(0, max) + '…' : s
}

/**
 * opts: { assetId, dialect, sql(Ref), draft(useQueryDraft 返回值),
 *         restoredDraft, onActive(columns, rows), storage }
 */
export function useQueryWorkbench(opts = {}) {
  const store = (opts.storage || defaultStorage)
    .forConnection(opts.assetId ?? 'default')
  const qr = useQueryResults({ maxResults: 20, pageSize: 500 })

  // ---- 多结果集：新查询清未固定，固定保留；每条结果集一个标签 ----
  function pushSets(sets, meta, ms) {
    qr.clearUnpinned()
    const list = (Array.isArray(sets) ? sets : [sets]).filter(Boolean)
    const made = list.map((set, i) => {
      const columns = set.columns || []
      const rows = markRaw((set.rows || []).map((r) =>
        Array.isArray(r) ? r : columns.map((c) => r?.[c])))
      return qr.addResult({
        title: list.length > 1 ? `${i + 1}` : sqlSummary(meta?.sql),
        columns, rows,
        meta: { ...meta, ms, affected: set.affected ?? null,
          totalRows: set.totalRows ?? rows.length, setIndex: i },
      })
    })
    const first = made.find((r) => r.columns.length) || made[0]
    if (first) qr.activate(first.id)
    return made
  }
  watch(qr.active, (r) => opts.onActive?.(r?.columns || [], r?.rows || []),
    { flush: 'sync' }) // 同步回写旧 resultCols/resultRows，运行提示读到新行数

  // ---- 查询参数：随 SQL 变化识别，值/类型/历史走统一存储层 ----
  const paramDefs = computed(() => extractQueryParams(opts.sql?.value || ''))
  const paramValues = ref({})
  const history = ref(store.read('query-param-history', {}, { validate: isHistory }))
  watch(paramDefs, (defs) => {
    const next = { ...paramValues.value }
    for (const d of defs) {
      if (!next[d.key]) {
        const last = history.value[d.name]?.[0]
        next[d.key] = last
          ? { value: last.value, type: last.type || 'text' }
          : { value: '', type: 'text' }
      }
    }
    paramValues.value = next
  }, { immediate: true })
  const hasParams = computed(() => paramDefs.value.length > 0)
  /** 预览与执行同一入口；无参数原样返回，非法抛带参数名的错误。 */
  function boundSql(sqlText) {
    if (!extractQueryParams(sqlText).length) return sqlText
    return bindQueryParams(sqlText, paramValues.value,
      { dialect: opts.dialect }).sql
  }
  const boundPreview = computed(() => {
    try { return { sql: boundSql(opts.sql?.value || ''), error: '' } }
    catch (e) { return { sql: '', error: e.message } }
  })
  function recordParamHistory() {
    const next = { ...history.value }
    for (const d of paramDefs.value) {
      const v = paramValues.value[d.key]
      if (!v || v.value === '' || v.value == null) continue
      const list = (next[d.name] || []).filter((h) => h.value !== v.value)
      next[d.name] = [{ value: v.value, type: v.type, at: Date.now() },
        ...list].slice(0, 8)
    }
    history.value = next
    store.write('query-param-history', next, { validate: isHistory })
  }

  // ---- 草稿恢复条 + 未保存标识（dirty 供第 4 批标签圆点直接消费） ----
  const showDraftBar = ref(!!opts.restoredDraft)
  const savedSnapshot = ref(opts.restoredDraft || opts.sql?.value || '')
  const dirty = computed(() =>
    !!opts.sql?.value?.trim() && opts.sql.value !== savedSnapshot.value)
  function discardDraft() {
    showDraftBar.value = false
    opts.draft?.clear()
    if (opts.sql) opts.sql.value = ''
    savedSnapshot.value = ''
  }
  function keepDraft() { showDraftBar.value = false }
  function markSaved() { savedSnapshot.value = opts.sql?.value || '' }
  // 标签未保存圆点 + 上下文条当前查询（第 4 批消费 wb.dirty）
  watch(dirty, (v) => publishTabStatus(opts.assetId, { dirty: v }),
    { immediate: true })
  watch(() => opts.sql?.value, (v) => publishExecContext(opts.assetId,
    { query: sqlSummary(v || '', 80) }), { immediate: true })
  if (opts.database) watch(opts.database, (v) =>
    publishExecContext(opts.assetId, { database: v || '' }),
    { immediate: true })

  return {
    ...qr, pushSets,
    paramDefs, paramValues, hasParams, boundSql, boundPreview,
    paramHistory: history, recordParamHistory,
    showDraftBar, dirty, discardDraft, keepDraft, markSaved,
  }
}
