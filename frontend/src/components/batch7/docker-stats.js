// DockerView stats 解析：CPU% 按官方公式，内存扣 page cache
// （由 DockerView.vue 内联拆出，纯函数）。
export function parseStats(s) {
  const cpu = s?.cpu_stats || {}, pre = s?.precpu_stats || {}
  const cpuDelta = (cpu.cpu_usage?.total_usage || 0) - (pre.cpu_usage?.total_usage || 0)
  const sysDelta = (cpu.system_cpu_usage || 0) - (pre.system_cpu_usage || 0)
  const cpus = cpu.online_cpus || cpu.cpu_usage?.percpu_usage?.length || 1
  const cpuPct = sysDelta > 0 && cpuDelta > 0 ? +(cpuDelta / sysDelta * cpus * 100).toFixed(2) : 0
  const mem = s?.memory_stats || {}
  const cache = mem.stats?.inactive_file ?? mem.stats?.cache ?? 0
  const memUsed = Math.max(0, (mem.usage || 0) - cache)
  const memLimit = mem.limit || 0
  const memPct = memLimit ? +(memUsed / memLimit * 100).toFixed(2) : 0
  let netRx = 0, netTx = 0
  Object.values(s?.networks || {}).forEach(n => { netRx += n.rx_bytes || 0; netTx += n.tx_bytes || 0 })
  let blkRead = 0, blkWrite = 0
  ;(s?.blkio_stats?.io_service_bytes_recursive || []).forEach(e => {
    if (/^read$/i.test(e.op)) blkRead += e.value || 0
    else if (/^write$/i.test(e.op)) blkWrite += e.value || 0
  })
  return { cpuPct, memUsed, memLimit, memPct, netRx, netTx, blkRead, blkWrite }
}
