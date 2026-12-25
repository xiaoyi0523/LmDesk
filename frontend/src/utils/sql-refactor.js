// 跨文件 SQL 重构的纯逻辑：查找引用、重命名、提取 CTE、展开 SELECT *。
//
// findUsages(sources, target)
//   sources: [{id, label, text}]（文件/视图/过程等 SQL 文本集合）
//   target:  {kind:'table'|'column', name, qualifier?}
//   返回 [{sourceId, label, start, end, line, snippet}]，line 为 1 起行号，
//   snippet 为命中所在行（过长时截取命中附近）。字符串/注释里的同名
//   文本不算引用。表重命名还会命中以表名作限定符的位置（orders.id 的
//   orders；但别名限定 o.id 不动）。字段带 qualifier 时，别名与表名
//   互相等价（qualifier 给表名能命中别名限定的字段，反之亦然），单表
//   语句里的未限定字段也算命中。
//
// applyRenameToText(text, hits, newName)：hits 为同一 source 的命中，
//   倒序替换并保留原引用风格（反引号/双引号/方括号）。
//
// extractCte(sql, subqueryText, cteName)：把 sql 中出现的子查询提取为
//   CTE 并替换全部出现处；表位置（FROM/JOIN 后）替换为 CTE 名，标量/
//   IN/EXISTS 位置替换为 (SELECT * FROM cte)。找不到、子查询就是整条
//   语句、多语句、名字冲突时返回 null。空白差异不敏感。
//
// expandSelectStar(sql, schema)：按 schema 把 SELECT * / t.* 展开为
//   限定字段列表；schema 缺失或表未知时该处保持原样。

import { parseSql, tokenizeSql } from './sql-ast.js'

const eq = (a, b) => String(a || '').toLowerCase() === String(b || '').toLowerCase()

function lineInfo(text, pos) {
  let line = 1
  let lineStart = 0
  for (let i = 0; i < pos; i++) {
    if (text[i] === '\n') { line++; lineStart = i + 1 }
  }
  let lineEnd = text.indexOf('\n', pos)
  if (lineEnd === -1) lineEnd = text.length
  let snippet = text.slice(lineStart, lineEnd).trim()
  if (snippet.length > 160) {
    const col = pos - lineStart
    const from = Math.max(0, col - 60)
    snippet = (from > 0 ? '…' : '') + snippet.slice(from, from + 160) + '…'
  }
  return { line, snippet }
}

export function findUsages(sources, target) {
  if (!target || !target.name || !['table', 'column'].includes(target.kind)) return []
  const hits = []
  for (const source of sources || []) {
    const text = String(source?.text ?? '')
    if (!text) continue
    const { statements } = parseSql(text)
    const found = []
    for (const stmt of statements) {
      const aliasOf = new Map()
      for (const t of stmt.tables) {
        aliasOf.set(t.name.toLowerCase(), t)
        if (t.alias) aliasOf.set(t.alias.toLowerCase(), t)
      }
      const resolveQual = (q) => {
        const entry = q ? aliasOf.get(String(q).toLowerCase()) : null
        return entry ? entry.name : q
      }
      if (target.kind === 'table') {
        for (const t of stmt.tables) {
          if (eq(t.name, target.name)) found.push({ start: t.start, end: t.end })
        }
        for (const c of stmt.columns) {
          if (!c.qualifier || c.qualifierStart === null || !eq(c.qualifier, target.name)) continue
          // 限定符是显式别名（FROM orders AS orders / FROM users AS orders）时
          // 它引用的是别名而非表名，重命名表不应改它
          const entry = aliasOf.get(c.qualifier.toLowerCase())
          if (entry && entry.alias && eq(entry.alias, c.qualifier)) continue
          found.push({ start: c.qualifierStart, end: c.qualifierEnd })
        }
      } else {
        const realTables = stmt.tables.filter(t => !t.definition && !t.target)
        for (const c of stmt.columns) {
          if (!eq(c.name, target.name)) continue
          if (!target.qualifier) { found.push({ start: c.start, end: c.end }); continue }
          if (c.qualifier) {
            if (eq(c.qualifier, target.qualifier) ||
                eq(resolveQual(c.qualifier), resolveQual(target.qualifier))) {
              found.push({ start: c.start, end: c.end })
            }
          } else if (realTables.length === 1 &&
                     (eq(realTables[0].name, target.qualifier) || eq(realTables[0].alias, target.qualifier))) {
            found.push({ start: c.start, end: c.end })
          }
        }
      }
    }
    const seen = new Set()
    found.sort((a, b) => a.start - b.start)
    for (const hit of found) {
      const key = hit.start + ':' + hit.end
      if (seen.has(key)) continue
      seen.add(key)
      const { line, snippet } = lineInfo(text, hit.start)
      hits.push({
        sourceId: source.id, label: source.label,
        start: hit.start, end: hit.end, line, snippet,
      })
    }
  }
  return hits
}

