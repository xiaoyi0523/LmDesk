// 可视化 JOIN 构建器的纯逻辑：model <-> SQL 双向转换 + JOIN 建议。
//
// model 形如：
//   {
//     tables:     [{name, alias}],                       // alias 可为 null
//     joins:      [{type:'INNER'|'LEFT'|'RIGHT'|'CROSS',
//                   leftTable, leftField, rightTable, rightField}],
//     selects:    [{table, field, agg|null, alias}],     // field 可为 '*'
//     conditions: [{table, field, op, value, connector:'AND'|'OR'}],
//     groupBy:    [{table, field}],
//     having:     [同 conditions，可带 agg],
//     orderBy:    [{table, field, dir:'ASC'|'DESC'}],
//     limit:      number|null,
//     offset:     number|null,                           // 扩展字段，可省略
//   }
// joins/conditions 等处的 table 是别名或表名（优先按别名匹配 tables）。
// conditions.value：字符串/数字/布尔/null 直接成字面量；IN 用数组、
// BETWEEN 用 [起, 止]；{raw:'...'} 原样嵌入，{column:'t.f'} 表示字段引用。
//
// parseQueryToModel 只支持单层 SELECT+JOIN 子集（无子查询/CTE/UNION/
// CASE/DISTINCT/窗口函数/表达式字段），超出子集返回 null，调用方据此
// 降级为纯 SQL 编辑。buildQuerySql 生成的 SQL 可被它完整反解析。

import { tokenizeSql } from './sql-ast.js'

const AGGS = new Set(['COUNT', 'SUM', 'AVG', 'MAX', 'MIN'])
const JOIN_TYPES = new Set(['INNER', 'LEFT', 'RIGHT', 'CROSS'])
const RESERVED = new Set((
  'SELECT FROM WHERE JOIN INNER LEFT RIGHT FULL OUTER CROSS ON USING GROUP ' +
  'ORDER BY HAVING LIMIT OFFSET UNION ALL DISTINCT AS AND OR NOT NULL IS IN ' +
  'LIKE BETWEEN EXISTS CASE WHEN THEN ELSE END INSERT INTO VALUES UPDATE SET ' +
  'DELETE CREATE TABLE VIEW INDEX KEY PRIMARY FOREIGN REFERENCES CHECK ' +
  'DEFAULT USER ROLE TYPE VALUE LEVEL'
).split(/\s+/))

const isSimpleIdent = (name) =>
  /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) && !RESERVED.has(name.toUpperCase())

