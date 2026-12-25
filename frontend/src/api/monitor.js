// 资源监控数据适配层（前端唯一入口）。
//
// 后端监控命令（src-tauri/src/commands/monitor.rs + lm-monitor，已对齐）：
//   本机 monitor_local_sample{includeProcesses,processLimit,sortBy} -> LocalSample
//        + monitor_connections/monitor_gpu/monitor_smart（TTL 缓存合并）
//        + 采样器 monitor_sampler_start/stop 推送事件 monitor-sample（LocalSample）
//   远程 monitor_remote_sample{asset} -> {metrics:ServerMetrics, rates:RemoteRates}
//        （含每核/多分区/温度/连接/GPU 扩展段）+ monitor_remote_smart{asset}
//   Docker monitor_overview{assets} -> 总览口径（详情卡标注口径）
//   历史 monitor_history_query{source,fromMs,toMs,maxPoints} / _events
//        source：本机 'local'，远程为连接 id（无 id 时 ssh:host）
//   结束进程 monitor_process_kill{pid,force}（远程经 ssh_exec kill）
//   文件占用 monitor_file_holders{path} / monitor_remote_file_holders{asset,path}
// 浏览器预览（非 Tauri）走 mock/monitor.js 兜底；Tauri 内失败如实抛错，
// 不拿假数据冒充真机读数。
import { invoke, inTauriEnv, sshMetrics, sshExec, withMfaPrompt } from './tauri.js'
import { mockSnapshot, mockHistory, mockKill, mockFileHolders } from '../mock/monitor.js'
import { t as $t } from '../locales/index.js'
import { confirmTerminalCommand } from '../components/safety/safety-runtime.js'

const num = (v, d = null) => (v === null || v === undefined || v === '' || Number.isNaN(Number(v)) ? d : Number(v))
const pick = (o, keys) => { for (const k of keys) if (o && o[k] !== undefined && o[k] !== null) return o[k]; return undefined }
const clampPct = (v) => (v === null || v === undefined ? null : Math.max(0, Math.min(100, Number(v))))
// 百分比：*_ratio/*_fraction 视为 0~1，其余按 0~100
function pctOf(o, keys) {
  for (const k of keys) {
    const v = num(o?.[k]); if (v === null) continue
    return clampPct(/ratio|fraction/.test(k) ? v * 100 : v)
  }
  return null
}
// 字节：优先 *_bytes/裸名，其次 *_kb/*_mb/*_gb 换算
const camel = (s) => s.replace(/_([a-z])/g, (_, c) => c.toUpperCase())
function bytesOf(o, base) {
  const direct = num(pick(o, [base, camel(base), base + '_bytes', base + 'Bytes']))
  if (direct !== null) return direct
  const kb = num(pick(o, [base + '_kb', base + 'Kb', base + '_kib']))
  if (kb !== null) return kb * 1024
  const mb = num(pick(o, [base + '_mb', base + 'Mb']))
  if (mb !== null) return mb * 1024 ** 2
  const gb = num(pick(o, [base + '_gb', base + 'Gb']))
  if (gb !== null) return gb * 1024 ** 3
  return null
}
const arr = (v) => (Array.isArray(v) ? v : [])

