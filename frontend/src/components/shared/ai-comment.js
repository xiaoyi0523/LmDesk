// AI 补全数据库注释：扫描无注释表/字段、拼提示词、严格校验 AI 草稿、
// 按方言生成 COMMENT 写回语句。纯逻辑无副作用，弹窗组件负责 IO。
// 红线（审计 R05/R06/R07）：
// - 目标必须锁定 kind+database+schema+资产身份，缺一不生成任何语句，
//   绝不产生未限定表名（靠连接当前库猜目标）。
// - MySQL 改字段注释必须用 SHOW CREATE TABLE 的原样列定义只换 COMMENT，
//   拿不到完整定义（ON UPDATE/字符集/排序/生成列/可见性等可能丢失）
//   就拒绝写字段，只允许表注释；不默认 varchar(255) 拼定义。
// - AI 响应严格 schema 校验 + 去重；大库分批并受 context 字符预算约束。
// - 只生成草稿与语句，执行必须经用户勾选确认 + 写守卫审批，
//   写入前由弹窗重新扫描确认原注释仍为空（冲突跳过）。

import { t as $t } from '../../locales/index.js'
export const AI_COMMENT_KINDS = ['mysql', 'postgres', 'sql_server', 'clickhouse', 'duckdb', 'doris', 'starrocks']
export const aiCommentSupported = (kind) => AI_COMMENT_KINDS.includes(String(kind || '').toLowerCase())
export const AI_COMMENT_MAX_COMMENT = 200
export const AI_COMMENT_BATCH_MAX_CHARS = 24000
export const AI_COMMENT_BATCH_MAX_TABLES = 40

const clean = (v) => (typeof v === 'string' ? v.trim() : '')
const hasComment = (v) => clean(v).length > 0
const hasControl = (v) => [...String(v ?? '')].some(ch => {
  const c = ch.codePointAt(0)
  return c < 0x20 || c === 0x7f
})

// 目标锁定：database/schema 口径按方言——
// mysql/doris/starrocks/clickhouse 的 schema 即 database；
// postgres/sql_server 两者都必须显式给出（连接锁 database、语句限定 schema）；
// duckdb 的 database 是 catalog、schema 是模式，语句三段限定。
export function normalizeCommentTarget(input = {}) {
  const kind = String(input.kind || '').toLowerCase()
  if (!aiCommentSupported(kind)) return { ok: false, error: $t("不支持的方言：{0}", [input.kind || '（空）']) }
  let database = clean(input.database)
  let schema = clean(input.schema)
  if (['mysql', 'doris', 'starrocks', 'clickhouse'].includes(kind)) {
    database = database || schema
    schema = database
  }
  const assetId = clean(String(input.assetId ?? ''))
  for (const [label, v] of [['database', database], ['schema', schema], [$t('资产身份'), assetId]]) {
    if (!v) return { ok: false, error: $t("目标未锁定：缺少 {0}，拒绝生成注释语句", [label]) }
    if (v.length > 255 || hasControl(v)) return { ok: false, error: $t("目标未锁定：{0} 不合法", [label]) }
  }
  return {
    ok: true,
    target: {
      kind, database, schema, assetId,
      assetName: clean(input.assetName),
      dialect: clean(input.dialect),
      // MySQL 兼容库的真实 sql_mode；null=未知（字符串引用走通用安全编码）
      sqlMode: typeof input.sqlMode === 'string' ? input.sqlMode : null,
    },
  }
}
export const commentTargetLabel = (t) => t
  ? `${t.assetName || t.assetId} · ${t.database}${t.schema && t.schema !== t.database ? `.${t.schema}` : ''} · ${t.kind}`
  : ''

