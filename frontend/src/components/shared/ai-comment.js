// AI 补全数据库注释：扫描无注释表/字段、拼提示词、解析 AI 草稿、
// 按方言生成 COMMENT 写回语句。纯逻辑无副作用，弹窗组件负责 IO。
// 红线：只生成草稿与语句，执行必须经用户勾选确认 + 写守卫审批。

export const AI_COMMENT_KINDS = ['mysql', 'postgres', 'sql_server', 'clickhouse', 'duckdb', 'doris', 'starrocks']
export const aiCommentSupported = (kind) => AI_COMMENT_KINDS.includes(String(kind || '').toLowerCase())

const clean = (v) => String(v ?? '').trim()
const hasComment = (v) => clean(v).length > 0

// schema: db_schema 返回 {database, tables:[{name, comment, columns:[{name,data_type,nullable,primary_key,comment,default,auto_increment}]}]}
// 返回待补清单：{tables:[{name, columns:[...]}], missingTables, missingColumns, totalTables}
export function scanMissingComments(schema, { includeColumns = true } = {}) {
  const tables = schema?.tables || []
  const out = []
  let missingTables = 0, missingColumns = 0
  for (const t of tables) {
    const cols = (t.columns || []).filter(c => !hasComment(c.comment))
    const tableMissing = !hasComment(t.comment)
    if (tableMissing) missingTables++
    if (includeColumns) missingColumns += cols.length
    if (tableMissing || (includeColumns && cols.length)) {
      out.push({
        name: t.name,
        comment: clean(t.comment),
        tableMissing,
        columns: (t.columns || []).map(c => ({
          name: c.name, data_type: c.data_type || '', nullable: c.nullable !== false,
          primary_key: !!c.primary_key, comment: clean(c.comment),
          default: c.default ?? null, auto_increment: !!c.auto_increment,
          missing: !hasComment(c.comment),
        })),
      })
    }
  }
  return { tables: out, missingTables, missingColumns, totalTables: tables.length }
}

// 发给 AI 的上下文：只带结构（表名/字段名类型/已有注释），不带数据行
export function buildAiCommentPrompt(scan, { dialect = '', database = '', includeColumns = true } = {}) {
  const lines = []
  for (const t of scan.tables) {
    const cols = t.columns.map(c =>
      `${c.name} ${c.data_type}${c.primary_key ? ' PK' : ''}${c.comment ? ` -- ${c.comment}` : ''}`).join(', ')
    lines.push(`表 ${t.name}${t.comment ? `（已有注释：${t.comment}）` : '（无注释）'}：${cols}`)
  }
  return [
    `你是数据库注释助手。数据库类型：${dialect || '未知'}，当前库/模式：${database || '未知'}。`,
    '下面是缺少注释的表结构（只含表名、字段名、类型与已有注释，没有数据）。',
    includeColumns
      ? '请为每张无注释的表生成简短中文表注释，并为每个无注释的字段生成简短中文注释；已有注释的不要重复生成。'
      : '请只为每张无注释的表生成简短中文表注释；已有注释的不要重复生成。',
    '注释要求：一句话说清用途，不超过 30 字，不要编造结构里看不出的业务细节，不确定的按字段名直译。',
    '只输出 JSON，不要解释、不要代码块标记，格式：',
    includeColumns
      ? '{"tables":[{"name":"表名","comment":"表注释","columns":[{"name":"字段名","comment":"字段注释"}]}]}'
      : '{"tables":[{"name":"表名","comment":"表注释"}]}',
    '',
    ...lines,
  ].join('\n')
}

// 解析 AI 输出为草稿项：[{key, table, column|null, comment, checked}]
// 只接受扫描清单里真实存在的表/字段，AI 编造的名字丢弃；注释截断防超长
export function parseAiCommentDrafts(text, scan, { includeColumns = true } = {}) {
  const raw = String(text || '')
  const start = raw.indexOf('{'), end = raw.lastIndexOf('}')
  if (start < 0 || end <= start) return []
  let data
  try { data = JSON.parse(raw.slice(start, end + 1)) } catch { return [] }
  const byName = new Map(scan.tables.map(t => [t.name, t]))
  const drafts = []
  for (const item of data?.tables || []) {
    const t = byName.get(item?.name)
    if (!t) continue
    const comment = clean(item.comment).slice(0, 200)
    if (t.tableMissing && comment) {
      drafts.push({ key: `t:${t.name}`, table: t.name, column: null, comment, checked: true })
    }
    if (!includeColumns) continue
    const colByName = new Map(t.columns.filter(c => c.missing).map(c => [c.name, c]))
    for (const c of item.columns || []) {
      const col = colByName.get(c?.name)
      const cc = clean(c?.comment).slice(0, 200)
      if (col && cc) {
        drafts.push({ key: `c:${t.name}.${col.name}`, table: t.name, column: col.name, comment: cc, checked: true })
      }
    }
  }
  return drafts
}

const WORDS = {
  id: '主键ID', user: '用户', users: '用户', order: '订单', orders: '订单', product: '商品',
  products: '商品', name: '名称', email: '邮箱', phone: '手机号', status: '状态',
  created: '创建时间', updated: '更新时间', amount: '金额', price: '价格', stock: '库存',
  qty: '数量', count: '数量', type: '类型', title: '标题', content: '内容', remark: '备注',
  address: '地址', password: '密码', token: '令牌', code: '编码', no: '编号', at: '时间',
  item: '明细', items: '明细', log: '日志', config: '配置', role: '角色', dept: '部门',
}
const guessComment = (name, isTable) => {
  const parts = String(name || '').split('_').filter(Boolean)
  let zh = ''
  for (const p of parts) {
    const w = WORDS[p.toLowerCase()] || ''
    if (w && !zh.endsWith(w)) zh += w
  }
  if (zh) return isTable && !zh.endsWith('表') ? `${zh}表` : zh
  return isTable ? `${name}表` : String(name || '')
}

