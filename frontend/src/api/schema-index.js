// 结构索引（省 token 第三招，前端侧）：@ 连接的表结构拉一次建索引缓存，
// 注入上下文时用紧凑行（表名(列 类型 PK, …) FK …），问题里提到的表
// 全列展开、其余只列名；10 分钟内复用不重拉。完整 DDL 由 Agent 用
// db_table_ddl/schema_index 工具按需取，不整包塞上下文。

import { t as $t } from '../locales/index.js'

const cache = new Map() // key -> { at, index }
export const SCHEMA_INDEX_TTL_MS = 10 * 60 * 1000

/** db_schema 结果 -> 索引 { database, tables:[{name, columns, fks}] } */
export function buildSchemaIndex(res) {
  const tables = (res?.tables || []).map((t) => ({
    name: t.name,
    columns: (t.columns || []).map((c) => ({
      name: c.name,
      type: c.data_type || '',
      pk: !!c.primary_key,
    })),
    fks: (t.foreign_keys || []).map(
      (f) => `${(f.columns || []).join(',')}->${f.ref_table}.${(f.ref_columns || []).join(',')}`,
    ),
  }))
  return { database: res?.database || '', tables }
}

function tableLine(t) {
  const cols = t.columns
    .map((c) => `${c.name}${c.type ? ' ' + c.type : ''}${c.pk ? ' PK' : ''}`)
    .join(', ')
  let line = `${t.name}(${cols})`
  if (t.fks.length) line += ` FK ${t.fks.join('; ')}`
  return line
}

/**
 * 索引 -> 紧凑上下文。focusText（用户问题）里出现的表名全列展开，
 * 其余表只列名；无聚焦时按顺序展开到 maxChars 为止，剩余只列名。
 */
export function formatSchemaIndex(index, { dialect = '', focusText = '', maxChars = 6000 } = {}) {
  const tables = index?.tables || []
  const head = $t('数据库类型：{0}；当前库/模式：{1}；共 {2} 张表（结构索引，完整 DDL 用 db_table_ddl 按表取）。',
    [dialect || $t('未知'), index?.database || $t('未知'), tables.length])
  if (!tables.length) return head
  const focus = String(focusText || '').toLowerCase()
  const focused = tables.filter((t) => focus && focus.includes(String(t.name).toLowerCase()))
  const rest = tables.filter((t) => !focused.includes(t))
  const parts = [head]
  let used = head.length
  const nameOnly = []
  for (const t of [...focused, ...rest]) {
    const line = tableLine(t)
    const mustShow = focused.includes(t)
    if (!mustShow && used + line.length > maxChars) {
      nameOnly.push(t.name)
      continue
    }
    parts.push(line)
    used += line.length + 1
  }
  if (nameOnly.length) parts.push($t('其余表（仅列名，需要结构时用 schema_index 查）：{0}', [nameOnly.join(', ')]))
  return parts.join('\n')
}

/** 带缓存取索引：命中未过期直接返回 {index, cached:true}。 */
export async function getSchemaIndex(key, loader, now = Date.now()) {
  const hit = cache.get(key)
  if (hit && now - hit.at < SCHEMA_INDEX_TTL_MS) return { index: hit.index, cached: true }
  const res = await loader()
  const index = buildSchemaIndex(res)
  cache.set(key, { at: now, index })
  return { index, cached: false }
}

export function clearSchemaIndexCache() {
  cache.clear()
}
