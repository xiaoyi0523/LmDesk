// 连接健康检查：状态单例（连接列表指示点 / 筛选 / 设置页巡检间隔共用一份）。
// Tauri 环境走后端命令 asset_health_check / _all / _list；
// 浏览器预览降级为确定性模拟状态（标注 simulated），不真巡检。
import { reactive } from 'vue'
import { inTauriEnv, assetHealthCheck, assetHealthCheckAll, assetHealthList, onEvent } from './tauri.js'
import { getSetting, setSetting, typeKind } from './tools.js'
import { t as $t } from '../locales/index.js'

export const HEALTH_INTERVAL_KEY = 'health_check_interval_minutes'

export const healthState = reactive({
  records: {},        // asset_id -> {asset_id,status,latency_ms,error,checked_at,last_success_at,simulated?}
  checking: {},       // asset_id -> 并发计数（>0 即检测中）
  checkingAll: false,
  intervalMinutes: 0, // 0 = 关定时巡检
  loaded: false,
  patrol: null, // 后端巡检状态 {state:'paused'|'running'|'done', reason?, interval_minutes?, next_at?}（审计四-17）
})

const delay = (ms) => new Promise(r => setTimeout(r, ms))
const nowSecs = () => Math.floor(Date.now() / 1000)

export function healthRecord(id) { return healthState.records[String(id)] || null }
export function isChecking(id) { return (healthState.checking[String(id)] || 0) > 0 }
/** 记录状态（筛选口径）：online | offline | unknown（检测中沿用上次记录） */
export function healthStatusOf(id) {
  const s = healthRecord(id)?.status
  return s === 'online' || s === 'offline' ? s : 'unknown'
}
/** 指示点状态：checking 优先，其次记录状态 */
export function healthDotOf(id) { return isChecking(id) ? 'checking' : healthStatusOf(id) }

function setChecking(id, delta) {
  const k = String(id)
  const n = (healthState.checking[k] || 0) + delta
  if (n > 0) healthState.checking[k] = n
  else delete healthState.checking[k]
}
function applyRecords(list) {
  for (const r of list || []) {
    if (!r || r.asset_id == null) continue
    const prev = healthState.records[String(r.asset_id)]
    healthState.records[String(r.asset_id)] = r
    // 连接状态真翻转（非模拟、非首次加载）广播，壳层发系统通知
    if (prev && !r.simulated && prev.status !== r.status
        && (r.status === 'offline' || r.status === 'online')
        && typeof dispatchEvent === 'function') {
      const asset = (assetsProvider() || [])
        .find(a => String(a.id) === String(r.asset_id))
      dispatchEvent(new CustomEvent('lmdesk:connection-status', {
        detail: { asset_id: String(r.asset_id),
          name: asset?.name || String(r.asset_id),
          status: r.status, error: r.error || '' } }))
    }
  }
}

/* ---------------- 浏览器模拟（确定性：同一连接状态稳定） ---------------- */
function hashId(id) {
  let h = 0
  for (const c of String(id)) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return h
}
function mockResult(asset, checkedAt) {
  const h = hashId(asset.id)
  const m = h % 10
  const online = m < 7 || m === 9 // 7/8 离线，其余在线（9 为种子阶段的未知，检测后转在线）
  const prev = healthRecord(asset.id)
  return {
    asset_id: String(asset.id),
    status: online ? 'online' : 'offline',
    latency_ms: 3 + (h % 42),
    error: online ? null : (h % 2 ? $t('连接超时（模拟）') : $t('连接被拒绝（模拟）')),
    checked_at: checkedAt,
    last_success_at: online ? checkedAt
      : (prev?.last_success_at ?? (h % 3 ? checkedAt - 3600 * (1 + (h % 24)) : null)),
    simulated: true,
  }
}
function seedMockHistory(assets) {
  for (const a of assets || []) {
    if (healthRecord(a.id)) continue // 已检测过的不覆盖
    if (hashId(a.id) % 10 === 9) continue // 留一部分未知，演示灰点与筛选
    healthState.records[String(a.id)] = mockResult(a, nowSecs() - (5 + (hashId(a.id) % 50)) * 60)
  }
}

