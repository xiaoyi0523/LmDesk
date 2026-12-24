// 磁盘占用分析共享状态：按数据源缓存扫描结果/进度/收集器/选中详情，
// 状态与执行都活在模块层，不随组件卸载丢失——切监控子页签、切外层
// 标签页回来，分析结果与进行中的扫描都还在，不用重新分析。
import { reactive } from 'vue'
import { inTauriEnv } from './invoke.js'
import { scanSummary, saveScanHistory, loadScanHistory, compareScans }
  from './disk-history.js'

const bySource = reactive({}) // sourceId -> state
const inflight = new Map() // sourceId -> Promise（组件卸载不取消、不丢结果）

function blankState(source) {
  return {
    path: source?.kind === 'ssh' ? '/' : '',
    scan: null,
    scanning: false,
    progress: { scanned: 0, bytes: 0 },
    error: '',
    mock: false,
    collector: [],
    detail: null,
    activeIndex: -1,
    resultMsg: '',
    scannedAt: 0, // 上次扫描完成时刻，界面据此提示数据新旧
    startedAt: 0,
    // 目录索引导航：scan 是根目录扫描结果，view 是当前目录的
    // 一级子项视图（下钻/返回只查索引，不重扫、不动历史对比）
    scanRoot: '',
    currentPath: '',
    indexId: '',
    view: null, // null = 显示根目录（scan 本身）
    viewCache: {}, // path -> view，返回上级直接复用
    // 当前根目录最近两次真实扫描摘要（按数据源+根目录持久化）
    history: [],
  }
}

export function diskScanState(source) {
  const id = source?.id || 'local'
  if (!bySource[id]) bySource[id] = blankState(source)
  return bySource[id]
}

/** 扫描结果是否已过期（默认 5 分钟）：界面提示重新扫描，不假装最新 */
export function isScanStale(state, now = Date.now(), maxAgeMs = 5 * 60 * 1000) {
  return !!state?.scan && state.scannedAt > 0 && now - state.scannedAt > maxAgeMs
}

/**
 * 启动一次扫描（executor 执行真扫描并返回结果，onProgress 回报进度）。
 * 同源已有扫描在跑时直接返回在途 Promise，不重复启动、不重置进度；
 * Promise 与结果都落 store，调用方组件卸载后扫描照常完成并落页面。
 */
export function runDiskScan(source, executor, { persist = false } = {}) {
  const id = source?.id || 'local'
  const state = diskScanState(source)
  if (inflight.has(id)) return inflight.get(id)
  state.scanning = true
  state.error = ''
  state.resultMsg = ''
  state.progress = { scanned: 0, bytes: 0 }
  state.startedAt = Date.now()
  const onProgress = (p) => {
    if (p && typeof p === 'object')
      state.progress = { scanned: p.scanned || 0, bytes: p.bytes || 0 }
  }
  const promise = (async () => {
    try {
      const scan = await executor(onProgress)
      state.scan = scan
      state.path = scan.root
      state.scanRoot = scan.root
      state.currentPath = scan.root
      state.indexId = scan.indexId || ''
      state.view = null
      state.viewCache = {}
      state.scannedAt = Date.now()
      // 只持久化真实扫描（persist 由调用方按 Tauri 环境给），
      // 浏览器 mock 结果绝不冒充真实历史
      if (persist) {
        const summary = scanSummary(scan, state.scannedAt)
        if (summary) state.history = saveScanHistory(id, summary)
      } else {
        state.history = loadScanHistory(id, scan.root)
      }
      state.activeIndex = -1
      state.detail = scan.children?.[0] || null
      return scan
    } catch (e) {
      state.error = String(e?.message || e)
      return null
    } finally {
      state.scanning = false
      inflight.delete(id)
    }
  })()
  inflight.set(id, promise)
  return promise
}

/** 当前扫描与上一次真实扫描的对比（增长排行+清理候选）。
 *  当前扫描已落历史时比 history[1]->history[0]，未落（mock/未持久化）
 *  时比 history[0]->当前；无上一次或根目录不同返回 null，不硬凑。 */