// schema: db_schema 返回 {database, tables:[{name, comment, columns:[...]}]}
// 返回待补清单（表/字段按名去重、畸形项丢弃）：
// {database, tables:[{name, comment, tableMissing, columns:[...]}], missingTables, missingColumns, totalTables}
export function scanMissingComments(schema, { includeColumns = true } = {}) {
  const tables = Array.isArray(schema?.tables) ? schema.tables : []
  const out = []
  const seenTables = new Set()
  let missingTables = 0, missingColumns = 0
  for (const t of tables) {
    if (!t || typeof t.name !== 'string' || !t.name.trim() || seenTables.has(t.name)) continue
    seenTables.add(t.name)
    const seenCols = new Set()
    const columns = []
    for (const c of Array.isArray(t.columns) ? t.columns : []) {
      if (!c || typeof c.name !== 'string' || !c.name.trim() || seenCols.has(c.name)) continue
      seenCols.add(c.name)
      columns.push({
        name: c.name, data_type: typeof c.data_type === 'string' ? c.data_type : '',
        nullable: c.nullable !== false, primary_key: !!c.primary_key,
        comment: clean(c.comment), originalComment: clean(c.comment),
        default: c.default ?? null, auto_increment: !!c.auto_increment,
        // 完整定义相关元数据（后端能给时透传；缺失即视为不能完整重述）
        extra: typeof c.extra === 'string' ? c.extra : '',
        charset: typeof c.charset === 'string' ? c.charset : '',
        collation: typeof c.collation === 'string' ? c.collation : '',
        generation_expression: typeof c.generation_expression === 'string' ? c.generation_expression : '',
        column_definition: typeof c.column_definition === 'string' ? c.column_definition : '',
        missing: !hasComment(c.comment),
      })
    }
    const cols = columns.filter(c => c.missing)
    const tableMissing = !hasComment(t.comment)
    if (tableMissing) missingTables++
    if (includeColumns) missingColumns += cols.length
    if (tableMissing || (includeColumns && cols.length)) {
      out.push({
        name: t.name, comment: clean(t.comment), originalComment: clean(t.comment),
        tableMissing, columns,
      })
    }
  }
  return {
    database: clean(schema?.database), tables: out,
    missingTables, missingColumns, totalTables: seenTables.size,
  }
}

// 发给 AI 的上下文：只带最少必要结构——无注释字段 + 主键列作上下文、
// 已有表注释；不带数据行、不带已有注释字段的清单。
export function buildAiCommentPrompt(scan, {
  dialect = '', database = '', schema = '', includeColumns = true,
  batchIndex = 0, batchTotal = 1,
} = {}) {
  const lines = []
  for (const t of scan.tables) {
    const cols = includeColumns
      ? t.columns.filter(c => c.missing || c.primary_key).map(c =>
        `${c.name} ${c.data_type}${c.primary_key ? ' PK' : ''}${c.missing ? '' : ` -- ${c.comment}`}`).join(', ')
      : ''
    lines.push($t("表 {0}{1}{2}", [t.name, t.comment ? $t("（已有注释：{0}）", [t.comment]) : '（无注释）', cols ? `：${cols}` : '']))
  }
  const scope = schema && schema !== database ? `${database}.${schema}` : database
  return [
    $t("你是数据库注释助手。数据库类型：{0}，目标库/模式：{1}。", [dialect || '未知', scope || '未知']),
    batchTotal > 1 ? $t("这是第 {0}/{1} 批，只处理本批列出的表。", [batchIndex + 1, batchTotal]) : '',
    '下面是缺少注释的表结构（只含表名、无注释字段名与类型、主键和已有表注释，没有数据）。',
    includeColumns
      ? '请为每张无注释的表生成简短中文表注释，并为每个无注释的字段生成简短中文注释；已有注释的不要重复生成。'
      : '请只为每张无注释的表生成简短中文表注释；已有注释的不要重复生成。',
    $t("注释要求：一句话说清用途，不超过 30 字且不超过 {0} 字，不要编造结构里看不出的业务细节，不确定的按字段名直译。", [AI_COMMENT_MAX_COMMENT]),
    '只输出 JSON，不要解释、不要代码块标记，格式：',
    includeColumns
      ? '{"tables":[{"name":"表名","comment":"表注释","columns":[{"name":"字段名","comment":"字段注释"}]}]}'
      : '{"tables":[{"name":"表名","comment":"表注释"}]}',
    '',
    ...lines,
  ].filter(l => l !== '').join('\n')
}

