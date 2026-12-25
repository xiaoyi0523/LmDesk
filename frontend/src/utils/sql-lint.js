// SQL 静态检查（纯逻辑）：语法闭合、表/字段存在性、别名、歧义与危险写法。
//
// lintSql(sql, schema) -> [{start, end, severity, code, message, fix}]
//   schema 形如 { tables: { 表名: [字段名...] } }，可为 null（只查语法与
//   不依赖 schema 的规则）。表名/字段名匹配不区分大小写。
//   fix 为 null 或 {start, end, text, label}：把 [start,end) 替换为 text
//   即可修复，label 是给用户看的修复说明。
//
// 规则与 code：
//   unclosed-bracket / unclosed-quote / unclosed-comment  括号/引号/注释未闭合（error）
//   unknown-table     表不存在（error，拼写接近时给改名 fix）
//   unknown-column    字段不存在（error，拼写接近时给改名 fix）
//   unknown-alias     限定符别名未定义（error）
//   ambiguous-column  多表同名字段未限定（error）
//   unqualified-column 多表查询中字段未加别名限定（warning，fix 补别名）
//   select-star       SELECT *（warning，schema 已知时 fix 展开字段列表）
//   missing-where     DELETE/UPDATE 无 WHERE（warning）
//
// 保守原则：拿不准就不报。语句里只要混有 CTE、派生表或 schema 未知的表，
// 未限定字段的存在性检查就跳过（字段可能来自那些来源）；字段别名
// （SELECT amount AS amt ... ORDER BY amt）不按真实字段检查。

import { parseSql, tokenizeSql } from './sql-ast.js'
import { t as $t } from '../locales/index.js'

const PSEUDO_QUALIFIERS = new Set(['new', 'old', 'excluded'])

// 编辑距离（字段拼写纠错用）
function levenshtein(a, b) {
  const m = a.length
  const n = b.length
  if (!m) return n
  if (!n) return m
  let prev = Array.from({ length: n + 1 }, (_, j) => j)
  for (let i = 1; i <= m; i++) {
    const cur = [i]
    for (let j = 1; j <= n; j++) {
      cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1))
    }
    prev = cur
  }
  return prev[n]
}

// 在候选里找最接近的名字：距离 <= 2，或一方是另一方前缀且长度差 <= 3
function closest(name, candidates) {
  const lower = name.toLowerCase()
  if (lower.length < 2) return null // 单字符猜不出意图，不给误导性 fix
  let best = null
  let bestDist = Infinity
  for (const cand of candidates) {
    const c = String(cand)
    const cl = c.toLowerCase()
    if (cl === lower) continue
    let d = levenshtein(lower, cl)
    if ((cl.startsWith(lower) || lower.startsWith(cl)) && Math.abs(cl.length - lower.length) <= 3) {
      d = Math.min(d, 1)
    }
    if (d < bestDist) { bestDist = d; best = c }
  }
  return bestDist <= 2 ? best : null
}

function normalizeSchema(schema) {
  if (!schema || typeof schema !== 'object' || !schema.tables) return null
  const map = new Map() // 小写表名 -> {name, columns:[原样], colSet:Set<小写>}
  for (const [name, cols] of Object.entries(schema.tables)) {
    const columns = (cols || []).map(c => String(typeof c === 'string' ? c : c?.name || '')).filter(Boolean)
    map.set(name.toLowerCase(), {
      name,
      columns,
      colSet: new Set(columns.map(c => c.toLowerCase())),
    })
  }
  return map
}

// 语句顶层（深度 0）是否有 WHERE；子查询里的 WHERE 不算
function hasTopLevelWhere(sql, stmt) {
  const toks = tokenizeSql(sql.slice(stmt.start, stmt.end))
  let depth = 0
  for (const t of toks) {
    if (t.type === 'punct' && t.value === '(') depth++
    else if (t.type === 'punct' && t.value === ')') depth--
    else if (depth === 0 && t.type === 'keyword' && t.value.toUpperCase() === 'WHERE') return true
  }
  return false
}