// sysinfo ProcessStatus Debug 名 / ps stat 码 -> 前端规范状态
function canonicalStatus(v) {
  const s = String(v ?? '')
  return { Run: 'running', R: 'running', Sleep: 'sleeping', S: 'sleeping',
    Idle: 'idle', I: 'idle', Zombie: 'zombie', Z: 'zombie', Stop: 'stopped',
    T: 'stopped', DiskSleep: 'disk', D: 'disk' }[s] || s.toLowerCase()
}
export function normalizeProcess(p) {
  if (!p || typeof p !== 'object') return null
  return {
    pid: num(pick(p, ['pid', 'id']), 0), ppid: num(pick(p, ['ppid', 'parent_pid', 'parentPid']), 0),
    name: String(pick(p, ['name', 'comm', 'process', 'process_name']) ?? ''),
    user: String(pick(p, ['user', 'username', 'owner']) ?? ''),
    cpu: pctOf(p, ['cpu', 'cpu_percent', 'cpuPercent', 'cpu_usage', 'cpu_ratio']) ?? 0,
    memBytes: bytesOf(p, 'mem') ?? bytesOf(p, 'memory') ?? bytesOf(p, 'rss') ?? 0,
    memPct: pctOf(p, ['mem_pct', 'memPct', 'mem_percent', 'memPercent', 'memory_percent', 'mem_ratio']) ?? 0,
    diskReadBps: num(pick(p, ['disk_read_bps', 'diskReadBps', 'read_bps', 'io_read_bps', 'disk_read_bytes_per_sec']), 0),
    diskWriteBps: num(pick(p, ['disk_write_bps', 'diskWriteBps', 'write_bps', 'io_write_bps', 'disk_write_bytes_per_sec']), 0),
    status: canonicalStatus(pick(p, ['status', 'state'])),
    threads: num(pick(p, ['threads', 'thread_count', 'num_threads']), null),
    cmd: Array.isArray(p.cmd) ? p.cmd.join(' ')
      : String(pick(p, ['cmd', 'command', 'cmdline', 'exe']) ?? ''),
    containerId: String(pick(p, ['containerId', 'container_id']) ?? ''),
    startedAt: num(pick(p, ['started_at', 'startedAt', 'start_time']), null)
      ?? (p.start_time_secs ? p.start_time_secs * 1000 : null),
  }
}
// 连接状态/协议统一口径（MON-01）：ss 的 ESTAB、Windows netstat 的
// LISTENING、tcp6/udp6 都收敛，否则端口页按 LISTEN/ESTABLISHED/udp
// 筛选计数会整类漏数（后端 parse.rs 已归一，这里兜旧后端/mock）。
const PORT_STATE_CANON = { ESTAB: 'ESTABLISHED', LISTENING: 'LISTEN', SYN_RECV: 'SYN_RECEIVED' }
export function normalizePort(p) {
  if (!p || typeof p !== 'object') return null
  const rawProto = String(pick(p, ['proto', 'protocol']) ?? 'tcp').toLowerCase()
  const localAddr = String(pick(p, ['local_addr', 'localAddr', 'local_address', 'addr']) ?? '')
  const remoteAddr = String(pick(p, ['remote_addr', 'remoteAddr', 'remote_address', 'peer_addr']) ?? '')
  const rawState = String(pick(p, ['state', 'status']) ?? '').toUpperCase().replace(/-/g, '_')
  const portOrNull = (v) => { const n = num(v, null); return n > 0 ? n : null }
  return {
    proto: rawProto.replace(/^(tcp|udp)6$/, '$1'),
    v6: /6$/.test(rawProto) || localAddr.includes(':') || remoteAddr.includes(':'),
    localAddr,
    localPort: portOrNull(pick(p, ['local_port', 'localPort', 'port'])),
    remoteAddr,
    remotePort: portOrNull(pick(p, ['remote_port', 'remotePort', 'peer_port'])),
    state: PORT_STATE_CANON[rawState] || rawState,
    pid: num(pick(p, ['pid']), null),
    process: String(pick(p, ['process', 'process_name', 'name']) ?? ''),
  }
}
function normalizeSmart(s) {
  if (!s || typeof s !== 'object') return null
  return {
    supported: s.supported !== false,
    healthy: pick(s, ['healthy', 'health', 'ok']) ?? null,
    tempC: num(pick(s, ['temp_c', 'tempC', 'temperature']), null),
    powerOnHours: num(pick(s, ['power_on_hours', 'powerOnHours', 'power_on_time']), null),
    percentageUsed: num(pick(s, ['percentage_used', 'percentageUsed']), null),
    mediaErrors: num(pick(s, ['media_errors', 'mediaErrors']), null),
    reallocatedSectors: num(pick(s, ['reallocated_sectors', 'reallocatedSectors']), null),
    pendingSectors: num(pick(s, ['pending_sectors', 'pendingSectors']), null),
    note: String(s.note || s.reason || ''),
  }
}
export function normalizeSnapshot(raw, source = {}) {
  if (!raw || typeof raw !== 'object') return null
  const r = raw.snapshot || raw.data || raw
  const cpu = r.cpu || {}, mem = r.memory || r.mem || {}, net = r.network || r.net || {}
  const flatCores = arr(r.cpu_cores) // LocalSample 每核（name/usage_percent/frequency_mhz/brand）
  const gpuRaw = r.gpu || {}
  const memTotal = bytesOf(mem, 'total'), memUsed = bytesOf(mem, 'used')
  const loadRaw = pick(cpu, ['load', 'load_average', 'loadAverage']) || r.load || r.load_average
  const sample = {
    ts: num(pick(r, ['ts', 'timestamp', 'sampled_at', 'sampledAt', 'sampled_at_ms']), Date.now()),
    mock: !!r.mock,
    source: (() => {
      const rs = (r.source && typeof r.source === 'object') ? r.source : {}
      return {
        kind: source.kind || r.kind || rs.kind || 'local',
        name: source.name || r.name || rs.name || '',
        host: source.host || r.host || rs.host || '',
        hostname: String(pick(r, ['hostname', 'host_name']) || rs.hostname || source.host || ''),
        os: String([pick(r, ['os', 'os_name', 'platform']) || rs.os, r.os_version]
          .filter(Boolean).join(' ') || ''),
        kernel: String(pick(r, ['kernel', 'kernel_version']) || rs.kernel || ''),
        arch: String(pick(r, ['arch', 'architecture', 'cpu_arch']) || rs.arch || ''),
        uptimeSecs: num(pick(r, ['uptime_secs', 'uptimeSecs', 'uptime']) ?? rs.uptimeSecs ?? rs.uptime_secs, null),
      }
    })(),
    cpu: {
      usage: pctOf(cpu, ['usage', 'usage_percent', 'percent', 'total_usage', 'ratio'])
        ?? pctOf(r, ['cpu_usage', 'cpu_percent', 'cpuUsage', 'cpu_usage_percent']),
      model: String(pick(cpu, ['model', 'brand', 'name']) || flatCores[0]?.brand || ''),
      physicalCores: num(pick(cpu, ['physical_cores', 'physicalCores', 'physical_core_count'])
        ?? r.physical_core_count, null),
      logicalCores: num(pick(cpu, ['logical_cores', 'logicalCores', 'cores_count', 'core_count']), null)
        ?? (flatCores.length || arr(cpu.cores).length || null),
      freqMhz: num(pick(cpu, ['freq_mhz', 'freqMhz', 'frequency_mhz', 'frequency']), null)
        ?? (flatCores.length
          ? Math.round(flatCores.reduce((a, c) => a + (c.frequency_mhz || 0), 0) / flatCores.length) || null
          : null),
      tempC: num(pick(cpu, ['temp_c', 'tempC', 'temperature_c', 'temperature']), null),
      load: Array.isArray(loadRaw) ? loadRaw.map(v => num(v, 0))
        : [num(r.load1), num(r.load5), num(r.load15)].filter(v => v !== null),
      processes: num(pick(cpu, ['processes', 'process_count']) ?? pick(r, ['process_count']), null),
      threads: num(pick(cpu, ['threads', 'thread_count']), null),
      cores: (flatCores.length ? flatCores : arr(pick(cpu, ['cores', 'per_core', 'perCore']))).map(c =>
        typeof c === 'number'
          ? { usage: clampPct(c), freqMhz: null, kind: '' }
          : { usage: pctOf(c, ['usage', 'percent', 'ratio', 'usage_percent']) ?? 0,
              freqMhz: num(pick(c, ['freq_mhz', 'freqMhz', 'frequency_mhz']), null),
              kind: String(c.kind || c.core_type || '') }),
    },
    mem: {
      total: memTotal, used: memUsed,
      available: bytesOf(mem, 'available'), free: bytesOf(mem, 'free'),
      cached: bytesOf(mem, 'cached') ?? bytesOf(mem, 'cache'),
      buffers: bytesOf(mem, 'buffers') ?? bytesOf(mem, 'buffer'),
      swapTotal: bytesOf(mem, 'swap_total') ?? bytesOf(mem, 'swapTotal'),
      swapUsed: bytesOf(mem, 'swap_used') ?? bytesOf(mem, 'swapUsed'),
      usage: pctOf(mem, ['usage', 'used_percent', 'percent', 'ratio'])
        ?? (memTotal && memUsed !== null ? clampPct(memUsed / memTotal * 100) : null),
    },
    disks: arr(pick(r, ['disks', 'disk', 'filesystems', 'mounts'])).map(d => {
      const total = bytesOf(d, 'total'), used = bytesOf(d, 'used')
      return {
        name: String(pick(d, ['name', 'device', 'dev']) || ''),
        mount: String(pick(d, ['mount', 'mount_point', 'mountPoint', 'path']) || ''),
        fs: String(pick(d, ['fs', 'file_system', 'fstype', 'type']) || ''),
        total, used, avail: bytesOf(d, 'avail') ?? bytesOf(d, 'available') ?? bytesOf(d, 'free'),
        usage: pctOf(d, ['usage', 'used_percent', 'percent', 'ratio'])
          ?? (total && used !== null ? clampPct(used / total * 100) : null),
        readBps: num(pick(d, ['read_bps', 'readBps', 'read_rate', 'read_bytes_per_sec']), null),
        writeBps: num(pick(d, ['write_bps', 'writeBps', 'write_rate', 'write_bytes_per_sec']), null),
        activePct: pctOf(d, ['active_pct', 'activePct', 'active_percent', 'busy_percent']),
        smart: normalizeSmart(d.smart),
      }
    }),
    net: (() => {
      const ifaces = arr(pick(net, ['ifaces', 'interfaces', 'nics']) || r.networks).map(n => ({
        name: String(n.name || ''),
        rxBps: num(pick(n, ['rx_bps', 'rxBps', 'rx_rate', 'rx_bytes_per_sec']), null),
        txBps: num(pick(n, ['tx_bps', 'txBps', 'tx_rate', 'tx_bytes_per_sec']), null),
        rxTotal: bytesOf(n, 'rx_total') ?? bytesOf(n, 'total_rx') ?? bytesOf(n, 'rx') ?? num(n.rx_bytes, null),
        txTotal: bytesOf(n, 'tx_total') ?? bytesOf(n, 'total_tx') ?? bytesOf(n, 'tx') ?? num(n.tx_bytes, null),
        ip: String(pick(n, ['ip', 'ipv4', 'address']) || arr(n.ip_addresses)[0] || ''),
        mac: String(pick(n, ['mac', 'mac_address']) || ''),
      }))
      return {
        rxBps: num(pick(net, ['rx_bps', 'rxBps', 'download_bps', 'rx_rate', 'recv_bps'])
          ?? r.net_rx_bytes_per_sec, null),
        txBps: num(pick(net, ['tx_bps', 'txBps', 'upload_bps', 'tx_rate', 'sent_bps'])
          ?? r.net_tx_bytes_per_sec, null),
        rxTotal: bytesOf(net, 'rx_total') ?? bytesOf(net, 'rxTotal')
          ?? (ifaces.length ? ifaces.reduce((a, n) => a + (n.rxTotal || 0), 0) : null),
        txTotal: bytesOf(net, 'tx_total') ?? bytesOf(net, 'txTotal')
          ?? (ifaces.length ? ifaces.reduce((a, n) => a + (n.txTotal || 0), 0) : null),
        ifaces,
      }
    })(),
    gpu: {
      supported: gpuRaw.supported !== false && arr(gpuRaw.devices || gpuRaw.gpus).length > 0
        || gpuRaw.supported === true,
      note: String(gpuRaw.note || gpuRaw.reason || r.unsupported?.gpu || ''),
      devices: arr(gpuRaw.devices || gpuRaw.gpus || (gpuRaw.name ? [gpuRaw] : [])).map(g => ({
        name: String(g.name || 'GPU'),
        usage: pctOf(g, ['usage', 'utilization', 'percent', 'ratio', 'usage_percent']),
        memUsed: bytesOf(g, 'mem_used') ?? bytesOf(g, 'memory_used'),
        memTotal: bytesOf(g, 'mem_total') ?? bytesOf(g, 'memory_total'),
        tempC: num(pick(g, ['temp_c', 'tempC', 'temperature', 'temperature_celsius']), null),
        powerW: num(pick(g, ['power_w', 'powerW', 'power', 'power_watts']), null),
      })),
    },
    temps: arr(pick(r, ['temps', 'temperatures', 'sensors'])).map(t => ({
      label: String(t.label || t.name || ''),
      tempC: num(pick(t, ['temp_c', 'tempC', 'temperature', 'value', 'celsius']), null),
    })).filter(t => t.tempC !== null),
    processes: arr(pick(r, ['processes', 'procs', 'process_list'])).map(normalizeProcess).filter(Boolean),
    ports: arr(pick(r, ['ports', 'connections', 'listening', 'sockets'])).map(normalizePort).filter(Boolean),
    // R06：区分「字段缺失（基础帧没采，保留慢指标）」与「已测为空
    // （端口全关/GPU 无设备，必须清空旧值）」；ingest 据此决定保留与否
    measured: {
      ports: ['ports', 'connections', 'listening', 'sockets']
        .some(k => r[k] !== undefined && r[k] !== null),
      gpu: (r.gpu !== undefined && r.gpu !== null)
        || r.unsupported?.gpu !== undefined,
    },
    unsupported: {
      ...((r.unsupported && typeof r.unsupported === 'object') ? r.unsupported : {}),
      ...(r.temperature_support?.supported === false
        ? { temp: r.temperature_support.reason || '' } : {}),
    },
  }
  if (sample.cpu.tempC === null && sample.temps.length)
    sample.cpu.tempC = Math.round(Math.max(...sample.temps.map(t => t.tempC)))
  if (!sample.gpu.devices.length && !sample.gpu.note)
    sample.gpu.note = sample.unsupported.gpu || ''
  if (!sample.gpu.devices.length && sample.gpu.note && !sample.unsupported.gpu)
    sample.unsupported.gpu = sample.gpu.note
  return sample
}