// 分批：每批 prompt 不超过 maxChars 字符、表数不超过 maxTables。
// 单表字段过多时按字段切分（表注释每批都可给，合并时去重先到为准）。
export function planAiCommentBatches(scan, {
  dialect = '', database = '', schema = '', includeColumns = true,
  maxChars = AI_COMMENT_BATCH_MAX_CHARS, maxTables = AI_COMMENT_BATCH_MAX_TABLES,
} = {}) {
  // 预留批号行长度，保证最终 prompt（含「第 i/n 批」）不超预算
  const budget = Math.max(256, maxChars - 64)
  const promptOf = (tables) => buildAiCommentPrompt(
    { tables }, { dialect, database, schema, includeColumns })
  // 切成单元：单表（必要时字段分片），保证单元 prompt 尽量不超预算
  const units = []
  for (const t of scan.tables) {
    let chunks = [t]
    while (chunks.some(c => promptOf([c]).length > budget && c.columns.length > 1)) {
      const next = []
      for (const c of chunks) {
        if (promptOf([c]).length <= budget || c.columns.length <= 1) { next.push(c); continue }
        const mid = Math.ceil(c.columns.length / 2)
        next.push({ ...c, columns: c.columns.slice(0, mid) })
        next.push({ ...c, columns: c.columns.slice(mid) })
      }
      chunks = next
    }
    units.push(...chunks)
  }
  // 打包用缓存的行长估算，避免逐候选重拼 prompt（1000 表时 O(n²)）
  const headerLen = promptOf([]).length
  const lineLen = new Map(units.map(u => [u, promptOf([u]).length - headerLen - 1]))
  const estLen = (list) => headerLen + (list.length ? 1 : 0)
    + list.reduce((a, u) => a + lineLen.get(u), 0) + Math.max(0, list.length - 1)
  const batches = []
  let cur = []
  for (const u of units) {
    const candidate = [...cur, u]
    if (cur.length && (candidate.length > maxTables || estLen(candidate) > budget)) {
      batches.push(cur); cur = [u]
    } else cur = candidate
  }
  if (cur.length) batches.push(cur)
  return batches.map((tables, i) => {
    const prompt = buildAiCommentPrompt({ tables }, {
      dialect, database, schema, includeColumns,
      batchIndex: i, batchTotal: batches.length,
    })
    return { index: i, tables, prompt, chars: prompt.length, oversize: prompt.length > maxChars }
  })
}

const isPlainObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v)
function validComment(v) {
  return typeof v === 'string' && v.trim().length > 0
    && v.trim().length <= AI_COMMENT_MAX_COMMENT && !hasControl(v)
}

