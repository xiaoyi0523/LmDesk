// 全局搜索筛选语法（第 4 批）：db:/table:/ssh:/docker:/task:/file:
// 前缀限定对象类型，可与自由关键词组合（空格分隔，全部 AND）。
// 纯函数可单测；解析结果真生效过滤，语法提示由界面渲染。
import { t as $t } from '../../locales/index.js'

export const SEARCH_SCOPES = [
  { key: 'db', label: '数据库', kinds: ['database', 'table'],
    types: ['MySQL', 'PostgreSQL', 'SQLite', 'Redis', 'DuckDB',
      'SQLServer', 'MongoDB', 'ClickHouse', 'Elasticsearch',
      'Cassandra', 'Doris', 'StarRocks', 'TDengine'] },
  { key: 'table', label: '表/对象', kinds: ['table'] },
  { key: 'ssh', label: 'SSH 连接', kinds: ['asset'], types: ['SSH', 'SFTP', 'Telnet'] },
  { key: 'docker', label: 'Docker', kinds: ['container', 'asset'], types: ['Docker'] },
  { key: 'task', label: '自动化任务', kinds: ['task'] },
  { key: 'file', label: '文件', kinds: ['file'] },
]
const scopeOf = (k) => SEARCH_SCOPES.find(s => s.key === k) || null

/**
 * 解析查询串：scope:值 限定类型并以值作该类关键词；
 * 其余词为自由关键词。未知前缀按普通关键词处理不吞掉。
 * 返回 { scopes:[{key,value}], keywords:[], plain }
 */
export function parseSearchQuery(input) {
  const scopes = [], keywords = []
  for (const tok of String(input || '').trim().split(/\s+/).filter(Boolean)) {
    const m = tok.match(/^([a-z]+):(.*)$/i)
    const scope = m && scopeOf(m[1].toLowerCase())
    if (scope) scopes.push({ key: scope.key, value: m[2] })
    else keywords.push(tok)
  }
  return { scopes, keywords,
    plain: [...keywords, ...scopes.map(s => s.value).filter(Boolean)]
      .join(' ') }
}

const haystack = (item) => [item.name, item.subtitle, item.path,
  item.host, item.type, item.db, item.table]
  .filter(Boolean).join(' ').toLowerCase()

/** 单条结果是否命中解析后查询（类型限定 + 关键词 AND） */
export function matchSearchQuery(item, parsed) {
  if (!parsed) return true
  const hay = haystack(item)
  for (const kw of parsed.keywords)
    if (!hay.includes(kw.toLowerCase())) return false
  for (const s of parsed.scopes) {
    const scope = scopeOf(s.key)
    const kindOk = scope.kinds.includes(item.kind)
      || (item.kind === 'recent' && scope.kinds.includes(
        item.table ? 'table' : 'asset'))
    const typeOk = !scope.types || scope.types.includes(item.type)
      || item.kind === 'container' || item.kind === 'table'
      || item.kind === 'database'
    if (!kindOk || !typeOk) return false
    if (s.value && !hay.includes(s.value.toLowerCase())) return false
  }
  return true
}

/**
 * 结果直接操作（真接线才出现）：打开/复制名称/复制路径/
 * 定位所属连接/查看历史。kind 决定可用操作，界面按此渲染。
 */
export function searchItemActions(item) {
  const acts = [{ key: 'open', label: '打开', icon: 'mdi-open-in-new' },
    { key: 'copy-name', label: '复制名称', icon: 'mdi-content-copy' }]
  if (item.kind === 'file' && (item.filePath || item.subtitle))
    acts.push({ key: 'copy-path', label: '复制路径', icon: 'mdi-folder-outline' })
  if ((item.kind === 'table' || item.kind === 'database'
      || item.kind === 'container' || item.kind === 'file') && item.asset)
    acts.push({ key: 'locate', label: '定位连接', icon: 'mdi-crosshairs-gps' })
  if (item.kind === 'task' && item.taskId)
    acts.push({ key: 'history', label: '查看历史', icon: 'mdi-history' })
  if (item.kind === 'asset' && item.host)
    acts.push({ key: 'copy-host', label: '复制地址', icon: 'mdi-server-network' })
  return acts
}

export const scopeHint = () => SEARCH_SCOPES
  .map(s => `${s.key}:`).join('  ')
export const scopeLabel = (key) => $t(scopeOf(key)?.label || key)
