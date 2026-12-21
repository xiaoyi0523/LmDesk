// 资源监控模拟数据：浏览器预览（非 Tauri）时兜底，形状与 api/monitor.js
// 归一化后的 canonical sample 一致。每个数据源一份随机游走状态，
// 每次调用推进一帧，曲线/进程/端口随之变化；本机带 GPU/SMART，
// SSH 源演示「不支持时标注」，Docker 源演示容器主机口径。
const GB = 1024 ** 3, MB = 1024 ** 2
function rng(seed) { let s = seed >>> 0; return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 4294967296) }
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v))
const walk = (r, v, step, lo, hi) => clamp(v + (r() - 0.5) * 2 * step + (lo + hi) / 2 * 0.004 - v * 0.004, lo, hi)

const PROC_POOL = [
  ['LmDesk', 'yangxiaoyi'], ['Google Chrome', 'yangxiaoyi'], ['Code', 'yangxiaoyi'],
  ['node', 'yangxiaoyi'], ['mysqld', '_mysql'], ['redis-server', 'yangxiaoyi'],
  ['Docker Desktop', 'yangxiaoyi'], ['WindowServer', 'root'], ['kernel_task', 'root'],
  ['WeChat', 'yangxiaoyi'], ['Spotify', 'yangxiaoyi'], ['Finder', 'yangxiaoyi'],
  ['nginx', 'www'], ['postgres', 'postgres'], ['java', 'deploy'], ['python3', 'deploy'],
  ['sshd', 'root'], ['systemd', 'root'], ['containerd', 'root'], ['dockerd', 'root'],
  ['mds_stores', 'root'], ['cloudd', 'yangxiaoyi'], ['QQ', 'yangxiaoyi'], ['Telegram', 'yangxiaoyi'],
  ['rust-analyzer', 'yangxiaoyi'], ['vite', 'yangxiaoyi'], ['cargo', 'yangxiaoyi'], ['gopls', 'yangxiaoyi'],
]
const PORT_POOL = [
  ['tcp', '0.0.0.0', 22, 'LISTEN', 'sshd'], ['tcp', '127.0.0.1', 3306, 'LISTEN', 'mysqld'],
  ['tcp', '127.0.0.1', 6379, 'LISTEN', 'redis-server'], ['tcp', '0.0.0.0', 8080, 'LISTEN', 'node'],
  ['tcp', '0.0.0.0', 80, 'LISTEN', 'nginx'], ['tcp', '0.0.0.0', 443, 'LISTEN', 'nginx'],
  ['tcp', '127.0.0.1', 5432, 'LISTEN', 'postgres'], ['tcp', '0.0.0.0', 2375, 'LISTEN', 'dockerd'],
  ['tcp', '192.168.1.20', 22, 'ESTABLISHED', 'sshd'], ['tcp', '192.168.1.8', 5173, 'ESTABLISHED', 'vite'],
  ['tcp', '127.0.0.1', 18767, 'LISTEN', 'vite'], ['udp', '0.0.0.0', 5353, '', 'mDNSResponder'],
  ['udp', '0.0.0.0', 68, '', 'configd'], ['tcp', '127.0.0.1', 9229, 'LISTEN', 'node'],
  ['tcp', '0.0.0.0', 9000, 'LISTEN', 'java'], ['tcp', '192.168.1.8', 443, 'ESTABLISHED', 'Google Chrome'],
  ['tcp', '192.168.1.8', 443, 'TIME_WAIT', 'Google Chrome'], ['udp', '192.168.1.8', 123, '', 'timed'],
]

