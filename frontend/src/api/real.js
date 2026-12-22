// 真数据对接共享工具：Tauri 环境且连接带 raw（来自连接库）才走真命令，
// 浏览器预览或模拟连接一律返回 null/降级，视图保留模拟数据。
import { inTauriEnv } from './tauri.js'
export const isReal = (asset) => inTauriEnv() && !!asset?.raw
export const rawOf = (asset) => asset?.raw || asset
export const fmtCell = (v) => v === null || v === undefined ? 'NULL' : typeof v === 'object' ? JSON.stringify(v) : String(v)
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
  if (v === '') return "''"
  return "'" + String(v).replace(/'/g, "''") + "'"
}
