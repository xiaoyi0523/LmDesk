// SQL 格式化/压缩统一词法模块（审计 P1-2）：字符串、引用标识符、
// 注释均为原子 token 逐字节保留，格式化/压缩只动 token 间空白；
// 产出前做 token 等价校验，不等价或词法异常一律保留原文，
// 绝不把字面量里的空格/换行/关键字改掉。纯逻辑无依赖，可单测。

const KEYWORDS = new Set(('SELECT FROM WHERE GROUP ORDER BY HAVING LIMIT OFFSET JOIN LEFT RIGHT INNER OUTER FULL CROSS ON AS AND OR NOT IN IS NULL LIKE BETWEEN EXISTS CASE WHEN THEN ELSE END UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW PRIMARY KEY FOREIGN REFERENCES CONSTRAINT DEFAULT CHECK UNIQUE ASC DESC RETURNING WITH RECURSIVE OVER PARTITION ROW_NUMBER COUNT SUM AVG MAX MIN').split(' '))
const NEWLINE_BEFORE = new Set(['FROM', 'WHERE', 'GROUP', 'ORDER', 'HAVING', 'LIMIT', 'OFFSET', 'JOIN', 'LEFT', 'RIGHT', 'INNER', 'FULL', 'CROSS', 'UNION', 'VALUES', 'SET', 'RETURNING'])

export function tokenizeSql(sql) {
  const tokens = []
  let i = 0
  const s = String(sql || '')
  while (i < s.length) {
    const ch = s[i]
    if (/\s/.test(ch)) { i++; continue }
    // 行注释：-- 与 MySQL 的 #；注释体逐字节保留到行尾（不含换行）
    if ((ch === '-' && s[i + 1] === '-') || ch === '#') {
      let j = s.indexOf('\n', i); if (j < 0) j = s.length
      tokens.push({ type: 'comment', text: s.slice(i, j).replace(/\r$/, '') }); i = j; continue
    }
    if (ch === '/' && s[i + 1] === '*') {
      const j = s.indexOf('*/', i + 2)
      if (j < 0) throw new Error('块注释未闭合')
      tokens.push({ type: 'comment', text: s.slice(i, j + 2) }); i = j + 2; continue
    }
    if (ch === "'" || ch === '"' || ch === '`' || ch === '[') {
      const close = ch === '[' ? ']' : ch
      let j = i + 1
      let closed = false
      while (j < s.length) {
        if (s[j] === close) {
          if (s[j + 1] === close) { j += 2; continue }
          j++; closed = true; break
        }
        if (ch === "'" && s[j] === '\\') j++
        j++
      }
      if (!closed) throw new Error('字符串/引用标识符未闭合')
      tokens.push({ type: ch === "'" ? 'string' : 'ident', text: s.slice(i, j) }); i = j; continue
    }
    if (ch === '$') {
      const m = s.slice(i).match(/^\$[A-Za-z_][\w]*\$|^\$\$/)
      if (m) {
        const tag = m[0]
        const j = s.indexOf(tag, i + tag.length)
        if (j >= 0) { tokens.push({ type: 'string', text: s.slice(i, j + tag.length) }); i = j + tag.length; continue }
      }
    }
    if (/[A-Za-z_]/.test(ch)) {
      let j = i
      while (j < s.length && /[\w$]/.test(s[j])) j++
      const word = s.slice(i, j)
      // 前缀字符串 N'…'/E'…'/B'…'/X'…'/_utf8'…' 与引号间不能插空格，整体作字符串
      if (s[j] === "'" && (/^[NEBXnebx]$/.test(word) || /^_[A-Za-z0-9]+$/.test(word))) {
        let k = j + 1
        let closed = false
        while (k < s.length) {
          if (s[k] === "'") {
            if (s[k + 1] === "'") { k += 2; continue }
            k++; closed = true; break
          }
          if ((word === 'E' || word === 'e') && s[k] === '\\') k++
          k++
        }
        if (!closed) throw new Error('字符串/引用标识符未闭合')
        tokens.push({ type: 'string', text: s.slice(i, k) }); i = k; continue
      }
      tokens.push({ type: 'word', text: word }); i = j; continue
    }
    if (/[0-9]/.test(ch)) {
      let j = i
      while (j < s.length && /[0-9a-fA-FxX._eE+-]/.test(s[j])) {
        if ((s[j] === '+' || s[j] === '-') && !/[eE]/.test(s[j - 1])) break
        j++
      }
      tokens.push({ type: 'number', text: s.slice(i, j) }); i = j; continue
    }
    const two = s.slice(i, i + 2)
    if (['<=', '>=', '<>', '!=', '||', '::', '->', '=>'].includes(two)) {
      tokens.push({ type: 'op', text: two }); i += 2; continue
    }
    tokens.push({ type: 'punct', text: ch }); i++
  }
  return tokens
}

const normToken = (t) => (t.type === 'word' && KEYWORDS.has(t.text.toUpperCase())
  ? t.text.toUpperCase() : t.text)