// 既有 ssh_metrics(ServerMetrics) -> canonical：CPU/网速靠两次采集差分
const prevSsh = new Map()
export function normalizeSshMetrics(m, source) {
  if (!m) return null
  const prev = prevSsh.get(source.id)
  const now = Date.now()
  let cpuUsage = null, rxBps = null, txBps = null
  if (prev && m.cpu_total_jiffies > prev.m.cpu_total_jiffies) {
    const total = m.cpu_total_jiffies - prev.m.cpu_total_jiffies
    const idle = m.cpu_idle_jiffies - prev.m.cpu_idle_jiffies
    cpuUsage = clampPct((total - idle) / total * 100)
    const dt = Math.max(0.2, (now - prev.at) / 1000)
    rxBps = Math.max(0, (m.net_rx_bytes - prev.m.net_rx_bytes) / dt)
    txBps = Math.max(0, (m.net_tx_bytes - prev.m.net_tx_bytes) / dt)
  }
  prevSsh.set(source.id, { m, at: now })
  const ifaceRates = new Map((prev?.m.net_ifaces || []).map(n => [n.name, n]))
  const dt = prev ? Math.max(0.2, (now - prev.at) / 1000) : 1
  return normalizeSnapshot({
    ts: now, uptime_secs: m.uptime_secs, load: [m.load1, m.load5, m.load15],
    cpu: { usage: cpuUsage, logical_cores: m.cpu_cores, cores: [] },
    mem: {
      total_kb: m.mem_total_kb, available_kb: m.mem_available_kb,
      used_kb: Math.max(0, m.mem_total_kb - m.mem_available_kb),
      swap_total_kb: m.swap_total_kb, swap_used_kb: Math.max(0, m.swap_total_kb - m.swap_free_kb),
      used_percent: m.mem_used_percent,
    },
    disks: [{ mount: '/', total_kb: m.disk_total_kb, used_kb: m.disk_used_kb, used_percent: m.disk_used_percent,
      smart: { supported: false, note: '远程 SMART 未采集（需 smartctl 且多需 root）' } }],
    net: {
      rx_bps: rxBps, tx_bps: txBps, rx_total: m.net_rx_bytes, tx_total: m.net_tx_bytes,
      ifaces: arr(m.net_ifaces).map(n => {
        const p = ifaceRates.get(n.name)
        return { name: n.name, rx_total: n.rx_bytes, tx_total: n.tx_bytes,
          rx_bps: p ? Math.max(0, (n.rx_bytes - p.rx_bytes) / dt) : null,
          tx_bps: p ? Math.max(0, (n.tx_bytes - p.tx_bytes) / dt) : null }
      }),
    },
    gpu: { supported: false, note: '远程未检测到 nvidia-smi，GPU 指标不可用', devices: [] },
    processes: arr(m.processes),
    unsupported: { gpu: '远程未检测到 nvidia-smi，GPU 指标不可用', temp: '远程温度未采集' },
  }, source)
}