export function lintSql(sql, schema = null) {
  const s = String(sql ?? '')
  const diags = []
  const push = (start, end, severity, code, message, fix = null) =>
    diags.push({ start, end, severity, code, message, fix })

  const { errors, statements } = parseSql(s)
  for (const e of errors) {
    push(e.start, e.end, 'error', e.code || 'syntax', e.message)
  }

  const schemaMap = normalizeSchema(schema)

  for (const stmt of statements) {
    const cteSet = new Set(stmt.ctes.map(c => c.toLowerCase()))
    const derivedSet = new Set(stmt.derivedAliases.map(c => c.toLowerCase()))
    const aliasOf = new Map() // 小写别名/表名 -> 表条目
    for (const t of stmt.tables) {
      aliasOf.set(t.name.toLowerCase(), t)
      if (t.alias) aliasOf.set(t.alias.toLowerCase(), t)
    }
    // 本语句涉及的真实表（去重、排除定义目标与 CTE 引用）
    const realTables = []
    const seenTable = new Set()
    for (const t of stmt.tables) {
      if (t.definition || t.target || cteSet.has(t.name.toLowerCase())) continue
      const key = (t.alias || t.name).toLowerCase()
      if (seenTable.has(key)) continue
      seenTable.add(key)
      realTables.push(t)
    }
    const knownTables = schemaMap
      ? realTables.filter(t => schemaMap.has(t.name.toLowerCase()))
      : []
    // 存在未知来源（CTE/派生表/schema 外的表）时，未限定字段不做存在性判定
    const hasUnknownSource = !schemaMap || stmt.hasSubquery ||
      stmt.ctes.length > 0 || stmt.derivedAliases.length > 0 ||
      knownTables.length < realTables.length
    const colAliasSet = new Set(stmt.columnAliases.map(c => c.toLowerCase()))

    // ---- 表存在性
    if (schemaMap) {
      for (const t of stmt.tables) {
        if (t.definition || cteSet.has(t.name.toLowerCase())) continue
        if (schemaMap.has(t.name.toLowerCase())) continue
        const cand = closest(t.name, [...schemaMap.values()].map(v => v.name))
        push(t.start, t.end, 'error', 'unknown-table',
          cand ? $t('表「{0}」不存在，是否指「{1}」？', [t.name, cand]) : $t('表「{0}」不存在', [t.name]),
          cand ? { start: t.start, end: t.end, text: cand, label: $t('改为 {0}', [cand]) } : null)
      }
    }

    // ---- DELETE/UPDATE 无 WHERE
    if ((stmt.kind === 'delete' || stmt.kind === 'update') && !hasTopLevelWhere(s, stmt)) {
      const verb = stmt.kind === 'delete' ? 'DELETE' : 'UPDATE'
      push(stmt.start, stmt.start + verb.length, 'warning', 'missing-where',
        $t('{0} 没有 WHERE 条件，将影响整张表', [verb]))
    }

    // ---- 字段检查
    for (const col of stmt.columns) {
      if (col.name === '*') {
        // SELECT * 警告 + 展开 fix
        let fix = null
        if (schemaMap) {
          const expandFor = (t) => {
            const info = schemaMap.get(t.name.toLowerCase())
            if (!info || !info.columns.length) return null
            const qual = t.alias || t.name
            return info.columns.map(c => `${qual}.${c}`).join(', ')
          }
          if (col.qualifier) {
            const t = aliasOf.get(col.qualifier.toLowerCase())
            const text = t && !cteSet.has(t.name.toLowerCase()) ? expandFor(t) : null
            if (text) fix = { start: col.qualifierStart, end: col.end, text, label: $t('展开为字段列表') }
          } else if (realTables.length && knownTables.length === realTables.length) {
            const parts = realTables.map(expandFor)
            if (parts.every(Boolean)) {
              fix = { start: col.start, end: col.end, text: parts.join(', '), label: $t('展开为字段列表') }
            }
          }
        }
        push(col.qualifier ? col.qualifierStart : col.start, col.end, 'warning', 'select-star',
          $t('不建议使用 SELECT *，请明确列出需要的字段'), fix)
        continue
      }

      if (col.qualifier) {
        const q = col.qualifier.toLowerCase()
        if (PSEUDO_QUALIFIERS.has(q)) continue
        const t = aliasOf.get(q)
        if (!t && !derivedSet.has(q) && !cteSet.has(q)) {
          // 限定符既不是表名/别名，也不是派生表/CTE 别名
          const cand = closest(col.qualifier, [...aliasOf.keys(), ...derivedSet])
          push(col.qualifierStart, col.qualifierEnd, 'error', 'unknown-alias',
            cand ? $t('别名「{0}」未定义，是否指「{1}」？', [col.qualifier, cand]) : $t('别名「{0}」未定义', [col.qualifier]),
            cand ? { start: col.qualifierStart, end: col.qualifierEnd, text: cand, label: $t('改为 {0}', [cand]) } : null)
          continue
        }
        if (schemaMap && t && !cteSet.has(t.name.toLowerCase())) {
          const info = schemaMap.get(t.name.toLowerCase())
          if (info && !info.colSet.has(col.name.toLowerCase())) {
            const cand = closest(col.name, info.columns)
            push(col.start, col.end, 'error', 'unknown-column',
              cand
                ? $t('表「{0}」没有字段「{1}」，是否指「{2}」？', [t.name, col.name, cand])
                : $t('表「{0}」没有字段「{1}」', [t.name, col.name]),
              cand ? { start: col.start, end: col.end, text: cand, label: $t('改为 {0}', [cand]) } : null)
          }
        }
        continue
      }

      // 未限定字段
      if (colAliasSet.has(col.name.toLowerCase())) continue
      if (!schemaMap || !knownTables.length) continue
      const owners = knownTables.filter(t =>
        schemaMap.get(t.name.toLowerCase()).colSet.has(col.name.toLowerCase()))
      if (owners.length >= 2 && !stmt.hasSubquery) {
        push(col.start, col.end, 'error', 'ambiguous-column',
          $t('字段「{0}」在多张表中都存在（{1}），请用别名限定', [col.name, owners.map(t => t.name).join('、')]))
      } else if (owners.length === 1) {
        if (realTables.length >= 2 && !stmt.hasSubquery) {
          const qual = owners[0].alias || owners[0].name
          push(col.start, col.end, 'warning', 'unqualified-column',
            $t('字段「{0}」未加表别名限定', [col.name]),
            { start: col.start, end: col.end, text: `${qual}.${col.name}`, label: $t('补上别名 {0}.', [qual]) })
        }
      } else if (!hasUnknownSource) {
        const allCols = [...new Set(knownTables.flatMap(t => schemaMap.get(t.name.toLowerCase()).columns))]
        const cand = closest(col.name, allCols)
        push(col.start, col.end, 'error', 'unknown-column',
          cand ? $t('字段「{0}」不存在，是否指「{1}」？', [col.name, cand]) : $t('字段「{0}」不存在', [col.name]),
          cand ? { start: col.start, end: col.end, text: cand, label: $t('改为 {0}', [cand]) } : null)
      }
    }
  }

  diags.sort((a, b) => a.start - b.start || a.end - b.end)
  return diags
}