// 严格校验 AI 响应：根对象、tables/columns 必须是数组、name/comment 必须是
// 合规字符串、长度受限、table/column 组合唯一；编造或已有注释项丢弃。
// 返回 {drafts, errors}，任何畸形输入都不抛错。
export function parseAiCommentResponse(text, scan, { includeColumns = true } = {}) {
  const errors = []
  const raw = String(text || '')
  const start = raw.indexOf('{'), end = raw.lastIndexOf('}')
  if (start < 0 || end <= start) return { drafts: [], errors: ['响应中没有 JSON 对象'] }
  let data
  try { data = JSON.parse(raw.slice(start, end + 1)) } catch { return { drafts: [], errors: ['响应 JSON 解析失败'] } }
  if (!isPlainObject(data)) return { drafts: [], errors: ['响应根节点不是对象'] }
  if (!Array.isArray(data.tables)) return { drafts: [], errors: ['响应 tables 不是数组'] }
  if (data.tables.length > 2000) return { drafts: [], errors: ['响应 tables 数量超限'] }
  const byName = new Map(scan.tables.map(t => [t.name, t]))
  const drafts = []
  const seen = new Set()
  const push = (d) => {
    if (seen.has(d.key)) { errors.push($t("重复项已去重：{0}", [d.key])); return }
    seen.add(d.key); drafts.push(d)
  }
  for (const item of data.tables) {
    if (!isPlainObject(item) || typeof item.name !== 'string' || !item.name.trim() || item.name.length > 255) {
      errors.push('表条目不合规（须为对象且 name 为字符串）'); continue
    }
    if (Object.keys(item).some(k => !['name', 'comment', 'columns'].includes(k))) {
      errors.push($t("表条目含未知字段：{0}", [item.name])); continue
    }
    const t = byName.get(item.name)
    if (!t) { errors.push($t("编造或不在扫描清单的表：{0}", [item.name])); continue }
    if (item.comment !== undefined) {
      if (!validComment(item.comment)) errors.push($t("表注释不合规：{0}", [item.name]))
      else if (!t.tableMissing) errors.push($t("表已有注释，不覆盖：{0}", [item.name]))
      else push({ key: `t:${t.name}`, table: t.name, column: null, comment: item.comment.trim(), checked: true, originalComment: '' })
    }
    if (!includeColumns || item.columns === undefined) continue
    if (!Array.isArray(item.columns)) { errors.push($t("字段清单不是数组：{0}", [item.name])); continue }
    if (item.columns.length > 2000) { errors.push($t("字段数量超限：{0}", [item.name])); continue }
    const colByName = new Map(t.columns.filter(c => c.missing).map(c => [c.name, c]))
    for (const c of item.columns) {
      if (!isPlainObject(c) || typeof c.name !== 'string' || !c.name.trim() || c.name.length > 255
        || Object.keys(c).some(k => !['name', 'comment'].includes(k))) {
        errors.push($t("字段条目不合规：{0}", [item.name])); continue
      }
      const col = colByName.get(c.name)
      if (!col) { errors.push($t("编造或已有注释的字段：{0}.{1}", [item.name, c.name])); continue }
      if (!validComment(c.comment)) { errors.push($t("字段注释不合规：{0}.{1}", [item.name, c.name])); continue }
      push({ key: `c:${t.name}.${col.name}`, table: t.name, column: col.name, comment: c.comment.trim(), checked: true, originalComment: '' })
    }
  }
  return { drafts, errors }
}
export const parseAiCommentDrafts = (text, scan, opts) =>
  parseAiCommentResponse(text, scan, opts).drafts

// 草稿合并去重（分批生成时先到为准）
export function dedupCommentDrafts(drafts) {
  const seen = new Set(), out = []
  for (const d of drafts || []) {
    const key = d?.key || (d?.column ? `c:${d.table}.${d.column}` : `t:${d?.table}`)
    if (!d || seen.has(key)) continue
    seen.add(key); out.push(d)
  }
  return out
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
  if (zh) return isTable && !zh.endsWith('表') ? $t("{0}表", [zh]) : zh
  return isTable ? $t("{0}表", [name]) : String(name || '')
}

// 无模型时的本地模拟草稿（浏览器预览/未配置时演示，界面须标注模拟）
export function mockCommentDrafts(scan, { includeColumns = true } = {}) {
  const drafts = []
  for (const t of scan.tables) {
    if (t.tableMissing) drafts.push({ key: `t:${t.name}`, table: t.name, column: null, comment: guessComment(t.name, true), checked: true, originalComment: '' })
    if (!includeColumns) continue
    for (const c of t.columns) {
      if (c.missing) drafts.push({ key: `c:${t.name}.${c.name}`, table: t.name, column: c.name, comment: guessComment(c.name, false), checked: true, originalComment: '' })
    }
  }
  return dedupCommentDrafts(drafts)
}

