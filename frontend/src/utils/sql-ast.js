// SQL 词法 + 语法解析地基（纯逻辑，无 Vue/Rust 依赖，可 node --test）。
// 数据库高级功能（lint / 可视化构建器 / 重构 / 依赖分析）的共享地基：
// 只做「引用收集」级别的解析——表、字段、CTE、别名及其在原文中的位置，
// 不构建完整表达式 AST。方言以 MySQL 为主，兼容 PostgreSQL/SQLite/SQL Server 常见写法。
//
// token.value 约定：keyword/number/punct 为原文；ident 为去引号后的名字
// （`orders`/"orders"/[orders] 的 value 都是 orders）；string 为去引号并处理
// '' 与 \' 转义后的内容；comment 为原文。start/end 覆盖原文完整片段（含引号）。
//
// parseSql 的 statements 除约定字段外还带附加信息（供上层逻辑使用）：
//   start/end 语句范围（不含结尾分号）；columnAliases 字段别名；
//   derivedAliases 派生表别名；hasSubquery 是否含子查询（作用域拍平，上层保守判定）；
//   tables[].schema（db.orders 的 db）；tables[].definition（CREATE 目标）；
//   tables[].target（INSERT/SELECT INTO 目标）；columns[].qualifierStart/End 限定符位置。
// SELECT * 收集为 name='*'（COUNT(*) 不算）；CTE 引用仍在 tables 里，调用方用 ctes 过滤。


import { t as $t } from '../locales/index.js'
const KEYWORDS = new Set((
  'SELECT FROM WHERE JOIN INNER LEFT RIGHT FULL OUTER CROSS NATURAL ON USING ' +
  'GROUP ORDER BY HAVING LIMIT OFFSET FETCH FIRST NEXT ROWS ONLY UNION INTERSECT ' +
  'EXCEPT ALL DISTINCT AS AND OR NOT NULL IS IN LIKE ILIKE BETWEEN EXISTS CASE ' +
  'WHEN THEN ELSE END INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE VIEW ' +
  'INDEX TRIGGER PROCEDURE FUNCTION DROP ALTER ADD COLUMN PRIMARY FOREIGN ' +
  'REFERENCES CONSTRAINT UNIQUE CHECK DEFAULT RETURNING WITH RECURSIVE ' +
  'MATERIALIZED WINDOW OVER PARTITION RANGE UNBOUNDED PRECEDING FOLLOWING ' +
  'CURRENT ROW ASC DESC NULLS LAST TRUE FALSE INTERVAL REPLACE TRUNCATE GRANT ' +
  'REVOKE TO IF EXISTS TEMP TEMPORARY UNLOGGED BEFORE AFTER EACH FOR BEGIN ' +
  'COMMIT ROLLBACK TRANSACTION SAVEPOINT SHOW DESCRIBE EXPLAIN CALL DECLARE ' +
  'HANDLER CURSOR LOOP WHILE REPEAT LEAVE ITERATE BOTH LEADING TRAILING ' +
  'COLLATE ESCAPE REGEXP RLIKE DIV MOD XOR IGNORE LOW_PRIORITY HIGH_PRIORITY ' +
  'DELAYED QUICK STRAIGHT_JOIN LATERAL PIVOT UNPIVOT TABLESAMPLE ' +
  'DATABASE SCHEMA CONFLICT DO NOTHING EXCLUDED NEW OLD EXCEPTION ELSIF ELSEIF ' +
  'DEFERRABLE INITIALLY DEFERRED IMMEDIATE CASCADE RESTRICT NO SIMILAR ' +
  'SYMMETRIC ASYMMETRIC AT CURRENT_USER SESSION_USER CURRENT_DATE ' +
  'CURRENT_TIME CURRENT_TIMESTAMP LOCALTIME LOCALTIMESTAMP MINUS ' +
  'MERGE MATCHED TOP PERCENT TIES ISOLATION COMMITTED UNCOMMITTED SERIALIZABLE NOWAIT OF'
).split(/\s+/))

// 这些函数内部的 FROM 不是表引用：EXTRACT(YEAR FROM x)、TRIM(BOTH ' ' FROM x) 等
const SPECIAL_FROM_FUNCS = new Set(['EXTRACT', 'TRIM', 'SUBSTRING', 'POSITION', 'OVERLAY'])

const isIdentStart = (c) => /[A-Za-z_$\u0080-\uFFFF]/.test(c || '')
const isIdentChar = (c) => /[A-Za-z0-9_$\u0080-\uFFFF]/.test(c || '')
const isDigit = (c) => c >= '0' && c <= '9'

