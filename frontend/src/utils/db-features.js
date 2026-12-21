import { t as $t } from '../locales/index.js'
// 数据库视图 P3 前端真功能纯逻辑：表目录分组 / 列式视图转置 / 列锁定顺序 /
// 环境选项 / Mongo·ES 对象操作计划。组件只负责状态与执行，逻辑在此单测。

export const ENV_OPTIONS = [
  { v: '', get label() { return $t('无') } },
  { v: '本地', get label() { return $t('本地') } },
  { v: '开发', get label() { return $t('开发') } },
  { v: '测试', get label() { return $t('测试') } },
  { v: '预发', get label() { return $t('预发') } },
  { v: '生产', get label() { return $t('生产') } },
]
export const ENV_VALUES = ENV_OPTIONS.map(o => o.v).filter(Boolean)

/** 连接的环境标记：优先 raw.extra.config.env，其次模拟数据 env 字段 */
export function assetEnv(asset) {
  return asset?.raw?.extra?.config?.env || asset?.env || ''
}

/* ---------- 表目录（本地分组，localStorage 持久化） ----------
 * 结构：{ dirs: [{ name, collapsed }], assign: { 表名: 目录名 } } */
export function emptyDirs() { return { dirs: [], assign: {} } }
export function parseDirs(json) {
  try {
    const v = typeof json === 'string' ? JSON.parse(json) : json
    if (!v || !Array.isArray(v.dirs) || typeof v.assign !== 'object' || !v.assign) return emptyDirs()
    return {
      dirs: v.dirs.filter(d => d && typeof d.name === 'string' && d.name)
        .map(d => ({ name: d.name, collapsed: !!d.collapsed })),
      assign: Object.fromEntries(Object.entries(v.assign).filter(([, d]) => typeof d === 'string' && d)),
    }
  } catch { return emptyDirs() }
}
export function createDir(state, name) {
  const n = String(name || '').trim()
  if (!n) return { state, error: $t('目录名不能为空') }
  if (state.dirs.some(d => d.name === n)) return { state, error: $t('目录「') + n + $t('」已存在') }
  return { state: { dirs: [...state.dirs, { name: n, collapsed: false }], assign: { ...state.assign } } }
}
export function renameDir(state, from, to) {
  const n = String(to || '').trim()
  if (!n) return { state, error: $t('目录名不能为空') }
  if (n !== from && state.dirs.some(d => d.name === n)) return { state, error: $t('目录「') + n + $t('」已存在') }
  const assign = {}
  for (const [t, d] of Object.entries(state.assign)) assign[t] = d === from ? n : d
  return { state: { dirs: state.dirs.map(d => d.name === from ? { ...d, name: n } : d), assign } }
}
export function deleteDir(state, name) {
  const assign = {}
  for (const [t, d] of Object.entries(state.assign)) if (d !== name) assign[t] = d
  return { dirs: state.dirs.filter(d => d.name !== name), assign }
}
export function moveToDir(state, tables, dirName) {
  const assign = { ...state.assign }
  for (const t of tables || []) {
    if (dirName) assign[t] = dirName
    else delete assign[t]
  }
  return { dirs: state.dirs, assign }
}
export function toggleDirCollapsed(state, name) {
  return { dirs: state.dirs.map(d => d.name === name ? { ...d, collapsed: !d.collapsed } : d),
    assign: state.assign }
}
/** 列表行组装：目录头行（_dir）+ 展开时成员行（_inDir）+ 未分组行。
 *  keyword 过滤时目录头仅在有命中成员时出现且强制展开。 */
export function groupRows(rows, state, keyword = '') {
  const kw = String(keyword || '').trim()
  const byDir = new Map(state.dirs.map(d => [d.name, []]))
  const loose = []
  for (const r of rows || []) {
    const d = state.assign[r.name]
    if (d && byDir.has(d)) byDir.get(d).push(r)
    else loose.push(r)
  }
  const out = []
  for (const d of state.dirs) {
    const members = byDir.get(d.name) || []
    if (kw && !members.length) continue
    const collapsed = kw ? false : d.collapsed
    out.push({ name: d.name, comment: members.length + $t(' 项'), _dir: true,
      _collapsed: collapsed, _count: members.length })
    if (!collapsed) for (const r of members) out.push({ ...r, _inDir: d.name })
  }
  for (const r of loose) out.push(r)
  return out
}

/* ---------- 列式视图：行列转置 ---------- */
/** dataCols/dataRows -> { columns:[字段,类型,行1..], rows:[{field,type,values,srcCol}] } */
export function transposeData(dataCols, dataColTypes, displayRows) {
  const rows = (dataCols || []).map((c, ci) => ({
    field: c, type: (dataColTypes || [])[ci] || '', srcCol: ci,
    values: (displayRows || []).map(r => r[ci]),
  }))
  return rows
}

/* ---------- 列锁定 ---------- */
/** 点击第 ci 列锁定：锁定到该列（含）；再次点同一锁定边界则解锁 */
export function nextLockedCols(current, ci) {
  const want = ci + 1
  return current === want ? 0 : want
}

/* ---------- Mongo / ES 对象操作计划 ----------
 * 现有命令边界（核过后端）：Mongo execute 不支持 SQL，但 mongo_aggregate
 * 的 $out 可真建/复制/清空集合；无 drop/rename 命令。ES execute 只有
 * _search DSL 与只读 _sql，无索引管理命令——计划如实标注，执行时把
 * 后端错误原样报出，不假装成功。 */
export function mongoPlan(action, name, target) {
  const emptyMatch = { $match: { _id: { $exists: false } } }
  if (action === 'create') return {
    steps: [{ collection: target, pipeline: [{ $limit: 0 }, { $out: target }] }],
    note: $t('已新建集合「') + target + '」',
  }
  if (action === 'rename') return {
    steps: [
      { collection: name, pipeline: [{ $out: target }] },
      { collection: name, pipeline: [emptyMatch, { $out: name }] },
    ],
    note: $t('已复制到「') + target + $t('」并清空原集合；后端暂无 rename/drop 命令，空的原集合「') + name + $t('」仍保留'),
  }
  if (action === 'delete') return {
    steps: [{ collection: name, pipeline: [emptyMatch, { $out: name }] }],
    note: $t('已清空集合「') + name + $t('」全部文档；后端暂无 drop 命令，空集合仍保留'),
  }
  return null
}
export function esPlan(action, name, target) {
  // 经 db_execute 真发语句；ES SQL 只读，服务端会明确报错，前端原样呈现
  const q = s => '"' + String(s).replace(/"/g, '""') + '"'
  if (action === 'create') return { sql: 'CREATE INDEX ' + q(target) }
  if (action === 'delete') return { sql: 'DROP INDEX ' + q(name) }
  if (action === 'rename') return { sql: 'ALTER INDEX ' + q(name) + ' RENAME TO ' + q(target) }
  return null
}

/* ---------- 页码栏齿轮 ---------- */
export const PAGE_SIZES = [20, 50, 100, 200, 500]