// 字符串字面量：MySQL 兼容库按真实 sql_mode 编码——
// NO_BACKSLASH_ESCAPES 时反斜杠是普通字符，只能 '' 双写引号；
// 默认模式可用 \' 转义；sql_mode 未知时用两种模式都安全的
// 「反斜杠双写 + 引号双写」（NO_BACKSLASH 下反斜杠会多存一个，但不破串）。
export function sqlStringLiteral(kind, v, sqlMode = null) {
  const s = String(v ?? '')
  if (['mysql', 'doris', 'starrocks'].includes(kind)) {
    if (typeof sqlMode === 'string') {
      if (/NO_BACKSLASH_ESCAPES/i.test(sqlMode)) return `'${s.replace(/'/g, "''")}'`
      return `'${s.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
    }
    return `'${s.replace(/\\/g, '\\\\').replace(/'/g, "''")}'`
  }
  if (kind === 'clickhouse') return `'${s.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
  return `'${s.replace(/'/g, "''")}'`
}
const q = (kind, name) => {
  const s = String(name ?? '')
  if (kind === 'sql_server') return `[${s.replace(/]/g, ']]')}]`
  if (kind === 'postgres' || kind === 'duckdb') return `"${s.replace(/"/g, '""')}"`
  return `\`${s.replace(/`/g, '``')}\``
}
// 限定表名：目标已锁定才调用；postgres/sql_server 的 database 由连接锁定，
// 语句内限定 schema；duckdb 三段限定 catalog.schema.table。
function qualifiedTable(target, table) {
  const { kind, database, schema } = target
  if (kind === 'duckdb') return `${q(kind, database)}.${q(kind, schema)}.${q(kind, table)}`
  if (kind === 'postgres' || kind === 'sql_server') return `${q(kind, schema)}.${q(kind, table)}`
  return `${q(kind, database)}.${q(kind, table)}`
}

// ---- MySQL SHOW CREATE TABLE 列定义解析（原样重述，只换 COMMENT）----
// 扫描引号/反引号/括号，找顶层分隔与关键字；解析不确定一律返回空，
// 调用方据此拒绝写字段，绝不猜定义。
function scanSql(s, onTopChar) {
  let depth = 0, quote = ''
  for (let i = 0; i < s.length; i++) {
    const ch = s[i]
    if (quote) {
      if (ch === '\\' && quote === "'") { i++; continue }
      if (ch === quote) {
        if (s[i + 1] === quote) { i++; continue }
        quote = ''
      }
      continue
    }
    if (ch === "'" || ch === '"' || ch === '`') { quote = ch; continue }
    if (ch === '(') depth++
    else if (ch === ')') depth--
    else if (depth === 0 && onTopChar(ch, i) === false) return i
  }
  return -1
}
function splitTopLevel(body) {
  const parts = []
  let start = 0
  scanSql(body, (ch, i) => {
    if (ch === ',') { parts.push(body.slice(start, i)); start = i + 1 }
  })
  parts.push(body.slice(start))
  return parts.map(p => p.trim()).filter(Boolean)
}
function parseQuotedIdent(s) {
  if (!s.startsWith('`')) return null
  let name = '', i = 1
  while (i < s.length) {
    if (s[i] === '`') {
      if (s[i + 1] === '`') { name += '`'; i += 2; continue }
      return { name, rest: s.slice(i + 1) }
    }
    name += s[i]; i++
  }
  return null
}
function stripColumnComment(definition) {
  let commentAt = -1
  scanSql(definition, (ch, i) => {
    if (/[A-Za-z]/.test(ch) && /^COMMENT\b/i.test(definition.slice(i, i + 8))
      && (i === 0 || /[\s]/.test(definition[i - 1]))) { commentAt = i; return false }
  })
  if (commentAt < 0) return { base: definition.trim(), originalComment: '' }
  const tail = definition.slice(commentAt + 'COMMENT'.length).trim()
  let originalComment = ''
  if (tail.startsWith("'")) {
    let out = ''
    for (let i = 1; i < tail.length; i++) {
      if (tail[i] === '\\' && i + 1 < tail.length) { out += tail[i + 1]; i++; continue }
      if (tail[i] === "'") {
        if (tail[i + 1] === "'") { out += "'"; i++; continue }
        break
      }
      out += tail[i]
    }
    originalComment = out
  }
  return { base: definition.slice(0, commentAt).trim(), originalComment }
}
// 返回 {列名: {name, definition, baseDefinition, originalComment}}
export function parseMysqlCreateTableColumns(createSql) {
  const s = String(createSql || '')
  const open = s.indexOf('(')
  if (open < 0) return {}
  let depth = 0, quote = '', close = -1
  for (let i = open; i < s.length; i++) {
    const ch = s[i]
    if (quote) {
      if (ch === '\\' && quote === "'") { i++; continue }
      if (ch === quote) {
        if (s[i + 1] === quote) { i++; continue }
        quote = ''
      }
      continue
    }
    if (ch === "'" || ch === '"' || ch === '`') quote = ch
    else if (ch === '(') depth++
    else if (ch === ')' && --depth === 0) { close = i; break }
  }
  if (close < 0) return {}
  const out = {}
  for (const part of splitTopLevel(s.slice(open + 1, close))) {
    const ident = parseQuotedIdent(part)
    if (!ident || !ident.name || !ident.rest.trim()) continue // 索引/约束行不以反引号列名开头
    if (scanSql(part, ch => ch !== ';') >= 0) continue
    const { base, originalComment } = stripColumnComment(part)
    const baseIdent = parseQuotedIdent(base)
    if (!baseIdent || baseIdent.name !== ident.name || !baseIdent.rest.trim()) continue
    out[ident.name] = {
      name: ident.name, definition: part, baseDefinition: base, originalComment,
    }
  }
  return out
}