export function scanComparison(state) {
  if (!state?.scan) return null
  const history = state.history || []
  const cur = scanSummary(state.scan, state.scannedAt || Date.now())
  if (!cur) return null
  // 历史已按根目录分开存，这里再按根过滤一层防旧数据串扰
  const sameRoot = history.filter((h) => h.root === cur.root)
  const prev = sameRoot[0] && sameRoot[0].at === state.scannedAt
    ? sameRoot[1] : sameRoot[0]
  return compareScans(prev, cur)
}

export function diskScanInflight(source) {
  return inflight.get(source?.id || 'local') || null
}

/** 源被删/改主机时清缓存，避免旧主机扫描结果贴到新主机上 */
export function forgetDiskScan(sourceId) {
  delete bySource[sourceId]
  inflight.delete(sourceId)
}

// 本地扫描进度事件全局只绑一次，路由到正在扫描的本地源；
// 组件卸载不再 unlisten，进度不会因为切 tab 断掉。
let progressBound = false
export function bindDiskScanProgress() {
  if (progressBound || !inTauriEnv()) return
  progressBound = true
  import('@tauri-apps/api/event')
    .then(({ listen }) => listen('disk-scan-progress', (e) => {
      for (const state of Object.values(bySource))
        if (state.scanning && e.payload)
          state.progress = { scanned: e.payload.scanned || 0, bytes: e.payload.bytes || 0 }
    }))
    .catch(() => { progressBound = false })
}

/** 路径是否在扫描根目录内（含根目录本身），兼容 / 与 \ 分隔。 */
export function isPathWithin(root, path) {
  if (!root || !path) return false
  const norm = (p) => String(p).replace(/[/\\]+$/, '') || '/'
  const r = norm(root)
  const p = norm(path)
  if (r === '/') return p.startsWith('/')
  return p === r || p.startsWith(r + '/') || p.startsWith(r + '\\')
}

/** 当前目录的上一级（不越过扫描根目录）；已在根目录返回 null。 */
export function parentWithinRoot(root, path) {
  if (!root || !path || !isPathWithin(root, path)) return null
  const norm = (p) => String(p).replace(/[/\\]+$/, '') || '/'
  if (norm(path) === norm(root)) return null
  const trimmed = norm(path)
  const cut = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'))
  if (cut < 0) return null
  const parent = cut === 0 ? '/' : trimmed.slice(0, cut)
  return isPathWithin(root, parent) ? parent : norm(root)
}

/** 面包屑：从扫描根目录到当前目录逐级（不越到根目录之上）。 */
export function crumbsFor(root, current) {
  if (!root) return []
  const sep = root.includes('\\') ? '\\' : '/'
  const norm = (p) => String(p).replace(/[/\\]+$/, '') || sep
  const r = norm(root)
  const cur = current && isPathWithin(root, current) ? norm(current) : r
  const rootName = r === sep ? sep
    : r.split(sep).filter(Boolean).pop() || r
  const out = [{ name: rootName, path: r }]
  if (cur === r) return out
  const rel = r === sep ? cur.slice(1) : cur.slice(r.length + 1)
  let acc = r
  for (const part of rel.split(sep).filter(Boolean)) {
    acc = acc === sep ? sep + part : acc + sep + part
    out.push({ name: part, path: acc })
  }
  return out
}

/** 把索引查到的一级子项视图落到状态（下钻/返回共用，缓存复用）。 */
export function applyDiskView(state, view) {
  if (!state || !view?.path) return null
  state.viewCache = { ...state.viewCache, [view.path]: view }
  state.currentPath = view.path
  state.path = view.path
  state.view = view.path === state.scanRoot ? null : view
  state.activeIndex = -1
  state.detail = view.children?.[0] || null
  state.error = ''
  return view
}

/** 当前应展示的目录数据：根目录用 scan，下钻后用索引 view。 */
export function currentDiskView(state) {
  if (!state?.scan) return null
  if (!state.view) {
    return {
      path: state.scanRoot || state.scan.root,
      totalAllocated: state.scan.totalAllocated,
      totalApparent: state.scan.totalApparent,
      fileCount: state.scan.scanned,
      children: state.scan.children || [],
      categories: state.scan.categories || [],
    }
  }
  return state.view
}
