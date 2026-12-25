// 数据库高级功能集成层（查询构建器 / 即时报错 / 高级对话框共用）：
// 把各数据源视图已有的元数据（metaTables.children、rows、routineRows）
// 归一化成高级组件的 props 形状，并封装 sql 变化防抖 lint、问题跳转
// 与快速修复。纯逻辑在 utils/sql-*.js（并行任务实现），这里只做接线；
// lint 模块动态 import，缺失/抛错时降级为无问题，不拖垮查询页。
import { ref, computed, watch, onUnmounted } from 'vue'
import { t as $t } from '../locales/index.js'
import { mockSchema } from './tools.js'
import { errText } from '../utils/errors.js'
import { openDbAdvancedTab } from './db-advanced-tab.js'

const colOf = (c) => typeof c === 'string'
  ? { name: c, type: '' }
  : { name: String(c?.name || ''), type: String(c?.type || c?.data_type || '') }

/** 元数据表 -> [{name, kind, columns:[{name,type}], foreign_keys}]，同名合并字段。 */
export function normalizeTables(list) {
  const byName = new Map()
  for (const raw of list || []) {
    const name = typeof raw === 'string' ? raw : String(raw?.name || '')
    if (!name) continue
    const cols = (raw?.columns || raw?.children || []).map(colOf).filter(c => c.name)
    const prev = byName.get(name.toLowerCase())
    if (prev) {
      const seen = new Set(prev.columns.map(c => c.name.toLowerCase()))
      for (const c of cols) if (!seen.has(c.name.toLowerCase())) prev.columns.push(c)
      if (!prev.foreign_keys.length && raw?.foreign_keys) prev.foreign_keys = raw.foreign_keys
    } else {
      byName.set(name.toLowerCase(), {
        name, kind: raw?.kind || raw?._kind || (raw?.engine === 'VIEW' ? 'view' : 'table'),
        columns: cols, foreign_keys: raw?.foreign_keys || [],
        ddl: raw?.ddl || raw?.definition || '',
      })
    }
  }
  return [...byName.values()]
}

/** 外键 -> JOIN 建议关系（双键形状，兼容 suggestJoins 两种读法）。 */
export function relationsFromTables(tables) {
  const out = []
  for (const t of tables || []) {
    for (const fk of t?.foreign_keys || []) {
      const fromField = (fk.columns || [])[0] || ''
      const toField = (fk.ref_columns || [])[0] || ''
      if (!fk.ref_table || !fromField || !toField) continue
      out.push({
        leftTable: t.name, leftField: fromField,
        rightTable: fk.ref_table, rightField: toField,
        fromTable: t.name, fromField, toTable: fk.ref_table, toField,
        from_table: t.name, from_columns: fk.columns || [fromField],
        to_table: fk.ref_table, to_columns: fk.ref_columns || [toField],
        name: fk.name || '',
      })
    }
  }
  return out
}

/** 表/视图/过程 -> 依赖分析与模型导出的 objects（ddl 拿不到如实留空）。 */
export function objectsFromMeta(tables, routineRows) {
  const objs = (tables || []).map(t => ({
    kind: t.kind === 'view' ? 'view' : 'table', name: t.name, ddl: t.ddl || '',
  }))
  for (const r of routineRows || []) {
    if (!r?.name) continue
    const engine = String(r.engine || r.kind || r._kind || '').toLowerCase()
    objs.push({
      kind: engine.includes('func') ? 'function'
        : engine.includes('seq') ? 'sequence' : 'procedure',
      name: r.name, ddl: r.ddl || r.definition || r.sql || '',
    })
  }
  return objs
}

/** lintSql 的 schema 入参：{tables:[{name,columns:[{name,type}]}]}；无字段信息时传 null 只做语法级检查。 */
export function schemaForLint(tables) {
  const list = (tables || []).filter(t => t?.name)
  if (!list.length || !list.some(t => t.columns?.length)) return null
  const map = {}
  for (const t of list) map[t.name] = (t.columns || []).map(c => typeof c === 'string' ? c : c.name).filter(Boolean)
  return { tables: map }
}

export const lineOfOffset = (text, offset) =>
  String(text ?? '').slice(0, Math.max(0, offset || 0)).split('\n').length