// 从 db_execute 结果里提取 SHOW CREATE TABLE 的 DDL 文本。
// 不能只认 res[0].rows[0][1]：隔离级别前置 SET 的结果剔除口径、
// 驱动把文本列按字节返回（base64: 前缀）、行以对象形态回来时，
// 固定下标都会拿到空，导致全部字段被误判「未取得完整列定义」。
// 这里扫全部结果集/行/单元格，认第一条 CREATE TABLE 文本。
export function extractCreateTableDdl(res) {
  const decode = (v) => {
    if (typeof v !== 'string') return ''
    if (v.startsWith('base64:')) {
      try {
        const bin = atob(v.slice(7))
        const bytes = Uint8Array.from(bin, c => c.charCodeAt(0))
        return new TextDecoder().decode(bytes)
      } catch { return '' }
    }
    return v
  }
  const isDdl = (s) => /^\s*CREATE\s+(?:TEMPORARY\s+)?TABLE\b/i.test(s)
  const scanCell = (cell) => {
    const s = decode(cell)
    return isDdl(s) ? s : ''
  }
  const results = Array.isArray(res) ? res : (res ? [res] : [])
  for (const r of results) {
    const rows = Array.isArray(r?.rows) ? r.rows : []
    for (const row of rows) {
      const cells = Array.isArray(row) ? row : Object.values(row || {})
      // 优先第二列（Create Table），再扫整行
      for (const cell of [cells[1], ...cells]) {
        const ddl = scanCell(cell)
        if (ddl) return ddl
      }
    }
  }
  return ''
}

// MySQL 字段可写性：只有拿到原样完整定义才可写；
// 扫描元数据里出现 ON UPDATE/生成列/不可见/字符集等而无原样定义时明确拒绝。
export function assessMysqlColumnWrite(col, definition) {
  const def = typeof definition === 'string'
    ? (() => { const p = parseMysqlCreateTableColumns(`CREATE TABLE t (${definition})`); return Object.values(p)[0] })()
    : definition
  if (def?.baseDefinition) {
    const ident = parseQuotedIdent(def.baseDefinition)
    if (ident?.name === col?.name && ident.rest.trim()) {
      return { writable: true, baseDefinition: def.baseDefinition, reason: '' }
    }
    return { writable: false, baseDefinition: '', reason: '完整列定义与目标字段不匹配，拒绝写字段' }
  }
  const hints = []
  const extra = `${col?.extra || ''}`.toLowerCase()
  if (extra.includes('on update')) hints.push('ON UPDATE')
  if (extra.includes('generated') || col?.generation_expression) hints.push('生成列')
  if (extra.includes('invisible')) hints.push('列可见性')
  if (col?.charset || col?.collation) hints.push('字符集/排序规则')
  return {
    writable: false, baseDefinition: '',
    reason: $t("未取得 SHOW CREATE TABLE 完整列定义{0}，拒绝写字段注释，只允许表注释", [hints.length ? $t("（含 {0}，无法完整重述）", [hints.join('、')]) : '']),
  }
}

const RISK = {
  mysqlColumn: 'MODIFY COLUMN 原样重述完整列定义、只换 COMMENT；仍可能触发表重建与元数据锁，大表请避开高峰',
  alterTable: 'ALTER TABLE 改注释需要元数据锁，可能短暂阻塞读写',
  commentOn: 'COMMENT ON 只改注释元数据，不重写表数据',
  extended: '写入扩展属性 MS_Description，只改注释元数据',
}