export function normalizeHistory(raw) {
  const r = raw?.history || raw?.data || raw || {}
  const points = arr(r.points || r.samples || r.series || (Array.isArray(r) ? r : [])).map(p => ({
    ts: num(pick(p, ['ts', 'timestamp', 'time', 'ts_ms']), 0),
    cpu: pctOf(p, ['cpu', 'cpu_usage', 'cpu_percent']),
    mem: pctOf(p, ['mem', 'mem_usage', 'memory', 'mem_percent', 'memory_percent']),
    gpu: pctOf(p, ['gpu', 'gpu_usage']),
    netRx: num(pick(p, ['net_rx', 'netRx', 'rx_bps', 'net_rx_bps', 'net_rx_bytes_per_sec']), null),
    netTx: num(pick(p, ['net_tx', 'netTx', 'tx_bps', 'net_tx_bps', 'net_tx_bytes_per_sec']), null),
    diskRead: num(pick(p, ['disk_read', 'diskRead', 'read_bps', 'disk_read_bytes_per_sec']), null),
    diskWrite: num(pick(p, ['disk_write', 'diskWrite', 'write_bps', 'disk_write_bytes_per_sec']), null),
    top: arr(p.top || p.top_processes).map(normalizeProcess).filter(Boolean),
  })).filter(p => p.ts > 0).sort((a, b) => a.ts - b.ts)
  const KIND_MSG = { cpu: 'CPU 持续高占用', memory: '内存持续高占用', mem: '内存持续高占用',
    disk: '磁盘持续高占用', network: '网络持续高占用', net: '网络持续高占用', gpu: 'GPU 持续高占用' }
  const events = arr(r.events).map(e => ({
    ts: num(pick(e, ['ts', 'timestamp', 'time', 'start_ms']), 0),
    kind: String(e.kind || e.metric || ''),
    level: e.level || (e.peak >= 90 ? 'critical' : 'warn'),
    message: String(e.message || e.label || KIND_MSG[e.kind] || ''),
  })).filter(e => e.ts > 0).sort((a, b) => b.ts - a.ts)
  return { points, events }
}

