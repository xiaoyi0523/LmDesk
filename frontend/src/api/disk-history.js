// 资源监控联动（审计五第三节-4）：持久化真实扫描结果并对比
// 大小/增长，产出清理候选清单（只列候选、不自动删，删除仍走
// 收集器人工确认）。纯函数 + localStorage 摘要存储：只存根目录、
// 总量与 top 子项（路径/大小/安全等级），不存整棵扫描树。
// 历史按「数据源 + 根目录」分开保存：每个根目录各留最近两次，
// 扫别的目录（或下钻）不会把根目录的对比记录挤掉。
export const DISK_HISTORY_KEY = 'lmdesk-disk-scan-history'
const MAX_CHILDREN = 200
const MAX_ROOTS = 20 // 每源最多保留多少个根目录的历史（LRU 淘汰）

const storage = () => {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}

/** 扫描结果 -> 可持久化摘要（真实扫描才调用；mock 不落盘由调用方保证）。 */
export function scanSummary(scan, at = Date.now()) {
  if (!scan?.root) return null
  const children = (Array.isArray(scan.children) ? scan.children : [])
    .map((c) => ({
      path: String(c?.path || ''),
      name: String(c?.name || ''),
      allocated: Number(c?.allocated) || 0,
      level: String(c?.level || 'unknown'),
      category: String(c?.category || ''),
      title: String(c?.title || ''),
      isDir: !!c?.isDir,
    }))
    .filter((c) => c.path)
    .sort((a, b) => b.allocated - a.allocated)
    .slice(0, MAX_CHILDREN)
  return {
    root: String(scan.root),
    at,
    totalAllocated: Number(scan.totalAllocated) || 0,
    totalApparent: Number(scan.totalApparent) || 0,
    scanned: Number(scan.scanned) || 0,
    engine: String(scan.engine || ''),
    children,
  }
}

function readAll(store) {
  try {
    const raw = store?.getItem(DISK_HISTORY_KEY)
    const obj = raw ? JSON.parse(raw) : {}
    return obj && typeof obj === 'object' && !Array.isArray(obj) ? obj : {}
  } catch { return {} }
}

/** 归一化某源的历史：新格式 { roots: {root: [摘要]}, order: [root] }；
 *  旧格式是摘要数组（只按源存最近两次），迁移时按各自 root 分组。 */
function normalizeSource(raw) {
  if (Array.isArray(raw)) {
    const roots = {}
    const order = []
    for (const s of raw) {
      if (!s?.root) continue
      if (!roots[s.root]) { roots[s.root] = []; order.push(s.root) }
      if (roots[s.root].length < 2) roots[s.root].push(s)
    }
    return { roots, order }
  }
  if (raw && typeof raw === 'object' && raw.roots) {
    const roots = {}
    for (const [root, list] of Object.entries(raw.roots))
      if (Array.isArray(list)) roots[root] = list.filter((s) => s?.root)
    const order = (Array.isArray(raw.order) ? raw.order : Object.keys(roots))
      .filter((r) => roots[r]?.length)
    for (const r of Object.keys(roots)) if (!order.includes(r)) order.push(r)
    return { roots, order }
  }
  return { roots: {}, order: [] }
}

const isStore = (v) => !!v && typeof v === 'object'
  && typeof v.getItem === 'function'

/** 读某源某根目录最近两次摘要（新在前）；不给 root 时返回最近
 *  扫描过的那个根目录的。无记录返回 []，不编造历史。 */
export function loadScanHistory(sourceId, root, store = storage()) {
  if (isStore(root)) { store = root; root = '' }
  const { roots, order } = normalizeSource(
    readAll(store)[String(sourceId || 'local')])
  const key = root ? String(root) : order[0]
  return key ? (roots[key] || []) : []
}

/** 写入一次真实扫描摘要：只进它自己根目录的历史（各留最近两次），
 *  其他根目录的记录原样保留。返回该根目录的最近两次。 */
export function saveScanHistory(sourceId, summary, store = storage()) {
  if (!store || !summary?.root) return loadScanHistory(sourceId, summary?.root, store)
  const all = readAll(store)
  const id = String(sourceId || 'local')
  const src = normalizeSource(all[id])
  const root = String(summary.root)
  // 与上一条同根且时间相同（重复保存同一扫描）不重复入列
  const dedup = (src.roots[root] || [])
    .filter((s) => !(s.root === root && s.at === summary.at))
  src.roots[root] = [summary, ...dedup].slice(0, 2)
  src.order = [root, ...src.order.filter((r) => r !== root)]
  while (src.order.length > MAX_ROOTS) {
    const drop = src.order.pop()
    delete src.roots[drop]
  }
  all[id] = src
  try { store.setItem(DISK_HISTORY_KEY, JSON.stringify(all)) } catch { /* 配额满则仅内存 */ }
  return src.roots[root]
}

/** 两次扫描对比：总量增减 + 子项增长排行 + 新增/消失。
 *  根目录不同直接返回 null（不同目录不可比，不硬凑对比）。 */
export function compareScans(prev, cur) {
  if (!prev?.root || !cur?.root || prev.root !== cur.root) return null
  const before = new Map((prev.children || []).map((c) => [c.path, c]))
  const after = new Map((cur.children || []).map((c) => [c.path, c]))
  const rows = []
  for (const [path, c] of after) {
    const p = before.get(path)
    rows.push({
      path, name: c.name, level: c.level, category: c.category,
      title: c.title, isDir: c.isDir,
      allocated: c.allocated,
      prevAllocated: p ? p.allocated : null,
      delta: p ? c.allocated - p.allocated : c.allocated,
      isNew: !p,
    })
  }
  const gone = [...before.values()]
    .filter((c) => !after.has(c.path))
    .map((c) => ({ path: c.path, name: c.name, allocated: c.allocated,
      level: c.level, category: c.category, title: c.title }))
    .sort((a, b) => b.allocated - a.allocated)
  const growth = rows.filter((r) => r.delta > 0)
    .sort((a, b) => b.delta - a.delta)
  const shrink = rows.filter((r) => r.delta < 0)
    .sort((a, b) => a.delta - b.delta)
  return {
    root: cur.root,
    prevAt: prev.at, curAt: cur.at,
    totalDelta: (cur.totalAllocated || 0) - (prev.totalAllocated || 0),
    prevTotal: prev.totalAllocated || 0,
    curTotal: cur.totalAllocated || 0,
    growth, shrink, gone,
    candidates: cleanupCandidates(cur, growth),
  }
}

/** 清理候选清单：只列候选不自动删。入选条件（任一）：
 *  安全等级 safe 且体积可观；或 safe 且本次增长明显。
 *  forbidden/unknown 一律不入选（拿不准的不建议清）。 */
export function cleanupCandidates(cur, growthRows = [], {
  minBytes = 100 * 1024 * 1024, minGrowth = 50 * 1024 * 1024,
} = {}) {
  const growthByPath = new Map(growthRows.map((r) => [r.path, r.delta]))
  return (cur?.children || [])
    .filter((c) => c.level === 'safe')
    .map((c) => ({
      path: c.path, name: c.name, allocated: c.allocated,
      level: c.level, category: c.category, title: c.title,
      isDir: c.isDir,
      delta: growthByPath.get(c.path) || 0,
      reason: (growthByPath.get(c.path) || 0) >= minGrowth
        ? 'growth' : 'large-safe',
    }))
    .filter((c) => c.allocated >= minBytes || c.delta >= minGrowth)
    .sort((a, b) => (b.delta - a.delta) || (b.allocated - a.allocated))
}