// 草稿 -> 写回语句。target 必须经 normalizeCommentTarget 锁定；
// definitions: {表名: {列名: parseMysqlCreateTableColumns 的条目}}（MySQL 字段必填）
// 返回 {statements:[{key,table,column,sql,before,after,risk}], rejected:[{key,table,column,reason}]}
export function buildCommentStatements(targetInput, drafts, scan, { definitions = {} } = {}) {
  const statements = [], rejected = []
  const norm = targetInput?.kind && targetInput?.assetId && targetInput?.database && targetInput?.schema
    ? normalizeCommentTarget(targetInput) : normalizeCommentTarget(targetInput || {})
  const list = Array.isArray(drafts) ? drafts : []
  if (!norm.ok) {
    for (const d of list) rejected.push({ key: d?.key, table: d?.table, column: d?.column || null, reason: norm.error })
    return { statements, rejected }
  }
  const target = norm.target
  const k = target.kind
  const byName = new Map((scan?.tables || []).map(t => [t.name, t]))
  const seen = new Set()
  for (const d of dedupCommentDrafts(list)) {
    const key = d.key || (d.column ? `c:${d.table}.${d.column}` : `t:${d.table}`)
    const reject = (reason) => rejected.push({ key, table: d.table, column: d.column || null, reason })
    if (seen.has(key)) { reject('重复草稿已去重'); continue }
    seen.add(key)
    if (!validComment(d.comment)) { reject('注释为空、超长或含控制字符'); continue }
    const comment = d.comment.trim()
    const t = byName.get(d.table)
    if (!t) { reject('目标表不在扫描清单中'); continue }
    const table = qualifiedTable(target, d.table)
    const lit = (v) => sqlStringLiteral(k, v, target.sqlMode)
    if (!d.column) {
      if (!t.tableMissing) { reject('表已有注释，不覆盖'); continue }
      let sql = '', risk = RISK.alterTable
      if (k === 'mysql' || k === 'doris' || k === 'starrocks') sql = `ALTER TABLE ${table} COMMENT = ${lit(comment)};`
      else if (k === 'clickhouse') sql = `ALTER TABLE ${table} MODIFY COMMENT ${lit(comment)};`
      else if (k === 'postgres' || k === 'duckdb') { sql = `COMMENT ON TABLE ${table} IS ${lit(comment)};`; risk = RISK.commentOn }
      else if (k === 'sql_server') { sql = sqlServerCommentSql(target.schema, d.table, null, comment); risk = RISK.extended }
      statements.push({ key, table: d.table, column: null, sql, before: t.originalComment || '', after: comment, risk })
    } else {
      const col = t.columns.find(c => c.name === d.column)
      if (!col) { reject('目标字段不在扫描清单中'); continue }
      if (!col.missing) { reject('字段已有注释，不覆盖'); continue }
      let sql = '', risk = RISK.alterTable
      if (k === 'mysql') {
        const def = definitions?.[d.table]?.[d.column]
          || (col.column_definition ? { baseDefinition: stripColumnComment(col.column_definition).base } : null)
        const assess = assessMysqlColumnWrite(col, def)
        if (!assess.writable) { reject(assess.reason); continue }
        sql = `ALTER TABLE ${table} MODIFY COLUMN ${assess.baseDefinition} COMMENT ${lit(comment)};`
        risk = RISK.mysqlColumn
      } else if (k === 'doris' || k === 'starrocks') {
        sql = `ALTER TABLE ${table} MODIFY COLUMN ${q(k, d.column)} COMMENT ${lit(comment)};`
      } else if (k === 'clickhouse') {
        sql = `ALTER TABLE ${table} COMMENT COLUMN ${q(k, d.column)} ${lit(comment)};`
      } else if (k === 'postgres' || k === 'duckdb') {
        sql = `COMMENT ON COLUMN ${table}.${q(k, d.column)} IS ${lit(comment)};`; risk = RISK.commentOn
      } else if (k === 'sql_server') {
        sql = sqlServerCommentSql(target.schema, d.table, d.column, comment); risk = RISK.extended
      }
      statements.push({ key, table: d.table, column: d.column, sql, before: col.originalComment || '', after: comment, risk })
    }
  }
  // dedupCommentDrafts 已去重，重复项也要回显为 rejected
  if (list.length > dedupCommentDrafts(list).length) {
    const kept = new Set(dedupCommentDrafts(list).map(d => d.key || (d.column ? `c:${d.table}.${d.column}` : `t:${d.table}`)))
    const counted = new Set()
    for (const d of list) {
      const key = d?.key || (d?.column ? `c:${d.table}.${d.column}` : `t:${d?.table}`)
      if (kept.has(key) && !counted.has(key)) { counted.add(key); continue }
      rejected.push({ key, table: d?.table, column: d?.column || null, reason: '重复草稿已去重' })
    }
  }
  return { statements, rejected }
}