// ---- 真命令对接 ----
const assetArg = (source) => withMfaPrompt(source.raw)
// 历史 source 名与后端一致：本机 local，远程连接 id（无 id 时 ssh:host）
export const historySourceOf = (source) => source.kind === 'local' ? 'local'
  : (source.raw?.id || ('ssh:' + (source.host || 'unknown')))

// 连接/GPU/SMART 变化慢，TTL 缓存后合并进采样，避免每秒重跑 lsof/smartctl
const extrasCache = new Map()
// 删源清理（MON-03）：连接被删/改名后，清掉该源的差分基线与慢指标
// 缓存，否则同 id 重建会拿旧主机的计数差分、旧 SMART 贴新主机。
export function forgetMonitorSource(sourceId) {
  if (!sourceId) return
  prevSsh.delete(sourceId)
  for (const key of [...extrasCache.keys()])
    if (key === sourceId || key.endsWith(':' + sourceId)) extrasCache.delete(key)
}
async function extras(key, ttlMs, loader) {
  const hit = extrasCache.get(key)
  if (hit && Date.now() - hit.at < ttlMs) return hit.value
  if (hit?.loading) return hit.value
  const entry = { at: hit?.at || 0, value: hit?.value ?? null, loading: true }
  extrasCache.set(key, entry)
  try { entry.value = await loader(); entry.at = Date.now() }
  catch { /* 附加指标失败不拖垮主采样，保留旧值 */ }
  entry.loading = false
  return entry.value
}
// SMART 设备与挂载磁盘的对应（MON-02）：按整盘名精确匹配，分区名先
// 还原整盘（sda1→sda、nvme0n1p2→nvme0、mmcblk0p1→mmcblk0、
// disk3s1→disk3）。旧实现用子串 includes + 单设备兜底全盘：多盘时
// 一块盘的 SMART 会贴到所有盘上，sda 还会误配 sdab。
export function smartDiskKey(name) {
  const base = String(name || '').split('/').pop().toLowerCase()
  let m
  if ((m = base.match(/^(nvme\d+)n\d+(?:p\d+)?$/))) return m[1]
  if ((m = base.match(/^(mmcblk\d+)(?:p\d+)?$/))) return m[1]
  if ((m = base.match(/^(disk\d+)(?:s\d+)?$/))) return m[1]
  if ((m = base.match(/^((?:sd|vd|hd|xvd)[a-z]+)\d*$/))) return m[1]
  return base
}
export function matchSmartDevice(diskName, devices, distinctDiskKeys) {
  const key = smartDiskKey(diskName)
  const hit = arr(devices).find(x => x?.device && smartDiskKey(x.device) === key)
  if (hit) return hit
  // 命名对不上（macOS APFS 合成卷 disk3 vs 物理盘 disk0、Windows
  // PhysicalDrive0 vs C:）时，仅当全机只有一块盘才兜底，不串盘。
  if (arr(devices).length === 1 && distinctDiskKeys <= 1) return devices[0]
  return null
}
export function mergeExtras(sample, { connections, gpu, smart } = {}) {
  sample.measured = { ports: false, gpu: false, ...(sample.measured || {}) }
  // R06：connections 是数组即已测（空数组=无监听，必须清空旧端口，
  // 不能因 length 0 跳过）；support 明确不支持才标 unsupported，
  // 已恢复支持时清掉旧理由
  if (Array.isArray(connections?.connections) || connections?.support) {
    sample.measured.ports = true
    sample.ports = arr(connections.connections).map(normalizePort).filter(Boolean)
    if (connections.support?.supported === false)
      sample.unsupported.ports = connections.support.reason || ''
    else delete sample.unsupported.ports
  }
  if (gpu) {
    sample.measured.gpu = true
    sample.gpu = {
      supported: gpu.support?.supported !== false && arr(gpu.gpus).length > 0,
      note: gpu.support?.reason || '',
      devices: arr(gpu.gpus).map(g => normalizeSnapshot({ gpu: { devices: [g] } }, {}).gpu.devices[0]),
    }
    if (!sample.gpu.supported && sample.gpu.note) sample.unsupported.gpu = sample.gpu.note
    else delete sample.unsupported.gpu
  }
  if (smart) {
    const devices = arr(smart.devices)
    const distinctDiskKeys = new Set(sample.disks.map(d => smartDiskKey(d.name))).size
    for (const d of sample.disks) {
      const hit = matchSmartDevice(d.name, devices, distinctDiskKeys)
      if (hit) d.smart = { supported: true, device: hit.device || '',
        healthy: hit.healthy ?? null,
        tempC: hit.temperature_celsius ?? null, powerOnHours: hit.power_on_hours ?? null,
        percentageUsed: hit.percentage_used ?? null,
        availableSparePercent: hit.available_spare_percent ?? null,
        mediaErrors: hit.media_errors ?? null,
        reallocatedSectors: hit.reallocated_sectors ?? null,
        pendingSectors: hit.pending_sectors ?? null, note: '' }
      else if (smart.support?.supported === false)
        d.smart = { supported: false, healthy: null, tempC: null, powerOnHours: null,
          note: smart.support.reason || '' }
      else if (devices.length)
        // 有 SMART 设备但没配上这块盘：如实标注，不借别的盘数据
        d.smart = { supported: false, healthy: null, tempC: null, powerOnHours: null,
          note: '未匹配到该磁盘的 SMART 设备' }
    }
    if (smart.support?.supported === false && smart.support.reason)
      sample.unsupported.smart = smart.support.reason
  }
  return sample
}