/** 两段 SQL 的 token 序列是否等价（关键字大小写不计，其余逐字节）。 */
export function sqlTokensEquivalent(a, b) {
  try {
    const ta = tokenizeSql(a)
    const tb = tokenizeSql(b)
    return ta.length === tb.length && ta.every((t, i) => normToken(t) === normToken(tb[i]))
  } catch { return false }
}

// 产出校验：等价才交付，不等价/异常保留原文
function checked(original, produced) {
  return sqlTokensEquivalent(original, produced) ? produced : String(original)
}

export function formatSqlText(sql) {
  const tokens = tokenizeSql(sql)
  if (!tokens.length) return ''
  let out = ''
  let depth = 0
  let lineStart = true
  const newline = (indent = depth) => { out = out.replace(/[ ]+$/, '') + '\n' + '  '.repeat(Math.max(0, indent)); lineStart = true }
  tokens.forEach((tok, idx) => {
    const upper = tok.type === 'word' ? tok.text.toUpperCase() : ''
    const text = KEYWORDS.has(upper) ? upper : tok.text
    if (tok.type === 'word' && NEWLINE_BEFORE.has(upper) && !lineStart && depth === 0) newline(0)
    if (tok.text === '(') {
      out += (lineStart || out.endsWith('(') || out.endsWith('.') ? '' : ' ') + '('
      depth++; lineStart = false; return
    }
    if (tok.text === ')') {
      depth = Math.max(0, depth - 1)
      out = out.replace(/[ ]+$/, '') + ')'; lineStart = false; return
    }
    if (tok.text === ',') { out = out.replace(/[ ]+$/, '') + ','; newline(depth); return }
    if (tok.text === ';') { out = out.replace(/[ ]+$/, '') + ';\n'; lineStart = true; return }
    if (tok.text === '.') { out = out.replace(/[ ]+$/, '') + '.'; lineStart = false; return }
    const prev = tokens[idx - 1]
    const needSpace = !lineStart && prev && prev.text !== '(' && prev.text !== '.'
    out += (needSpace ? ' ' : '') + text
    lineStart = false
    // 行注释后必须换行，否则后续 SQL 被注释吞掉
    if (tok.type === 'comment' && !tok.text.startsWith('/*')) newline(depth)
  })
  return checked(sql, out.trim())
}

/**
 * 压缩为一行（行注释后保留必要换行、字符串内换行原样保留）。
 * token 间只去掉可去的空白：逗号/右括号/分号/点前不留空格，
 * 其余保留单个空格，避免 `a - -1` 拼成注释、`1 -2` 拼成新数字等。
 */
export function compressSqlText(sql) {
  const tokens = tokenizeSql(sql)
  if (!tokens.length) return ''
  let out = ''
  tokens.forEach((tok, idx) => {
    if (idx === 0) { out = tok.text; return }
    const prev = tokens[idx - 1]
    if (prev.type === 'comment' && !prev.text.startsWith('/*')) { out += '\n' + tok.text; return }
    const noSpace = [',', ')', ';', '.'].includes(tok.text) || ['(', '.'].includes(prev.text)
    out += (noSpace ? '' : ' ') + tok.text
  })
  return checked(sql, out)
}

/**
 * MySQL 限制行数（审计：限制须传入真实查询）：单条 SELECT/WITH…SELECT
 * 且顶层无 LIMIT、非 INTO/FOR UPDATE 等尾随子句时在语句尾追加 LIMIT n；
 * 其余情况原样返回 { sql, applied:false }，由调用方只限制显示行数。
 * limit 为空/非正数表示无限制。
 */
export function applyMysqlRowLimit(sql, limit) {
  const n = Number(limit)
  const original = String(sql || '')
  if (!Number.isFinite(n) || n <= 0) return { sql: original, applied: false }
  let tokens
  try { tokens = tokenizeSql(original) } catch { return { sql: original, applied: false } }
  const words = tokens.filter((t) => t.type === 'word').map((t) => t.text.toUpperCase())
  if (!words.length || !['SELECT', 'WITH'].includes(words[0])) return { sql: original, applied: false }
  if (words[0] === 'WITH' && !words.includes('SELECT')) return { sql: original, applied: false }
  // 多语句（分号后还有 token）不拼，避免只限制最后一条或拼出语法错误
  const semi = tokens.findIndex((t) => t.text === ';')
  if (semi >= 0 && semi < tokens.length - 1) return { sql: original, applied: false }
  let depth = 0
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]
    if (t.text === '(') depth++
    else if (t.text === ')') depth--
    else if (depth === 0 && t.type === 'word') {
      const w = t.text.toUpperCase()
      const next = tokens[i + 1]?.type === 'word' ? tokens[i + 1].text.toUpperCase() : ''
      // 已有顶层 LIMIT 不叠加；尾随子句后拼 LIMIT 会语法错误/改语义
      if (w === 'LIMIT' || w === 'INTO' || w === 'PROCEDURE') return { sql: original, applied: false }
      if (w === 'FOR' && ['UPDATE', 'SHARE', 'NO', 'KEY'].includes(next)) return { sql: original, applied: false }
      if (w === 'LOCK' && next === 'IN') return { sql: original, applied: false }
    }
  }
  const body = original.trim().replace(/;\s*$/, '')
  return { sql: body + ' LIMIT ' + Math.floor(n), applied: true }
}
