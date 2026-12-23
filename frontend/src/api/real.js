// 真数据对接共享工具：Tauri 环境且连接带 raw（来自连接库）才走真命令，
// 浏览器预览或模拟连接一律返回 null/降级，视图保留模拟数据。
import { inTauriEnv } from './tauri.js'
export const isReal = (asset) => inTauriEnv() && !!asset?.raw
export const rawOf = (asset) => asset?.raw || asset
// DB-05：超 JS 安全范围的 64 位整数后端以 {"$lm_bigint":"<十进制>"} 传输，
 // 显示/编辑/写回一律还原十进制文本，防 Number 丢精度选错行
export const bigIntText = (v) => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return null
  const keys = Object.keys(v)
  if (keys.length !== 1 || keys[0] !== '$lm_bigint') return null
  const t = v.$lm_bigint
  return typeof t === 'string' && /^-?(0|[1-9]\d*)$/.test(t) && t !== '-0' ? t : null
}
// typed-cell 统一口径（R04）：bigint 标签是标量，编辑/WHERE/克隆/排序/过滤
// 都按十进制文本走；真对象/数组才算对象列。克隆草稿是字符串数组，
// 对象列序列化为 JSON 文本，禁止 String(v) 变 [object Object]。
export const isBigIntCell = (v) => bigIntText(v) !== null
export const isObjectCell = (v) => v !== null && typeof v === 'object' && !isBigIntCell(v)
export const cellEditText = (v) => (v === null || v === undefined ? '' : fmtCell(v))
export const cloneCellText = (v) => cellEditText(v)
export const isValidBigIntEdit = (t) => t === '' || /^-?(0|[1-9]\d*)$/.test(t)
export const fmtCell = (v) => {
  if (v === null || v === undefined) return 'NULL'
  const big = bigIntText(v)
  if (big !== null) return big
  return typeof v === 'object' ? JSON.stringify(v, (k, x) => bigIntText(x) ?? x) : String(v)
}
// 元数据树拍平：[{name,kind,children}] -> 数据库名列表与表名列表
export function flattenMeta(nodes) {
  const dbs = [], tables = []
  const walk = (ns, db) => { for (const n of ns || []) {
    if (n.kind === 'database' || n.kind === 'schema') { dbs.push(n.name); walk(n.children, n.name) }
    else if (n.kind === 'table' || n.kind === 'view' || n.kind === 'collection') tables.push({ name: n.name, db: db || '', kind: n.kind, children: n.children || [] })
    else walk(n.children, db)
  } }
  walk(nodes, '')
  return { dbs: [...new Set(dbs)], tables }
}
/** B03: 按方言引用标识符。MySQL/MariaDB/Doris 等默认反引号；PG/SQLite 双引号。 */
export function quoteIdent(s, dialect) {
  const d = String(dialect || '').toLowerCase().replace(/[\s_-]/g, '')
  if (d === 'sqlserver' || d === 'mssql') return '[' + String(s).replace(/]/g, ']]') + ']'
  const mysqlLike = /mysql|mariadb|doris|starrocks|tidb|clickhouse|tdengine/.test(d)
  if (mysqlLike) return '`' + String(s).replace(/`/g, '``') + '`'
  return '"' + String(s).replace(/"/g, '""') + '"'
}
/** 空字符串保留为 ''，仅 null/undefined 写成 NULL（调用方可再覆盖） */
export const sqlLiteral = (v) => {
  if (v === null || v === undefined) return 'NULL'
  const big = bigIntText(v)
  if (big !== null) return big
  if (v === '') return "''"
  return "'" + String(v).replace(/'/g, "''") + "'"
}