// monitor_remote_sample -> canonical（metrics 扩展段 + rates 差分）
export function normalizeRemoteSample(raw, source) {
  const m = raw?.metrics || raw
  if (!m) return null
  const rates = raw?.rates || {}
  const perDisk = new Map(arr(rates.per_disk).map(d => [d.name, d]))
  const disks = arr(m.disks).length ? arr(m.disks).map(d => {
    const rate = [...perDisk.values()].find(r => d.filesystem?.includes(r.name))
    return { name: d.filesystem, mount: d.mount_point, fs: '',
      total_kb: d.total_kb, used_kb: d.used_kb, avail_kb: d.available_kb,
      used_percent: d.used_percent,
      read_bytes_per_sec: rate?.read_bytes_per_sec ?? null,
      write_bytes_per_sec: rate?.write_bytes_per_sec ?? null,
      smart: { supported: false, note: '远程 SMART 未采集（需 smartctl 且多需 root）' } }
  }) : [{ mount: '/', total_kb: m.disk_total_kb, used_kb: m.disk_used_kb,
      used_percent: m.disk_used_percent,
      smart: { supported: false, note: '远程 SMART 未采集（需 smartctl 且多需 root）' } }]
  const sample = normalizeSnapshot({
    ts: raw?.sampled_at_ms || Date.now(),
    hostname: m.hostname || source.host, kernel: m.kernel || '',
    uptime_secs: m.uptime_secs, load: [m.load1, m.load5, m.load15],
    cpu: { usage: rates.cpu_percent ?? null, model: m.cpu_model || '',
      logical_cores: m.cpu_cores,
      cores: arr(rates.core_percent).map(v => ({ usage: v })) },
    mem: { total_kb: m.mem_total_kb, available_kb: m.mem_available_kb,
      used_kb: Math.max(0, m.mem_total_kb - m.mem_available_kb),
      free_kb: m.mem_free_kb || null, buffers_kb: m.mem_buffers_kb || null,
      cached_kb: m.mem_cached_kb || null,
      swap_total_kb: m.swap_total_kb,
      swap_used_kb: Math.max(0, m.swap_total_kb - m.swap_free_kb),
      used_percent: m.mem_used_percent },
    disks,
    net: { rx_bps: rates.net_rx_bytes_per_sec ?? null,
      tx_bps: rates.net_tx_bytes_per_sec ?? null,
      rx_total: m.net_rx_bytes, tx_total: m.net_tx_bytes,
      ifaces: arr(m.net_ifaces).map(n => ({ name: n.name,
        rx_total: n.rx_bytes, tx_total: n.tx_bytes })) },
    gpu: { supported: m.gpu_support?.supported !== false && arr(m.gpus).length > 0,
      note: m.gpu_support?.reason || '远程未检测到 nvidia-smi，GPU 指标不可用',
      devices: arr(m.gpus) },
    temps: arr(m.temperatures),
    processes: arr(m.processes),
    ports: arr(m.connections),
    unsupported: arr(m.temperatures).length ? {} : { temp: '远程温度未采集' },
  }, source)
  if (sample && !sample.gpu.devices.length && sample.gpu.note)
    sample.unsupported.gpu = sample.gpu.note
  return sample
}

