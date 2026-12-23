// 表统计元数据格式化（TreeNode.stats -> 表列表单元格）。
// 查不到/不适用（视图引擎、长度等为 null）如实显示 —，不编造。
const DASH = '—'

export function fmtCount(v) {
  if (v == null || v === '' || Number.isNaN(Number(v))) return DASH
  return Number(v).toLocaleString('en-US')
}

export function fmtBytes(v) {
  if (v == null || v === '' || Number.isNaN(Number(v))) return DASH
  let n = Number(v)
  if (n < 0) return DASH
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
  let i = 0
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++ }
  const text = i === 0 ? String(Math.round(n)) : n.toFixed(1).replace(/\.0$/, '')
  return `${text} ${units[i]}`
}

export function fmtMetaTime(v) {
  if (v == null || v === '') return DASH
  const s = String(v).trim().replace('T', ' ')
  const m = s.match(/^(\d{4}-\d{2}-\d{2})[ ](\d{2}:\d{2})(?::\d{2})?/)
  if (m) return `${m[1]} ${m[2]}`
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return s
  return s || DASH
}

/** TABLE_COLLATION（如 utf8mb4_general_ci）-> 编码（utf8mb4）。 */
export function charsetOf(collation) {
  if (!collation) return DASH
  const s = String(collation).trim()
  if (!s) return DASH
  const idx = s.indexOf('_')
  return idx > 0 ? s.slice(0, idx) : s
}

/** stats -> 表列表行字段（与 MysqlView/DbGenericView 列 key 对齐）。 */
export function tableMetaCells(stats) {
  const s = stats || {}
  return {
    rows: fmtCount(s.table_rows),
    data: fmtBytes(s.data_length),
    index: fmtBytes(s.index_length),
    autoInc: fmtCount(s.auto_increment),
    engine: s.engine ? String(s.engine) : DASH,
    charset: charsetOf(s.collation),
    updated: fmtMetaTime(s.update_time),
    created: fmtMetaTime(s.create_time),
    // 通用视图各类型列（PG 所有者/表空间、SQLite 主键/索引/外键、
    // ClickHouse 排序/分区/策略/临时表、ES 文档数/存储、Mongo 采样等）
    owner: s.owner ? String(s.owner) : DASH,
    tablespace: s.tablespace ? String(s.tablespace) : DASH,
    pk: s.primary_key ? String(s.primary_key) : DASH,
    pri: s.primary_key ? String(s.primary_key) : DASH,
    indexes: fmtCount(s.index_count),
    indexCount: fmtCount(s.index_count),
    fks: fmtCount(s.fk_count),
    triggers: fmtCount(s.trigger_count),
    sortKey: s.sort_key ? String(s.sort_key) : DASH,
    partitionKey: s.partition_key ? String(s.partition_key) : DASH,
    storagePolicy: s.storage_policy ? String(s.storage_policy) : DASH,
    temp: s.is_temporary == null ? DASH : (s.is_temporary ? '是' : '否'),
    docCount: fmtCount(s.table_rows),
    estDocs: fmtCount(s.table_rows),
    storeSize: fmtBytes(s.data_length),
    dataSize: fmtBytes(s.data_length),
    indexSize: fmtBytes(s.index_length),
    priSize: fmtBytes(s.primary_size),
    sampleFields: s.sample_fields ? String(s.sample_fields) : DASH,
  }
}