// 无模型时的本地模拟草稿（浏览器预览/未配置时演示，界面须标注模拟）
export function mockCommentDrafts(scan, { includeColumns = true } = {}) {
  const drafts = []
  for (const t of scan.tables) {
    if (t.tableMissing) drafts.push({ key: `t:${t.name}`, table: t.name, column: null, comment: guessComment(t.name, true), checked: true })
    if (!includeColumns) continue
    for (const c of t.columns) {
      if (c.missing) drafts.push({ key: `c:${t.name}.${c.name}`, table: t.name, column: c.name, comment: guessComment(c.name, false), checked: true })
    }
  }
  return drafts
}

const lit = (kind, v) => {
  const s = String(v ?? '')
  if (kind === 'mysql' || kind === 'doris' || kind === 'starrocks' || kind === 'clickhouse')
    return `'${s.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
  return `'${s.replace(/'/g, "''")}'`
}
const q = (kind, name) => {
  const s = String(name ?? '')
  if (kind === 'sql_server') return `[${s.replace(/]/g, ']]')}]`
  if (kind === 'postgres' || kind === 'duckdb') return `"${s.replace(/"/g, '""')}"`
  return `\`${s.replace(/`/g, '``')}\``
}
const qualified = (kind, scope, table) => scope ? `${q(kind, scope)}.${q(kind, table)}` : q(kind, table)

// 草稿 -> 写回语句。scan 提供字段类型等信息（MySQL 改列注释需重述列定义）
// 返回 [{key, sql}]，与勾选草稿一一对应
export function buildCommentStatements(kind, scope, drafts, scan) {
  const k = String(kind || '').toLowerCase()
  const byName = new Map((scan?.tables || []).map(t => [t.name, t]))
  const out = []
  for (const d of drafts || []) {
    const comment = clean(d.comment)
    if (!comment) continue
    const table = qualified(k, scope, d.table)
    let sql = ''
    if (!d.column) {
      if (k === 'mysql' || k === 'doris' || k === 'starrocks') sql = `ALTER TABLE ${table} COMMENT = ${lit(k, comment)};`
      else if (k === 'clickhouse') sql = `ALTER TABLE ${table} MODIFY COMMENT ${lit(k, comment)};`
      else if (k === 'postgres' || k === 'duckdb') sql = `COMMENT ON TABLE ${table} IS ${lit(k, comment)};`
      else if (k === 'sql_server') sql = sqlServerCommentSql(scope, d.table, null, comment)
    } else {
      const col = byName.get(d.table)?.columns.find(c => c.name === d.column)
      if (k === 'mysql') {
        // MODIFY COLUMN 必须重述完整列定义：类型/可空/默认/自增按结构还原，
        // 字符集、ON UPDATE 等结构里没有的信息可能丢失，弹窗须提示核对
        const parts = [q(k, d.column), col?.data_type || 'varchar(255)']
        parts.push(col && col.nullable === false ? 'NOT NULL' : 'NULL')
        if (col?.auto_increment) parts.push('AUTO_INCREMENT')
        else if (col?.default !== null && col?.default !== undefined && col.default !== '')
          parts.push(`DEFAULT ${col.default}`)
        parts.push(`COMMENT ${lit(k, comment)}`)
        sql = `ALTER TABLE ${table} MODIFY COLUMN ${parts.join(' ')};`
      } else if (k === 'doris' || k === 'starrocks') {
        sql = `ALTER TABLE ${table} MODIFY COLUMN ${q(k, d.column)} COMMENT ${lit(k, comment)};`
      } else if (k === 'clickhouse') {
        sql = `ALTER TABLE ${table} COMMENT COLUMN ${q(k, d.column)} ${lit(k, comment)};`
      } else if (k === 'postgres' || k === 'duckdb') {
        sql = `COMMENT ON COLUMN ${table}.${q(k, d.column)} IS ${lit(k, comment)};`
      } else if (k === 'sql_server') {
        sql = sqlServerCommentSql(scope, d.table, d.column, comment)
      }
    }
    if (sql) out.push({ key: d.key, sql })
  }
  return out
}

function sqlServerCommentSql(scope, table, column, comment) {
  const schema = scope || 'dbo'
  const level2 = column ? `, @level2type = N'COLUMN', @level2name = N${lit('sql_server', column)}` : ''
  const args = `@name = N'MS_Description', @value = N${lit('sql_server', comment)}, ` +
    `@level0type = N'SCHEMA', @level0name = N${lit('sql_server', schema)}, ` +
    `@level1type = N'TABLE', @level1name = N${lit('sql_server', table)}${level2}`
  const exists = `SELECT 1 FROM sys.extended_properties ep ` +
    `JOIN sys.tables t ON ep.major_id = t.object_id ` +
    `JOIN sys.schemas s ON s.schema_id = t.schema_id ` +
    `WHERE s.name = N${lit('sql_server', schema)} AND t.name = N${lit('sql_server', table)} ` +
    `AND ep.name = N'MS_Description' AND ep.minor_id = ` +
    (column
      ? `(SELECT c.column_id FROM sys.columns c WHERE c.object_id = t.object_id AND c.name = N${lit('sql_server', column)})`
      : '0')
  return `IF EXISTS (${exists}) EXEC sp_updateextendedproperty ${args}; ELSE EXEC sp_addextendedproperty ${args};`
}