export async function fetchSnapshot(source) {
  if (!inTauriEnv()) return normalizeSnapshot(mockSnapshot(source), source)
  if (source.kind === 'local') {
    const raw = await invoke('monitor_local_sample',
      { includeProcesses: true, processLimit: 0, sortBy: 'cpu' })
    const sample = normalizeSnapshot(raw, source)
    const [connections, gpu, smart] = await Promise.all([
      extras('local:conn', 3000, () => invoke('monitor_connections')),
      extras('local:gpu', 5000, () => invoke('monitor_gpu')),
      extras('local:smart', 30000, () => invoke('monitor_smart')),
    ])
    return mergeExtras(sample, { connections, gpu, smart })
  }
  if (source.kind === 'ssh') {
    if (!source.raw) throw new Error('missing asset')
    try {
      const raw = await invoke('monitor_remote_sample', { asset: assetArg(source) })
      const sample = normalizeRemoteSample(raw, source)
      const smart = await extras('ssh:smart:' + source.id, 30000,
        () => invoke('monitor_remote_smart', { asset: assetArg(source) }))
      return mergeExtras(sample, { smart })
    } catch (e) {
      const m = await sshMetrics(source.raw) // 旧后端兜底
      const s = normalizeSshMetrics(m, source)
      if (s) return s
      throw e
    }
  }
  // Docker 主机（13）：容器 stats 真聚合，容器作进程行展示
  if (!source.raw) throw new Error('missing asset')
  const [overview, containers] = await Promise.all([
    invoke('monitor_overview', { assets: [assetArg(source)] }),
    invoke('monitor_docker_containers', { asset: assetArg(source) }).catch((e) => {
      throw new Error(String(e?.message || e))
    }),
  ])
  const entry = arr(overview?.entries).find(e => e.kind === 'docker') || arr(overview?.entries)[0]
  if (!entry) throw new Error('Docker 主机无监控数据')
  if (entry.online === false) throw new Error(entry.error || 'Docker 主机离线')
  const snap = normalizeSnapshot({
    ts: entry.updated_at_ms || Date.now(), uptime_secs: entry.uptime_secs,
    load: entry.load1 != null ? [entry.load1] : [],
    cpu: { usage: entry.cpu_percent }, mem: { usage: entry.memory_percent },
    disks: [{ mount: '/', usage: entry.disk_percent }],
    net: { rx_bps: entry.net_rx_bytes_per_sec, tx_bps: entry.net_tx_bytes_per_sec },
    gpu: { supported: false, note: 'Docker 主机未透传 GPU 指标', devices: [] },
    unsupported: { temp: 'Docker 主机口径下不采集温度传感器' },
  }, source)
  snap.processes = arr(containers).map((c) => ({
    pid: 0, containerId: c.id || '', name: c.name || c.id, cpu: c.cpu_percent, mem: c.memory_percent,
    mem_bytes: c.memory_bytes, user: c.state || '', command: c.image || '',
    net_rx_bps: c.net_rx_bps, net_tx_bps: c.net_tx_bps,
    disk_read_bps: c.blk_read_bps, disk_write_bps: c.blk_write_bps,
    error: c.error || null,
  }))
  snap.containers = arr(containers)
  return snap
}

export async function fetchHistory(source, hours) {
  if (!inTauriEnv()) return normalizeHistory(mockHistory(source, hours))
  const toMs = Date.now(), fromMs = toMs - hours * 3600e3
  const hs = historySourceOf(source)
  const [points, events] = await Promise.all([
    invoke('monitor_history_query', { source: hs, fromMs, toMs, maxPoints: 600 }),
    invoke('monitor_history_events', { source: hs, fromMs, toMs }).catch(() => []),
  ])
  return normalizeHistory({ points, events })
}

export async function killProcess(source, pid, { force = false, expectedStartSecs = null } = {}) {
  if (!inTauriEnv()) return mockKill(source, pid)
  if (source.kind === 'local') {
    if (!(await confirmTerminalCommand({ name: $t('本机') }, `kill ${Number(pid)}`))) {
      throw new Error($t('已取消，未执行'))
    }
    return invoke('monitor_process_kill', { pid, force, expectedStartSecs })
  }
  if (source.kind === 'ssh' && source.raw) {
    const r = await sshExec(source.raw, `kill ${Number(pid)}`)
    if (r?.exit_code && r.exit_code !== 0)
      throw new Error((r.stderr || r.stdout || 'kill failed').trim())
    return true
  }
  throw new Error('Docker 主机口径下不支持结束进程')
}

export async function fetchFileHolders(source, path) {
  if (!inTauriEnv()) return mockFileHolders(source, path)
  const report = source.kind === 'ssh' && source.raw
    ? await invoke('monitor_remote_file_holders', { asset: assetArg(source), path })
    : await invoke('monitor_file_holders', { path })
  if (report?.support?.supported === false)
    throw new Error(report.support.reason || '文件占用查询不受支持')
  return arr(report?.holders || report).map(h => ({
    pid: num(h.pid, null), process: String(h.process || h.process_name || h.name || ''),
    user: String(h.user || ''), mode: String(h.mode || h.access || ''),
    fd: h.fd ?? null,
  }))
}

