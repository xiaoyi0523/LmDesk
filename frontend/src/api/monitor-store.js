// 资源监控共享状态：数据源清单（本机 + SSH + Docker 连接）、当前选中源、
// 每源最新采样与 5 分钟环形曲线缓冲、轮询调度（面板开时巡检全部源的
// 小读数，详情页开时当前源按采样间隔刷新；无人看时停采，不常驻耗电）。
import { reactive } from 'vue'
import { fetchSnapshot, normalizeSnapshot, startSampler, stopSampler,
  forgetMonitorSource } from './monitor.js'
import { inTauriEnv, onEvent } from './tauri.js'
import { t as $t } from '../locales/index.js'

const RING = 300 // 1 秒间隔约 5 分钟
export const monitorState = reactive({
  sources: [{ id: 'local', kind: 'local', name: '本机', host: '', raw: null }],
  selectedId: 'local',
  intervalMs: 1000,
  paused: false,
  byId: {}, // id -> { sample, series:{cpu:[],mem:[],...}, status, error, lastAt }
})
export const selectedSource = () =>
  monitorState.sources.find(s => s.id === monitorState.selectedId) || monitorState.sources[0]
export const entryOf = (id) => monitorState.byId[id] || null

function blankEntry() {
  return {
    sample: null, status: 'idle', error: '', lastAt: 0, fetching: false, failCount: 0,
    series: { cpu: [], mem: [], diskRead: [], diskWrite: [], netRx: [], netTx: [], gpu: [] },
  }
}
function pushSeries(entry, s) {
  const d0 = s.disks[0] || {}
  const vals = {
    cpu: s.cpu.usage, mem: s.mem.usage,
    diskRead: d0.readBps, diskWrite: d0.writeBps,
    netRx: s.net.rxBps, netTx: s.net.txBps,
    gpu: s.gpu.devices[0]?.usage ?? null,
  }
  for (const k of Object.keys(entry.series)) {
    entry.series[k].push(vals[k] ?? null)
    if (entry.series[k].length > RING) entry.series[k].splice(0, entry.series[k].length - RING)
  }
}
export function ingest(source, sample) {
  if (!sample) return
  const entry = monitorState.byId[source.id] || (monitorState.byId[source.id] = blankEntry())
  // C04: 推送基础帧不含端口/GPU/SMART 时保留上一帧慢指标
  const prev = entry.sample
  if (prev) {
    if ((!sample.ports || !sample.ports.length) && prev.ports?.length)
      sample.ports = prev.ports
    if ((!sample.gpu?.devices?.length) && prev.gpu?.devices?.length) {
      sample.gpu = prev.gpu
      if (prev.unsupported?.gpu) sample.unsupported = { ...sample.unsupported, gpu: prev.unsupported.gpu }
    }
    if (prev.disks?.length && sample.disks?.length) {
      // SMART 按磁盘身份（设备名+挂载点）保留，不按下标：磁盘增删/
      // 排序变化时下标对齐会把一块盘的 SMART 贴到另一块（MON-02）
      const prevSmart = new Map(prev.disks
        .filter(d => d.smart)
        .map(d => [(d.name || '') + '|' + (d.mount || ''), d.smart]))
      for (const d of sample.disks) {
        if (!d.smart)
          d.smart = prevSmart.get((d.name || '') + '|' + (d.mount || '')) || d.smart
      }
    }
    if (prev.unsupported?.ports && !sample.unsupported?.ports)
      sample.unsupported = { ...sample.unsupported, ports: prev.unsupported.ports }
  }
  entry.sample = sample; entry.status = 'ok'; entry.error = ''
  entry.lastAt = Date.now(); entry.failCount = 0
  pushSeries(entry, sample)
}

export async function refreshSource(source, { force = false } = {}) {
  const entry = monitorState.byId[source.id] || (monitorState.byId[source.id] = blankEntry())
  if (entry.fetching && !force) return entry.sample
  entry.fetching = true
  if (!entry.sample) entry.status = 'loading'
  try {
    const sample = await fetchSnapshot(source)
    ingest(source, sample)
    return sample
  } catch (e) {
    entry.failCount++
    entry.status = entry.sample ? 'stale' : 'error'
    entry.error = String(e?.message || e || '')
    return entry.sample
  } finally { entry.fetching = false }
}

// C05: 仅真实 SSH 走远程主机采集；FTP/SFTP 不冒充 SSH；Docker 单独列出（后端可提示未接入主机指标）
export function syncSources(assets) {
  const list = [{ id: 'local', kind: 'local', name: $t('本机'), host: '', raw: null }]
  for (const a of assets || []) {
    const kind = String(a.raw?.kind || a.kind || '').toLowerCase()
    if (kind === 'ssh' || (a.type === 'SSH' && kind !== 'ftp'))
      list.push({ id: 'ssh:' + a.id, kind: 'ssh', name: a.name, host: a.host || '', raw: a.raw || null, asset: a })
    else if (kind === 'docker' || a.type === 'Docker')
      list.push({ id: 'docker:' + a.id, kind: 'docker', name: a.name + $t('（容器指标）'), host: a.host || '', raw: a.raw || null, asset: a })
  }
  monitorState.sources = list
  if (!list.some(s => s.id === monitorState.selectedId)) monitorState.selectedId = 'local'
  // 删源清理（MON-03）：已删连接的采样/曲线/调度/差分基线一并释放，
  // 不然 byId 只增不减，且同 id 重建会先闪旧主机数据
  const alive = new Set(list.map(s => s.id))
  for (const id of Object.keys(monitorState.byId)) {
    if (!alive.has(id)) {
      delete monitorState.byId[id]
      lastEventAtById.delete(id)
      dueAt.delete(id)
      forgetMonitorSource(id)
    }
  }
  return list
}
export function selectSource(id) {
  monitorState.selectedId = id
  const s = selectedSource()
  if (s) refreshSource(s)
}