function makeState(source) {
  const kind = source.kind
  const r = rng([...String(source.id)].reduce((a, c) => a + c.charCodeAt(0) * 131, 7))
  const cores = kind === 'local' ? 10 : kind === 'docker' ? 4 : 4
  // 稳定 pid + 真实父子链，进程树视图才能缩进（原先 ppid=320 找不到父进程，看起来像没切换）
  const n = kind === 'local' ? 26 : 18
  const procs = PROC_POOL.slice(0, n).map(([name, user], i) => {
    const pid = 1000 + i
    let ppid = 0
    if (i === 0) ppid = 0
    else if (i <= 4) ppid = 1000
    else if (i <= 10) ppid = 1001
    else if (i <= 16) ppid = 1002
    else ppid = 1000 + (1 + (i % 4))
    return {
      pid, ppid, name, user, cpu: +(r() * (i < 4 ? 26 : 6)).toFixed(1),
      memBytes: Math.round((40 + r() * (i < 5 ? 1600 : 320)) * MB),
      diskReadBps: Math.round(r() * 4 * MB), diskWriteBps: Math.round(r() * 2 * MB),
      status: r() > 0.85 ? 'sleeping' : 'running', threads: 2 + Math.floor(r() * 60),
      cmd: name === 'node' ? 'node server/index.js --port 8080' : name,
    }
  })
  return {
    r, cores, procs, killed: new Set(),
    cpu: 18 + r() * 30, memPct: 52 + r() * 22,
    coreLoad: Array.from({ length: cores }, () => 8 + r() * 55),
    rx: (2 + r() * 14) * MB, tx: (1 + r() * 7) * MB,
    diskR: r() * 38 * MB, diskW: r() * 22 * MB, gpu: 12 + r() * 40,
    rxTotal: 812 * GB, txTotal: 296 * GB, uptime: 86400 * (2 + Math.floor(r() * 20)) + 3720,
    temp: 52 + r() * 14,
  }
}
const states = new Map()
const stateOf = (source) => {
  if (!states.has(source.id)) states.set(source.id, makeState(source))
  return states.get(source.id)
}

