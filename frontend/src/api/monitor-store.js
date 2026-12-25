// 资源监控共享状态：数据源清单（本机 + SSH + Docker 连接）、当前选中源、
// 每源最新采样与 5 分钟环形曲线缓冲、轮询调度（面板开时巡检全部源的
// 小读数，详情页开时当前源按采样间隔刷新；无人看时停采，不常驻耗电）。
// 场景链阶段 1：每次采样统一喂告警引擎（监控真产生告警事件），另有
// 常驻低频采样与自动化指标触发器同生命周期（应用开着就采本机 +
// 有启用规则的源，30 秒一轮），告警落告警中心喂首页与 feed 触发器。
import { reactive } from 'vue'
import { fetchSnapshot, normalizeSnapshot, startSampler, stopSampler,
  forgetMonitorSource } from './monitor.js'
import { inTauriEnv, onEvent, invoke } from './tauri.js'
import { forgetDiskScan } from './disk-scan-store.js'
import { ingestMonitorSample, effectiveAlertRules } from './alert-engine.js'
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

// R06 代际：源删除或同 id 改主机（指纹变化）即 bump 代际，迟到的
// refresh 结果凭旧代际/序号被丢弃，不复活已删源、不覆盖新帧。
const genById = new Map()
const seqById = new Map()
export function sourceFingerprint(source) {
  if (!source || source.kind === 'local') return 'local'
  const r = source.raw || {}
  return [source.kind, source.host || r.host || '', r.id || '', r.host || '',
    r.port || '', r.username || r.user || '', r.kind || ''].join('|')
}
function bumpGeneration(id) {
  genById.set(id, (genById.get(id) || 0) + 1)
  seqById.set(id, (seqById.get(id) || 0) + 1)
}
function isCurrent(source, gen, seq) {
  if ((genById.get(source.id) || 0) !== gen) return false
  if (seq !== undefined && seqById.get(source.id) !== seq) return false
  return monitorState.sources.some(x => x.id === source.id
    && sourceFingerprint(x) === sourceFingerprint(source))
}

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
export function ingest(source, sample, token = null) {
  if (!sample) return false
  if (token && !isCurrent(source, token.gen, token.seq)) return false
  // 新建 entry 必须经 reactive 代理回读：赋值表达式返回的是原始
  // 对象，与代理 !==，会导致 refreshSource 的 fetching 永不清除、
  // 后续非 force 轮询全部短路（首帧后冻结），且原始对象上的
  // 赋值不触发响应式。ingest/refreshSource 两处同此处理。
  if (!monitorState.byId[source.id]) monitorState.byId[source.id] = blankEntry()
  const entry = monitorState.byId[source.id]
  // C04+R06: 仅「未测」（基础帧缺字段）才保留上一帧慢指标；「已测
  // 为空」（ports:[]/GPU 无设备）必须清空，旧端口不能继续显示在线。
  // 无 measured 标记的样本按已测处理（形状完整即视为实测结果）。
  const measuredPorts = sample.measured ? !!sample.measured.ports : true
  const measuredGpu = sample.measured ? !!sample.measured.gpu : true
  const prev = entry.sample
  if (prev) {
    if (!measuredPorts) {
      if (prev.ports?.length) sample.ports = prev.ports
      if (prev.unsupported?.ports && !sample.unsupported?.ports)
        sample.unsupported = { ...sample.unsupported, ports: prev.unsupported.ports }
    }
    if (!measuredGpu && prev.gpu
      && (prev.gpu.devices?.length || prev.gpu.note)) {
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
  }
  entry.sample = sample; entry.status = 'ok'; entry.error = ''
  entry.lastAt = Date.now(); entry.failCount = 0
  pushSeries(entry, sample)
  // 统一告警评估：面板/详情/常驻采样都走这一处，事件落告警中心；
  // 需通知的事件喂 feed 触发器（alert_firing/alert_recovered）并
  // 广播给壳层弹可点通知。mock 采样不产生真告警。
  if (!sample.mock) {
    try {
      for (const { event, incident, notify }
          of ingestMonitorSample(source, sample)) {
        if (!notify) continue
        if (inTauriEnv())
          invoke('schedule_trigger_event', {
            kind: event.kind === 'recovered'
              ? 'alert_recovered' : 'alert_firing',
            payload: { rule_id: event.rule_id, asset_id: event.asset_id,
              metric: event.metric, value: event.value,
              threshold: event.threshold },
          }).catch(() => {})
        if (typeof dispatchEvent === 'function'
            && typeof CustomEvent === 'function')
          dispatchEvent(new CustomEvent('lmdesk:alert', {
            detail: { event, incident } }))
      }
    } catch { /* 告警评估失败不拖垮采样展示 */ }
  }
  return true
}

// ---------- 常驻低频采样（与自动化指标触发器同生命周期） ----------
export const RESIDENT_ALERT_INTERVAL_MS = 30000
let residentTimer = null, residentAssets = null
/** 应用启动即常驻：30 秒采一轮本机 + 有启用规则指向的 SSH 源。
 *  规则 asset_id='*' 时只采本机（不为默认规则去连全部 SSH）；
 *  规则明确指向 ssh:<id>/连接 id 时才采对应源。返回停止函数。 */
export function startResidentAlertSampling(getAssets) {
  residentAssets = getAssets
  if (residentTimer) return stopResidentAlertSampling
  const tick = async () => {
    if (monitorState.paused) return
    try {
      const assets = residentAssets?.() || []
      if (assets.length) syncSources(assets)
      const wanted = new Set(['local'])
      for (const rule of effectiveAlertRules()) {
        if (rule.asset_id === '*') continue
        const src = monitorState.sources.find(s => s.id === rule.asset_id
          || String(s.asset?.id ?? '') === rule.asset_id)
        if (src) wanted.add(src.id)
      }
      for (const source of monitorState.sources)
        if (wanted.has(source.id)) refreshSource(source)
    } catch { /* 本轮失败下轮再试，不常驻报错 */ }
  }
  residentTimer = setInterval(tick, RESIDENT_ALERT_INTERVAL_MS)
  tick()
  return stopResidentAlertSampling
}
export function stopResidentAlertSampling() {
  if (residentTimer) clearInterval(residentTimer)
  residentTimer = null
}

// P13 全局并发预算：overview 每 5 秒巡检全部源、常驻 30 秒采样、
// 详情轮询三路叠加时，原先每源各自 firing，N 个 SSH 源同时建连
// 采集。非优先刷新全局在途上限 4，其余排队（每源 fetching 标记
// 保证同源不重复排队）；选中源与用户手动 force 优先直通。
export const MAX_CONCURRENT_REFRESH = 4
let inFlightRefresh = 0
const refreshWaiters = []
async function acquireRefreshSlot(priority) {
  if (priority || inFlightRefresh < MAX_CONCURRENT_REFRESH) {
    inFlightRefresh++
    return
  }
  // 槽位由 release 直接转交，醒来时计数已含本请求，不再自增
  await new Promise(resolve => refreshWaiters.push(resolve))
}
function releaseRefreshSlot() {
  const next = refreshWaiters.shift()
  if (next) next() // 转交槽位，inFlightRefresh 不变
  else inFlightRefresh--
}

export async function refreshSource(source, { force = false } = {}) {
  const gen = genById.get(source.id) || 0
  // 源已被删/已改主机：不启动、不复活 entry
  if (!isCurrent(source, gen)) return null
  if (!monitorState.byId[source.id]) monitorState.byId[source.id] = blankEntry()
  const entry = monitorState.byId[source.id]
  if (entry.fetching && !force) return entry.sample
  const seq = (seqById.get(source.id) || 0) + 1
  seqById.set(source.id, seq)
  entry.fetching = true
  if (!entry.sample) entry.status = 'loading'
  await acquireRefreshSlot(force || source.id === monitorState.selectedId)
  try {
    // 排队期间源被删/改主机/被更新请求取代：不再真采
    if (!isCurrent(source, gen, seq))
      return monitorState.byId[source.id]?.sample || null
    const sample = await fetchSnapshot(source)
    // await 期间源被删/改主机/有更新的请求：迟到结果丢弃（R06）
    if (!isCurrent(source, gen, seq)) return monitorState.byId[source.id]?.sample || null
    ingest(source, sample, { gen, seq })
    return sample
  } catch (e) {
    if (!isCurrent(source, gen, seq)) return monitorState.byId[source.id]?.sample || null
    entry.failCount++
    entry.status = entry.sample ? 'stale' : 'error'
    entry.error = String(e?.message || e || '')
    return entry.sample
  } finally {
    releaseRefreshSlot()
    // 只有仍是最新请求且 entry 未被换掉时才清 fetching，
    // 旧请求收尾不能误清新请求的在途标记
    if (seqById.get(source.id) === seq && monitorState.byId[source.id] === entry)
      entry.fetching = false
  }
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
  const prevById = new Map(monitorState.sources.map(x => [x.id, x]))
  monitorState.sources = list
  if (!list.some(s => s.id === monitorState.selectedId)) monitorState.selectedId = 'local'
  // R06：同 id 改主机（指纹变）清基线+bump 代际，旧主机采样/差分/
  // 在途请求一律作废，不能贴到新主机上
  for (const src of list) {
    const prev = prevById.get(src.id)
    if (prev && sourceFingerprint(prev) !== sourceFingerprint(src)) {
      bumpGeneration(src.id)
      delete monitorState.byId[src.id]
      lastEventAtById.delete(src.id)
      dueAt.delete(src.id)
      forgetMonitorSource(src.id)
      forgetDiskScan(src.id)
    }
  }
  // 删源清理（MON-03）：已删连接的采样/曲线/调度/差分基线一并释放，
  // 不然 byId 只增不减，且同 id 重建会先闪旧主机数据；bump 代际使
  // 在途 refresh 迟到结果被丢弃、不复活 entry（R06）
  const alive = new Set(list.map(s => s.id))
  for (const id of Object.keys(monitorState.byId)) {
    if (!alive.has(id)) {
      bumpGeneration(id)
      delete monitorState.byId[id]
      lastEventAtById.delete(id)
      dueAt.delete(id)
      forgetMonitorSource(id)
      forgetDiskScan(id)
    }
  }
  // 已删源可能没有 entry（从未采过）但有在途请求：同样 bump
  for (const id of prevById.keys())
    if (!alive.has(id) && !monitorState.byId[id]) bumpGeneration(id)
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
  // 选中源排前面先拿并发槽位，overview 其余源随后排队
  const ordered = sel
    ? [sel, ...monitorState.sources.filter(x => x.id !== sel.id)]
    : monitorState.sources
  for (const source of ordered) {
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
