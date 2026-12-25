// 资源监控适配层测试：字段归一化（snake/camel、kb 换算、ratio）、
// ssh_metrics 差分、历史归一化、heat 分级、格式化、mock 形状。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { normalizeSnapshot, normalizeSshMetrics, normalizeHistory,
  heatLevel, fmtBytes, fmtRate, fmtUptime } from './monitor.js'
import { mockSnapshot, mockHistory } from '../mock/monitor.js'

const src = { id: 'local', kind: 'local', name: '本机', host: '' }

test('normalizeSnapshot: snake_case + kb 换算 + ratio', () => {
  const s = normalizeSnapshot({
    hostname: 'h1', os: 'Debian 12', uptime_secs: 90061,
    cpu: { usage: 42.5, model: 'Xeon', logical_cores: 4, freq_mhz: 2600, temp_c: 61,
      load: [1.2, 0.8, 0.5], cores: [{ usage: 80 }, 20] },
    mem: { total_kb: 16777216, used_kb: 8388608, swap_total_kb: 4194304, swap_used_kb: 0 },
    disks: [{ mount: '/', fs: 'ext4', total_kb: 41943040, used_kb: 20971520,
      read_bps: 1024, smart: { supported: true, healthy: true, temp_c: 40, power_on_hours: 100 } }],
    net: { rx_bps: 2048, tx_bps: 1024, ifaces: [{ name: 'eth0', rx_bytes: 5000, tx_bytes: 3000 }] },
    gpu: { supported: true, devices: [{ name: 'RTX', usage: 55, mem_used: 2e9, mem_total: 8e9, temp_c: 70 }] },
    processes: [{ pid: 10, name: 'node', user: 'deploy', cpu_percent: 12.5, mem_percent: 3.2 }],
    ports: [{ proto: 'tcp', local_addr: '0.0.0.0', local_port: 8080, state: 'LISTEN', pid: 10, process: 'node' }],
  }, src)
  assert.equal(s.cpu.usage, 42.5)
  assert.equal(s.cpu.cores.length, 2)
  assert.equal(s.cpu.cores[1].usage, 20)
  assert.equal(s.mem.total, 16777216 * 1024)
  assert.equal(s.mem.usage, 50)
  assert.equal(s.disks[0].usage, 50)
  assert.equal(s.disks[0].smart.healthy, true)
  assert.equal(s.net.ifaces[0].rxTotal, 5000)
  assert.equal(s.gpu.devices[0].usage, 55)
  assert.equal(s.processes[0].cpu, 12.5)
  assert.equal(s.ports[0].localPort, 8080)
})

test('normalizeSnapshot: GPU 缺失保留标注不假装', () => {
  const s = normalizeSnapshot({ cpu: { usage: 5 }, gpu: { supported: false, note: '无 nvidia-smi' } }, src)
  assert.equal(s.gpu.supported, false)
  assert.equal(s.gpu.devices.length, 0)
  assert.match(s.gpu.note, /nvidia/)
  assert.equal(s.mem.usage, null)
})

test('normalizeSshMetrics: 两次采集差分 CPU 与网速', () => {
  const ssh = { id: 'ssh:1', kind: 'ssh', name: 'srv', host: '10.0.0.1' }
  const base = { load1: 1, load5: 1, load15: 1, mem_total_kb: 1000, mem_available_kb: 400,
    mem_used_percent: 60, swap_total_kb: 0, swap_free_kb: 0, cpu_cores: 4,
    cpu_total_jiffies: 1000, cpu_idle_jiffies: 800, disk_total_kb: 100, disk_used_kb: 50,
    disk_used_percent: 50, uptime_secs: 3600, net_rx_bytes: 1000, net_tx_bytes: 500,
    net_ifaces: [{ name: 'eth0', rx_bytes: 1000, tx_bytes: 500 }],
    processes: [{ pid: 7, user: 'root', cpu_percent: 3, mem_percent: 1, name: 'sshd' }] }
  const first = normalizeSshMetrics(base, ssh)
  assert.equal(first.cpu.usage, null) // 首帧无差分
  const second = normalizeSshMetrics({ ...base, cpu_total_jiffies: 2000, cpu_idle_jiffies: 1300,
    net_rx_bytes: 3000, net_tx_bytes: 1500,
    net_ifaces: [{ name: 'eth0', rx_bytes: 3000, tx_bytes: 1500 }] }, ssh)
  assert.equal(second.cpu.usage, 50)
  assert.ok(second.net.rxBps > 0)
  assert.equal(second.processes[0].name, 'sshd')
  assert.equal(second.gpu.supported, false)
})

