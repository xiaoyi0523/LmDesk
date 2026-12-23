/** SQL / DDL 只读高亮：返回 token 分段（配 theme --tok-*），模板 v-for 渲染文本节点，不走 v-html */

const KW = new Set((
  'ADD ALTER AND AS ASC AUTO_INCREMENT BEGIN BETWEEN BY CASCADE CASE CHARSET CHECK ' +
  'COLLATE COLUMN COMMENT CONSTRAINT CREATE CROSS CURRENT_TIMESTAMP DATABASE DEFAULT ' +
  'DELETE DESC DISTINCT DROP ELSE END ENGINE EXISTS FALSE FOREIGN FROM FULL GROUP ' +
  'HAVING IF IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT NULL ON ' +
  'OR ORDER OUTER PARTITION PRIMARY REFERENCES RIGHT SELECT SET SHOW TABLE THEN ' +
  'TRUE UNION UNIQUE UPDATE USING VALUES VIEW WHEN WHERE WITH WITHOUT'
).split(/\s+/))

const TYPE = new Set((
  'BIGINT BINARY BIT BLOB BOOL BOOLEAN CHAR DATE DATETIME DECIMAL DOUBLE ENUM FLOAT ' +
  'GEOMETRY INT INTEGER JSON LONGBLOB LONGTEXT MEDIUMBLOB MEDIUMINT MEDIUMTEXT ' +
  'NUMERIC REAL SERIAL SET SMALLINT TEXT TIME TIMESTAMP TINYBLOB TINYINT TINYTEXT ' +
  'UNSIGNED UUID VARBINARY VARCHAR YEAR INT4 INT8 FLOAT4 FLOAT8 NUMBER NVARCHAR ' +
  'NTEXT MONEY SMALLMONEY UNIQUEIDENTIFIER XML'
).split(/\s+/))

/**
 * @param {string} src
 * @returns {{ cls: string, text: string }[]} token 分段，cls 空串为普通文本
 */
export function sqlTokens(src) {
  const s = String(src ?? '')
  if (!s) return []
  const tokens = []
  let i = 0
  const push = (cls, text) => {
    if (!text) return
    const last = tokens[tokens.length - 1]
    if (last && last.cls === cls) last.text += text
    else tokens.push({ cls, text })
  }
  while (i < s.length) {
    const c = s[i]
    // 行注释
    if (c === '-' && s[i + 1] === '-') {
      let j = i + 2
      while (j < s.length && s[j] !== '\n') j++
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 块注释
    if (c === '/' && s[i + 1] === '*') {
      let j = i + 2
      while (j < s.length && !(s[j] === '*' && s[j + 1] === '/')) j++
      j = Math.min(s.length, j + 2)
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 字符串
    if (c === "'" || c === '"') {
      let j = i + 1
      while (j < s.length) {
        if (s[j] === '\\') { j += 2; continue }
        if (s[j] === c) { j++; break }
        j++
      }
      push('tok-str', s.slice(i, j))
      i = j
      continue
    }
    // 标识符 `name` / [name]
    if (c === '`' || c === '[') {
      const end = c === '`' ? '`' : ']'
      let j = i + 1
      while (j < s.length && s[j] !== end) j++
      if (j < s.length) j++
      push('tok-def', s.slice(i, j))
      i = j
      continue
    }
    // 数字
    if (/\d/.test(c) || (c === '.' && /\d/.test(s[i + 1] || ''))) {
      let j = i
      while (j < s.length && /[\d.eE+-]/.test(s[j])) j++
      push('tok-num', s.slice(i, j))
      i = j
      continue
    }
    // 标识符 / 关键字 / 类型
    if (/[A-Za-z_]/.test(c)) {
      let j = i + 1
      while (j < s.length && /[A-Za-z0-9_]/.test(s[j])) j++
      const word = s.slice(i, j)
      const up = word.toUpperCase()
      if (KW.has(up)) push('tok-kw', word)
      else if (TYPE.has(up)) push('tok-type', word)
      else push('', word)
      i = j
      continue
    }
    // 运算符
    if (/[(){},.;=<>!+\-*/%]/.test(c)) {
      push('tok-op', c)
      i++
      continue
    }
    push('', c)
    i++
  }
  return tokens
}
