// 查询参数：识别 SQL 中的 :name / ? 占位符，执行前按类型安全替换。
// 识别跳过字符串、引用标识符与注释；:: 类型转换、:= 赋值不误判。
// 预览与实际执行共用 bindQueryParams，看到的即执行的。
import { t as $t } from '../locales/index.js'

const isNameStart = (c) => /[A-Za-z_]/.test(c || '')
const isNameChar = (c) => /[A-Za-z0-9_]/.test(c || '')

/** 扫描占位符位置：[{ key, name, kind:'named'|'positional', start, end }] */
export function scanQueryParams(sql) {
  const s = String(sql || '')
  const out = []
  let positional = 0
  for (let i = 0; i < s.length; i++) {
    const c = s[i], n = s[i + 1]
    if (c === '-' && n === '-') { while (i < s.length && s[i] !== '\n') i++; continue }
    if (c === '/' && n === '*') { i += 2; while (i < s.length && !(s[i] === '*' && s[i + 1] === '/')) i++; i++; continue }
    if (c === "'" || c === '"' || c === '`') {
      i++
      while (i < s.length) {
        if (s[i] === '\\' && c === "'") { i += 2; continue }
        if (s[i] === c) { if (s[i + 1] === c) { i += 2; continue } break }
        i++
      }
      continue
    }
    if (c === '[') { while (i < s.length && s[i] !== ']') i++; continue }
    if (c === ':' && isNameStart(n) && s[i - 1] !== ':') {
      let j = i + 1
      while (j < s.length && isNameChar(s[j])) j++
      const name = s.slice(i + 1, j)
      out.push({ key: ':' + name, name, kind: 'named', start: i, end: j })
      i = j - 1
      continue
    }
    if (c === '?') {
      positional++
      out.push({ key: '?' + positional, name: '?' + positional, kind: 'positional', start: i, end: i + 1 })
    }
  }
  return out
}

/** 去重后的参数定义（同名 :name 只填一次，? 逐个填）。 */
export function extractQueryParams(sql) {
  const seen = new Map()
  for (const p of scanQueryParams(sql)) {
    if (!seen.has(p.key)) seen.set(p.key, { key: p.key, name: p.name, kind: p.kind, occurrences: 0 })
    seen.get(p.key).occurrences++
  }
  return [...seen.values()]
}

export const PARAM_TYPES = ['text', 'number', 'date', 'boolean']

const quoteText = (v, dialect) => {
  let s = String(v)
  if (dialect === 'mysql') s = s.replaceAll('\\', '\\\\')
  return "'" + s.replaceAll("'", "''") + "'"
}

/** 单个参数值 → SQL 字面量；非法抛 Error（message 为中文原因）。 */
export function paramLiteral(entry, dialect = '') {
  const type = PARAM_TYPES.includes(entry?.type) ? entry.type : 'text'
  const raw = entry?.value
  if (raw == null || (typeof raw === 'string' && raw === '' && type !== 'text'))
    throw new Error('参数未填写')
  if (type === 'number') {
    const s = String(raw).trim()
    if (!/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s) || !Number.isFinite(Number(s)))
      throw new Error('不是合法数字')
    return s
  }
  if (type === 'date') {
    const s = String(raw).trim()
    if (!/^\d{4}-\d{2}-\d{2}([ T]\d{2}:\d{2}(:\d{2})?)?$/.test(s)
      || Number.isNaN(Date.parse(s.replace(' ', 'T'))))
      throw new Error('日期格式应为 YYYY-MM-DD 或 YYYY-MM-DD HH:mm:ss')
    return quoteText(s, dialect)
  }
  if (type === 'boolean') {
    if (raw === true || raw === 'true' || raw === '1' || raw === 1) return 'TRUE'
    if (raw === false || raw === 'false' || raw === '0' || raw === 0) return 'FALSE'
    throw new Error('布尔值应为 true / false')
  }
  return quoteText(raw ?? '', dialect)
}

/**
 * 替换全部占位符。values: { [key]: { value, type } | 原始值 }。
 * 返回 { sql, params }；任一参数非法抛 Error（带参数名），不产生半成品 SQL。
 */
export function bindQueryParams(sql, values = {}, opts = {}) {
  const found = scanQueryParams(sql)
  if (!found.length) return { sql: String(sql || ''), params: [] }
  const entryOf = (key) => {
    const v = values[key]
    return v && typeof v === 'object' ? v : { value: v, type: 'text' }
  }
  let out = '', last = 0
  for (const p of found) {
    let literal
    try { literal = paramLiteral(entryOf(p.key), opts.dialect) }
    catch (e) { throw new Error($t('参数 {0}：{1}', [p.key, e.message]), { cause: e }) }
    out += String(sql).slice(last, p.start) + literal
    last = p.end
  }
  out += String(sql).slice(last)
  return { sql: out, params: extractQueryParams(sql) }
}