test('normalizeHistory: 点位与事件排序', () => {
  const h = normalizeHistory({
    points: [{ ts: 2000, cpu: 90, mem: 80, top: [{ pid: 1, name: 'a', cpu: 50 }] },
             { ts: 1000, cpu: 10, mem: 20 }],
    events: [{ ts: 2000, kind: 'cpu', level: 'warn', message: 'CPU 持续高占用' }],
  })
  assert.equal(h.points[0].ts, 1000)
  assert.equal(h.points[1].top[0].name, 'a')
  assert.equal(h.events.length, 1)
})

test('heat 分级与格式化', () => {
  assert.equal(heatLevel(50), 0); assert.equal(heatLevel(75), 1)
  assert.equal(heatLevel(95), 2); assert.equal(heatLevel(null), -1)
  assert.equal(fmtBytes(1536), '1.5 KB')
  assert.equal(fmtBytes(null), '—')
  assert.equal(fmtRate(2048), '2.0 KB/s')
  assert.equal(fmtUptime(90061), '1d 1h')
})

test('mock: 本机带 GPU/SMART，SSH 标注不支持', () => {
  const local = normalizeSnapshot(mockSnapshot(src), src)
  assert.ok(local.gpu.devices.length >= 1)
  assert.ok(local.disks.some(d => d.smart?.supported))
  assert.ok(local.processes.length >= 10)
  assert.ok(local.ports.some(p => p.state === 'LISTEN'))
  const ssh = normalizeSnapshot(mockSnapshot({ id: 'ssh:9', kind: 'ssh', name: 'srv', host: 'h' }),
    { id: 'ssh:9', kind: 'ssh', name: 'srv', host: 'h' })
  assert.equal(ssh.gpu.devices.length, 0)
  assert.ok(ssh.gpu.note)
  const hist = normalizeHistory(mockHistory(src, 24))
  assert.ok(hist.points.length >= 100)
  assert.ok(hist.points[0].top.length >= 1)
})

import { normalizeRemoteSample } from './monitor.js'
test('normalizeSnapshot: 后端 LocalSample 扁平形状', () => {
  const s = normalizeSnapshot({
    sampled_at_ms: 1735689600000, host_name: 'MacBook-Pro', os_name: 'macOS',
    os_version: '15.2', kernel_version: '24.2.0', cpu_arch: 'arm64', uptime_secs: 86400,
    cpu_usage_percent: 33.3,
    cpu_cores: [{ name: 'CPU 0', usage_percent: 80, frequency_mhz: 3200, brand: 'Apple M3 Pro' },
                { name: 'CPU 1', usage_percent: 10, frequency_mhz: 2000, brand: 'Apple M3 Pro' }],
    physical_core_count: 6, load_average: [1.1, 0.9, 0.7],
    memory: { total_bytes: 32e9, used_bytes: 16e9, available_bytes: 16e9, free_bytes: 2e9,
      used_percent: 50, swap_total_bytes: 4e9, swap_used_bytes: 1e9, swap_used_percent: 25 },
    disks: [{ name: 'disk0', mount_point: '/', file_system: 'APFS', total_bytes: 512e9,
      available_bytes: 170e9, used_bytes: 342e9, used_percent: 66.8,
      read_bytes_per_sec: 5e6, write_bytes_per_sec: 2e6 }],
    networks: [{ name: 'en0', mac_address: 'aa:bb', ip_addresses: ['192.168.1.8'],
      rx_bytes_per_sec: 3e6, tx_bytes_per_sec: 1e6, total_rx_bytes: 9e11, total_tx_bytes: 3e11 }],
    disk_read_bytes_per_sec: 5e6, disk_write_bytes_per_sec: 2e6,
    net_rx_bytes_per_sec: 3e6, net_tx_bytes_per_sec: 1e6,
    temperatures: [{ label: 'CPU', celsius: 61.5, max_celsius: 70, critical_celsius: 100 }],
    temperature_support: { supported: true },
    process_count: 412,
    processes: [{ pid: 99, parent_pid: 1, name: 'node', exe: '/usr/bin/node',
      cmd: ['node', 'server.js'], user: 'deploy', cpu_percent: 120.5,
      memory_bytes: 5e8, memory_percent: 1.6, disk_read_bytes_per_sec: 1024,
      disk_write_bytes_per_sec: 0, status: 'Run', start_time_secs: 1735680000 }],
  }, src)
  assert.equal(s.source.hostname, 'MacBook-Pro')
  assert.equal(s.source.os, 'macOS 15.2')
  assert.equal(s.cpu.usage, 33.3)
  assert.equal(s.cpu.model, 'Apple M3 Pro')
  assert.equal(s.cpu.cores[0].usage, 80)
  assert.equal(s.cpu.tempC, 62)
  assert.equal(s.mem.usage, 50)
  assert.equal(s.disks[0].readBps, 5e6)
  assert.equal(s.net.rxBps, 3e6)
  assert.equal(s.net.ifaces[0].ip, '192.168.1.8')
  assert.equal(s.net.rxTotal, 9e11)
  assert.equal(s.processes[0].cmd, 'node server.js')
  assert.equal(s.processes[0].status, 'running')
  assert.equal(s.processes[0].memBytes, 5e8)
})

