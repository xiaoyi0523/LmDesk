//! 监控数据模型：本机采样、连接、GPU/SMART、文件占用、总览与托盘。
//! 拿不到的指标一律用 `Support { supported: false, reason }` 明确标注，
//! 不填假数据（方案九：平台差异大，拿不到明确标注）。

use serde::{Deserialize, Serialize};

/// 某项能力在本平台/当前环境是否可用；不可用时 reason 说明原因与替代。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Support {
    pub supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Support {
    pub fn yes() -> Self {
        Self { supported: true, reason: None }
    }
    pub fn no(reason: impl Into<String>) -> Self {
        Self { supported: false, reason: Some(reason.into()) }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CpuCore {
    pub name: String,
    pub usage_percent: f64,
    pub frequency_mhz: u64,
    pub brand: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub free_bytes: u64,
    pub used_percent: f64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_used_percent: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DiskInfo {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    /// SSD/HDD/Unknown（sysinfo DiskKind）
    pub kind: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
    pub is_removable: bool,
    pub is_read_only: bool,
    /// 自上次采样以来的读写速率（字节/秒）；首次采样为 0
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub total_read_bytes: u64,
    pub total_written_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NetInfo {
    pub name: String,
    pub mac_address: String,
    pub mtu: u64,
    pub ip_addresses: Vec<String>,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub total_rx_bytes: u64,
    pub total_tx_bytes: u64,
    pub total_rx_packets: u64,
    pub total_tx_packets: u64,
    pub total_rx_errors: u64,
    pub total_tx_errors: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TemperatureInfo {
    pub label: String,
    pub celsius: Option<f64>,
    pub max_celsius: Option<f64>,
    pub critical_celsius: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    pub cmd: Vec<String>,
    pub user: Option<String>,
    /// 相对单核的百分比（多线程进程可超过 100，与 sysinfo 口径一致）
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub virtual_memory_bytes: u64,
    pub memory_percent: f64,
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
    pub total_disk_read_bytes: u64,
    pub total_disk_written_bytes: u64,
    /// Run/Sleep/Idle/Zombie/Stop/...（sysinfo ProcessStatus 的 Debug 名）
    pub status: String,
    pub start_time_secs: u64,
    pub run_time_secs: u64,
}

/// 进程树节点（由扁平列表按 parent_pid 组装；父进程不在列表中的为根）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcessNode {
    pub process: ProcessInfo,
    pub children: Vec<ProcessNode>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessSort {
    #[default]
    Cpu,
    Memory,
    DiskRead,
    DiskWrite,
    Name,
    Pid,
}

impl ProcessSort {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "memory" | "mem" => Self::Memory,
            "disk_read" | "read" => Self::DiskRead,
            "disk_write" | "write" => Self::DiskWrite,
            "name" => Self::Name,
            "pid" => Self::Pid,
            _ => Self::Cpu,
        }
    }
}

/// 一次本机采样。`processes` 是否包含由采样选项决定（托盘轻采样不带）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalSample {
    pub sampled_at_ms: i64,
    pub host_name: Option<String>,
    pub os_name: Option<String>,
    pub os_version: Option<String>,
    pub kernel_version: Option<String>,
    pub cpu_arch: String,
    pub uptime_secs: u64,
    pub boot_time_secs: u64,
    pub cpu_usage_percent: f64,
    pub cpu_cores: Vec<CpuCore>,
    pub physical_core_count: Option<usize>,
    pub load_average: [f64; 3],
    pub memory: MemoryInfo,
    pub disks: Vec<DiskInfo>,
    pub networks: Vec<NetInfo>,
    /// 全部磁盘合计读写速率 / 全部非回环网卡合计收发速率
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
    pub net_rx_bytes_per_sec: f64,
    pub net_tx_bytes_per_sec: f64,
    pub temperatures: Vec<TemperatureInfo>,
    pub temperature_support: Support,
    pub process_count: usize,
    #[serde(default)] pub gpu_percent: Option<f64>,
    #[serde(default)] pub gpu_sampled_at_ms: i64,
    #[serde(default)]
    pub processes: Vec<ProcessInfo>,
}

impl Default for Support {
    fn default() -> Self {
        Self::yes()
    }
}

/// 一条网络连接（本机 ss/lsof/netstat 或远程 ss 解析的统一结构）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConnectionInfo {
    /// tcp / udp / tcp6 / udp6
    pub protocol: String,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: Option<String>,
    pub remote_port: Option<u16>,
    /// LISTEN/ESTABLISHED/TIME_WAIT/UNCONN/...（统一大写下划线）
    pub state: String,
    pub pid: Option<u32>,
    pub process_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConnectionReport {
    pub support: Support,
    pub connections: Vec<ConnectionInfo>,
    /// 实际使用的采集命令（便于前端标注来源/权限提示）
    pub source_command: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: String,
    pub usage_percent: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_celsius: Option<f64>,
    pub power_watts: Option<f64>,
    /// nvidia-smi / amdgpu-sysfs 等
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GpuReport {
    #[serde(default)] pub sampled_at_ms: i64,
    pub support: Support,
    pub gpus: Vec<GpuInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SmartInfo {
    pub device: String,
    pub model: Option<String>,
    pub serial: Option<String>,
    /// SMART 自检总体健康（smart_status.passed）；读不到为 None
    pub healthy: Option<bool>,
    pub temperature_celsius: Option<f64>,
    pub power_on_hours: Option<u64>,
    /// NVMe 已用寿命百分比 / ATA 无此项
    pub percentage_used: Option<u64>,
    pub available_spare_percent: Option<u64>,
    pub media_errors: Option<u64>,
    /// ATA 关键属性 raw 值：重映射扇区(5)/不可校正(187)/待映射(197)/离线不可校正(198)
    pub reallocated_sectors: Option<u64>,
    pub reported_uncorrectable: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub offline_uncorrectable: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SmartReport {
    #[serde(default)] pub sampled_at_ms: i64,
    pub support: Support,
    pub devices: Vec<SmartInfo>,
}

/// 占用某文件的进程（lsof/fuser 解析）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileHolder {
    pub pid: u32,
    pub process_name: String,
    pub user: Option<String>,
    pub fd: Option<String>,
    /// r/w/u 等访问模式（lsof a 字段）
    pub access: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileHolderReport {
    pub support: Support,
    pub path: String,
    pub holders: Vec<FileHolder>,
}

/// 总览里的一台机器（本机/SSH/Docker 主机）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OverviewEntry {
    pub source_id: String,
    pub name: String,
    /// local / ssh / docker
    pub kind: String,
    pub online: bool,
    pub cpu_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub disk_percent: Option<f64>,
    pub net_rx_bytes_per_sec: Option<f64>,
    pub net_tx_bytes_per_sec: Option<f64>,
    pub load1: Option<f64>,
    pub uptime_secs: Option<f64>,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OverviewSummary {
    pub total: usize,
    pub online: usize,
    pub offline: usize,
    pub avg_cpu_percent: Option<f64>,
    pub avg_memory_percent: Option<f64>,
    pub max_cpu_source_id: Option<String>,
    pub max_cpu_percent: Option<f64>,
    pub max_memory_source_id: Option<String>,
    pub max_memory_percent: Option<f64>,
    pub total_net_rx_bytes_per_sec: f64,
    pub total_net_tx_bytes_per_sec: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Overview {
    pub entries: Vec<OverviewEntry>,
    pub summary: OverviewSummary,
    pub sampled_at_ms: i64,
}

/// 托盘读数：text 给菜单栏标题（Mac/Linux），tooltip 给悬停（Win/Mac）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrayMetrics {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub text: String,
    pub tooltip: String,
    pub sampled_at_ms: i64,
}

/// 平台能力矩阵：前端据此保留卡片结构并标注原因（借 Argus sensor_layout）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MonitorCapabilities {
    pub platform: String,
    pub cpu_per_core: Support,
    pub temperature: Support,
    pub gpu: Support,
    pub smart: Support,
    pub connections: Support,
    pub file_holders: Support,
    pub process_kill: Support,
    pub process_priority: Support,
    pub tray_title: Support,
    pub tray_tooltip: Support,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// heat 分级：normal / high / critical（阈值可配，默认 70/90）。
pub fn heat_level(percent: f64, high: f64, critical: f64) -> &'static str {
    if percent >= critical {
        "critical"
    } else if percent >= high {
        "high"
    } else {
        "normal"
    }
}

pub fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used.min(total) as f64) * 100.0 / total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_and_heat_and_sort_parse() {
        assert_eq!(percent(50, 200), 25.0);
        assert_eq!(percent(300, 200), 100.0);
        assert_eq!(percent(1, 0), 0.0);
        assert_eq!(heat_level(95.0, 70.0, 90.0), "critical");
        assert_eq!(heat_level(70.0, 70.0, 90.0), "high");
        assert_eq!(heat_level(10.0, 70.0, 90.0), "normal");
        assert_eq!(ProcessSort::parse("MEM"), ProcessSort::Memory);
        assert_eq!(ProcessSort::parse("whatever"), ProcessSort::Cpu);
        assert!(!Support::no("x").supported);
    }
}