function sqlServerCommentSql(schema, table, column, comment) {
  const lit = (v) => `N${sqlStringLiteral('sql_server', v)}`
  const level2 = column ? `, @level2type = N'COLUMN', @level2name = ${lit(column)}` : ''
  const args = `@name = N'MS_Description', @value = ${lit(comment)}, ` +
    `@level0type = N'SCHEMA', @level0name = ${lit(schema)}, ` +
    `@level1type = N'TABLE', @level1name = ${lit(table)}${level2}`
  const exists = `SELECT 1 FROM sys.extended_properties ep ` +
    `JOIN sys.tables t ON ep.major_id = t.object_id ` +
    `JOIN sys.schemas s ON s.schema_id = t.schema_id ` +
    `WHERE s.name = ${lit(schema)} AND t.name = ${lit(table)} ` +
    `AND ep.name = N'MS_Description' AND ep.minor_id = ` +
    (column
      ? `(SELECT c.column_id FROM sys.columns c WHERE c.object_id = t.object_id AND c.name = ${lit(column)})`
      : '0')
  return `IF EXISTS (${exists}) EXEC sp_updateextendedproperty ${args}; ELSE EXEC sp_addextendedproperty ${args};`
}

// 写入前复核：用最新结构确认原注释仍为空、目标仍存在；
// MySQL 字段另比对完整列定义指纹（previewDefinitions vs freshDefinitions）。
// 返回 {ready:[草稿], conflicts:[{key,table,column,reason,current}]}
export function recheckCommentDrafts(drafts, freshSchema, {
  previewDefinitions = {}, freshDefinitions = {}, kind = '',
} = {}) {
  const ready = [], conflicts = []
  const tables = new Map((Array.isArray(freshSchema?.tables) ? freshSchema.tables : [])
    .filter(t => t && typeof t.name === 'string').map(t => [t.name, t]))
  for (const d of dedupCommentDrafts(drafts)) {
    const key = d.key || (d.column ? `c:${d.table}.${d.column}` : `t:${d.table}`)
    const conflict = (reason, current = '') =>
      conflicts.push({ key, table: d.table, column: d.column || null, reason, current })
    const t = tables.get(d.table)
    if (!t) { conflict('目标表已不存在或不在当前库/模式'); continue }
    if (!d.column) {
      const cur = clean(t.comment)
      if (cur) { conflict('表注释已被他人补上，冲突跳过', cur); continue }
      ready.push(d); continue
    }
    const col = (Array.isArray(t.columns) ? t.columns : []).find(c => c?.name === d.column)
    if (!col) { conflict('目标字段已不存在'); continue }
    const cur = clean(col.comment)
    if (cur) { conflict('字段注释已被他人补上，冲突跳过', cur); continue }
    if (kind === 'mysql') {
      const before = previewDefinitions?.[d.table]?.[d.column]?.baseDefinition
      const now = freshDefinitions?.[d.table]?.[d.column]?.baseDefinition
      if (!now) { conflict('复核时未取得完整列定义，拒绝写字段'); continue }
      if (before && before !== now) { conflict('列定义在预览后已变更，冲突跳过，请重新生成预览'); continue }
    }
    ready.push(d)
  }
  return { ready, conflicts }
}