export function mockSnapshot(source) {
  const s = stateOf(source), r = s.r, kind = source.kind
  s.cpu = walk(r, s.cpu, 7, 3, 94); s.memPct = walk(r, s.memPct, 1.6, 30, 93)
  s.coreLoad = s.coreLoad.map((v, i) => walk(r, v, 13, 1, 99) * (i < 2 ? 1.12 : 0.92))
  s.rx = walk(r, s.rx, 5 * MB, 0.1 * MB, 68 * MB); s.tx = walk(r, s.tx, 2.6 * MB, 0.05 * MB, 34 * MB)
  s.diskR = walk(r, s.diskR, 11 * MB, 0, 210 * MB); s.diskW = walk(r, s.diskW, 7 * MB, 0, 140 * MB)
  s.gpu = walk(r, s.gpu, 9, 2, 96); s.temp = walk(r, s.temp, 1.4, 42, 88)
  s.rxTotal += s.rx; s.txTotal += s.tx; s.uptime += 1
  for (const p of s.procs) {
    p.cpu = +walk(r, p.cpu, 2.6, 0, 68).toFixed(1)
    p.diskReadBps = Math.round(walk(r, p.diskReadBps, 0.8 * MB, 0, 26 * MB))
    p.diskWriteBps = Math.round(walk(r, p.diskWriteBps, 0.5 * MB, 0, 16 * MB))
  }
  const memTotal = (kind === 'local' ? 32 : 16) * GB
  const memUsed = memTotal * s.memPct / 100
  const local = kind === 'local', docker = kind === 'docker'
  return {
    ts: Date.now(), mock: true,
    source: {
      kind, name: source.name, host: source.host || '',
      hostname: local ? 'MacBook-Pro.local' : docker ? 'docker-host' : 'VM-0-4-opencloudos',
      os: local ? 'macOS 15.2' : docker ? 'Debian 12 (Docker 主机)' : 'OpenCloudOS 9.6',
      kernel: local ? 'Darwin 24.2.0' : '6.6.36-1.oc9', arch: local ? 'arm64' : 'x86_64',
      uptimeSecs: s.uptime,
    },
    cpu: {
      usage: +s.cpu.toFixed(1),
      model: local ? 'Apple M3 Pro' : 'Intel Xeon Platinum 8375C',
      physicalCores: local ? 6 : 4, logicalCores: s.cores,
      freqMhz: Math.round(walk(r, local ? 3200 : 2600, 160, 1400, 4200)),
      tempC: docker ? null : +s.temp.toFixed(0),
      load: [+(s.cpu / 22).toFixed(2), +(s.cpu / 26).toFixed(2), +(s.cpu / 31).toFixed(2)],
      processes: 412, threads: 2680,
      cores: s.coreLoad.map((v, i) => ({
        usage: +clamp(v, 0, 100).toFixed(0),
        freqMhz: Math.round(1800 + v * 16),
        kind: local ? (i < 6 ? 'P' : 'E') : '',
      })),
    },
    mem: {
      total: memTotal, used: memUsed, available: memTotal - memUsed,
      free: memTotal * 0.08, cached: memTotal * 0.16, buffers: memTotal * 0.02,
      swapTotal: 4 * GB, swapUsed: 4 * GB * clamp((s.memPct - 55) / 60, 0, 0.8),
      usage: +s.memPct.toFixed(1),
    },
    disks: local ? [
      { name: 'disk0s1', mount: '/', fs: 'APFS', total: 512 * GB, used: 341 * GB, avail: 171 * GB, usage: 66.6, readBps: s.diskR, writeBps: s.diskW, activePct: clamp(s.diskR / MB, 0, 96),
        smart: { supported: true, healthy: true, tempC: 41, powerOnHours: 5210, note: '' } },
      { name: 'disk2s1', mount: '/Volumes/Data', fs: 'APFS', total: 1024 * GB, used: 812 * GB, avail: 212 * GB, usage: 79.3, readBps: s.diskR * 0.3, writeBps: s.diskW * 0.5, activePct: 18,
        smart: { supported: false, healthy: null, tempC: null, powerOnHours: null, note: '外置盘经 USB 桥接，SMART 不可读' } },
    ] : [
      { name: '/dev/vda1', mount: '/', fs: 'ext4', total: 40 * GB, used: 27.4 * GB, avail: 12.6 * GB, usage: 68.5, readBps: s.diskR, writeBps: s.diskW, activePct: clamp(s.diskW / MB, 0, 92),
        smart: { supported: false, healthy: null, tempC: null, powerOnHours: null, note: '云盘无 SMART 接口（需 smartctl 且多需 root）' } },
      { name: '/dev/vdb1', mount: '/data', fs: 'xfs', total: 100 * GB, used: 46 * GB, avail: 54 * GB, usage: 46, readBps: s.diskR * 0.6, writeBps: s.diskW * 0.4, activePct: 12,
        smart: { supported: false, healthy: null, tempC: null, powerOnHours: null, note: '云盘无 SMART 接口（需 smartctl 且多需 root）' } },
    ],
    net: {
      rxBps: s.rx, txBps: s.tx, rxTotal: s.rxTotal, txTotal: s.txTotal,
      ifaces: [
        { name: local ? 'en0' : 'eth0', rxBps: s.rx, txBps: s.tx, rxTotal: s.rxTotal, txTotal: s.txTotal, ip: local ? '192.168.1.8' : source.host || '10.0.0.8', mac: '8c:85:90:12:34:56' },
        { name: 'lo', rxBps: 0.4 * MB, txBps: 0.4 * MB, rxTotal: 18 * GB, txTotal: 18 * GB, ip: '127.0.0.1', mac: '' },
      ],
    },
    gpu: local
      ? { supported: true, note: '', devices: [{ name: 'Apple M3 Pro GPU (18 核)', usage: +s.gpu.toFixed(0), memUsed: 5.2 * GB, memTotal: 32 * GB, tempC: Math.round(s.temp + 4), powerW: +(6 + s.gpu / 6).toFixed(1) }] }
      : { supported: false, note: docker ? 'Docker 主机未透传 GPU 指标' : '远程未检测到 nvidia-smi，GPU 指标不可用', devices: [] },
    temps: docker ? [] : [
      { label: 'CPU', tempC: Math.round(s.temp) },
      { label: local ? 'GPU' : '主板', tempC: Math.round(s.temp - 6) },
      { label: local ? 'SSD' : 'NVMe', tempC: 41 },
    ],
    processes: s.procs.filter(p => !s.killed.has(p.pid)).map(p => ({
      ...p, memPct: +(p.memBytes / memTotal * 100).toFixed(1), startedAt: Date.now() - 3600e3 * (1 + (p.pid % 30)),
    })),
    ports: PORT_POOL.map(([proto, localAddr, localPort, state, process], i) => ({
      proto, localAddr, localPort, state, process,
      remoteAddr: state === 'ESTABLISHED' ? '203.0.113.9' : state === 'TIME_WAIT' ? '198.51.100.4' : '',
      remotePort: state === 'ESTABLISHED' || state === 'TIME_WAIT' ? 443 : null,
      pid: 400 + i * 211,
    })),
    unsupported: docker
      ? { temp: 'Docker 主机口径下不采集温度传感器' }
      : local ? {} : { gpu: '远程未检测到 nvidia-smi，GPU 指标不可用', smart: '云盘无 SMART 接口（需 smartctl 且多需 root）' },
  }
}