test('normalizeRemoteSample: metrics 扩展段 + rates', () => {
  const ssh = { id: 'ssh:5', kind: 'ssh', name: 'srv', host: '10.0.0.5' }
  const s = normalizeRemoteSample({
    source: '5', sampled_at_ms: 1735689600000, has_previous: true,
    metrics: { load1: 0.5, load5: 0.4, load15: 0.3, mem_total_kb: 16384000,
      mem_available_kb: 8192000, mem_used_percent: 50, swap_total_kb: 0, swap_free_kb: 0,
      cpu_cores: 4, cpu_total_jiffies: 100, cpu_idle_jiffies: 50,
      disk_total_kb: 41943040, disk_used_kb: 20971520, disk_used_percent: 50,
      uptime_secs: 90000, net_rx_bytes: 1000, net_tx_bytes: 500,
      net_ifaces: [{ name: 'eth0', rx_bytes: 1000, tx_bytes: 500 }],
      processes: [{ pid: 7, user: 'root', cpu_percent: 3, mem_percent: 1, name: 'sshd',
        ppid: 1, rss_kb: 8192, state: 'S' }],
      hostname: 'vm-1', kernel: '6.6.0', cpu_model: 'Xeon',
      mem_free_kb: 1024000, mem_buffers_kb: 204800, mem_cached_kb: 4096000,
      cores: [], disks: [{ filesystem: '/dev/vda1', mount_point: '/', total_kb: 41943040,
        used_kb: 20971520, available_kb: 20971520, used_percent: 50 }],
      disk_ios: [], temperatures: [{ label: 'cpu_thermal', celsius: 55 }],
      connections: [{ protocol: 'tcp', local_addr: '0.0.0.0', local_port: 22,
        remote_addr: null, remote_port: null, state: 'LISTEN', pid: 7, process_name: 'sshd' }],
      gpus: [], gpu_support: { supported: false, reason: 'no nvidia-smi' },
    },
    rates: { cpu_percent: 42, core_percent: [80, 20, null, 5],
      net_rx_bytes_per_sec: 2048, net_tx_bytes_per_sec: 1024,
      disk_read_bytes_per_sec: 4096, disk_write_bytes_per_sec: 2048,
      per_disk: [{ name: 'vda', read_bytes_per_sec: 4096, write_bytes_per_sec: 2048 }] },
  }, ssh)
  assert.equal(s.cpu.usage, 42)
  assert.equal(s.cpu.cores.length, 4)
  assert.equal(s.cpu.cores[0].usage, 80)
  assert.equal(s.source.hostname, 'vm-1')
  assert.equal(s.disks[0].readBps, 4096)
  assert.equal(s.ports[0].localPort, 22)
  assert.equal(s.processes[0].memBytes, 8192 * 1024)
  assert.equal(s.processes[0].status, 'sleeping')
  assert.equal(s.gpu.supported, false)
  assert.equal(s.temps[0].tempC, 55)
})

test('normalizeHistory: 后端 HistoryPoint/Event 形状', () => {
  const h = normalizeHistory({
    points: [{ source: 'local', ts_ms: 1000, cpu_percent: 90, memory_percent: 80,
      disk_read_bytes_per_sec: 10, disk_write_bytes_per_sec: 5,
      net_rx_bytes_per_sec: 20, net_tx_bytes_per_sec: 8, load1: 2,
      top_processes: [{ pid: 1, name: 'a', cpu_percent: 50, memory_bytes: 123 }] }],
    events: [{ kind: 'cpu', start_ms: 1000, end_ms: 2000, peak: 95, threshold: 85 }],
  })
  assert.equal(h.points[0].cpu, 90)
  assert.equal(h.points[0].top[0].memBytes, 123)
  assert.equal(h.events[0].level, 'critical')
  assert.equal(h.events[0].message, 'CPU 持续高占用')
})

