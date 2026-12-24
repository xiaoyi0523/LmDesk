// 数据源方言生成器（审计数据源第 4/5/12 条）：与 lm-db dialect.rs /
// format_sql.rs / workbench explain 同语义的 JS 镜像，golden 测试
// （db-dialect.test.mjs）锁定两边一致。写路径一律全限定名，
// 缺坐标直接抛错，绝不拼裸表名。

import { t as $t } from '../../locales/index.js'
export function canonicalKind(kind) {
  const k = String(kind || '').toLowerCase().replace(/[\s_-]/g, '')
  const map = {
    mysql: 'mysql', mariadb: 'mysql', postgresql: 'postgres', postgres: 'postgres', pg: 'postgres',
    sqlite: 'sqlite', duckdb: 'duckdb', sqlserver: 'sql_server', mssql: 'sql_server',
    clickhouse: 'clickhouse', doris: 'doris', starrocks: 'starrocks', tdengine: 'tdengine',
    cassandra: 'cassandra', scylladb: 'cassandra', mongodb: 'mongo', mongo: 'mongo',
    elasticsearch: 'elasticsearch', es: 'elasticsearch', redis: 'redis',
  }
  return map[k] || k
}

const BACKTICK = new Set(['mysql', 'doris', 'starrocks', 'clickhouse', 'tdengine'])
export function quoteIdent(name, kind) {
  const k = canonicalKind(kind)
  const s = String(name ?? '')
  if (k === 'sql_server') return '[' + s.replace(/]/g, ']]') + ']'
  if (BACKTICK.has(k)) return '`' + s.replace(/`/g, '``') + '`'
  return '"' + s.replace(/"/g, '""') + '"'
}

export function sqlLiteral(v) {
  if (v === null || v === undefined) return 'NULL'
  // DB-05：大整数标签写回裸十进制（与 real.js bigIntText 同口径）
  if (v && typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length === 1
    && typeof v.$lm_bigint === 'string' && /^-?(0|[1-9]\d*)$/.test(v.$lm_bigint) && v.$lm_bigint !== '-0') return v.$lm_bigint
  if (typeof v === 'number' || typeof v === 'bigint') return String(v)
  if (typeof v === 'boolean') return v ? 'true' : 'false'
  return "'" + String(v).replace(/'/g, "''") + "'"
}

/** 全限定名：coords {kind,database,schema,table}，缺必需坐标抛错。 */
export function qualifiedTableName(coords) {
  const kind = canonicalKind(coords?.kind)
  const table = String(coords?.table || '').trim()
  if (!table) throw new Error('写操作缺表名坐标，已取消')
  const database = String(coords?.database || '').trim()
  const schema = String(coords?.schema || '').trim()
  const q = (s) => quoteIdent(s, kind)
  switch (kind) {
    case 'mysql': case 'doris': case 'starrocks': case 'clickhouse': case 'tdengine': case 'cassandra':
      if (!database) throw new Error($t("写操作缺库坐标（{0} 需要 database），已取消，避免写错库", [kind]))
      return q(database) + '.' + q(table)
    case 'postgres': case 'duckdb':
      if (!schema) throw new Error($t("写操作缺 schema 坐标（{0}），已取消", [kind]))
      return q(schema) + '.' + q(table)
    case 'sql_server':
      if (!database || !schema) throw new Error('写操作缺库/schema 坐标（SQLServer），已取消')
      return q(database) + '.' + q(schema) + '.' + q(table)
    case 'sqlite':
      return q(schema || 'main') + '.' + q(table)
    default:
      throw new Error($t("{0} 不走 SQL 网格写通道", [kind || '未知数据源']))
  }
}

function whereFromPk(coords, pk, row) {
  if (!pk?.length) throw new Error('缺主键信息，无法定位行（请先刷新表结构）')
  return pk.map((c) => {
    const v = row?.[c]
    if (v === undefined) throw new Error($t("主键列 {0} 无值，无法定位行", [c]))
    return v === null ? quoteIdent(c, coords.kind) + ' IS NULL'
      : quoteIdent(c, coords.kind) + ' = ' + sqlLiteral(v)
  }).join(' AND ')
}

/** 网格更新：CH mutation / Cassandra 必须全主键 / 其余 UPDATE。 */
export function gridUpdateSql(coords, pk, row, changes) {
  const kind = canonicalKind(coords.kind)
  const target = qualifiedTableName(coords)
  const entries = Object.entries(changes || {})
  if (!entries.length) throw new Error('没有要更新的列')
  const set = entries.map(([c, v]) => quoteIdent(c, kind) + ' = ' + sqlLiteral(v)).join(', ')
  const where = whereFromPk(coords, pk, row)
  if (kind === 'clickhouse') return `ALTER TABLE ${target} UPDATE ${set} WHERE ${where}`
  return `UPDATE ${target} SET ${set} WHERE ${where}`
}

export function gridDeleteSql(coords, pk, row) {
  const kind = canonicalKind(coords.kind)
  const target = qualifiedTableName(coords)
  const where = whereFromPk(coords, pk, row)
  if (kind === 'clickhouse') return `ALTER TABLE ${target} DELETE WHERE ${where}`
  return `DELETE FROM ${target} WHERE ${where}`
}

export function gridInsertSql(coords, values) {
  const kind = canonicalKind(coords.kind)
  const target = qualifiedTableName(coords)
  const entries = Object.entries(values || {}).filter(([, v]) => v !== undefined)
  if (!entries.length) {
    if (kind === 'cassandra') throw new Error('Cassandra INSERT 必须给主键列值')
    return `INSERT INTO ${target} DEFAULT VALUES`
  }
  const cols = entries.map(([c]) => quoteIdent(c, kind)).join(', ')
  const vals = entries.map(([, v]) => sqlLiteral(v)).join(', ')
  return `INSERT INTO ${target} (${cols}) VALUES (${vals})`
}

export function renameTableSql(coords, newName) {
  const kind = canonicalKind(coords.kind)
  const target = ['mongo', 'elasticsearch', 'redis'].includes(kind) ? '' : qualifiedTableName(coords)
  const name = String(newName || '').trim()
  if (!name) throw new Error('新表名为空')
  switch (kind) {
    case 'sql_server': {
      const old = [coords.database, coords.schema, coords.table].join('.')
      return `EXEC sp_rename ${sqlLiteral(old)}, ${sqlLiteral(name)}`
    }
    case 'clickhouse': {
      const dest = qualifiedTableName({ ...coords, table: name })
      return `RENAME TABLE ${target} TO ${dest}`
    }
    case 'cassandra':
      throw new Error('Cassandra 不支持改表名，请走设计器迁移计划（建新表+迁移+校验）')
    case 'mongo':
      return `db.getCollection(${JSON.stringify(coords.table)}).renameCollection(${JSON.stringify(name)})`
    case 'elasticsearch':
      throw new Error('ES 改索引名走 reindex+别名流程（右键重命名已接专用命令）')
    case 'redis':
      throw new Error('Redis 改键名请用 RENAME 命令')
    default:
      return `ALTER TABLE ${target} RENAME TO ${quoteIdent(name, kind)}`
  }
}

export function optimizeTableSql(coords) {
  const kind = canonicalKind(coords.kind)
  const target = ['mongo', 'elasticsearch', 'redis'].includes(kind) ? '' : qualifiedTableName(coords)
  switch (kind) {
    case 'mysql': return `OPTIMIZE TABLE ${target}`
    case 'postgres': case 'duckdb': return `VACUUM ANALYZE ${target}`
    case 'sqlite': return `VACUUM; ANALYZE ${target}`
    case 'sql_server': return `ALTER INDEX ALL ON ${target} REBUILD`
    case 'clickhouse': return `OPTIMIZE TABLE ${target} FINAL`
    case 'doris': case 'starrocks': return `ALTER TABLE ${target} COMPACT`
    case 'tdengine': return `COMPACT TABLE ${target}`
    case 'cassandra': throw new Error('Cassandra 表优化请在节点上执行 nodetool compact（CQL 无此命令）')
    case 'mongo': return `db.runCommand({"compact": ${JSON.stringify(coords.table)}})`
    case 'elasticsearch': return `POST /${coords.table}/_forcemerge?max_num_segments=1`
    case 'redis': return 'MEMORY PURGE'
    default: throw new Error($t("{0} 不支持优化表", [kind]))
  }
}

/** EXPLAIN 分发（与 lm-db workbench/explain.rs 同语义）。 */
export function explainStatement(kind, sql) {
  const k = canonicalKind(kind)
  const stmt = String(sql || '').trim().replace(/;\s*$/, '')
  if (!stmt) throw new Error('请先输入语句再看执行计划')
  switch (k) {
    case 'mysql': case 'postgres': case 'sqlite': case 'duckdb':
      return 'EXPLAIN ' + stmt.replace(/^EXPLAIN\s+/i, '')
    case 'sql_server':
      return `SET SHOWPLAN_XML ON; ${stmt}; SET SHOWPLAN_XML OFF`
    case 'clickhouse':
      return 'EXPLAIN PLAN ' + stmt.replace(/^EXPLAIN\s+(PLAN\s+)?/i, '')
    case 'doris': case 'starrocks': case 'tdengine':
      return 'EXPLAIN ' + stmt.replace(/^EXPLAIN\s+/i, '')
    case 'cassandra':
      return `TRACING ON; ${stmt}; TRACING OFF`
    case 'mongo': {
      if (/\.explain\s*\(/.test(stmt)) return stmt
      return stmt.replace(/\.(find|aggregate)\s*\(/, '.explain("executionStats").$1(')
    }
    case 'elasticsearch': {
      if (/^\s*(GET|POST|PUT|DELETE|HEAD)\s+\//i.test(stmt)) return stmt
      if (stmt.trimStart().startsWith('{')) {
        try {
          const dsl = JSON.parse(stmt)
          dsl.profile = true
          return 'POST /_search\n' + JSON.stringify(dsl, null, 2)
        } catch { return stmt }
      }
      return 'POST /_sql/translate\n' + JSON.stringify({ query: stmt })
    }
    case 'redis':
      return 'INFO commandstats\nSLOWLOG GET 10\nMEMORY STATS'
    default:
      return 'EXPLAIN ' + stmt
  }
}

// ---- 词法级 SQL 格式化（字符串/引用标识符/注释为原子，逐字节保留）----
const KEYWORDS = new Set(('SELECT FROM WHERE GROUP ORDER BY HAVING LIMIT OFFSET JOIN LEFT RIGHT INNER OUTER FULL CROSS ON AS AND OR NOT IN IS NULL LIKE BETWEEN EXISTS CASE WHEN THEN ELSE END UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW PRIMARY KEY FOREIGN REFERENCES CONSTRAINT DEFAULT CHECK UNIQUE ASC DESC RETURNING WITH RECURSIVE OVER PARTITION ROW_NUMBER COUNT SUM AVG MAX MIN').split(' '))
const NEWLINE_BEFORE = new Set(['FROM', 'WHERE', 'GROUP', 'ORDER', 'HAVING', 'LIMIT', 'OFFSET', 'JOIN', 'LEFT', 'RIGHT', 'INNER', 'FULL', 'CROSS', 'UNION', 'VALUES', 'SET', 'RETURNING'])

export function tokenizeSql(sql) {
  const tokens = []
  let i = 0
  const s = String(sql || '')
  while (i < s.length) {
    const ch = s[i]
    if (/\s/.test(ch)) { i++; continue }
    if (ch === '-' && s[i + 1] === '-') {
      let j = s.indexOf('\n', i); if (j < 0) j = s.length
      tokens.push({ type: 'comment', text: s.slice(i, j) }); i = j; continue
    }
    if (ch === '/' && s[i + 1] === '*') {
      const j = s.indexOf('*/', i + 2)
      if (j < 0) throw new Error('块注释未闭合')
      tokens.push({ type: 'comment', text: s.slice(i, j + 2) }); i = j + 2; continue
    }
    if (ch === "'" || ch === '"' || ch === '`' || ch === '[') {
      const close = ch === '[' ? ']' : ch
      let j = i + 1
      while (j < s.length) {
        if (s[j] === close) {
          if (s[j + 1] === close) { j += 2; continue }
          j++; break
        }
        if (ch === "'" && s[j] === '\\') j++
        j++
      }
      if (j > s.length || s[j - 1] !== close) throw new Error('字符串/引用标识符未闭合')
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
      tokens.push({ type: 'word', text: s.slice(i, j) }); i = j; continue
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
    if (tok.type === 'comment' && tok.text.startsWith('--')) newline(depth)
  })
  const formatted = out.trim()
  // token 等价校验：不等价返回原文，绝不改坏字面量
  const norm = (list) => list.map((t) => t.type === 'word' && KEYWORDS.has(t.text.toUpperCase()) ? t.text.toUpperCase() : t.text).join('\u0001')
  if (norm(tokenizeSql(formatted)) !== norm(tokens)) return String(sql)
  return formatted
}