// 多字符运算符（长者优先匹配）
const MULTI_PUNCT = [
  '->>', '#>>', '<=>', '->', '#>', '<>', '!=', '>=', '<=', '==', '||', ':=',
  '::', '=>', '!~*', '~*', '!~', '@>', '<@', '?|', '?&', '<<', '>>', '**',
]

function tokenizeInternal(sql) {
  const s = String(sql ?? '')
  const tokens = []
  const errors = []
  let i = 0
  const push = (type, value, start, end) => tokens.push({ type, value, start, end })
  while (i < s.length) {
    const c = s[i]
    if (c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f' || c === '\v') { i++; continue }
    // 行注释：-- 需后跟空白（MySQL 约定，避免 a--b 被误判）；# 到行尾
    if ((c === '-' && s[i + 1] === '-' && (i + 2 >= s.length || /\s/.test(s[i + 2]))) || c === '#') {
      let j = i
      while (j < s.length && s[j] !== '\n') j++
      push('comment', s.slice(i, j), i, j)
      i = j
      continue
    }
    // 块注释
    if (c === '/' && s[i + 1] === '*') {
      let j = i + 2
      while (j < s.length && !(s[j] === '*' && s[j + 1] === '/')) j++
      if (j >= s.length) {
        errors.push({ start: i, end: s.length, code: 'unclosed-comment', message: $t('块注释未闭合') })
        push('comment', s.slice(i), i, s.length)
        i = s.length
      } else {
        push('comment', s.slice(i, j + 2), i, j + 2)
        i = j + 2
      }
      continue
    }
    // 字符串（单引号；E'...' / N'...' / B'...' / X'...' 前缀一并吞入）
    const strPrefix = (c === 'e' || c === 'E' || c === 'n' || c === 'N' || c === 'b' || c === 'B' || c === 'x' || c === 'X') && s[i + 1] === "'"
    if (c === "'" || strPrefix) {
      const start = i
      let j = i + (strPrefix ? 2 : 1)
      let value = ''
      let closed = false
      while (j < s.length) {
        const ch = s[j]
        if (ch === '\\' && j + 1 < s.length) { value += s[j + 1]; j += 2; continue }
        if (ch === "'") {
          if (s[j + 1] === "'") { value += "'"; j += 2; continue }
          closed = true
          j++
          break
        }
        value += ch
        j++
      }
      if (!closed) errors.push({ start, end: s.length, code: 'unclosed-quote', message: $t('字符串引号未闭合') })
      push('string', value, start, j)
      i = j
      continue
    }
    // 引号标识符：`name` / "name" / [name]
    if (c === '`' || c === '"' || c === '[') {
      const close = c === '[' ? ']' : c
      let j = i + 1
      let value = ''
      let closed = false
      while (j < s.length) {
        if (s[j] === close) {
          if (s[j + 1] === close) { value += close; j += 2; continue }
          closed = true
          j++
          break
        }
        value += s[j]
        j++
      }
      if (!closed) errors.push({ start: i, end: s.length, code: 'unclosed-quote', message: $t('标识符引号未闭合') })
      push('ident', value, i, j)
      i = j
      continue
    }
    // 变量 / 参数：@var @@var :name $1 ? —— 归为 ident，解析层按前缀跳过
    if ((c === '@' && (isIdentStart(s[i + 1]) || s[i + 1] === '@')) ||
        (c === ':' && isIdentStart(s[i + 1])) ||
        (c === '$' && isDigit(s[i + 1]))) {
      let j = i + 1
      if (s[j] === '@') j++
      while (j < s.length && isIdentChar(s[j])) j++
      push('ident', s.slice(i, j), i, j)
      i = j
      continue
    }
    if (c === '?') { push('punct', '?', i, i + 1); i++; continue }
    // 数字（含 .5、1e10、0x1F）
    if (isDigit(c) || (c === '.' && isDigit(s[i + 1]))) {
      let j = i
      if (c === '0' && (s[j + 1] === 'x' || s[j + 1] === 'X')) {
        j += 2
        while (j < s.length && /[0-9A-Fa-f]/.test(s[j])) j++
      } else {
        while (j < s.length && isDigit(s[j])) j++
        if (s[j] === '.' && isDigit(s[j + 1])) { j++; while (j < s.length && isDigit(s[j])) j++ }
        if (s[j] === 'e' || s[j] === 'E') {
          let k = j + 1
          if (s[k] === '+' || s[k] === '-') k++
          if (isDigit(s[k])) { j = k; while (j < s.length && isDigit(s[j])) j++ }
        }
      }
      push('number', s.slice(i, j), i, j)
      i = j
      continue
    }
    // 标识符 / 关键字
    if (isIdentStart(c)) {
      let j = i + 1
      while (j < s.length && isIdentChar(s[j])) j++
      const word = s.slice(i, j)
      push(KEYWORDS.has(word.toUpperCase()) ? 'keyword' : 'ident', word, i, j)
      i = j
      continue
    }
    // 运算符 / 标点
    const multi = MULTI_PUNCT.find(p => s.startsWith(p, i))
    if (multi) { push('punct', multi, i, i + multi.length); i += multi.length; continue }
    push('punct', c, i, i + 1)
    i++
  }
  return { tokens, errors }
}

export function tokenizeSql(sql) {
  return tokenizeInternal(sql).tokens
}

const up = (t) => (t && t.type === 'keyword' ? t.value.toUpperCase() : null)
const isKw = (t, kw) => up(t) === kw
const isPunct = (t, p) => !!t && t.type === 'punct' && t.value === p

// toks 中 idx 处 '(' 的匹配 ')' 下标；找不到返回 toks.length - 1
function matchParen(toks, idx) {
  let depth = 0
  for (let i = idx; i < toks.length; i++) {
    if (isPunct(toks[i], '(')) depth++
    else if (isPunct(toks[i], ')')) { depth--; if (depth === 0) return i }
  }
  return toks.length - 1
}

// 解析一个语句的 token 区间（已去掉注释与结尾分号），收集引用。
// 子查询通过递归处理后合并，内层 token 在本层标记 consumed 避免重复扫描。
function parseRange(toks) {
  const tables = []
  const columns = []
  const ctes = []
  const columnAliases = []
  const derivedAliases = []
  let hasSubquery = false
  const consumed = new Set()
  const n = toks.length

  const merge = (sub) => {
    tables.push(...sub.tables)
    columns.push(...sub.columns)
    ctes.push(...sub.ctes)
    columnAliases.push(...sub.columnAliases)
    derivedAliases.push(...sub.derivedAliases)
    if (sub.hasSubquery) hasSubquery = true
  }
  const consumeRange = (a, b) => { for (let k = a; k <= b && k < n; k++) consumed.add(k) }

  // ---- CTE 定义：WITH [RECURSIVE] name [(cols)] AS [NOT] [MATERIALIZED] (...) [, ...]
  for (let i = 0; i < n; i++) {
    if (!isKw(toks[i], 'WITH') || consumed.has(i)) continue
    let j = i + 1
    if (isKw(toks[j], 'RECURSIVE')) j++
    // 形如 WITH CHECK OPTION / WITH (...) 的不是 CTE
    if (!toks[j] || toks[j].type !== 'ident') continue
    const afterName = toks[j + 1]
    if (!isKw(afterName, 'AS') && !isPunct(afterName, '(')) continue
    while (j < n && toks[j].type === 'ident') {
      ctes.push(toks[j].value)
      consumed.add(j)
      j++
      if (isPunct(toks[j], '(')) { const m = matchParen(toks, j); consumeRange(j, m); j = m + 1 }
      if (isKw(toks[j], 'AS')) j++
      if (isKw(toks[j], 'NOT')) j++
      if (isKw(toks[j], 'MATERIALIZED')) j++
      if (isPunct(toks[j], '(')) {
        const m = matchParen(toks, j)
        merge(parseRange(toks.slice(j + 1, m)))
        consumeRange(j, m)
        j = m + 1
      }
      if (isPunct(toks[j], ',') && toks[j + 1]?.type === 'ident' &&
          (isKw(toks[j + 2], 'AS') || isPunct(toks[j + 2], '('))) { j++; continue }
      break
    }
  }

  // ---- 语句类型：WITH 时看深度 0 的主谓词（CTE 体在括号内）
  let kind = 'other'
  let verbIdx = -1
  {
    let depth = 0
    for (let i = 0; i < n; i++) {
      const t = toks[i]
      if (isPunct(t, '(')) depth++
      else if (isPunct(t, ')')) depth--
      if (depth !== 0 || t.type !== 'keyword') continue
      const kw = up(t)
      if (kw === 'WITH') continue
      // WITH 开头：CTE 定义区的 AS 等关键字不是主谓词，继续找深度 0 的动词
      if (isKw(toks[0], 'WITH') &&
          !['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'CREATE', 'REPLACE'].includes(kw)) continue
      if (['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'CREATE'].includes(kw)) { kind = kw.toLowerCase(); verbIdx = i; break }
      if (kw === 'REPLACE') { kind = 'insert'; verbIdx = i; break }
      if (verbIdx === -1) verbIdx = i
      break
    }
    if (kind === 'other' && verbIdx === -1 && n > 0) verbIdx = 0
  }

  // 别名解析：[AS] ident，返回 {alias, next}；无别名时 alias=null、next=j
  const parseAlias = (j) => {
    if (isKw(toks[j], 'AS') && toks[j + 1]?.type === 'ident') {
      consumed.add(j); consumed.add(j + 1)
      return { alias: toks[j + 1].value, next: j + 2 }
    }
    if (toks[j]?.type === 'ident') {
      consumed.add(j)
      return { alias: toks[j].value, next: j + 1 }
    }
    return { alias: null, next: j }
  }

  // 表因子：ident[.ident]* [别名] | (子查询) [别名] | 表函数(...) [别名]
  // 返回因子之后的下标；解析不出返回 j 本身。opts.definition 标记 CREATE 目标。
  const parseTableFactor = (j, opts = {}) => {
    const t = toks[j]
    if (!t) return j
    if (isPunct(t, '(')) {
      const m = matchParen(toks, j)
      const inner = toks.slice(j + 1, m)
      const first = inner.find(x => !isPunct(x, '('))
      if (first && (isKw(first, 'SELECT') || isKw(first, 'WITH') || isKw(first, 'VALUES'))) {
        hasSubquery = true
        merge(parseRange(inner))
        consumeRange(j, m)
        const { alias, next } = parseAlias(m + 1)
        let end = next
        if (alias) {
          derivedAliases.push(alias)
          if (isPunct(toks[end], '(')) { const mm = matchParen(toks, end); consumeRange(end, mm); end = mm + 1 }
        }
        return end
      }
      // 括号里的表/连接：(orders) / (a JOIN b ON ...) 交回主扫描处理内部，
      // 但要先认领括号后的别名，避免被当成字段。
      if (inner.length && inner.every(x => x.type === 'ident' || isPunct(x, '.'))) {
        // (db.orders) 单表
        const parts = inner.filter(x => x.type === 'ident')
        const nameTok = parts[parts.length - 1]
        tables.push({
          name: nameTok.value, alias: null,
          schema: parts.length > 1 ? parts[parts.length - 2].value : null,
          start: nameTok.start, end: nameTok.end, definition: !!opts.definition,
        })
        consumeRange(j, m)
        const { alias, next } = parseAlias(m + 1)
        if (alias) tables[tables.length - 1].alias = alias
        return next
      }
      return j // 主扫描会逐 token 进入括号内，JOIN/FROM 在内部被识别
    }
    if (t.type !== 'ident' || t.value.startsWith('@') || t.value.startsWith(':')) return j
    // ident[.ident]*
    const parts = [t]
    let k = j
    while (isPunct(toks[k + 1], '.') && toks[k + 2]?.type === 'ident') {
      parts.push(toks[k + 2])
      k += 2
    }
    if (!opts.noTableFunc && isPunct(toks[k + 1], '(')) {
      // 表函数 FROM generate_series(1, 10) AS g：不是表引用，参数里的字段仍要收集
      const m = matchParen(toks, k + 1)
      merge(parseRange(toks.slice(k + 2, m)))
      consumeRange(j, m)
      const { alias, next } = parseAlias(m + 1)
      if (alias) derivedAliases.push(alias)
      return next
    }
    for (let p = j; p <= k; p++) consumed.add(p)
    const nameTok = parts[parts.length - 1]
    const entry = {
      name: nameTok.value, alias: null,
      schema: parts.length > 1 ? parts[parts.length - 2].value : null,
      start: nameTok.start, end: nameTok.end, definition: !!opts.definition,
    }
    tables.push(entry)
    if (opts.noAlias) return k + 1
    const { alias, next } = parseAlias(k + 1)
    entry.alias = alias
    return next
  }

  // 括号后的字段名列表：INSERT INTO t (a, b) / REFERENCES t (id) / INDEX ON t (a)
  const parseColumnList = (j, qualifier) => {
    if (!isPunct(toks[j], '(')) return j
    const m = matchParen(toks, j)
    let depth = 0
    for (let k = j; k <= m; k++) {
      const t = toks[k]
      if (isPunct(t, '(')) depth++
      else if (isPunct(t, ')')) depth--
      else if (depth === 1 && t.type === 'ident' && !consumed.has(k)) {
        // 跳过索引字段的 ASC/DESC 已是关键字；前缀长度 (10) 是数字
        columns.push({ name: t.value, qualifier, qualifierStart: null, qualifierEnd: null, start: t.start, end: t.end })
      }
    }
    consumeRange(j, m)
    return m + 1
  }

  // ---- 主扫描：表引用上下文
  let i = 0
  const parenStack = [] // {func, fromSeen}
  while (i < n) {
    const t = toks[i]
    if (consumed.has(i)) { i++; continue }
    if (isPunct(t, '(')) {
      const prev = toks[i - 1]
      const func = prev?.type === 'ident' ? prev.value.toUpperCase() : null
      const m = matchParen(toks, i)
      const inner = toks.slice(i + 1, m)
      const first = inner.find(x => !isPunct(x, '('))
      if (first && (isKw(first, 'SELECT') || isKw(first, 'WITH'))) {
        // 标量/IN/EXISTS 子查询
        hasSubquery = true
        merge(parseRange(inner))
        consumeRange(i, m)
        const { alias, next } = parseAlias(m + 1)
        if (alias) columnAliases.push(alias)
        i = next
        continue
      }
      parenStack.push({ func, fromSeen: false })
      i++
      continue
    }
    if (isPunct(t, ')')) { parenStack.pop(); i++; continue }
    if (t.type !== 'keyword') { i++; continue }
    const kw = up(t)
    const top = parenStack[parenStack.length - 1]

    if (kw === 'FROM' || kw === 'JOIN') {
      if (top && SPECIAL_FROM_FUNCS.has(top.func || '') && !top.fromSeen) {
        top.fromSeen = true
        i++
        continue
      }
      let j = parseTableFactor(i + 1)
      if (kw === 'FROM') {
        // FROM a, b, (SELECT ...) c 逗号表列表
        while (isPunct(toks[j], ',')) {
          const after = parseTableFactor(j + 1)
          if (after === j + 1) break
          j = after
        }
      }
      i = Math.max(j, i + 1)
      continue
    }
    if (kw === 'INTO') {
      // INSERT/REPLACE/MERGE INTO t；SELECT ... INTO @var / INTO TEMP TABLE t
      let j = i + 1
      if (isKw(toks[j], 'TEMP') || isKw(toks[j], 'TEMPORARY')) j++
      if (isKw(toks[j], 'TABLE')) j++
      const before = tables.length
      const after = parseTableFactor(j, { noTableFunc: true })
      if (after > j) {
        const entry = tables[tables.length - 1]
        if (entry && tables.length > before) entry.target = true
        // INSERT INTO t (a, b) 的字段列表；括号内全是标识符/逗号才算字段列表，
        // 避免误吞子查询。触发器/过程体内的 INSERT 也走这里（kind 不是 insert）。
        let isColList = false
        if (tables.length > before && entry && isPunct(toks[after], '(')) {
          const m = matchParen(toks, after)
          isColList = toks.slice(after + 1, m).every(x => x.type === 'ident' || isPunct(x, ','))
        }
        i = isColList ? parseColumnList(after, entry.name) : after
        continue
      }
      i++
      continue
    }
    if (kw === 'UPDATE' && i === verbIdx) {
      let j = i + 1
      while (isKw(toks[j], 'IGNORE') || isKw(toks[j], 'LOW_PRIORITY')) j++
      j = parseTableFactor(j)
      while (isPunct(toks[j], ',')) {
        const after = parseTableFactor(j + 1)
        if (after === j + 1) break
        j = after
      }
      i = Math.max(j, i + 1)
      continue
    }
    if (kw === 'DELETE' && i === verbIdx) {
      // DELETE FROM t 由 FROM 分支处理；DELETE t, u FROM ... 先认领别名列表
      let j = i + 1
      if (!isKw(toks[j], 'FROM')) {
        while (toks[j]?.type === 'ident' || isPunct(toks[j], ',') || isPunct(toks[j], '.')) {
          consumed.add(j)
          j++
        }
      }
      i = Math.max(j, i + 1)
      continue
    }
    if (kw === 'REFERENCES') {
      const before = tables.length
      const after = parseTableFactor(i + 1, { noAlias: true, noTableFunc: true })
      if (after > i + 1) {
        const entry = tables.length > before ? tables[tables.length - 1] : null
        i = entry ? parseColumnList(after, entry.name) : after
        continue
      }
      i++
      continue
    }
    if (kw === 'CREATE' && i === verbIdx) {
      let j = i + 1
      if (isKw(toks[j], 'OR')) j += 2 // OR REPLACE
      while (isKw(toks[j], 'TEMP') || isKw(toks[j], 'TEMPORARY') || isKw(toks[j], 'UNLOGGED') ||
             isKw(toks[j], 'GLOBAL') || isKw(toks[j], 'LOCAL')) j++
      if (isKw(toks[j], 'MATERIALIZED')) j++
      const objKw = up(toks[j])
      if (objKw === 'TABLE' || objKw === 'VIEW') {
        j++
        if (isKw(toks[j], 'IF')) j += 3 // IF NOT EXISTS
        const after = parseTableFactor(j, { definition: true, noAlias: true, noTableFunc: true })
        j = Math.max(after, j)
        // CREATE VIEW v (a, b) AS SELECT：字段名列表是定义，认领掉
        if (objKw === 'VIEW' && isPunct(toks[j], '(')) {
          const m = matchParen(toks, j)
          consumeRange(j, m)
          j = m + 1
        }
        // CREATE TABLE t (列定义...)：定义区不收集字段，只认 REFERENCES 目标
        if (objKw === 'TABLE' && isPunct(toks[j], '(')) {
          const m = matchParen(toks, j)
          for (let k = j; k <= m; k++) {
            if (isKw(toks[k], 'REFERENCES')) {
              const before = tables.length
              const afterRef = parseTableFactor(k + 1, { noAlias: true, noTableFunc: true })
              if (afterRef > k + 1 && tables.length > before) {
                parseColumnList(afterRef, tables[tables.length - 1].name)
              }
            }
          }
          consumeRange(j, m)
          j = m + 1
        }
        i = j
        continue
      }
      if (objKw === 'INDEX' || objKw === 'TRIGGER' || objKw === 'PROCEDURE' || objKw === 'FUNCTION') {
        j++
        if (isKw(toks[j], 'IF')) j += 3
        // 对象名（可能带 schema）认领掉，不是表引用
        while (toks[j]?.type === 'ident' || isPunct(toks[j], '.')) { consumed.add(j); j++ }
        if (objKw === 'PROCEDURE' || objKw === 'FUNCTION') {
          if (isPunct(toks[j], '(')) { const m = matchParen(toks, j); consumeRange(j, m); j = m + 1 }
          i = j
          continue
        }
        // INDEX/TRIGGER：ON t 是表引用
        let k = j
        while (k < n && !isKw(toks[k], 'ON') && !isKw(toks[k], 'BEGIN') && !isPunct(toks[k], ';')) k++
        if (isKw(toks[k], 'ON')) {
          const before = tables.length
          const after = parseTableFactor(k + 1, { noAlias: true, noTableFunc: true })
          if (after > k + 1) {
            const entry = tables.length > before ? tables[tables.length - 1] : null
            i = entry && objKw === 'INDEX' ? parseColumnList(after, entry.name) : after
            continue
          }
        }
        i = j
        continue
      }
      i++
      continue
    }
    if ((kw === 'ALTER' || kw === 'DROP' || kw === 'TRUNCATE') && i === verbIdx) {
      let j = i + 1
      if (isKw(toks[j], 'TEMP') || isKw(toks[j], 'TEMPORARY')) j++
      if (isKw(toks[j], 'TABLE') || isKw(toks[j], 'VIEW') || isKw(toks[j], 'INDEX')) j++
      if (isKw(toks[j], 'IF')) j += 2 // IF EXISTS
      j = parseTableFactor(j, { noAlias: kw !== 'ALTER', noTableFunc: true })
      while (isPunct(toks[j], ',')) {
        const after = parseTableFactor(j + 1, { noAlias: true, noTableFunc: true })
        if (after === j + 1) break
        j = after
      }
      i = Math.max(j, i + 1)
      continue
    }
    if (kw === 'TABLE' && i === verbIdx) {
      // PostgreSQL: TABLE orders
      kind = 'select'
      i = Math.max(parseTableFactor(i + 1), i + 1)
      continue
    }
    if ((kw === 'GRANT' || kw === 'REVOKE') && i === verbIdx) {
      // GRANT SELECT ON t TO ...：找深度 0 的 ON
      let k = i + 1
      let depth = 0
      while (k < n && !(depth === 0 && isKw(toks[k], 'ON'))) {
        if (isPunct(toks[k], '(')) depth++
        else if (isPunct(toks[k], ')')) depth--
        k++
      }
      if (isKw(toks[k], 'ON')) {
        let j = k + 1
        if (isKw(toks[j], 'TABLE')) j++
        const after = parseTableFactor(j, { noAlias: true, noTableFunc: true })
        if (after > j) { i = after; continue }
      }
      i++
      continue
    }
    i++
  }

  // ---- AS 别名认领（字段别名；CAST(x AS type) 的 type 只认领不登记）
  {
    const stack = []
    for (let k = 0; k < n; k++) {
      const t = toks[k]
      if (isPunct(t, '(')) {
        const prev = toks[k - 1]
        stack.push(prev?.type === 'ident' ? prev.value.toUpperCase() : null)
        continue
      }
      if (isPunct(t, ')')) { stack.pop(); continue }
      if (consumed.has(k) || !isKw(t, 'AS')) continue
      const nameTok = toks[k + 1]
      if (nameTok?.type === 'ident' && !consumed.has(k + 1)) {
        consumed.add(k)
        consumed.add(k + 1)
        if (stack[stack.length - 1] !== 'CAST') columnAliases.push(nameTok.value)
      }
    }
  }

  // ---- SELECT 列表裸别名：SELECT id user_id, COUNT(*) cnt
  {
    let depth = 0
    const depths = toks.map(t => {
      const d = depth
      if (isPunct(t, '(')) depth++
      else if (isPunct(t, ')')) depth--
      return d
    })
    for (let k = 0; k < n; k++) {
      if (consumed.has(k) || !isKw(toks[k], 'SELECT')) continue
      const d = depths[k]
      let start = k + 1
      if (isKw(toks[start], 'DISTINCT') || isKw(toks[start], 'ALL')) start++
      let end = start
      while (end < n) {
        const t = toks[end]
        if (depths[end] < d) break
        if (depths[end] === d && t.type === 'keyword' &&
            ['FROM', 'WHERE', 'GROUP', 'ORDER', 'HAVING', 'LIMIT', 'UNION', 'INTERSECT',
             'EXCEPT', 'INTO', 'WINDOW', 'OFFSET', 'FETCH', 'FOR'].includes(up(t))) break
        end++
      }
      // 按深度 d 的逗号切分选择项
      let itemStart = start
      const items = []
      for (let m = start; m <= end; m++) {
        if (m === end || (depths[m] === d && isPunct(toks[m], ','))) {
          items.push([itemStart, m - 1])
          itemStart = m + 1
        }
      }
      for (const [a, b] of items) {
        const live = []
        for (let m = a; m <= b; m++) if (!consumed.has(m)) live.push(m)
        if (live.length < 2) continue
        const lastIdx = live[live.length - 1]
        const last = toks[lastIdx]
        const prev = toks[live[live.length - 2]]
        if (last.type !== 'ident') continue
        const prevOk = prev.type === 'ident' || prev.type === 'number' || prev.type === 'string' ||
          isPunct(prev, ')') || isPunct(prev, '*') || isKw(prev, 'END')
        if (!prevOk) continue
        consumed.add(lastIdx)
        columnAliases.push(last.value)
      }
    }
  }

  // ---- 字段引用扫描
  {
    const stack = [] // {func, fromSeen}
    let k = 0
    while (k < n) {
      const t = toks[k]
      if (isPunct(t, '(')) {
        const prev = toks[k - 1]
        stack.push({ func: prev?.type === 'ident' ? prev.value.toUpperCase() : null, fromSeen: false })
        k++
        continue
      }
      if (isPunct(t, ')')) { stack.pop(); k++; continue }
      const top = stack[stack.length - 1]
      if (top && SPECIAL_FROM_FUNCS.has(top.func || '') && !top.fromSeen) {
        if (isKw(t, 'FROM')) top.fromSeen = true
        k++
        continue
      }
      if (consumed.has(k)) { k++; continue }
      const prev = toks[k - 1]
      // SELECT * / , *（COUNT(*) 的 * 前是 '('，不算；乘法 a * b 前是字段，不算）
      if (isPunct(t, '*')) {
        if (isKw(prev, 'SELECT') || isKw(prev, 'DISTINCT') || isPunct(prev, ',')) {
          columns.push({ name: '*', qualifier: null, qualifierStart: null, qualifierEnd: null, start: t.start, end: t.end })
        }
        k++
        continue
      }
      if (t.type === 'keyword' && ['NEW', 'OLD', 'EXCLUDED'].includes(up(t)) &&
          isPunct(toks[k + 1], '.') && toks[k + 2]?.type === 'ident') {
        const nameTok = toks[k + 2]
        columns.push({
          name: nameTok.value, qualifier: t.value,
          qualifierStart: t.start, qualifierEnd: t.end,
          start: nameTok.start, end: nameTok.end,
        })
        k += 3
        continue
      }
      if (t.type !== 'ident') { k++; continue }
      if (t.value.startsWith('@') || t.value.startsWith(':') || /^\$\d+$/.test(t.value)) { k++; continue }
      if (isPunct(prev, '.')) { k++; continue } // 限定字段由限定符处统一处理
      if (isPunct(prev, '::') || isPunct(prev, '->') || isPunct(prev, '->>') ||
          isPunct(prev, '#>') || isPunct(prev, '#>>') || isKw(prev, 'COLLATE')) { k++; continue }
      // 限定引用：a.b / a.b.c / a.* / a.b.*
      if (isPunct(toks[k + 1], '.')) {
        const parts = [t]
        let m = k
        while (isPunct(toks[m + 1], '.') &&
               (toks[m + 2]?.type === 'ident' || isPunct(toks[m + 2], '*'))) {
          parts.push(toks[m + 2])
          m += 2
          if (isPunct(parts[parts.length - 1], '*')) break
        }
        const lastTok = parts[parts.length - 1]
        if (isPunct(toks[m + 1], '(')) { k = m + 1; continue } // schema 函数调用
        if (parts.length >= 2) {
          const qualTok = parts[parts.length - 2]
          columns.push({
            name: isPunct(lastTok, '*') ? '*' : lastTok.value,
            qualifier: qualTok.value,
            qualifierStart: qualTok.start, qualifierEnd: qualTok.end,
            start: lastTok.start, end: lastTok.end,
          })
          k = m + 1
          continue
        }
      }
      if (isPunct(toks[k + 1], '(')) { k++; continue } // 函数名
      if (isPunct(toks[k + 1], ':')) { k++; continue } // 标签 / JSON 键
      columns.push({ name: t.value, qualifier: null, qualifierStart: null, qualifierEnd: null, start: t.start, end: t.end })
      k++
    }
  }

  columns.sort((a, b) => a.start - b.start)
  tables.sort((a, b) => a.start - b.start)
  return { kind, tables, columns, ctes, columnAliases, derivedAliases, hasSubquery }
}

export function parseSql(sql) {
  const s = String(sql ?? '')
  const { tokens, errors } = tokenizeInternal(s)
  const sig = tokens.filter(t => t.type !== 'comment')
  // 括号配平
  const stack = []
  for (const t of sig) {
    if (isPunct(t, '(')) stack.push(t)
    else if (isPunct(t, ')')) {
      if (stack.length) stack.pop()
      else errors.push({ start: t.start, end: t.end, code: 'unclosed-bracket', message: $t('右括号没有对应的左括号') })
    }
  }
  for (const t of stack) {
    errors.push({ start: t.start, end: t.end, code: 'unclosed-bracket', message: $t('左括号未闭合') })
  }
  errors.sort((a, b) => a.start - b.start)
  // 按深度 0 的分号切语句
  const ranges = []
  let depth = 0
  let cur = []
  for (const t of sig) {
    if (isPunct(t, '(')) depth++
    else if (isPunct(t, ')')) depth = Math.max(0, depth - 1)
    if (isPunct(t, ';') && depth === 0) {
      if (cur.length) ranges.push(cur)
      cur = []
      continue
    }
    cur.push(t)
  }
  if (cur.length) ranges.push(cur)
  const statements = ranges.map(toks => {
    const r = parseRange(toks)
    return {
      kind: r.kind,
      tables: r.tables,
      columns: r.columns,
      ctes: r.ctes,
      columnAliases: r.columnAliases,
      derivedAliases: r.derivedAliases,
      hasSubquery: r.hasSubquery,
      start: toks[0].start,
      end: toks[toks.length - 1].end,
    }
  })
  return { ok: errors.length === 0, errors, statements }
}

// 全部表/字段引用（不含字符串与注释里的内容），按位置排序。
// 表引用的 qualifier 为 schema 名（db.orders 的 db），字段的为别名/表名。
export function collectRefs(sql) {
  const { statements } = parseSql(sql)
  const refs = []
  for (const st of statements) {
    for (const t of st.tables) {
      refs.push({ kind: 'table', name: t.name, qualifier: t.schema || null, start: t.start, end: t.end })
    }
    for (const c of st.columns) {
      refs.push({ kind: 'column', name: c.name, qualifier: c.qualifier || null, start: c.start, end: c.end })
    }
  }
  refs.sort((a, b) => a.start - b.start || a.end - b.end)
  return refs
}
