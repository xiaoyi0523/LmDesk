// SQL textarea 自动补全共享逻辑（设置 database/查询/自动补全）。
// 纯函数（候选计算/插入/键盘移动）可 node test；useSqlComplete 是视图最小接入的组合式封装。
import { ref, computed } from 'vue'
import { t as $t } from '../locales/index.js'

export const SQL_KEYWORDS = [
  'SELECT', 'FROM', 'WHERE', 'INSERT INTO', 'UPDATE', 'DELETE FROM', 'CREATE TABLE',
  'DROP TABLE', 'ALTER TABLE', 'JOIN', 'LEFT JOIN', 'RIGHT JOIN', 'INNER JOIN',
  'ON', 'GROUP BY', 'ORDER BY', 'HAVING', 'LIMIT', 'OFFSET', 'UNION ALL', 'UNION',
  'DISTINCT', 'AS', 'AND', 'OR', 'NOT', 'NULL', 'IS NULL', 'IS NOT NULL', 'IN',
  'LIKE', 'BETWEEN', 'EXISTS', 'CASE', 'WHEN', 'THEN', 'ELSE', 'END', 'COUNT',
  'SUM', 'AVG', 'MAX', 'MIN', 'VALUES', 'SET', 'INTO', 'PRIMARY KEY', 'INDEX',
  'VIEW', 'EXPLAIN', 'SHOW TABLES', 'DESCRIBE', 'TRUNCATE TABLE', 'BEGIN',
  'COMMIT', 'ROLLBACK', 'ASC', 'DESC',
]

const IDENT = /[A-Za-z_][A-Za-z0-9_$]*/

// 光标处正在输入的词（光标前连续标识符字符）；无词时 word=''、start=end=caret
export function wordAt(text, caret) {
  const s = String(text ?? '')
  const c = Math.max(0, Math.min(caret ?? s.length, s.length))
  let start = c
  while (start > 0 && /[A-Za-z0-9_$]/.test(s[start - 1])) start--
  // 词不能以数字开头：回退到首个字母/下划线
  while (start < c && /[0-9]/.test(s[start])) start++
  return { word: s.slice(start, c), start, end: c }
}

const normTables = (tables) => (tables || []).map(t =>
  typeof t === 'string' ? { name: t, columns: [] }
    : { name: t?.name || '', columns: (t?.columns || t?.children || []).map(c => typeof c === 'string' ? c : c?.name).filter(Boolean) }
).filter(t => t.name)

// 从元数据表列表整理补全表选项：按当前库过滤（表无 db 归属时保留），同名去重合并字段
export function tableOptions(metaTables, db) {
  const byName = new Map()
  for (const raw of metaTables || []) {
    if (db && raw && typeof raw === 'object' && raw.db && raw.db !== db) continue
    const [t] = normTables([raw])
    if (!t) continue
    const prev = byName.get(t.name.toLowerCase())
    if (prev) prev.columns = [...new Set([...prev.columns, ...t.columns])]
    else byName.set(t.name.toLowerCase(), { name: t.name, columns: [...t.columns] })
  }
  return [...byName.values()]
}

// 全部字段名（各表 children + 额外列如当前数据/结果列），去重
export function collectColumns(tables, extra = []) {
  const seen = new Map()
  for (const c of [...normTables(tables).flatMap(t => t.columns), ...(extra || [])]) {
    const name = typeof c === 'string' ? c : c?.name || c?.title
    if (name && !seen.has(String(name).toLowerCase())) seen.set(String(name).toLowerCase(), String(name))
  }
  return [...seen.values()]
}

// FROM/JOIN 后的别名解析：orders o / orders AS o -> { o: 'orders' }
export function tableAliases(text) {
  const map = {}
  const re = new RegExp('\\b(?:from|join)\\s+([A-Za-z_][\\w$]*(?:\\.[A-Za-z_][\\w$]*)?)(?:\\s+(?:as\\s+)?([A-Za-z_][\\w$]*))?', 'gi')
  for (const m of String(text ?? '').matchAll(re)) {
    const table = m[1].split('.').pop()
    map[table.toLowerCase()] = table
    if (m[2] && !SQL_KEYWORDS.includes(m[2].toUpperCase())) map[m[2].toLowerCase()] = table
  }
  return map
}

