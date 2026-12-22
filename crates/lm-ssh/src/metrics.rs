//! 服务器监控命令与解析（资源监控一期远程扩展 + 二期连接 + 三期 GPU/SMART/文件占用）。
//!
//! 一条分段命令采集（[`METRICS_COMMAND`]）：load/mem/cpu 总+每核/磁盘
//! 多分区/磁盘 IO/uptime/网络/进程 Top50/温度/连接/GPU，解析器逐段
//! 容错——缺段对应字段为空，指标缺失逐项标注不假装。

use super::*;

/// 分段标记前缀 LM_。每段命令都带 `2>/dev/null`/`|| true` 容错：
/// 某段在目标机上不可用（如无 ss、无 thermal）不拖垮整次采集。
pub const METRICS_COMMAND: &str = "echo LM_HOST; hostname 2>/dev/null; uname -sr 2>/dev/null; \
echo LM_LOAD; cat /proc/loadavg 2>/dev/null; \
echo LM_MEM; grep -E '^(MemTotal|MemAvailable|MemFree|Buffers|Cached|SwapTotal|SwapFree):' /proc/meminfo 2>/dev/null; \
echo LM_CPU; grep -c ^processor /proc/cpuinfo 2>/dev/null; grep '^cpu ' /proc/stat 2>/dev/null; grep -m1 'model name' /proc/cpuinfo 2>/dev/null; \
echo LM_CORES; grep -E '^cpu[0-9]+ ' /proc/stat 2>/dev/null; \
echo LM_DISK; df -kP / 2>/dev/null | tail -n 1; \
echo LM_DISKS; df -kP 2>/dev/null | tail -n +2 | head -n 64; \
echo LM_DISKIO; cat /proc/diskstats 2>/dev/null | head -n 64; \
echo LM_UPTIME; cat /proc/uptime 2>/dev/null; \
echo LM_NET; cat /proc/net/dev 2>/dev/null; \
echo LM_TEMP; for z in /sys/class/thermal/thermal_zone*; do [ -r \"$z/temp\" ] && echo \"$(basename $z) $(cat $z/type 2>/dev/null) $(cat $z/temp 2>/dev/null)\"; done; \
echo LM_CONN; (ss -tunap 2>/dev/null || netstat -tunap 2>/dev/null) | head -n 201; \
echo LM_GPU; command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits 2>/dev/null; command -v rocm-smi >/dev/null 2>&1 && echo LM_GPU_ROCM && rocm-smi --showuse --showmeminfo vram --showtemp --showpower --showproductname --json 2>/dev/null; echo LM_GPU_SYSFS; for d in /sys/class/drm/card*/device; do [ -r \"$d/gpu_busy_percent\" ] && echo \"$(cat $d/vendor 2>/dev/null) $(cat $d/gpu_busy_percent 2>/dev/null) $(cat $d/mem_info_vram_used 2>/dev/null) $(cat $d/mem_info_vram_total 2>/dev/null)\"; done; \
echo LM_PROC; ps -eo pid,ppid,user,pcpu,pmem,rss,stat,comm --sort=-pcpu 2>/dev/null | head -n 51";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerMetrics {
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub mem_used_percent: f64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub cpu_cores: u32,
    /// 自开机累计 CPU 时间片（user+nice+system+idle+...），两次采集差分可算使用率。
    pub cpu_total_jiffies: u64,
    pub cpu_idle_jiffies: u64,
    pub disk_total_kb: u64,
    pub disk_used_kb: u64,
    pub disk_used_percent: f64,
    pub uptime_secs: f64,
    /// 非 lo 网卡累计接收字节（两次采集差分算下载速率）。
    #[serde(default)]
    pub net_rx_bytes: u64,
    /// 非 lo 网卡累计发送字节（两次采集差分算上传速率）。
    #[serde(default)]
    pub net_tx_bytes: u64,
    #[serde(default)]
    pub net_ifaces: Vec<NetIface>,
    /// CPU 占用最高的进程（Top 50，ps 输出解析）。
    #[serde(default)]
    pub processes: Vec<ProcInfo>,
    // ---- 资源监控扩展字段（旧数据反序列化靠 default）----
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub kernel: Option<String>,
    #[serde(default)]
    pub cpu_model: Option<String>,
    #[serde(default)]
    pub mem_free_kb: u64,
    #[serde(default)]
    pub mem_buffers_kb: u64,
    #[serde(default)]
    pub mem_cached_kb: u64,
    /// 每核累计时间片（差分算每核使用率，见 core_usage_percent）
    #[serde(default)]
    pub cores: Vec<CoreJiffies>,
    /// 多分区容量（df -kP 全量）
    #[serde(default)]
    pub disks: Vec<RemoteDisk>,
    /// 每盘累计 IO（/proc/diskstats，差分算速率）
    #[serde(default)]
    pub disk_ios: Vec<RemoteDiskIo>,
    /// 温度传感器（/sys/class/thermal，无则空）
    #[serde(default)]
    pub temperatures: Vec<RemoteTemperature>,
    /// 连接列表（ss/netstat，上限 200 条；无权限时进程列可能缺失）
    #[serde(default)]
    pub connections: Vec<lm_monitor::ConnectionInfo>,
    /// GPU（远程 nvidia-smi，有才有；无卡为 None 且 gpu_support 说明）
    #[serde(default)]
    pub gpus: Vec<lm_monitor::GpuInfo>,
    #[serde(default)]
    pub gpu_support: lm_monitor::Support,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NetIface {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcInfo {
    pub pid: u32,
    pub user: String,
    pub cpu_percent: f64,
    pub mem_percent: f64,
    pub name: String,
    #[serde(default)]
    pub ppid: Option<u32>,
    /// 常驻内存 KB（ps rss）
    #[serde(default)]
    pub rss_kb: u64,
    /// 进程状态码（R/S/D/Z/T...，ps stat 首字符）
    #[serde(default)]
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CoreJiffies {
    pub name: String,
    pub total: u64,
    pub idle: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteDisk {
    pub filesystem: String,
    pub mount_point: String,
    pub total_kb: u64,
    pub used_kb: u64,
    pub available_kb: u64,
    pub used_percent: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteDiskIo {
    pub name: String,
    pub reads: u64,
    pub writes: u64,
    /// 累计读写字节（扇区数 × 512）
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub io_time_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteTemperature {
    pub label: String,
    pub celsius: f64,
}

/// 解析 [`METRICS_COMMAND`] 的分段输出。缺段时对应字段为 0/空；
/// 完全无有效段报错。兼容旧版命令输出（无扩展段）。
pub fn parse_metrics(output: &str) -> Result<ServerMetrics> {
    let mut m = ServerMetrics::default();
    let mut section = "";
    let mut seen_any = false;
    let mut conn_lines: Vec<&str> = Vec::new();
    let mut gpu_lines: Vec<&str> = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        match line {
            "LM_HOST" | "LM_LOAD" | "LM_MEM" | "LM_CPU" | "LM_CORES" | "LM_DISK"
            | "LM_DISKS" | "LM_DISKIO" | "LM_UPTIME" | "LM_NET" | "LM_TEMP" | "LM_CONN"
            | "LM_GPU" | "LM_GPU_ROCM" | "LM_GPU_SYSFS" | "LM_PROC" => {
                section = line;
                continue;
            }
            "" => continue,
            _ => {}
        }
        match section {
            "LM_HOST" => {
                if m.hostname.is_none() {
                    m.hostname = Some(line.to_string());
                } else if m.kernel.is_none() {
                    m.kernel = Some(line.to_string());
                }
                seen_any = true;
            }
            "LM_LOAD" => {
                let mut it = line.split_whitespace();
                if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
                    m.load1 = a.parse().unwrap_or(0.0);
                    m.load5 = b.parse().unwrap_or(0.0);
                    m.load15 = c.parse().unwrap_or(0.0);
                    seen_any = true;
                }
            }
            "LM_MEM" => {
                // 形如 "MemTotal:       16384000 kB"
                if let Some((key, rest)) = line.split_once(':') {
                    let val: u64 = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    match key {
                        "MemTotal" => m.mem_total_kb = val,
                        "MemAvailable" => m.mem_available_kb = val,
                        "MemFree" => m.mem_free_kb = val,
                        "Buffers" => m.mem_buffers_kb = val,
                        "Cached" => m.mem_cached_kb = val,
                        "SwapTotal" => m.swap_total_kb = val,
                        "SwapFree" => m.swap_free_kb = val,
                        _ => {}
                    }
                    seen_any = true;
                }
            }
            "LM_CPU" => {
                if let Ok(n) = line.parse::<u32>() {
                    m.cpu_cores = n;
                    seen_any = true;
                } else if let Some(rest) = line.strip_prefix("cpu ") {
                    let vals: Vec<u64> = rest
                        .split_whitespace()
                        .filter_map(|v| v.parse().ok())
                        .collect();
                    if vals.len() >= 4 {
                        m.cpu_total_jiffies = vals.iter().sum();
                        m.cpu_idle_jiffies = vals[3] + vals.get(4).copied().unwrap_or(0);
                        seen_any = true;
                    }
                } else if let Some((_, model)) = line.split_once(':') {
                    let model = model.trim();
                    if !model.is_empty() {
                        m.cpu_model = Some(model.to_string());
                    }
                }
            }
            "LM_CORES" => {
                let mut it = line.split_whitespace();
                if let Some(name) = it.next() {
                    if name.starts_with("cpu") && name.len() > 3 {
                        let vals: Vec<u64> =
                            it.filter_map(|v| v.parse().ok()).collect();
                        if vals.len() >= 4 {
                            m.cores.push(CoreJiffies {
                                name: name.to_string(),
                                total: vals.iter().sum(),
                                idle: vals[3] + vals.get(4).copied().unwrap_or(0),
                            });
                            seen_any = true;
                        }
                    }
                }
            }
            "LM_DISK" => {
                // df -kP: Filesystem 1024-blocks Used Available Capacity Mounted
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 5 {
                    m.disk_total_kb = cols[1].parse().unwrap_or(0);
                    m.disk_used_kb = cols[2].parse().unwrap_or(0);
                    m.disk_used_percent = cols[4].trim_end_matches('%').parse().unwrap_or(0.0);
                    seen_any = true;
                }
            }
            "LM_DISKS" => {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 6 {
                    if let (Ok(total), Ok(used), Ok(avail)) = (
                        cols[1].parse::<u64>(),
                        cols[2].parse::<u64>(),
                        cols[3].parse::<u64>(),
                    ) {
                        m.disks.push(RemoteDisk {
                            filesystem: cols[0].to_string(),
                            mount_point: cols[5..].join(" "),
                            total_kb: total,
                            used_kb: used,
                            available_kb: avail,
                            used_percent: cols[4]
                                .trim_end_matches('%')
                                .parse()
                                .unwrap_or(0.0),
                        });
                        seen_any = true;
                    }
                }
            }
            "LM_DISKIO" => {
                // /proc/diskstats: major minor name reads merges sectors_read
                // time_reading writes merges sectors_written time_writing
                // ios_in_progress time_doing_io weighted_time
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 14 {
                    let num = |i: usize| cols[i].parse::<u64>().unwrap_or(0);
                    m.disk_ios.push(RemoteDiskIo {
                        name: cols[2].to_string(),
                        reads: num(3),
                        writes: num(7),
                        read_bytes: num(5) * 512,
                        write_bytes: num(9) * 512,
                        io_time_ms: num(12),
                    });
                    seen_any = true;
                }
            }
            "LM_NET" => {
                // /proc/net/dev: iface: rx_bytes rx_packets ... tx_bytes(第9列) ...
                if let Some((name, rest)) = line.split_once(':') {
                    let cols: Vec<u64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                    if cols.len() >= 9 {
                        let name = name.trim().to_string();
                        if name != "lo" {
                            m.net_rx_bytes += cols[0];
                            m.net_tx_bytes += cols[8];
                        }
                        m.net_ifaces.push(NetIface { name, rx_bytes: cols[0], tx_bytes: cols[8] });
                        seen_any = true;
                    }
                }
            }
            "LM_TEMP" => {
                // "thermal_zone0 x86_pkg_temp 45000"（毫摄氏度）
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 3 {
                    if let Ok(milli) = cols[cols.len() - 1].parse::<f64>() {
                        m.temperatures.push(RemoteTemperature {
                            label: cols[1..cols.len() - 1].join(" "),
                            celsius: milli / 1000.0,
                        });
                        seen_any = true;
                    }
                }
            }
            "LM_CONN" => conn_lines.push(line),
            "LM_GPU" | "LM_GPU_ROCM" | "LM_GPU_SYSFS" => {
                if gpu_lines.is_empty() && section != "LM_GPU" {
                    gpu_lines.push("LM_GPU");
                }
                if section != "LM_GPU" { gpu_lines.push(section); }
                gpu_lines.push(line);
            }
            "LM_PROC" => {
                let t: Vec<&str> = line.split_whitespace().collect();
                // 新格式: pid ppid user pcpu pmem rss stat comm...
                // 旧格式: pid user pcpu pmem comm...
                let is_new = t.len() >= 8
                    && t[0].parse::<u32>().is_ok()
                    && t[1].parse::<u32>().is_ok()
                    && t[3].parse::<f64>().is_ok()
                    && t[5].parse::<u64>().is_ok();
                if is_new {
                    m.processes.push(ProcInfo {
                        pid: t[0].parse().unwrap_or(0),
                        ppid: t[1].parse().ok(),
                        user: t[2].to_string(),
                        cpu_percent: t[3].parse().unwrap_or(0.0),
                        mem_percent: t[4].parse().unwrap_or(0.0),
                        rss_kb: t[5].parse().unwrap_or(0),
                        state: t[6].chars().next().map(|c| c.to_string()).unwrap_or_default(),
                        name: t[7..].join(" "),
                    });
                    seen_any = true;
                } else if t.len() >= 5 {
                    if let Ok(pid) = t[0].parse::<u32>() {
                        m.processes.push(ProcInfo {
                            pid,
                            user: t[1].to_string(),
                            cpu_percent: t[2].parse().unwrap_or(0.0),
                            mem_percent: t[3].parse().unwrap_or(0.0),
                            name: t[4..].join(" "),
                            ..Default::default()
                        });
                        seen_any = true;
                    }
                }
            }
            "LM_UPTIME" => {
                if let Some(v) = line.split_whitespace().next() {
                    m.uptime_secs = v.parse().unwrap_or(0.0);
                    seen_any = true;
                }
            }
            _ => {}
        }
    }
    if !conn_lines.is_empty() {
        let text = conn_lines.join("\n");
        let mut conns = lm_monitor::parse_ss(&text);
        if conns.is_empty() {
            conns = lm_monitor::parse_netstat(&text);
        }
        m.connections = conns;
    }
    if !gpu_lines.is_empty() {
        let report = parse_gpu_sections(&format!("LM_GPU\n{}", gpu_lines.join("\n")));
        m.gpus = report.gpus;
        m.gpu_support = report.support;
    } else {
        m.gpu_support = lm_monitor::Support::no(
            "远程未检测到 GPU 指标（nvidia-smi/rocm-smi/intel_gpu_top/amdgpu sysfs 均无数据）");
    }
    if !seen_any {
        return Err(SshError::Channel("监控输出无法解析（无有效分段）".into()));
    }
    if m.mem_total_kb > 0 {
        let used = m.mem_total_kb.saturating_sub(m.mem_available_kb);
        m.mem_used_percent = used as f64 * 100.0 / m.mem_total_kb as f64;
    }
    if m.cpu_cores == 0 && !m.cores.is_empty() {
        m.cpu_cores = m.cores.len() as u32;
    }
    Ok(m)
}

/// 两次采集间的 CPU 使用率百分比。
pub fn cpu_usage_percent(prev: &ServerMetrics, cur: &ServerMetrics) -> Option<f64> {
    let total = cur.cpu_total_jiffies.checked_sub(prev.cpu_total_jiffies)?;
    if total == 0 {
        return None;
    }
    let idle = cur.cpu_idle_jiffies.saturating_sub(prev.cpu_idle_jiffies);
    Some((total.saturating_sub(idle)) as f64 * 100.0 / total as f64)
}

/// 两次采集间的每核使用率（与 cur.cores 同序；无前值/无增量为 None）。
pub fn core_usage_percent(prev: &ServerMetrics, cur: &ServerMetrics) -> Vec<Option<f64>> {
    cur.cores
        .iter()
        .map(|core| {
            let before = prev.cores.iter().find(|c| c.name == core.name)?;
            let total = core.total.checked_sub(before.total)?;
            if total == 0 {
                return None;
            }
            let idle = core.idle.saturating_sub(before.idle);
            Some((total.saturating_sub(idle)) as f64 * 100.0 / total as f64)
        })
        .collect()
}

/// 两次采集差分出的速率（磁盘/网络），elapsed_secs 为两次采集间隔。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteRates {
    pub cpu_percent: Option<f64>,
    pub core_percent: Vec<Option<f64>>,
    pub net_rx_bytes_per_sec: f64,
    pub net_tx_bytes_per_sec: f64,
    /// 全部非 loop/ram 磁盘合计（分区行会与整盘重复计数，故只算整盘名）
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
    pub per_disk: Vec<RemoteDiskRate>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteDiskRate {
    pub name: String,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
}

/// 整盘名判定：sda/nvme0n1/vda/mmcblk0 等，排除分区 sda1/nvme0n1p1
/// 与 loop/ram/dm 映射（避免合计重复计数）。
pub fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("dm-") {
        return false;
    }
    if let Some(rest) = name.strip_prefix("nvme") {
        // nvme0n1 整盘，nvme0n1p1 分区
        return rest.contains('n') && !rest.contains('p');
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        return !rest.contains('p');
    }
    // sd/vd/xvd/hd + 字母：末尾为字母是整盘，带数字是分区
    name.chars().last().is_some_and(|c| c.is_ascii_alphabetic())
}

pub fn remote_rates(prev: &ServerMetrics, cur: &ServerMetrics, elapsed_secs: f64) -> RemoteRates {
    let elapsed = elapsed_secs.max(0.001);
    let mut rates = RemoteRates {
        cpu_percent: cpu_usage_percent(prev, cur),
        core_percent: core_usage_percent(prev, cur),
        net_rx_bytes_per_sec: cur.net_rx_bytes.saturating_sub(prev.net_rx_bytes) as f64 / elapsed,
        net_tx_bytes_per_sec: cur.net_tx_bytes.saturating_sub(prev.net_tx_bytes) as f64 / elapsed,
        ..Default::default()
    };
    for disk in &cur.disk_ios {
        if let Some(before) = prev.disk_ios.iter().find(|d| d.name == disk.name) {
            let read = disk.read_bytes.saturating_sub(before.read_bytes) as f64 / elapsed;
            let write = disk.write_bytes.saturating_sub(before.write_bytes) as f64 / elapsed;
            if is_whole_disk(&disk.name) {
                rates.disk_read_bytes_per_sec += read;
                rates.disk_write_bytes_per_sec += write;
            }
            rates.per_disk.push(RemoteDiskRate {
                name: disk.name.clone(),
                read_bytes_per_sec: read,
                write_bytes_per_sec: write,
            });
        }
    }
    rates
}

/// shell 单引号转义（远程路径参数防注入）。
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl SshConnection {
    /// 远程连接列表（单独采集，上限 500 条；指标命令里已带 200 条）。
    pub async fn collect_connections(&self) -> Result<lm_monitor::ConnectionReport> {
        let out = self
            .exec_command("(ss -tunap 2>/dev/null || netstat -tunap 2>/dev/null) | head -n 501")
            .await?;
        let mut conns = lm_monitor::parse_ss(&out.stdout);
        let mut source = "ss -tunap";
        if conns.is_empty() {
            conns = lm_monitor::parse_netstat(&out.stdout);
            source = "netstat -tunap";
        }
        if conns.is_empty() && out.stdout.trim().is_empty() {
            return Ok(lm_monitor::ConnectionReport {
                support: lm_monitor::Support::no(
                    "远程 ss 与 netstat 均不可用（请在服务器安装 iproute2 或 net-tools）",
                ),
                connections: Vec::new(),
                source_command: String::new(),
            });
        }
        Ok(lm_monitor::ConnectionReport {
            support: lm_monitor::Support::yes(),
            connections: conns,
            source_command: source.into(),
        })
    }

    /// 远程文件占用：lsof -F 优先，回退 fuser（只有 pid）。
    pub async fn collect_file_holders(
        &self,
        path: &str,
    ) -> Result<lm_monitor::FileHolderReport> {
        let quoted = shell_quote(path);
        let out = self
            .exec_command(&format!(
                "if command -v lsof >/dev/null 2>&1; then lsof -F pcnafu -- {quoted} 2>/dev/null; \
                 elif command -v fuser >/dev/null 2>&1; then fuser {quoted} 2>&1; \
                 else echo LM_NO_TOOL; fi"
            ))
            .await?;
        if out.stdout.contains("LM_NO_TOOL") {
            return Ok(lm_monitor::FileHolderReport {
                support: lm_monitor::Support::no(
                    "远程无 lsof/fuser（请在服务器安装 lsof 或 psmisc）",
                ),
                path: path.to_string(),
                holders: Vec::new(),
            });
        }
        let mut holders = lm_monitor::parse_lsof_holders(&out.stdout);
        if holders.is_empty() {
            holders = lm_monitor::parse_fuser(&out.stdout);
        }
        Ok(lm_monitor::FileHolderReport {
            support: lm_monitor::Support::yes(),
            path: path.to_string(),
            holders,
        })
    }

    /// 远程 GPU（NVIDIA/AMD ROCm+sysfs/Intel 全厂商；无工具明确标注探测结果）。
    pub async fn collect_gpu(&self) -> Result<lm_monitor::GpuReport> {
        let out = self.exec_command(GPU_COMMAND).await?;
        Ok(parse_gpu_sections(&out.stdout))
    }

    /// 远程 SMART（smartctl --scan + 逐盘 JSON；多需 root，失败明确标注）。
    pub async fn collect_smart(&self) -> Result<lm_monitor::SmartReport> {
        let scan = self
            .exec_command(
                "command -v smartctl >/dev/null 2>&1 && smartctl --scan -j 2>/dev/null || echo LM_NO_SMARTCTL",
            )
            .await?;
        if scan.stdout.contains("LM_NO_SMARTCTL") {
            return Ok(lm_monitor::SmartReport {
                sampled_at_ms: lm_monitor::now_ms(),
                support: lm_monitor::Support::no(
                    "远程未找到 smartctl（请在服务器安装 smartmontools）",
                ),
                devices: Vec::new(),
            });
        }
        let devices = lm_monitor::parse_smartctl_scan(&scan.stdout);
        if devices.is_empty() {
            return Ok(lm_monitor::SmartReport {
                sampled_at_ms: lm_monitor::now_ms(),
                support: lm_monitor::Support::no(
                    "远程 smartctl 未扫到磁盘（虚拟机/容器/权限不足时常见，多需 root）",
                ),
                devices: Vec::new(),
            });
        }
        let mut infos = Vec::new();
        for (device, ty) in devices.into_iter().take(16) {
            let type_arg = ty
                .as_deref()
                .map(|t| format!("-d {} ", shell_quote(t)))
                .unwrap_or_default();
            let out = self
                .exec_command(&format!(
                    "smartctl -H -A -i -j {type_arg}{} 2>/dev/null",
                    shell_quote(&device)
                ))
                .await?;
            if let Some(info) = lm_monitor::parse_smartctl_json(&device, &out.stdout) {
                infos.push(info);
            }
        }
        if infos.is_empty() {
            return Ok(lm_monitor::SmartReport {
                sampled_at_ms: lm_monitor::now_ms(),
                support: lm_monitor::Support::no(
                    "远程 smartctl 读取失败（多为权限不足，需 root）",
                ),
                devices: Vec::new(),
            });
        }
        Ok(lm_monitor::SmartReport { sampled_at_ms: lm_monitor::now_ms(), support: lm_monitor::Support::yes(), devices: infos })
    }
}

pub fn default_key_paths() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home {
        Some(h) => ["id_ed25519", "id_rsa", "id_ecdsa"]
            .iter()
            .map(|n| h.join(".ssh").join(n))
            .filter(|p| p.is_file())
            .collect(),
        None => Vec::new(),
    }
}

/// 远程 GPU 全厂商采集命令：NVIDIA nvidia-smi / AMD rocm-smi(JSON) /
/// AMD amdgpu sysfs / Intel intel_gpu_top(JSON 一帧) + 工具探测行。
pub const GPU_COMMAND: &str = "echo LM_GPU_NVIDIA; command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits 2>/dev/null; \
echo LM_GPU_ROCM; command -v rocm-smi >/dev/null 2>&1 && rocm-smi --showuse --showmeminfo vram --showtemp --showpower --showproductname --json 2>/dev/null; \
echo LM_GPU_SYSFS; for d in /sys/class/drm/card*/device; do [ -r \"$d/gpu_busy_percent\" ] && echo \"$(cat $d/vendor 2>/dev/null) $(cat $d/gpu_busy_percent 2>/dev/null) $(cat $d/mem_info_vram_used 2>/dev/null) $(cat $d/mem_info_vram_total 2>/dev/null)\"; done; \
echo LM_GPU_INTEL; command -v intel_gpu_top >/dev/null 2>&1 && timeout 2 intel_gpu_top -J -s 500 2>/dev/null | head -c 8192; echo; \
echo LM_GPU_TOOLS; for t in nvidia-smi rocm-smi intel_gpu_top; do command -v $t >/dev/null 2>&1 && echo \"$t=yes\" || echo \"$t=no\"; done";

/// 解析 GPU_COMMAND 分段输出（纯函数，可测）。
pub fn parse_gpu_sections(output: &str) -> lm_monitor::GpuReport {
    let mut section = "";
    let (mut nvidia, mut rocm, mut sysfs, mut intel, mut tools) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for line in output.lines() {
        match line.trim() {
            "LM_GPU_NVIDIA" => section = "nvidia",
            "LM_GPU_ROCM" => section = "rocm",
            "LM_GPU_SYSFS" => section = "sysfs",
            "LM_GPU_INTEL" => section = "intel",
            "LM_GPU_TOOLS" => section = "tools",
            "LM_GPU" => section = "nvidia",
            _ => match section {
                "nvidia" => nvidia.push(line.to_string()),
                "rocm" => rocm.push(line.to_string()),
                "sysfs" => sysfs.push(line.to_string()),
                "intel" => intel.push(line.to_string()),
                "tools" => tools.push(line.to_string()),
                _ => {}
            },
        }
    }
    let mut gpus = lm_monitor::parse_nvidia_smi(&nvidia.join("\n"));
    gpus.extend(parse_rocm_smi_json(&rocm.join("\n")));
    if gpus.iter().all(|g| g.vendor != "AMD") {
        gpus.extend(parse_amdgpu_sysfs(&sysfs.join("\n")));
    }
    gpus.extend(parse_intel_gpu_top(&intel.join("\n")));
    if gpus.is_empty() {
        let probe = if tools.is_empty() {
            "nvidia-smi/rocm-smi/intel_gpu_top 均未探测到".to_string()
        } else { tools.join(", ") };
        return lm_monitor::GpuReport {
            sampled_at_ms: lm_monitor::now_ms(),
            support: lm_monitor::Support::no(&format!(
                "远程未检测到 GPU 指标（工具探测: {probe}；无驱动工具或无权限时不填假数据）")),
            gpus,
        };
    }
    lm_monitor::GpuReport { sampled_at_ms: lm_monitor::now_ms(), support: lm_monitor::Support::yes(), gpus }
}

/// rocm-smi --json：{"card0": {"Card series": "...", "GPU use (%)": "12",
/// "VRAM Total Memory (B)": "...", "VRAM Total Used Memory (B)": "...",
/// "Temperature (Sensor edge) (C)": "55", "Average Graphics Package Power (W)": "90"}}
pub fn parse_rocm_smi_json(text: &str) -> Vec<lm_monitor::GpuInfo> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) else { return Vec::new() };
    let Some(obj) = v.as_object() else { return Vec::new() };
    let num = |card: &serde_json::Value, keys: &[&str]| -> Option<f64> {
        keys.iter().find_map(|k| card.get(k)).and_then(|x| {
            x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))
        })
    };
    obj.iter().filter(|(k, _)| k.starts_with("card")).map(|(k, card)| {
        lm_monitor::GpuInfo {
            name: card.get("Card series").or_else(|| card.get("Card model"))
                .and_then(|x| x.as_str()).unwrap_or(k).to_string(),
            vendor: "AMD".into(),
            usage_percent: num(card, &["GPU use (%)", "GPU use"]),
            memory_used_bytes: num(card, &["VRAM Total Used Memory (B)"]).map(|n| n as u64),
            memory_total_bytes: num(card, &["VRAM Total Memory (B)"]).map(|n| n as u64),
            temperature_celsius: num(card, &["Temperature (Sensor edge) (C)", "Temperature (Sensor junction) (C)"]),
            power_watts: num(card, &["Average Graphics Package Power (W)", "Current Socket Graphics Package Power (W)"]),
            source: "rocm-smi".into(),
        }
    }).collect()
}

