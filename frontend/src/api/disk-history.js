// 资源监控联动（审计五第三节-4）：持久化最近两次真实扫描结果并
// 对比大小/增长，产出清理候选清单（只列候选、不自动删，删除仍走
// 收集器人工确认）。纯函数 + localStorage 摘要存储：只存根目录、
// 总量与 top 子项（路径/大小/安全等级），不存整棵扫描树。
export const DISK_HISTORY_KEY = 'lmdesk-disk-scan-history'
const MAX_CHILDREN = 200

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

/** 读某源最近两次摘要（新在前）；无记录返回 []，不编造历史。 */
export function loadScanHistory(sourceId, store = storage()) {
  const list = readAll(store)[String(sourceId || 'local')]
  return Array.isArray(list) ? list.filter((s) => s?.root) : []
}

/** 写入一次真实扫描摘要，只保留最近两次（同根目录才互相覆盖对比；
 *  换根目录扫描时旧根摘要保留在次位但对比时按根过滤，见 compare）。 */
export function saveScanHistory(sourceId, summary, store = storage()) {
  if (!store || !summary?.root) return loadScanHistory(sourceId, store)
  const all = readAll(store)
  const id = String(sourceId || 'local')
  const prev = Array.isArray(all[id]) ? all[id] : []
  // 与上一条同根且时间相同（重复保存同一扫描）不重复入列
  const dedup = prev.filter((s) => !(s.root === summary.root
    && s.at === summary.at))
  all[id] = [summary, ...dedup].slice(0, 2)
  try { store.setItem(DISK_HISTORY_KEY, JSON.stringify(all)) } catch { /* 配额满则仅内存 */ }
  return all[id]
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