import { normalizePort, mergeExtras, smartDiskKey, forgetMonitorSource } from './monitor.js'
test('MON-01 normalizePort: 状态/协议归一，0 端口记 null', () => {
  const estab = normalizePort({ protocol: 'tcp', local_addr: '10.0.0.2', local_port: 22,
    remote_addr: '10.0.0.9', remote_port: 51234, state: 'ESTAB', pid: 1, process_name: 'sshd' })
  assert.equal(estab.state, 'ESTABLISHED')
  const win = normalizePort({ protocol: 'tcp', local_addr: '0.0.0.0', local_port: 135,
    remote_addr: '0.0.0.0', remote_port: 0, state: 'LISTENING', pid: 2 })
  assert.equal(win.state, 'LISTEN')
  assert.equal(win.remotePort, null)
  const udp6 = normalizePort({ protocol: 'udp6', local_addr: '::', local_port: 53, state: 'UNCONN' })
  assert.equal(udp6.proto, 'udp') // 端口页按 proto==='udp' 筛选不漏 v6
  assert.equal(udp6.v6, true)
})

test('MON-02 SMART 映射: 分区还原整盘，多盘不串，单盘兜底', () => {
  assert.equal(smartDiskKey('/dev/nvme0n1p2'), 'nvme0')
  assert.equal(smartDiskKey('/dev/sda1'), 'sda')
  assert.equal(smartDiskKey('/dev/mmcblk0p1'), 'mmcblk0')
  const smart = { support: { supported: true }, devices: [
    { device: '/dev/sda', healthy: true, temperature_celsius: 38, power_on_hours: 100 },
    { device: '/dev/nvme0', healthy: false, temperature_celsius: 55, percentage_used: 90 },
  ] }
  const sample = { disks: [
    { name: '/dev/sda1', mount: '/' }, { name: '/dev/nvme0n1p1', mount: '/data' },
    { name: '/dev/sdb1', mount: '/backup' }], unsupported: {} }
  mergeExtras(sample, { smart })
  assert.equal(sample.disks[0].smart.tempC, 38)
  assert.equal(sample.disks[1].smart.healthy, false)
  assert.equal(sample.disks[1].smart.percentageUsed, 90)
  // sdb 没有对应 SMART 设备：不借 sda 的（旧子串匹配会误配）
  assert.equal(sample.disks[2].smart.supported, false)
  assert.match(sample.disks[2].smart.note, /未匹配/)
  // 单盘命名对不上（APFS disk3 vs disk0）才兜底
  const mac = { disks: [{ name: 'disk3s1', mount: '/' }], unsupported: {} }
  mergeExtras(mac, { smart: { support: { supported: true },
    devices: [{ device: '/dev/disk0', healthy: true, temperature_celsius: 33 }] } })
  assert.equal(mac.disks[0].smart.tempC, 33)
  // 多盘只有一个 SMART 设备且对不上：不贴给任何一块
  const multi = { disks: [{ name: '/dev/sda1', mount: '/' },
    { name: '/dev/sdb1', mount: '/data' }], unsupported: {} }
  mergeExtras(multi, { smart: { support: { supported: true },
    devices: [{ device: '/dev/nvme0', healthy: true, temperature_celsius: 40 }] } })
  assert.ok(multi.disks.every(d => !d.smart?.supported))
})

test('MON-03 forgetMonitorSource: 差分基线释放后首帧无差分', () => {
  const ssh = { id: 'ssh:forget-me', kind: 'ssh', name: 'srv', host: '10.0.0.7' }
  const base = { load1: 1, load5: 1, load15: 1, mem_total_kb: 1000, mem_available_kb: 400,
    mem_used_percent: 60, swap_total_kb: 0, swap_free_kb: 0, cpu_cores: 4,
    cpu_total_jiffies: 1000, cpu_idle_jiffies: 800, disk_total_kb: 100, disk_used_kb: 50,
    disk_used_percent: 50, uptime_secs: 3600, net_rx_bytes: 1000, net_tx_bytes: 500,
    net_ifaces: [], processes: [] }
  normalizeSshMetrics(base, ssh)
  assert.notEqual(normalizeSshMetrics(
    { ...base, cpu_total_jiffies: 2000, cpu_idle_jiffies: 1300 }, ssh).cpu.usage, null)
  forgetMonitorSource(ssh.id)
  assert.equal(normalizeSshMetrics(
    { ...base, cpu_total_jiffies: 3000, cpu_idle_jiffies: 1800 }, ssh).cpu.usage, null)
})