/// amdgpu sysfs 行：vendor_hex busy% vram_used vram_total（vendor 0x1002=AMD，0x8086=Intel）
pub fn parse_amdgpu_sysfs(text: &str) -> Vec<lm_monitor::GpuInfo> {
    text.lines().filter_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 2 { return None; }
        let (vendor, name) = match f[0] {
            "0x1002" => ("AMD", "AMD GPU (amdgpu)"),
            "0x8086" => ("Intel", "Intel GPU (i915/xe)"),
            _ => return None,
        };
        Some(lm_monitor::GpuInfo {
            name: name.into(), vendor: vendor.into(),
            usage_percent: f.get(1).and_then(|s| s.parse().ok()),
            memory_used_bytes: f.get(2).and_then(|s| s.parse().ok()),
            memory_total_bytes: f.get(3).and_then(|s| s.parse().ok()),
            temperature_celsius: None, power_watts: None,
            source: "amdgpu-sysfs".into(),
        })
    }).collect()
}

/// intel_gpu_top -J：[{"engines":{"Render/3D/0":{"busy":12.3}}, "power":{"GPU":4.5}}]
pub fn parse_intel_gpu_top(text: &str) -> Vec<lm_monitor::GpuInfo> {
    let start = text.find('[').unwrap_or(text.len());
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text[start..]) else { return Vec::new() };
    let Some(frame) = v.as_array().and_then(|a| a.last()) else { return Vec::new() };
    let busy = frame.get("engines").and_then(|e| e.as_object()).map(|engines| {
        engines.values().filter_map(|e| e.get("busy").and_then(|b| b.as_f64()))
            .fold(0.0f64, f64::max)
    });
    if busy.is_none() { return Vec::new(); }
    vec![lm_monitor::GpuInfo {
        name: "Intel GPU".into(), vendor: "Intel".into(),
        usage_percent: busy,
        memory_used_bytes: None, memory_total_bytes: None,
        temperature_celsius: None,
        power_watts: frame.pointer("/power/GPU").and_then(|p| p.as_f64()),
        source: "intel_gpu_top".into(),
    }]
}
