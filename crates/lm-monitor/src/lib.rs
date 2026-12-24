//! LmDesk 资源监控后端（方案：资源监控方案.md 三期）。
//!
//! - 一期：本机采集（[`LocalCollector`]，sysinfo：CPU 每核/内存/磁盘/
//!   网络/进程/温度）+ 远程指标扩展（在 lm-ssh，解析器共用本 crate）。
//! - 二期：历史存储（[`HistoryStore`] SQLite + 回溯/事件）、连接与端口
//!   （[`collect_connections`]）、多机总览聚合（[`overview`]）、托盘读数
//!   （[`tray_metrics`]）。
//! - 三期：GPU（[`collect_gpu`] nvidia-smi/amdgpu sysfs）、SMART
//!   （[`collect_smart`] smartctl）、文件占用（[`collect_file_holders`]）
//!   平台分支；做不到的返回 [`Support`] 明确标注，不填假数据。
//!
//! feature：`local`（sysinfo 本机采集）、`history`（rusqlite 落盘）默认开；
//! lm-ssh 以 default-features=false 只用模型与纯解析器。

pub mod aggregate;
/// 路线图任务D：数据库诊断 DIAG / 告警 ALERT / 项目空间 SPACE / 巡检 CHECK
pub mod alert;
pub mod check;
pub mod diag;
pub mod disk;
pub mod disk_index;
#[cfg(feature = "history")]
pub mod feed;
#[cfg(feature = "history")]
pub mod feed_baseline;
#[cfg(feature = "history")]
pub mod feed_deep;
#[cfg(feature = "history")]
pub mod feed_learn;
#[cfg(feature = "history")]
pub mod feed_tune;
pub mod disk_knowledge;
#[cfg(windows)]
pub mod disk_mft;
pub mod model;
pub mod space;
pub mod parse;
pub mod platform;

#[cfg(feature = "local")]
pub mod local;
#[cfg(feature = "history")]
pub mod history;

pub use aggregate::{overview, summarize, tray_metrics};
pub use model::*;
pub use parse::{
    parse_fuser, parse_lsof_connections, parse_lsof_holders, parse_netstat,
    parse_nvidia_smi, parse_smartctl_json, parse_smartctl_scan, parse_ss, split_addr_port,
};
pub use platform::{
    capabilities, collect_connections, collect_file_holders, collect_gpu, collect_smart, collect_smart_refresh,
    platform_name, run_timeout, set_process_priority, NVIDIA_SMI_ARGS,
};

#[cfg(feature = "local")]
pub use local::{build_process_tree, sort_processes, LocalCollector, SampleOptions};
#[cfg(feature = "history")]
pub use history::{
    detect_events, EventThresholds, HistoryEvent, HistoryPoint, HistoryStats, HistoryStore,
    RingBuffer, TopProcess,
};