export function mockHistory(source, hours = 24) {
  const r = rng(991 + hours * 17 + String(source.id).length)
  const points = [], n = 180, now = Date.now(), span = hours * 3600e3
  let cpu = 26, mem = 58, net = 6 * MB, disk = 9 * MB, gpu = 22
  const names = ['node', 'mysqld', 'LmDesk', 'Google Chrome', 'nginx', 'redis-server', 'java', 'postgres']
  for (let i = 0; i < n; i++) {
    const wave = Math.sin(i / 17) * 14 + Math.sin(i / 5.3) * 6
    cpu = clamp(walk(r, cpu, 4.5, 4, 97) + wave * 0.14, 2, 99)
    mem = clamp(walk(r, mem, 1.1, 34, 94), 20, 98)
    net = walk(r, net, 2.4 * MB, 0.2 * MB, 72 * MB)
    disk = walk(r, disk, 4 * MB, 0, 180 * MB)
    gpu = clamp(walk(r, gpu, 5, 2, 95), 0, 99)
    points.push({
      ts: now - span + span * i / (n - 1),
      cpu: +cpu.toFixed(1), mem: +mem.toFixed(1), gpu: +gpu.toFixed(1),
      netRx: net, netTx: net * 0.45, diskRead: disk, diskWrite: disk * 0.6,
      top: names.slice(0, 5).map((name, k) => ({
        pid: 900 + k * 313, name,
        cpu: +clamp(cpu / (k + 1.6) + r() * 3, 0.2, 80).toFixed(1),
        memBytes: Math.round((180 + r() * 1400 / (k + 1)) * MB),
      })),
    })
  }
  const events = points.filter(p => p.cpu > 82).slice(0, 6).map(p => ({
    ts: p.ts, kind: 'cpu', level: p.cpu > 92 ? 'critical' : 'warn',
    message: 'CPU 持续高占用',
  })).concat(points.filter(p => p.mem > 86).slice(0, 3).map(p => ({
    ts: p.ts, kind: 'mem', level: 'warn', message: '内存持续高占用',
  }))).sort((a, b) => b.ts - a.ts)
  return { points, events, mock: true }
}

export function mockKill(source, pid) {
  stateOf(source).killed.add(Number(pid))
  return true
}

export function mockFileHolders(source, path) {
  const s = stateOf(source)
  if (!String(path || '').trim()) return []
  return s.procs.slice(0, 3).map((p, i) => ({
    pid: p.pid, process: p.name, user: p.user,
    mode: i === 0 ? '读写' : '只读', fd: 12 + i * 7,
  }))
}