// R06：已测为空必须清空旧指标；未测（基础帧缺字段）才保留慢指标
import { monitorState, ingest, entryOf, syncSources, refreshSource } from './monitor-store.js'
test('R06 空采样清空 ports/GPU/unsupported，缺字段保留', () => {
  const source = { id: 'r06-test', kind: 'local', name: 't', host: '' }
  const port = { proto: 'tcp', local_addr: '0.0.0.0', local_port: 43210, state: 'LISTEN' }
  const gpu = { supported: true, devices: [{ name: 'RTX', usage: 50 }] }
  ingest(source, normalizeSnapshot({ ports: [port], gpu }, source))
  assert.equal(entryOf(source.id).sample.ports[0].localPort, 43210)
  assert.equal(entryOf(source.id).sample.gpu.devices.length, 1)
  // 基础帧缺 ports/gpu 字段：保留慢指标
  ingest(source, normalizeSnapshot({ cpu: { usage: 10 } }, source))
  assert.equal(entryOf(source.id).sample.ports[0].localPort, 43210)
  assert.equal(entryOf(source.id).sample.gpu.devices.length, 1)
  // 明确测得为空：清空，不再显示旧端口在线
  ingest(source, normalizeSnapshot(
    { ports: [], gpu: { supported: false, note: '无 GPU', devices: [] } }, source))
  assert.deepEqual(entryOf(source.id).sample.ports, [])
  assert.deepEqual(entryOf(source.id).sample.gpu.devices, [])
  assert.equal(entryOf(source.id).sample.unsupported.gpu, '无 GPU')
  delete monitorState.byId[source.id]
})
test('R06 mergeExtras 空连接/GPU 清空并清旧 unsupported 理由', () => {
  const sample = normalizeSnapshot({
    ports: [{ proto: 'tcp', local_port: 43210, state: 'LISTEN' }],
    unsupported: { ports: '旧理由', gpu: '旧 GPU 理由' },
  }, src)
  mergeExtras(sample, {
    connections: { connections: [], support: { supported: true } },
    gpu: { support: { supported: true }, gpus: [] },
  })
  assert.deepEqual(sample.ports, [])
  assert.equal(sample.measured.ports, true)
  assert.equal(sample.measured.gpu, true)
  assert.equal(sample.unsupported.ports, undefined)
  assert.equal(sample.unsupported.gpu, undefined)
})
test('R06 代际：删源/改主机后迟到结果丢弃、不复活 entry', async () => {
  const asset = (host) => ({ id: 'r06', name: 'srv', type: 'SSH', host,
    raw: { kind: 'ssh', id: 'r06', host, port: 22, username: 'root' } })
  syncSources([asset('10.0.0.1')])
  const source = monitorState.sources.find(s => s.id === 'ssh:r06')
  ingest(source, normalizeSnapshot({ cpu: { usage: 5 } }, source))
  assert.ok(entryOf('ssh:r06'))
  // 同 id 改主机：基线清空
  syncSources([asset('10.0.0.2')])
  assert.equal(entryOf('ssh:r06'), null)
  // 在途请求期间删源：迟到结果不复活
  const src2 = monitorState.sources.find(s => s.id === 'ssh:r06')
  const pending = refreshSource(src2, { force: true })
  syncSources([])
  await pending
  assert.equal(entryOf('ssh:r06'), null)
  // 已删源再 refresh 直接拒绝、不建 entry
  assert.equal(await refreshSource(src2, { force: true }), null)
  assert.equal(entryOf('ssh:r06'), null)
})

test('P13 并发预算：多源同时刷新排队不死锁、全部落帧', async () => {
  const assets = Array.from({ length: 10 }, (_, i) => ({
    id: 'budget' + i, name: 'srv' + i, type: 'SSH', host: '10.0.1.' + i,
    raw: { kind: 'ssh', id: 'budget' + i, host: '10.0.1.' + i, port: 22, username: 'root' },
  }))
  syncSources(assets)
  const sources = monitorState.sources.filter(s => s.kind === 'ssh')
  assert.equal(sources.length, 10)
  const results = await Promise.all(sources.map(s => refreshSource(s)))
  assert.ok(results.every(r => r && r.cpu), '排队刷新最终全部完成')
  assert.ok(sources.every(s => entryOf(s.id)?.status === 'ok'))
  assert.ok(sources.every(s => !entryOf(s.id)?.fetching), 'fetching 标记全部释放')
  syncSources([])
})
