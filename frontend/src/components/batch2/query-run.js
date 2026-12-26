// 查询编辑器共享逻辑（MysqlView / DbGenericView 共用）：
// 格式化/压缩一次撤销（P1-2）与查询序号防旧结果覆盖（P1-4）。
import { ref, watch } from 'vue'
import { formatSqlText, compressSqlText } from './sql-format.js'
import { useQueryExecution } from '../../composables/use-query-execution.js'

/** 格式化/压缩走统一词法模块：异常保留原文；保存前文本支持一次撤销
 *  （工具栏按钮或编辑器 Ctrl+Z，编辑器内容被改动后撤销失效）。 */
export function useSqlFormatUndo({ sql, toast, t, complete }) {
  const formatUndo = ref(null) // { before, after }
  function applyFormat(fn, failKey) {
    const before = sql.value
    try {
      const after = fn(before)
      if (after !== before) { formatUndo.value = { before, after }; sql.value = after }
    } catch (e) { toast(t(failKey) + e.message) }
  }
  const formatSql = () => applyFormat(formatSqlText, '格式化失败：')
  const compressSql = () => applyFormat(compressSqlText, '压缩失败：')
  function undoFormat() {
    if (formatUndo.value && sql.value === formatUndo.value.after) {
      sql.value = formatUndo.value.before
      formatUndo.value = null
    }
  }
  function onEditorKeydown(e) {
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'z'
        && formatUndo.value && sql.value === formatUndo.value.after) {
      e.preventDefault(); undoFormat(); return
    }
    complete.onKeydown(e)
  }
  watch(sql, (v) => { if (formatUndo.value && v !== formatUndo.value.after) formatUndo.value = null })
  return { formatUndo, formatSql, compressSql, undoFormat, onEditorKeydown }
}

/** 查询序号：新请求使旧响应失效（旧结果/错误丢弃）；结果绑定
 *  原始语句/连接/库/时间到 resultMeta。实现走统一层 useQueryExecution
 *  （含取消/超时能力），本文件保留旧导出名兼容两查询页。 */
export function useQueryRun(opts) {
  return useQueryExecution(opts)
}