/** 快速修复落文本：fix 可为 {start,end,text|replacement} / 字符串（替换问题区间）。 */
export function applyFixToText(text, problem) {
  const fix = problem?.fix
  if (!fix) return null
  const s = String(text ?? '')
  const start = Number.isFinite(fix.start) ? fix.start : problem.start
  const end = Number.isFinite(fix.end) ? fix.end : problem.end
  const replacement = typeof fix === 'string' ? fix
    : fix.text ?? fix.replacement ?? fix.newText
  if (!Number.isFinite(start) || !Number.isFinite(end) || replacement == null) return null
  return s.slice(0, start) + replacement + s.slice(end)
}

/**
 * 查询页高级功能接线。opts: {sql, editor, metaTables, rows, routineRows,
 * real:()=>bool, database:()=>str, enabled:()=>bool, run(sql), saveDraft(sql), toast(msg)}
 * 返回模板直接用的状态与回调；视图只加工具栏按钮 + 三个组件挂载。
 */
export function useDbAdvanced(opts) {
  const showProblems = ref(false)
  const problems = ref([]), lintError = ref('')
  const enabled = () => opts.enabled ? opts.enabled() : true

  const advTables = computed(() => {
    const meta = normalizeTables(opts.metaTables?.value)
    if (meta.some(t => t.columns.length)) return meta
    // 浏览器 mock：metaTables 为空，用示例结构（带字段/外键）保证构建器可用
    if (!opts.real()) return normalizeTables(mockSchema(opts.database?.() || '').tables)
    return meta.length ? meta : normalizeTables(opts.rows?.value)
  })
  const advRelations = computed(() => relationsFromTables(advTables.value))
  const advObjects = computed(() =>
    objectsFromMeta(advTables.value, opts.routineRows?.value))

  let timer = null, seq = 0
  async function lintNow() {
    if (!enabled()) { problems.value = []; return }
    const mine = ++seq
    try {
      const { lintSql } = await import('../utils/sql-lint.js')
      const list = lintSql(opts.sql.value, schemaForLint(advTables.value)) || []
      if (mine !== seq) return
      problems.value = list.map(p => ({ ...p, line: p.line ?? lineOfOffset(opts.sql.value, p.start) }))
      lintError.value = ''
    } catch (e) {
      if (mine !== seq) return
      problems.value = []
      lintError.value = $t('即时检查不可用：{0}', [errText(e)])
    }
  }
  watch(() => opts.sql.value, () => {
    clearTimeout(timer)
    timer = setTimeout(lintNow, 300)
  }, { immediate: true })
  onUnmounted(() => clearTimeout(timer))

  function jumpToProblem(start, problem) {
    const el = opts.editor?.value
    if (!el) return
    el.focus()
    const end = Number.isFinite(problem?.end) && problem.end > start ? problem.end : start
    try { el.setSelectionRange(start, end) } catch { /* 编辑器未挂载时忽略 */ }
  }
  function applyProblemFix(problem) {
    const next = applyFixToText(opts.sql.value, problem)
    if (next == null) { opts.toast?.($t('该问题没有可自动应用的修复')); return }
    opts.sql.value = next
    opts.toast?.($t('已应用快速修复'))
  }
  function onBuilderExecute(sqlText) {
    opts.sql.value = sqlText
    opts.run?.(sqlText)
  }
  /** 在独立标签页打开高级功能（section: builder/problems/rename/deps/model/git）。 */
  function openTab(section = 'builder') {
    return openDbAdvancedTab({
      section,
      asset: opts.asset?.() || null,
      database: opts.database?.() || '',
      dialect: opts.dialect?.() || '',
      tables: advTables.value,
      relations: advRelations.value,
      objects: advObjects.value,
      problems: problems.value,
      initialSql: opts.sql.value,
      onExecute: onBuilderExecute,
      onSave: onBuilderSave,
      onJump: jumpToProblem,
      onFix: applyProblemFix,
    })
  }
  function onBuilderSave(sqlText) {
    opts.sql.value = sqlText
    opts.saveDraft?.(sqlText)
  }
  return {
    showProblems, problems, lintError,
    advTables, advRelations, advObjects,
    jumpToProblem, applyProblemFix, onBuilderExecute, onBuilderSave, openTab,
  }
}