function quoteIdent(name, dialect) {
  const raw = String(name ?? '')
  if (raw === '*') return '*'
  // db.orders 这类点分名逐段引用
  return raw.split('.').map(part => {
    if (part === '*' || isSimpleIdent(part)) return part
    if (dialect === 'mysql') return '`' + part.replace(/`/g, '``') + '`'
    if (dialect === 'sqlserver') return '[' + part.replace(/]/g, ']]') + ']'
    return '"' + part.replace(/"/g, '""') + '"'
  }).join('.')
}

function literal(value, dialect) {
  if (value === null || value === undefined) return 'NULL'
  if (typeof value === 'number') return Number.isFinite(value) ? String(value) : 'NULL'
  if (typeof value === 'boolean') {
    return dialect === 'sqlserver' ? (value ? '1' : '0') : (value ? 'TRUE' : 'FALSE')
  }
  if (value instanceof Date) return literal(value.toISOString(), dialect)
  if (typeof value === 'object') {
    if (typeof value.raw === 'string') return value.raw
    if (typeof value.column === 'string') return quoteIdent(value.column, dialect)
    return 'NULL'
  }
  let s = String(value)
  if (dialect === 'mysql') s = s.replace(/\\/g, '\\\\')
  return "'" + s.replace(/'/g, "''") + "'"
}

const normTables = (model) => (model?.tables || [])
  .filter(t => t && (t.name || typeof t === 'string'))
  .map(t => typeof t === 'string'
    ? { name: t, alias: null }
    : { name: String(t.name), alias: t.alias || null })

const qualifierOf = (entry) => entry.alias || entry.name.split('.').pop()

function resolveEntry(ref, tables) {
  if (!ref) return null
  const r = String(ref).toLowerCase()
  return tables.find(t => (t.alias || '').toLowerCase() === r) ||
    tables.find(t => t.name.toLowerCase() === r || t.name.split('.').pop().toLowerCase() === r) ||
    null
}

const refQualifier = (ref, tables) => {
  const entry = resolveEntry(ref, tables)
  return entry ? qualifierOf(entry) : String(ref)
}

function fieldExpr(table, field, tables, dialect, agg = null) {
  const core = table
    ? quoteIdent(refQualifier(table, tables), dialect) + '.' + quoteIdent(field, dialect)
    : quoteIdent(field, dialect)
  const fn = agg && AGGS.has(String(agg).toUpperCase()) ? String(agg).toUpperCase() : null
  return fn ? `${fn}(${core})` : core
}

function conditionSql(cond, tables, dialect) {
  const left = fieldExpr(cond.table, cond.field, tables, dialect, cond.agg)
  const op = String(cond.op || '=').toUpperCase()
  const value = cond.value
  if (op === 'IS NULL' || op === 'IS NOT NULL') return `${left} ${op}`
  if ((op === '=' || op === '<>' || op === '!=') && (value === null || value === undefined)) {
    return `${left} IS ${op === '=' ? '' : 'NOT '}NULL`
  }
  if (op === 'IN' || op === 'NOT IN') {
    const arr = Array.isArray(value) ? value : [value]
    if (!arr.length) return op === 'IN' ? '1 = 0' : '1 = 1'
    return `${left} ${op} (${arr.map(v => literal(v, dialect)).join(', ')})`
  }
  if (op === 'BETWEEN' || op === 'NOT BETWEEN') {
    const [a, b] = Array.isArray(value) ? value : [value, value]
    return `${left} ${op} ${literal(a, dialect)} AND ${literal(b, dialect)}`
  }
  return `${left} ${op} ${literal(value, dialect)}`
}

function conditionsSql(list, tables, dialect) {
  return (list || []).map((cond, idx) => {
    const sql = conditionSql(cond, tables, dialect)
    if (idx === 0) return sql
    const connector = String(cond.connector || 'AND').toUpperCase() === 'OR' ? 'OR' : 'AND'
    return `${connector} ${sql}`
  }).join(' ')
}

export function buildQuerySql(model, dialect = 'mysql') {
  if (!model || typeof model !== 'object') return ''
  const tables = normTables(model)
  const selects = model.selects || []
  if (!tables.length && !selects.length) return ''

  const limit = Number.isInteger(model.limit) && model.limit >= 0 ? model.limit : null
  const offset = Number.isInteger(model.offset) && model.offset > 0 ? model.offset : null

  const selectList = selects.length
    ? selects.map(sel => {
        const expr = fieldExpr(sel.table, sel.field || '*', tables, dialect, sel.agg)
        return sel.alias ? `${expr} AS ${quoteIdent(sel.alias, dialect)}` : expr
      }).join(', ')
    : '*'
  const top = dialect === 'sqlserver' && limit !== null && offset === null ? `TOP ${limit} ` : ''
  let sql = `SELECT ${top}${selectList}`

  if (tables.length) {
    const tableSql = (entry) =>
      quoteIdent(entry.name, dialect) +
      (entry.alias && entry.alias !== entry.name ? ` AS ${quoteIdent(entry.alias, dialect)}` : '')
    sql += ` FROM ${tableSql(tables[0])}`
    const joined = new Set([tables[0]])
    for (const join of model.joins || []) {
      const type = JOIN_TYPES.has(String(join.type || 'INNER').toUpperCase())
        ? String(join.type).toUpperCase() : 'INNER'
      const rightEntry = resolveEntry(join.rightTable, tables)
      if (rightEntry && joined.has(rightEntry)) continue
      const rightSql = rightEntry ? tableSql(rightEntry) : quoteIdent(join.rightTable, dialect)
      if (type === 'CROSS' || !join.leftField || !join.rightField) {
        sql += ` CROSS JOIN ${rightSql}`
      } else {
        const left = fieldExpr(join.leftTable, join.leftField, tables, dialect)
        const right = fieldExpr(join.rightTable, join.rightField, tables, dialect)
        sql += ` ${type} JOIN ${rightSql} ON ${left} = ${right}`
      }
      if (rightEntry) joined.add(rightEntry)
    }
    // tables 里没被 join 引用的表用 CROSS JOIN 补上，避免丢表
    for (const entry of tables.slice(1)) {
      if (!joined.has(entry)) sql += ` CROSS JOIN ${tableSql(entry)}`
    }
  }

  if (model.conditions?.length) sql += ` WHERE ${conditionsSql(model.conditions, tables, dialect)}`
  if (model.groupBy?.length) {
    sql += ` GROUP BY ${model.groupBy.map(g => fieldExpr(g.table, g.field, tables, dialect)).join(', ')}`
  }
  if (model.having?.length) sql += ` HAVING ${conditionsSql(model.having, tables, dialect)}`
  if (model.orderBy?.length) {
    sql += ` ORDER BY ${model.orderBy.map(o =>
      `${fieldExpr(o.table, o.field, tables, dialect)} ${String(o.dir || 'ASC').toUpperCase() === 'DESC' ? 'DESC' : 'ASC'}`
    ).join(', ')}`
  }
  if (dialect === 'sqlserver') {
    if (offset !== null) {
      if (!model.orderBy?.length) sql += ' ORDER BY (SELECT NULL)'
      sql += ` OFFSET ${offset} ROWS`
      if (limit !== null) sql += ` FETCH NEXT ${limit} ROWS ONLY`
    }
  } else if (limit !== null) {
    sql += ` LIMIT ${limit}`
    if (offset !== null) sql += ` OFFSET ${offset}`
  } else if (offset !== null) {
    sql += dialect === 'mysql' ? ` LIMIT 18446744073709551615 OFFSET ${offset}`
      : dialect === 'sqlite' ? ` LIMIT -1 OFFSET ${offset}`
      : ` OFFSET ${offset}`
  }
  return sql
}

// ---------------- parseQueryToModel ----------------

const isKw = (t, kw) => !!t && t.type === 'keyword' && t.value.toUpperCase() === kw
const isPunct = (t, p) => !!t && t.type === 'punct' && t.value === p

function splitTopLevel(toks, separator = ',') {
  const parts = []
  let depth = 0
  let cur = []
  for (const t of toks) {
    if (isPunct(t, '(')) depth++
    else if (isPunct(t, ')')) depth--
    if (depth === 0 && isPunct(t, separator)) { parts.push(cur); cur = []; continue }
    cur.push(t)
  }
  if (cur.length) parts.push(cur)
  return parts
}

// 字段引用 token 序列：ident | ident.ident | ident.* | *（agg 在外层处理）
function parseFieldRef(toks) {
  if (toks.length === 1 && isPunct(toks[0], '*')) return { table: null, field: '*' }
  if (toks.length === 1 && toks[0].type === 'ident') return { table: null, field: toks[0].value }
  if (toks.length === 3 && toks[0].type === 'ident' && isPunct(toks[1], '.') &&
      (toks[2].type === 'ident' || isPunct(toks[2], '*'))) {
    return { table: toks[0].value, field: isPunct(toks[2], '*') ? '*' : toks[2].value }
  }
  return null
}

// 聚合调用：AGG(fieldRef)；返回 {table, field, agg} 或 null
function parseAggCall(toks) {
  if (toks.length < 4 || toks[0].type !== 'ident' || !AGGS.has(toks[0].value.toUpperCase())) return null
  if (!isPunct(toks[1], '(') || !isPunct(toks[toks.length - 1], ')')) return null
  const inner = parseFieldRef(toks.slice(2, -1))
  if (!inner) return null
  return { ...inner, agg: toks[0].value.toUpperCase() }
}

function parseSelectItem(toks) {
  let alias = null
  let core = toks
  const n = toks.length
  if (n >= 3 && isKw(toks[n - 2], 'AS') && toks[n - 1].type === 'ident') {
    alias = toks[n - 1].value
    core = toks.slice(0, n - 2)
  } else if (n >= 2 && toks[n - 1].type === 'ident' &&
             (toks[n - 2].type === 'ident' || isPunct(toks[n - 2], ')') || isPunct(toks[n - 2], '*'))) {
    alias = toks[n - 1].value
    core = toks.slice(0, n - 1)
  }
  const agg = parseAggCall(core)
  if (agg) return { table: agg.table, field: agg.field, agg: agg.agg, alias }
  const ref = parseFieldRef(core)
  if (!ref) return null
  return { table: ref.table, field: ref.field, agg: null, alias }
}

function parseLiteral(toks, idx) {
  const t = toks[idx]
  if (!t) return null
  if (t.type === 'string') return { value: t.value, next: idx + 1 }
  if (t.type === 'number') return { value: Number(t.value), next: idx + 1 }
  if (isPunct(t, '-') && toks[idx + 1]?.type === 'number') {
    return { value: -Number(toks[idx + 1].value), next: idx + 2 }
  }
  if (isKw(t, 'TRUE')) return { value: true, next: idx + 1 }
  if (isKw(t, 'FALSE')) return { value: false, next: idx + 1 }
  if (isKw(t, 'NULL')) return { value: null, next: idx + 1 }
  return null
}

function parseCondition(toks, connector, allowAgg) {
  let idx = 0
  let ref = null
  let agg = null
  // 聚合字段：AGG(...) 后跟运算符
  if (allowAgg && toks[0]?.type === 'ident' && AGGS.has(toks[0].value.toUpperCase()) && isPunct(toks[1], '(')) {
    let depth = 0
    let end = -1
    for (let k = 1; k < toks.length; k++) {
      if (isPunct(toks[k], '(')) depth++
      else if (isPunct(toks[k], ')')) { depth--; if (depth === 0) { end = k; break } }
    }
    if (end === -1) return null
    const parsed = parseAggCall(toks.slice(0, end + 1))
    if (!parsed) return null
    ref = parsed
    agg = parsed.agg
    idx = end + 1
  } else {
    // 字段引用占 1 或 3 个 token
    if (toks[0]?.type !== 'ident') return null
    if (isPunct(toks[1], '.') && toks[2]?.type === 'ident') {
      ref = { table: toks[0].value, field: toks[2].value }
      idx = 3
    } else {
      ref = { table: null, field: toks[0].value }
      idx = 1
    }
  }
  const base = { table: ref.table, field: ref.field, connector }
  if (agg) base.agg = agg
  const rest = toks.slice(idx)
  if (!rest.length) return null

  if (isKw(rest[0], 'IS')) {
    if (isKw(rest[1], 'NULL') && rest.length === 2) return { ...base, op: 'IS NULL', value: null }
    if (isKw(rest[1], 'NOT') && isKw(rest[2], 'NULL') && rest.length === 3) {
      return { ...base, op: 'IS NOT NULL', value: null }
    }
    return null
  }
  let negated = false
  let r = rest
  if (isKw(r[0], 'NOT') && (isKw(r[1], 'IN') || isKw(r[1], 'BETWEEN') || isKw(r[1], 'LIKE') || isKw(r[1], 'ILIKE'))) {
    negated = true
    r = r.slice(1)
  }
  if (isKw(r[0], 'IN')) {
    if (!isPunct(r[1], '(') || !isPunct(r[r.length - 1], ')')) return null
    const items = splitTopLevel(r.slice(2, -1))
    if (!items.length) return null
    const values = []
    for (const item of items) {
      const lit = parseLiteral(item, 0)
      if (!lit || lit.next !== item.length) return null
      values.push(lit.value)
    }
    return { ...base, op: negated ? 'NOT IN' : 'IN', value: values }
  }
  if (isKw(r[0], 'BETWEEN')) {
    const a = parseLiteral(r, 1)
    if (!a || !isKw(r[a.next], 'AND')) return null
    const b = parseLiteral(r, a.next + 1)
    if (!b || b.next !== r.length) return null
    return { ...base, op: negated ? 'NOT BETWEEN' : 'BETWEEN', value: [a.value, b.value] }
  }
  if (isKw(r[0], 'LIKE') || isKw(r[0], 'ILIKE')) {
    const lit = parseLiteral(r, 1)
    if (!lit || lit.next !== r.length || typeof lit.value !== 'string') return null
    return { ...base, op: (negated ? 'NOT ' : '') + r[0].value.toUpperCase(), value: lit.value }
  }
  if (negated) return null
  if (r[0].type === 'punct' && ['=', '<>', '!=', '>', '<', '>=', '<='].includes(r[0].value)) {
    const lit = parseLiteral(r, 1)
    if (!lit || lit.next !== r.length) return null
    return { ...base, op: r[0].value, value: lit.value }
  }
  return null
}

function parseConditions(toks, allowAgg) {
  // 按深度 0 的 AND/OR 切分；BETWEEN ... AND ... 的 AND 不切
  const segments = []
  let depth = 0
  let cur = []
  let connector = 'AND'
  let betweenPending = false
  for (const t of toks) {
    if (isPunct(t, '(')) depth++
    else if (isPunct(t, ')')) depth--
    if (depth === 0 && isKw(t, 'BETWEEN')) betweenPending = true
    if (depth === 0 && (isKw(t, 'AND') || isKw(t, 'OR'))) {
      if (isKw(t, 'AND') && betweenPending) { betweenPending = false; cur.push(t); continue }
      segments.push({ toks: cur, connector })
      connector = t.value.toUpperCase()
      cur = []
      continue
    }
    cur.push(t)
  }
  if (cur.length) segments.push({ toks: cur, connector })
  if (!segments.length || segments.some(s => !s.toks.length)) return null
  const out = []
  for (const seg of segments) {
    const cond = parseCondition(seg.toks, seg.connector, allowAgg)
    if (!cond) return null
    out.push(cond)
  }
  return out
}

export function parseQueryToModel(sql) {
  const toks = tokenizeSql(sql).filter(t => t.type !== 'comment')
  while (toks.length && isPunct(toks[toks.length - 1], ';')) toks.pop()
  if (!toks.length || !isKw(toks[0], 'SELECT')) return null
  if (isKw(toks[1], 'DISTINCT') || isKw(toks[1], 'ALL')) return null
  // 子集外构造直接降级
  for (let k = 0; k < toks.length; k++) {
    const t = toks[k]
    if (t.type === 'keyword' &&
        ['WITH', 'UNION', 'INTERSECT', 'EXCEPT', 'CASE', 'EXISTS', 'WINDOW', 'OVER', 'INTO'].includes(t.value.toUpperCase())) {
      return null
    }
    if (isPunct(t, '(') && isKw(toks[k + 1], 'SELECT')) return null
    if (isPunct(t, ';')) return null
  }

  // 深度 0 子句切分（按出现顺序校验）
  const clauseAt = []
  {
    let depth = 0
    for (let k = 1; k < toks.length; k++) {
      const t = toks[k]
      if (isPunct(t, '(')) { depth++; continue }
      if (isPunct(t, ')')) { depth--; continue }
      if (depth !== 0 || t.type !== 'keyword') continue
      const kw = t.value.toUpperCase()
      if (kw === 'FROM' || kw === 'WHERE' || kw === 'HAVING' || kw === 'LIMIT' || kw === 'OFFSET') {
        clauseAt.push({ name: kw, idx: k, len: 1 })
      } else if ((kw === 'GROUP' || kw === 'ORDER') && isKw(toks[k + 1], 'BY')) {
        clauseAt.push({ name: kw + ' BY', idx: k, len: 2 })
        k++
      } else if (['FOR', 'FETCH', 'LOCK', 'PROCEDURE'].includes(kw)) {
        return null
      }
    }
  }
  const order = ['FROM', 'WHERE', 'GROUP BY', 'HAVING', 'ORDER BY', 'LIMIT', 'OFFSET']
  let lastOrder = -1
  for (const c of clauseAt) {
    const oi = order.indexOf(c.name)
    if (oi <= lastOrder) return null
    lastOrder = oi
  }
  const clauseToks = (name) => {
    const pos = clauseAt.findIndex(c => c.name === name)
    if (pos === -1) return null
    const start = clauseAt[pos].idx + clauseAt[pos].len
    const end = pos + 1 < clauseAt.length ? clauseAt[pos + 1].idx : toks.length
    return toks.slice(start, end)
  }

  // SELECT 列表
  const selectEnd = clauseAt.length ? clauseAt[0].idx : toks.length
  const selectToks = toks.slice(1, selectEnd)
  if (!selectToks.length) return null
  const selects = []
  for (const item of splitTopLevel(selectToks)) {
    const parsed = parseSelectItem(item)
    if (!parsed) return null
    selects.push(parsed)
  }

  // FROM + JOIN
  const tables = []
  const joins = []
  const fromToks = clauseToks('FROM')
  if (fromToks) {
    let pos = 0
    const parseFactor = () => {
      const t = fromToks[pos]
      if (!t || t.type !== 'ident') return null
      const parts = [t.value]
      pos++
      while (isPunct(fromToks[pos], '.') && fromToks[pos + 1]?.type === 'ident') {
        parts.push(fromToks[pos + 1].value)
        pos += 2
      }
      if (isPunct(fromToks[pos], '(')) return null // 表函数/子查询降级
      let alias = null
      if (isKw(fromToks[pos], 'AS') && fromToks[pos + 1]?.type === 'ident') {
        alias = fromToks[pos + 1].value
        pos += 2
      } else if (fromToks[pos]?.type === 'ident') {
        alias = fromToks[pos].value
        pos++
      }
      const entry = { name: parts.join('.'), alias }
      if (tables.some(x => qualifierOf(x).toLowerCase() === qualifierOf(entry).toLowerCase())) return null
      tables.push(entry)
      return entry
    }
    const first = parseFactor()
    if (!first) return null
    while (pos < fromToks.length) {
      if (isPunct(fromToks[pos], ',')) {
        pos++
        const entry = parseFactor()
        if (!entry) return null
        joins.push({
          type: 'CROSS', leftTable: qualifierOf(tables[0]), leftField: null,
          rightTable: qualifierOf(entry), rightField: null,
        })
        continue
      }
      let type = 'INNER'
      if (isKw(fromToks[pos], 'INNER')) { type = 'INNER'; pos++ }
      else if (isKw(fromToks[pos], 'LEFT')) { type = 'LEFT'; pos++ }
      else if (isKw(fromToks[pos], 'RIGHT')) { type = 'RIGHT'; pos++ }
      else if (isKw(fromToks[pos], 'CROSS')) { type = 'CROSS'; pos++ }
      else if (isKw(fromToks[pos], 'FULL') || isKw(fromToks[pos], 'NATURAL')) return null
      if (isKw(fromToks[pos], 'OUTER')) pos++
      if (!isKw(fromToks[pos], 'JOIN')) return null
      pos++
      const entry = parseFactor()
      if (!entry) return null
      if (type === 'CROSS') {
        joins.push({
          type, leftTable: qualifierOf(tables[0]), leftField: null,
          rightTable: qualifierOf(entry), rightField: null,
        })
        continue
      }
      if (!isKw(fromToks[pos], 'ON')) return null
      pos++
      // ON 条件：单个等式 qual.field = qual.field，直到下一个 JOIN/逗号
      const onToks = []
      let depth = 0
      while (pos < fromToks.length) {
        const t = fromToks[pos]
        if (isPunct(t, '(')) depth++
        else if (isPunct(t, ')')) depth--
        if (depth === 0 && (isPunct(t, ',') ||
            (t.type === 'keyword' && ['JOIN', 'INNER', 'LEFT', 'RIGHT', 'FULL', 'CROSS', 'NATURAL'].includes(t.value.toUpperCase())))) break
        onToks.push(t)
        pos++
      }
      if (onToks.length !== 7 ||
          onToks[0].type !== 'ident' || !isPunct(onToks[1], '.') || onToks[2].type !== 'ident' ||
          !isPunct(onToks[3], '=') ||
          onToks[4].type !== 'ident' || !isPunct(onToks[5], '.') || onToks[6].type !== 'ident') {
        return null
      }
      const a = { table: onToks[0].value, field: onToks[2].value }
      const b = { table: onToks[4].value, field: onToks[6].value }
      const newQual = qualifierOf(entry).toLowerCase()
      let left
      let right
      if (b.table.toLowerCase() === newQual) { left = a; right = b }
      else if (a.table.toLowerCase() === newQual) { left = b; right = a }
      else return null
      joins.push({
        type, leftTable: left.table, leftField: left.field,
        rightTable: right.table, rightField: right.field,
      })
    }
  }

  const whereToks = clauseToks('WHERE')
  const conditions = whereToks ? parseConditions(whereToks, false) : []
  if (conditions === null) return null

  const groupToks = clauseToks('GROUP BY')
  const groupBy = []
  if (groupToks) {
    for (const item of splitTopLevel(groupToks)) {
      const ref = parseFieldRef(item)
      if (!ref || ref.field === '*') return null
      groupBy.push(ref)
    }
  }

  const havingToks = clauseToks('HAVING')
  const having = havingToks ? parseConditions(havingToks, true) : []
  if (having === null) return null

  const orderToks = clauseToks('ORDER BY')
  const orderBy = []
  if (orderToks) {
    for (const item of splitTopLevel(orderToks)) {
      let dir = 'ASC'
      let core = item
      const last = item[item.length - 1]
      if (isKw(last, 'ASC') || isKw(last, 'DESC')) {
        dir = last.value.toUpperCase()
        core = item.slice(0, -1)
      }
      const ref = parseFieldRef(core)
      if (!ref || ref.field === '*') return null
      orderBy.push({ ...ref, dir })
    }
  }

  let limit = null
  let offset = null
  const limitToks = clauseToks('LIMIT')
  const offsetToks = clauseToks('OFFSET')
  const parseCount = (t) => (t?.type === 'number' && /^\d+$/.test(t.value) ? Number(t.value) : null)
  if (limitToks) {
    // LIMIT n | LIMIT offset, n
    if (limitToks.length === 1) {
      limit = parseCount(limitToks[0])
      if (limit === null) return null
    } else if (limitToks.length === 3 && isPunct(limitToks[1], ',')) {
      offset = parseCount(limitToks[0])
      limit = parseCount(limitToks[2])
      if (limit === null || offset === null) return null
    } else return null
  }
  if (offsetToks) {
    if (offsetToks.length !== 1 || offset !== null) return null
    offset = parseCount(offsetToks[0])
    if (offset === null) return null
  }

  return { tables, joins, selects, conditions, groupBy, having, orderBy, limit, offset }
}

// 按外键关系建议 JOIN：从第一张表出发做生成树，只建议能连通的表，
// 已连通表之间的额外关系不重复建议；连不上的表不硬凑 CROSS。
export function suggestJoins(tables, relations) {
  const entries = normTables({ tables })
  if (entries.length < 2) return []
  const byName = new Map()
  for (const e of entries) {
    const key = e.name.split('.').pop().toLowerCase()
    if (!byName.has(key)) byName.set(key, e)
  }
  const connected = new Set([entries[0]])
  const suggestions = []
  let progressed = true
  while (progressed && connected.size < entries.length) {
    progressed = false
    for (const rel of relations || []) {
      const from = byName.get(String(rel.fromTable || '').split('.').pop().toLowerCase())
      const to = byName.get(String(rel.toTable || '').split('.').pop().toLowerCase())
      if (!from || !to || from === to) continue
      const fromIn = connected.has(from)
      const toIn = connected.has(to)
      if (fromIn === toIn) continue
      if (fromIn) {
        suggestions.push({
          type: 'INNER', leftTable: qualifierOf(from), leftField: rel.fromField,
          rightTable: qualifierOf(to), rightField: rel.toField,
        })
        connected.add(to)
      } else {
        suggestions.push({
          type: 'INNER', leftTable: qualifierOf(to), leftField: rel.toField,
          rightTable: qualifierOf(from), rightField: rel.fromField,
        })
        connected.add(from)
      }
      progressed = true
    }
  }
  return suggestions
}