// ---- 轮询调度：watcher 引用计数，panel/view 各登记一份 ----
let watchers = 0, overviewWatchers = 0, timer = null
const overviewMode = () => overviewWatchers > 0
// C02: 分源记录事件新鲜度，本机推送不阻塞 SSH 轮询
const lastEventAtById = new Map()
const dueAt = new Map()

/** C03: 暂停采集（停推送采样器 + 轮询）；恢复时按当前间隔重启 */
export function setMonitorPaused(paused) {
  monitorState.paused = !!paused
  if (monitorState.paused) stopSampler()
  else if (watchers > 0) startSampler(monitorState.intervalMs).catch(() => {})
}

/** C03: 切换采样间隔并重启本机采样器 */
export function setMonitorInterval(ms) {
  const next = Math.max(200, Number(ms) || 1000)
  if (next === monitorState.intervalMs) return
  monitorState.intervalMs = next
  if (!monitorState.paused && watchers > 0) {
    // stop 落地前页面可能已关（MON-04）：重启前复查还有 watcher，
    // 否则关页后采样器被这次重启复活常驻
    stopSampler()
      .then(() => { if (!monitorState.paused && watchers > 0) return startSampler(next) })
      .catch(() => {})
  }
}

function tick() {
  if (monitorState.paused || document.hidden) return
  const now = Date.now(), sel = selectedSource()
  for (const source of monitorState.sources) {
    const isSel = sel && source.id === sel.id
    if (!isSel && !overviewMode()) continue
    // 仅当该源自身有新鲜推送时跳过轮询（本机事件不挡 SSH）
    const lastEv = lastEventAtById.get(source.id) || 0
    if (isSel && lastEv && now - lastEv < monitorState.intervalMs * 2.5) continue
    const entry = monitorState.byId[source.id]
    const backoff = entry?.failCount ? Math.min(30000, 2000 * 2 ** entry.failCount) : 0
    const period = Math.max(isSel ? monitorState.intervalMs : 5000, backoff)
    if (now < (dueAt.get(source.id) || 0)) continue
    dueAt.set(source.id, now + period)
    refreshSource(source)
  }
}
export function watchMonitor({ overview = false } = {}) {
  watchers++
  if (overview) overviewWatchers++
  bindMonitorEvents()
  if (!timer) {
    timer = setInterval(tick, 400); tick()
    // 启动后端采样器：事件推送本机帧 + 历史落盘；失败则纯轮询兜底
    if (!monitorState.paused) startSampler(monitorState.intervalMs).catch(() => {})
  }
  // 释放幂等（MON-04）：重复调用不把计数减穿、不误停别人的订阅；
  // overview 单独计数，一处卸载不关掉另一处的总览巡检
  let released = false
  return () => {
    if (released) return
    released = true
    watchers = Math.max(0, watchers - 1)
    if (overview) overviewWatchers = Math.max(0, overviewWatchers - 1)
    if (watchers <= 0) {
      clearInterval(timer); timer = null
      unbindMonitorEvents()
      stopSampler() // 关页即停，不常驻耗电（托盘读数开启时由设置侧另行保活）
    }
  }
}

// 后端事件推送（monitor-sample）：有则用，无则轮询兜底。
// 监听生命周期归 watchMonitor（MON-04）：最后一个 watcher 释放时
// 真正 unlisten，关页后托盘采样帧不再灌进曲线/驻留内存；
// bindMonitorEvents 保留为幂等预绑定入口（组件 onMounted 调用）。
let eventOff = null, eventBinding = null
export function bindMonitorEvents() {
  if (eventOff || eventBinding || !inTauriEnv()) return
  const binding = onEvent('monitor-sample', (payload) => {
    if (!payload) return
    // C03: 暂停时不吞推送进曲线
    if (monitorState.paused) return
    const id = payload.sourceId || payload.source_id
    const source = monitorState.sources.find(s => s.id === id)
      || (payload.source === 'local' || !id ? monitorState.sources[0] : null)
    if (!source) return
    lastEventAtById.set(source.id, Date.now())
    ingest(source, normalizeSnapshot(payload, source))
  })
  eventBinding = binding
  binding.then((off) => {
    // 绑定还没落地就已释放：拿到 unlisten 立即执行，不残留
    if (eventBinding !== binding) { try { off?.() } catch { /* 已释放 */ } return }
    eventOff = off
  }).catch(() => { if (eventBinding === binding) eventBinding = null })
}
function unbindMonitorEvents() {
  eventBinding = null
  if (eventOff) { try { eventOff() } catch { /* 已释放 */ } eventOff = null }
}