// 采样器：面板/详情打开时启动（事件推送 + 历史落盘），全关时停。
// 启停串行化（MON-04）：开页立刻关页时 start 的 invoke 可能晚于 stop
// 落到后端，订阅残留、采样器常驻。所有启停（含托盘）进同一队列，
// 按调用顺序执行，后发的 stop 必在先发的 start 之后生效。
let samplerOpChain = Promise.resolve()
function enqueueSamplerOp(op) {
  const run = samplerOpChain.then(op, op)
  samplerOpChain = run.catch(() => {})
  return run
}
export function startSampler(intervalMs = 1000, subscriber = 'panel') {
  if (!inTauriEnv()) return Promise.resolve(null)
  return enqueueSamplerOp(async () => {
    let tray = false
    let retention = 7
    try {
      const st = await invoke('monitor_sampler_status')
      tray = !!st?.config?.tray_enabled
      if (st?.config?.retention_days != null) retention = st.config.retention_days
    } catch { /* 状态读不到就直接启动 */ }
    return invoke('monitor_sampler_start', { subscriber, config: {
      interval_ms: intervalMs, include_processes: true, process_limit: 100,
      history_enabled: true, history_interval_ms: 5000, retention_days: retention,
      tray_enabled: tray } })
  })
}
export function stopSampler(subscriber = 'panel') {
  if (!inTauriEnv()) return Promise.resolve(null)
  return enqueueSamplerOp(async () => {
    try { return await invoke('monitor_sampler_stop', { subscriber }) } catch { return null }
  })
}
export async function samplerStatus() {
  if (!inTauriEnv()) return { running: true, mock: true, config: { tray_enabled: false, retention_days: 7, interval_ms: 1000 } }
  return invoke('monitor_sampler_status')
}
export async function historyConfig(retentionDays = null) {
  if (!inTauriEnv()) return { retention_days: 7, mock: true }
  return invoke('monitor_history_config', { enabled: null, retentionDays })
}
export async function historyStats() {
  if (!inTauriEnv()) return { rows: 120960, bytes: 48 * 1024 * 1024, mock: true }
  return invoke('monitor_history_stats')
}
export async function historyPrunePreview(retentionDays) {
  if (!inTauriEnv()) return Math.max(0, 30 - (retentionDays || 7)) * 17280
  return invoke('monitor_history_prune_preview', { retentionDays })
}
export async function historyPrune(retentionDays) {
  if (!inTauriEnv()) return Math.max(0, 30 - (retentionDays || 7)) * 17280 // 浏览器模拟清理
  return invoke('monitor_history_prune', { retentionDays })
}
export async function smartRefresh() {
  if (!inTauriEnv()) return { ok: true, mock: true }
  return invoke('monitor_smart_refresh')
}
export async function capabilities() {
  if (!inTauriEnv()) return { mock: true, cpu: true, memory: true, disk: true, network: true, gpu: true, temps: true, processes: true, ports: true }
  return invoke('monitor_capabilities')
}
export async function processesPage({ search = '', sortBy = 'cpu', limit = 100 } = {}) {
  if (!inTauriEnv()) {
    const all = mockSnapshot({ id: 'local', kind: 'local' }).processes
      .filter(p => !search || p.name.toLowerCase().includes(search.toLowerCase()))
    const key = sortBy === 'mem' ? 'memBytes' : 'cpu'
    all.sort((a, b) => (b[key] || 0) - (a[key] || 0))
    return { total: all.length, truncated: all.length > limit,
      processes: all.slice(0, limit), mock: true }
  }
  return invoke('monitor_processes_page', { search, sortBy, limit })
}
export async function processTree() {
  if (!inTauriEnv()) {
    const procs = mockSnapshot({ id: 'local', kind: 'local' }).processes
    return procs.map((p, i) => ({ ...p, ppid: i === 0 ? 1 : procs[0].pid,
      children: [] }))
  }
  return invoke('monitor_process_tree')
}
export async function setProcessPriority(pid, nice) {
  if (!inTauriEnv()) return { ok: true, mock: true, pid, nice } // 浏览器模拟调整
  return invoke('monitor_process_priority', { pid, nice })
}
export function traySetEnabled(enabled, intervalMs = null) {
  if (!inTauriEnv()) return Promise.resolve(null)
  // 与面板启停同队列（MON-04）：托盘快速开关不被乱序 invoke 残留订阅
  return enqueueSamplerOp(() => invoke('monitor_tray_set_enabled', { enabled, intervalMs }))
}

// ---- 格式化与 heat 分级（组件共用） ----
export function fmtBytes(v, digits = 1) {
  if (v === null || v === undefined || Number.isNaN(v)) return '—'
  const u = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']; let i = 0, n = Math.abs(v)
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++ }
  return (v < 0 ? '-' : '') + n.toFixed(i === 0 ? 0 : digits) + ' ' + u[i]
}
export const fmtRate = (v) => (v === null || v === undefined ? '—' : fmtBytes(v) + '/s')
export const fmtPct = (v, d = 0) => (v === null || v === undefined ? '—' : Number(v).toFixed(d) + '%')
/** 温度只显示整数 °C；无效值返回 null（调用方自行决定隐藏或 —） */
export function fmtTemp(c, withUnit = true) {
  if (c === null || c === undefined || c === '' || Number.isNaN(Number(c))) return null
  const n = Math.round(Number(c))
  return withUnit ? n + '°C' : String(n)
}
export function fmtUptime(secs) {
  if (!secs && secs !== 0) return '—'
  const d = Math.floor(secs / 86400), h = Math.floor(secs % 86400 / 3600), m = Math.floor(secs % 3600 / 60)
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`
}
// heat: 0 正常 / 1 偏高 / 2 严重（Argus 分级着色，阈值可调）
export function heatLevel(pct, warn = 70, crit = 88) {
  if (pct === null || pct === undefined) return -1
  return pct >= crit ? 2 : pct >= warn ? 1 : 0
}
export const HEAT_COLORS = ['#2f7fc4', '#D9930D', '#D84315']
// 指标固定配色（Argus 式全站一致：曲线/圆点/进度条/图例同色）
export const METRIC_COLORS = { cpu: '#2f7fc4', mem: '#7c5cd6', disk: '#d98a1f',
  net: '#2ea36b', gpu: '#d94f7a', temp: '#d9534f' }
export const METRIC_COLORS_DARK = { cpu: '#5aa3dd', mem: '#a58ae0', disk: '#e8a94e',
  net: '#4cc38a', gpu: '#e87ba0', temp: '#e87a74' }
export const metricColor = (key) =>
  (typeof document !== 'undefined' && document.documentElement.dataset.theme === 'dark'
    ? METRIC_COLORS_DARK : METRIC_COLORS)[key] || METRIC_COLORS.cpu
// 表格 heat 底色分级：<1 无 / 1-5 浅 / 5-15 中 / >15 深
export function heatCellClass(pct) {
  if (pct === null || pct === undefined || pct < 1) return 'h0'
  return pct < 5 ? 'h1' : pct < 15 ? 'h2' : 'h3'
}
export const heatColor = (pct, warn, crit) => HEAT_COLORS[Math.max(0, heatLevel(pct, warn, crit))]
export function fmtTime(ts) {
  const d = new Date(ts), p = (n) => String(n).padStart(2, '0')
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}
export function fmtClock(ts) {
  const d = new Date(ts), p = (n) => String(n).padStart(2, '0')
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}