export function applyRenameToText(text, hits, newName) {
  const s = String(text ?? '')
  const name = String(newName ?? '')
  if (!name) return s
  const sorted = [...(hits || [])]
    .filter(h => h && Number.isInteger(h.start) && Number.isInteger(h.end) &&
      h.start >= 0 && h.end > h.start && h.end <= s.length)
    .sort((a, b) => b.start - a.start)
  let result = s
  let minStart = Infinity
  for (const hit of sorted) {
    if (hit.end > minStart) continue // 与已替换区间重叠，跳过
    const original = s.slice(hit.start, hit.end)
    let replacement
    if (original.startsWith('`')) replacement = '`' + name.replace(/`/g, '``') + '`'
    else if (original.startsWith('"')) replacement = '"' + name.replace(/"/g, '""') + '"'
    else if (original.startsWith('[')) replacement = '[' + name.replace(/]/g, ']]') + ']'
    else if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) replacement = name
    else replacement = '`' + name.replace(/`/g, '``') + '`'
    result = result.slice(0, hit.start) + replacement + result.slice(hit.end)
    minStart = hit.start
  }
  return result
}

export function extractCte(sql, subqueryText, cteName) {
  const s = String(sql ?? '')
  const sub = String(subqueryText ?? '').trim().replace(/;$/, '')
  const name = String(cteName ?? '')
  if (!s.trim() || !sub || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return null
  const subParsed = parseSql(sub)
  if (subParsed.statements.length !== 1 || subParsed.statements[0].kind !== 'select') return null
  const parsed = parseSql(s)
  if (parsed.statements.length !== 1) return null
  const stmt = parsed.statements[0]
  if (stmt.ctes.some(c => eq(c, name)) || stmt.tables.some(t => eq(t.name, name))) return null

  // 空白不敏感地找全部出现处
  const pattern = sub.split(/\s+/).map(part => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('\\s+')
  const regex = new RegExp(pattern, 'g')
  const tokens = tokenizeSql(s).filter(t => t.type !== 'comment')
  const opaque = tokenizeSql(s).filter(t => t.type === 'string' || t.type === 'comment')
  const occurrences = []
  for (const m of s.matchAll(regex)) {
    const start = m.index
    const end = start + m[0].length
    if (opaque.some(t => start >= t.start && start < t.end)) continue
    occurrences.push({ start, end })
  }
  if (!occurrences.length) return null
  // 子查询就是整条语句，无可提取
  if (occurrences.length === 1 &&
      occurrences[0].start <= stmt.start && occurrences[0].end >= stmt.end) return null

  const prevToken = (pos) => {
    let found = null
    for (const t of tokens) {
      if (t.end <= pos) found = t
      else break
    }
    return found
  }
  const nextToken = (pos) => tokens.find(t => t.start >= pos) || null
  const isPunct = (t, p) => !!t && t.type === 'punct' && t.value === p
  const isKw = (t, kw) => !!t && t.type === 'keyword' && t.value.toUpperCase() === kw

  // 判断位置是否在 FROM 子句里（逗号表列表的上下文）
  const inFromClause = (pos) => {
    let depth = 0
    let clause = null
    for (const t of tokens) {
      if (t.start >= pos) break
      if (isPunct(t, '(')) depth++
      else if (isPunct(t, ')')) depth--
      else if (depth === 0 && t.type === 'keyword') {
        const kw = t.value.toUpperCase()
        if (['SELECT', 'FROM', 'WHERE', 'GROUP', 'ORDER', 'HAVING', 'LIMIT', 'JOIN'].includes(kw)) clause = kw
      }
    }
    return clause === 'FROM' || clause === 'JOIN'
  }

  let result = s
  const spans = occurrences.map(({ start, end }) => {
    let spanStart = start
    let spanEnd = end
    const before = prevToken(start)
    const after = nextToken(end)
    // 紧贴的括号对一并吞掉：FROM (sub) alias -> FROM cte alias
    if (isPunct(before, '(') && isPunct(after, ')') &&
        s.slice(before.end, start).trim() === '' && s.slice(end, after.start).trim() === '') {
      spanStart = before.start
      spanEnd = after.end
    }
    const context = prevToken(spanStart)
    const tableContext = isKw(context, 'FROM') || isKw(context, 'JOIN') ||
      (isPunct(context, ',') && inFromClause(spanStart))
    return {
      start: spanStart, end: spanEnd,
      text: tableContext ? name : `(SELECT * FROM ${name})`,
    }
  }).sort((a, b) => b.start - a.start)
  for (const span of spans) {
    result = result.slice(0, span.start) + span.text + result.slice(span.end)
  }

  const definition = `${name} AS (\n${sub}\n)`
  const firstTokens = tokenizeSql(result).filter(t => t.type !== 'comment')
  if (isKw(firstTokens[0], 'WITH')) {
    let insertAt = firstTokens[0].end
    if (isKw(firstTokens[1], 'RECURSIVE')) insertAt = firstTokens[1].end
    return result.slice(0, insertAt) + ` ${definition},` + result.slice(insertAt)
  }
  return `WITH ${definition}\n${result.trimStart()}`
}

export function expandSelectStar(sql, schema) {
  const s = String(sql ?? '')
  if (!schema || typeof schema !== 'object' || !schema.tables) return s
  const schemaMap = new Map()
  for (const [name, cols] of Object.entries(schema.tables)) {
    const columns = (cols || []).map(c => String(typeof c === 'string' ? c : c?.name || '')).filter(Boolean)
    schemaMap.set(name.toLowerCase(), columns)
  }
  const { statements } = parseSql(s)
  const replacements = []
  for (const stmt of statements) {
    const cteSet = new Set(stmt.ctes.map(c => c.toLowerCase()))
    const aliasOf = new Map()
    for (const t of stmt.tables) {
      aliasOf.set(t.name.toLowerCase(), t)
      if (t.alias) aliasOf.set(t.alias.toLowerCase(), t)
    }
    const realTables = stmt.tables.filter(t => !t.definition && !t.target && !cteSet.has(t.name.toLowerCase()))
    const expandFor = (t) => {
      const columns = schemaMap.get(t.name.toLowerCase())
      if (!columns || !columns.length) return null
      const qual = t.alias || t.name
      return columns.map(c => `${qual}.${c}`).join(', ')
    }
    for (const col of stmt.columns) {
      if (col.name !== '*') continue
      if (col.qualifier) {
        const t = aliasOf.get(col.qualifier.toLowerCase())
        const text = t && !cteSet.has(t.name.toLowerCase()) ? expandFor(t) : null
        if (text) replacements.push({ start: col.qualifierStart, end: col.end, text })
      } else if (realTables.length) {
        const parts = realTables.map(expandFor)
        if (parts.every(Boolean)) {
          replacements.push({ start: col.start, end: col.end, text: parts.join(', ') })
        }
      }
    }
  }
  let result = s
  for (const r of replacements.sort((a, b) => b.start - a.start)) {
    result = result.slice(0, r.start) + r.text + result.slice(r.end)
  }
  return result
}