// 候选计算。enabled=false（设置关闭）恒返回 []，视图据此不渲染下拉。
// 上下文：点号后 -> 该表/别名字段；FROM/JOIN/INTO/UPDATE/TABLE 后 -> 表名优先；其余关键字+表+字段混合。
export function completionCandidates({ text = '', caret, tables = [], columns = [], enabled = true, limit = 12 } = {}) {
  if (!enabled) return []
  const s = String(text ?? '')
  const { word, start } = wordAt(s, caret)
  const before = s.slice(0, start)
  const tbls = normTables(tables)
  const allCols = collectColumns(tbls, columns)
  const prefix = word.toLowerCase()
  const match = (label) => label.toLowerCase().startsWith(prefix) && label.toLowerCase() !== prefix

  let pools // [kind, labels, detail]
  const dot = before.match(/([A-Za-z_][\w$]*)\.\s*$/)
  if (dot) {
    const ownerName = tableAliases(s)[dot[1].toLowerCase()] || dot[1]
    const owner = tbls.find(t => t.name.toLowerCase() === ownerName.toLowerCase())
    pools = [['column', owner?.columns?.length ? owner.columns : allCols, owner ? owner.name + $t(' 的字段') : $t('字段')]]
  } else if (/\b(from|join|into|update|table)\s+$/i.test(before)) {
    pools = [['table', tbls.map(t => t.name), $t('表')]]
  } else {
    if (!word) return []
    pools = [['keyword', SQL_KEYWORDS, $t('关键字')], ['table', tbls.map(t => t.name), $t('表')], ['column', allCols, $t('字段')]]
  }
  const seen = new Set(), out = []
  for (const [kind, labels, detail] of pools) {
    const hits = labels.filter(l => match(l) && !seen.has(l.toLowerCase()))
      .sort((a, b) => a.length - b.length || a.localeCompare(b))
    for (const label of hits) {
      seen.add(label.toLowerCase())
      out.push({ label, kind, detail, insert: kind === 'keyword' ? label + ' ' : label })
      if (out.length >= limit) return out
    }
  }
  return out
}

// 把候选插入光标处，替换正在输入的词；返回新文本与新光标位置
export function applyCompletion(text, caret, item) {
  const s = String(text ?? '')
  const { start, end } = wordAt(s, caret)
  const insert = item?.insert ?? item?.label ?? ''
  return { text: s.slice(0, start) + insert + s.slice(end), caret: start + insert.length }
}

// 键盘上下移动选中项（循环）；count=0 时返回 -1
export function moveIndex(index, delta, count) {
  if (!count) return -1
  return ((index + delta) % count + count) % count
}

// 视图接入：getSql/setSql 读写 v-model，tables/columns/enabled 为 getter（每次输入现取，含当前库表/字段）。
// 返回下拉状态与 textarea 事件处理；enabled 关闭时候选恒空、下拉不出现。
export function useSqlComplete({ getSql, setSql, tables, columns, enabled }) {
  const items = ref([]), index = ref(0), style = ref({})
  const open = computed(() => items.value.length > 0)
  let el = null
  function close() { items.value = []; index.value = 0 }
  function place() {
    if (!el) return
    const before = String(getSql() ?? '').slice(0, el.selectionStart ?? 0)
    const lines = before.split('\n'), line = lines.length - 1
    const cs = getComputedStyle(el)
    const lh = parseFloat(cs.lineHeight) || 21
    const caretTop = (parseFloat(cs.paddingTop) || 0) + line * lh - el.scrollTop
    const dropH = Math.min(items.value.length * 26 + 8, 208)
    // 下方放不下就弹到光标行上方，避免被 editor-wrap 的 overflow 裁掉
    const top = caretTop + lh + dropH > el.clientHeight && caretTop > dropH
      ? caretTop - dropH : caretTop + lh
    const gutter = el.parentElement?.querySelector('.gutter')?.offsetWidth || 0
    const left = gutter + 12 + Math.min(lines[line].length * 7.8, Math.max(0, el.clientWidth - 280))
    style.value = { top: Math.max(4, top) + 'px', left: left + 'px' }
  }
  function refresh(e) {
    el = e?.target || el
    if (!el) return
    items.value = completionCandidates({
      text: getSql(), caret: el.selectionStart ?? 0,
      tables: tables?.() || [], columns: columns?.() || [], enabled: enabled(),
    })
    index.value = 0
    if (items.value.length) place()
  }
  function accept(i = index.value) {
    const item = items.value[i]
    if (!item || !el) return false
    const r = applyCompletion(getSql(), el.selectionStart ?? 0, item)
    setSql(r.text); close()
    requestAnimationFrame(() => { el.focus(); el.setSelectionRange(r.caret, r.caret) })
    return true
  }
  function onKeydown(e) {
    if (!open.value) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault(); index.value = moveIndex(index.value, e.key === 'ArrowDown' ? 1 : -1, items.value.length)
    } else if (e.key === 'Enter' || e.key === 'Tab') {
      e.preventDefault(); accept()
    } else if (e.key === 'Escape') {
      e.preventDefault(); e.stopPropagation(); close()
    }
  }
  return { items, index, open, style, refresh, accept, close, onKeydown }
}