/* ---------------- 加载历史 / 初始化 ---------------- */
let assetsProvider = () => []
export async function loadHealthHistory(assets) {
  if (!inTauriEnv()) { seedMockHistory(assets); healthState.loaded = true; return }
  applyRecords(await assetHealthList())
  healthState.loaded = true
}
export function parseInterval(v) {
  const n = parseInt(v, 10)
  return Number.isFinite(n) && n > 0 ? Math.min(n, 10080) : 0
}
/** App 启动（及解锁连接库后）调用：加载历史状态 + 读巡检间隔 + 启动定时巡检。 */
let patrolEventBound = false
export async function initHealth(getAssets) {
  if (getAssets) assetsProvider = getAssets
  await loadHealthHistory(assetsProvider())
  try { healthState.intervalMinutes = parseInterval(await getSetting(HEALTH_INTERVAL_KEY)) } catch { /* 未解锁时保留现值 */ }
  // 后端巡检完成事件：直接应用结果刷新状态点（巡检本身在后端跑，见 schedulePatrol 说明）
  if (inTauriEnv() && !patrolEventBound) {
    patrolEventBound = true
    onEvent('health-patrol-done', (records) => applyRecords(records)).catch(() => {})
    onEvent('health-patrol-status', (st) => { healthState.patrol = st }).catch(() => {})
  }
  schedulePatrol()
}
/** 只读刷新健康记录（不探活）：后端巡检写库后前端拉最新状态。 */
export async function refreshHealthRecords() {
  if (!inTauriEnv()) return
  applyRecords(await assetHealthList())
}

/* ---------------- 检测 ---------------- */
function assetPayload(asset) {
  return asset.raw || { id: String(asset.id), name: asset.name, kind: typeKind[asset.type] || 'mysql',
    host: asset.host || null, port: asset.port || null, username: asset.user || null, database: null,
    favorite: !!asset.favorite, tags: asset.tags || [], extra: {}, created_at: 0, updated_at: 0, last_connected_at: null }
}
/** 检测单个连接。opts.minIntervalMs：距上次检测不足该间隔则跳过（打开连接自动检测用，防连点重复探活）。 */
export async function checkAssetHealth(asset, opts = {}) {
  if (!asset || isChecking(asset.id)) return healthRecord(asset?.id)
  const prev = healthRecord(asset.id)
  if (opts.minIntervalMs && prev?.checked_at && nowSecs() - prev.checked_at < opts.minIntervalMs / 1000) return prev
  setChecking(asset.id, 1)
  try {
    if (!inTauriEnv()) {
      await delay(500 + (hashId(asset.id) % 500))
      const rec = mockResult(asset, nowSecs())
      healthState.records[String(asset.id)] = rec
      return rec
    }
    if (!asset.raw) return prev // 真环境只检测连接库里的连接（模拟连接不探活、不写健康表）
    const rec = await assetHealthCheck(assetPayload(asset))
    if (rec) applyRecords([rec])
    return rec
  } finally { setChecking(asset.id, -1) }
}
/** 一键检测全部：后端并发探活全部连接；assets 仅用于标记检测中与汇总计数。返回 {total,online,offline}。 */
export async function checkAllHealth(assets) {
  if (healthState.checkingAll) return null
  const list = assets || assetsProvider()
  healthState.checkingAll = true
  list.forEach(a => setChecking(a.id, 1))
  try {
    if (!inTauriEnv()) {
      await delay(900)
      const at = nowSecs()
      for (const a of list) healthState.records[String(a.id)] = mockResult(a, at)
    } else {
      applyRecords(await assetHealthCheckAll())
    }
    const online = list.filter(a => healthStatusOf(a.id) === 'online').length
    const offline = list.filter(a => healthStatusOf(a.id) === 'offline').length
    return { total: list.length, online, offline }
  } finally {
    list.forEach(a => setChecking(a.id, -1))
    healthState.checkingAll = false
  }
}

/* ---------------- 定时巡检 ----------------
   取舍：巡检以**后端**为准（src-tauri health_patrol_loop，每 30 秒重读
   间隔设置、到点并发探活写库并 emit health-patrol-done）。窗口最小化到
   托盘后 WebView 定时器会被节流/停摆，前端定时探活在常驻态不可靠；
   前端这里只做只读刷新（每 30 秒拉一次记录 + 监听后端完成事件），
   不再自己触发探活，避免与后端重复跑。手动「一键检测全部」不受影响。 */
let patrolTimer = null
export function schedulePatrol() {
  clearInterval(patrolTimer); patrolTimer = null
  // 浏览器模拟环境不真巡检；间隔为 0 关闭（后端同样不巡检）
  if (!inTauriEnv() || healthState.intervalMinutes <= 0) return
  patrolTimer = setInterval(() => {
    refreshHealthRecords().catch(() => {})
  }, 30000)
}
/** 设置页改间隔：持久化 setting 键，后端巡检下一轮（≤30 秒）重读即时生效；前端只读刷新同步重排（浏览器只存本地模拟值）。 */
export async function setHealthIntervalMinutes(v) {
  const minutes = parseInterval(v)
  const prev = healthState.intervalMinutes
  healthState.intervalMinutes = minutes
  try {
    await setSetting(HEALTH_INTERVAL_KEY, String(minutes))
  } catch (e) {
    healthState.intervalMinutes = prev
    schedulePatrol()
    throw e
  }
  schedulePatrol()
  return minutes
}
