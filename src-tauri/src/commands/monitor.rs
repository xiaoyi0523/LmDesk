//! 命令层分组：monitor（资源监控三期后端）。
//!
//! 一期本机采集 + SSH 远程扩展；二期历史落盘/回溯/事件、连接与端口、
//! 多机总览、托盘读数；三期 GPU/SMART/文件占用平台分支。
//! 采样器线程按可配置间隔推送 Tauri event `monitor-sample`（本机帧），
//! 历史按 history_interval 落盘；关掉采样器即停，不常驻耗电。

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use crate::*;

/// 本机历史 source 固定名；远程用连接 id（无 id 时 host）。
pub(crate) const LOCAL_SOURCE: &str = "local";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SamplerConfig {
    /// 采样/推送间隔毫秒（500..=60000，默认 1000）
    #[serde(default = "default_interval_ms")]
    pub interval_ms: u64,
    #[serde(default = "default_true")]
    pub include_processes: bool,
    /// 推送帧进程条数上限，0=全部（默认 100，防事件载荷过大）
    #[serde(default = "default_process_limit")]
    pub process_limit: usize,
    #[serde(default = "default_true")]
    pub history_enabled: bool,
    /// 历史落盘间隔毫秒（默认 5000，方案口径）
    #[serde(default = "default_history_interval_ms")]
    pub history_interval_ms: u64,
    /// 历史保留天数（默认 7；0=不清理天数，仅受行数上限约束）
    #[serde(default = "default_retention_days")]
    pub retention_days: i64,
    #[serde(default)]
    pub tray_enabled: bool,
}

fn default_interval_ms() -> u64 { 1000 }
fn default_history_interval_ms() -> u64 { 5000 }
fn default_retention_days() -> i64 { 7 }
fn default_process_limit() -> usize { 100 }
fn default_true() -> bool { true }

impl Default for SamplerConfig {
    fn default() -> Self {
        Self {
            interval_ms: default_interval_ms(),
            include_processes: true,
            process_limit: default_process_limit(),
            history_enabled: true,
            history_interval_ms: default_history_interval_ms(),
            retention_days: default_retention_days(),
            tray_enabled: false,
        }
    }
}

impl SamplerConfig {
    fn normalized(mut self) -> Self {
        self.interval_ms = self.interval_ms.clamp(500, 60_000);
        self.history_interval_ms = self.history_interval_ms.clamp(1000, 3_600_000);
        self.retention_days = self.retention_days.min(3650);
        self
    }
    fn validate(&self) -> Result<(), String> {
        if self.retention_days < 0 {
            return Err("历史保留天数不能为负数（0 表示永久保留）".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct SamplerStatus {
    pub running: bool,
    pub config: Option<SamplerConfig>,
    pub last_sampled_at_ms: i64,
    pub samples_emitted: u64,
    pub history_rows_written: u64,
    #[serde(default)]
    pub subscribers: Vec<String>,
}

pub(crate) struct SamplerHandle {
    stop: Arc<AtomicBool>,
    config: Arc<Mutex<SamplerConfig>>,
    last_sampled_at_ms: Arc<AtomicI64>,
    samples_emitted: Arc<AtomicU64>,
    history_rows_written: Arc<AtomicU64>,
}

/// 监控全局状态（挂 AppState，字段均为 Arc 可 Clone 共享）。
#[derive(Clone)]
pub(crate) struct MonitorState {
    collector: Arc<Mutex<lm_monitor::LocalCollector>>,
    history: Arc<Mutex<Option<lm_monitor::HistoryStore>>>,
    ring: Arc<Mutex<lm_monitor::RingBuffer>>,
    sampler: Arc<Mutex<Option<SamplerHandle>>>,
    /// 远程上次采集（算 CPU%/速率差分）：source -> (指标, 时刻)
    remote_prev: Arc<Mutex<HashMap<String, (lm_ssh::ServerMetrics, std::time::Instant)>>>,
    history_enabled: Arc<AtomicBool>,
    retention_days: Arc<AtomicU64>,
    last_history_write_ms: Arc<Mutex<HashMap<String, i64>>>,
    last_prune_ms: Arc<Mutex<i64>>,
    /// 采样订阅者（15）：panel/tray/alert 等引用计数，任一在订不关停
    subscribers: Arc<Mutex<HashMap<String, SamplerConfig>>>,
    /// Docker 容器累计计数差分：container_id -> (rx,tx,blk_r,blk_w,ts_ms)
    docker_prev: Arc<Mutex<HashMap<String, (u64, u64, u64, u64, i64)>>>,
}

impl MonitorState {
    pub(crate) fn new() -> Self {
        Self {
            collector: Arc::new(Mutex::new(lm_monitor::LocalCollector::new())),
            history: Arc::new(Mutex::new(None)),
            ring: Arc::new(Mutex::new(lm_monitor::RingBuffer::new(300))),
            sampler: Arc::new(Mutex::new(None)),
            remote_prev: Arc::new(Mutex::new(HashMap::new())),
            history_enabled: Arc::new(AtomicBool::new(true)),
            retention_days: Arc::new(AtomicU64::new(7)),
            last_history_write_ms: Arc::new(Mutex::new(HashMap::new())),
            last_prune_ms: Arc::new(Mutex::new(0)),
            subscribers: Arc::new(Mutex::new(HashMap::new())),
            docker_prev: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn history_path() -> PathBuf {
        store_path()
            .parent()
            .map(|p| p.join("monitor-history.db"))
            .unwrap_or_else(|| PathBuf::from("monitor-history.db"))
    }

    /// 历史库懒打开（~/.lmdesk/monitor-history.db），失败返回中文错误。
    pub(crate) fn with_history<T>(
        &self,
        f: impl FnOnce(&mut lm_monitor::HistoryStore) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.history.lock().map_err(friendly)?;
        if guard.is_none() {
            *guard = Some(lm_monitor::HistoryStore::open(&Self::history_path())?);
        }
        f(guard.as_mut().expect("history just opened"))
    }

    /// 落盘一帧（受 history_enabled 与每源最小间隔节流，默认 5 秒）。
    /// C06: 仅插入成功后更新节流时间，失败不计成功数。
    fn record_history(&self, point: &lm_monitor::HistoryPoint, min_interval_ms: i64) {
        if !self.history_enabled.load(Ordering::SeqCst) {
            return;
        }
        {
            let last = match self.last_history_write_ms.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if let Some(prev) = last.get(&point.source) {
                if point.ts_ms - prev < min_interval_ms {
                    return;
                }
            }
        }
        let retention = self.retention_days.load(Ordering::SeqCst) as i64;
        // 清理每小时最多跑一次，避免每次落盘都全表扫
        let should_prune = {
            let mut last = match self.last_prune_ms.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if point.ts_ms - *last >= 3_600_000 {
                *last = point.ts_ms;
                true
            } else {
                false
            }
        };
        let wrote = self.with_history(|store| {
            store.insert(point)?;
            if should_prune {
                // 每源上限：7 天 5 秒一帧约 12 万，留 1.5 倍余量防膨胀
                let max_rows = if retention == 0 {
                    500_000
                } else {
                    (retention as usize * 24 * 3600 / 5) * 3 / 2
                };
                // 清理失败单独记录，不阻断本次成功写入
                if let Err(e) = store.prune(retention, max_rows, point.ts_ms) {
                    eprintln!("monitor history prune failed: {e}");
                }
            }
            Ok(())
        });
        if wrote.is_ok() {
            if let Ok(mut last) = self.last_history_write_ms.lock() {
                last.insert(point.source.clone(), point.ts_ms);
            }
        }
    }

    /// 删源清理（MON-03）：连接删除/修改时清该源的远程差分基线与
    /// 历史节流记录，同 id 重建/改 host 后不拿旧计数算速率；
    /// Docker 差分按容器 id 记、无连接映射，只清过期条目防驻留。
    /// 历史落盘数据保留（回收站恢复后还能回溯）。
    pub(crate) fn evict_source(&self, asset_id: &str) {
        if !asset_id.trim().is_empty() {
            if let Ok(mut guard) = self.remote_prev.lock() {
                guard.remove(asset_id);
            }
            if let Ok(mut guard) = self.last_history_write_ms.lock() {
                guard.remove(asset_id);
            }
        }
        let cutoff = lm_monitor::now_ms() - 600_000;
        if let Ok(mut guard) = self.docker_prev.lock() {
            guard.retain(|_, (_, _, _, _, ts)| *ts >= cutoff);
        }
    }

    pub(crate) fn sample_local(&self, opts: lm_monitor::SampleOptions) -> Result<lm_monitor::LocalSample, String> {
        let mut collector = self.collector.lock().map_err(friendly)?;
        Ok(collector.sample(opts))
    }
}

fn remote_source(asset: &Asset) -> String {
    if asset.id.trim().is_empty() {
        format!("ssh:{}", asset.host.as_deref().unwrap_or("unknown"))
    } else {
        asset.id.clone()
    }
}

// ---------- 一期：本机采集 ----------

#[tauri::command]
pub(crate) async fn monitor_local_sample(
    state: State<'_, AppState>,
    include_processes: Option<bool>,
    process_limit: Option<usize>,
    sort_by: Option<String>,
) -> Result<lm_monitor::LocalSample, String> {
    let monitor = state.monitor.clone();
    tokio::task::spawn_blocking(move || {
        monitor.sample_local(lm_monitor::SampleOptions {
            include_processes: include_processes.unwrap_or(true),
            process_limit: process_limit.unwrap_or(0),
            sort: lm_monitor::ProcessSort::parse(sort_by.as_deref().unwrap_or("cpu")),
        })
    })
    .await
    .map_err(friendly)?
}

#[tauri::command]
pub(crate) async fn monitor_processes(
    state: State<'_, AppState>,
    limit: Option<usize>,
    sort_by: Option<String>,
    search: Option<String>,
) -> Result<Vec<lm_monitor::ProcessInfo>, String> {
    let monitor = state.monitor.clone();
    tokio::task::spawn_blocking(move || {
        let sample = monitor.sample_local(lm_monitor::SampleOptions {
            include_processes: true,
            process_limit: 0,
            sort: lm_monitor::ProcessSort::parse(sort_by.as_deref().unwrap_or("cpu")),
        })?;
        let mut list = sample.processes;
        if let Some(keyword) = search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let keyword = keyword.to_ascii_lowercase();
            list.retain(|p| {
                p.name.to_ascii_lowercase().contains(&keyword)
                    || p.pid.to_string() == keyword
                    || p.cmd.join(" ").to_ascii_lowercase().contains(&keyword)
            });
        }
        if let Some(limit) = limit.filter(|l| *l > 0) {
            list.truncate(limit);
        }
        Ok(list)
    })
    .await
    .map_err(friendly)?
}

/// 进程树（扁平列表组装，父不在列表中的为根）。
#[tauri::command]
pub(crate) async fn monitor_process_tree(
    state: State<'_, AppState>,
) -> Result<Vec<lm_monitor::ProcessNode>, String> {
    let monitor = state.monitor.clone();
    tokio::task::spawn_blocking(move || {
        let sample = monitor.sample_local(lm_monitor::SampleOptions::default())?;
        Ok(lm_monitor::build_process_tree(&sample.processes))
    })
    .await
    .map_err(friendly)?
}

#[tauri::command]
pub(crate) fn monitor_process_kill(
    state: State<'_, AppState>,
    pid: u32,
    force: Option<bool>,
    expected_start_secs: Option<u64>,
) -> Result<(), String> {
    let mut collector = state.monitor.collector.lock().map_err(friendly)?;
    collector.kill_process_verified(pid, force.unwrap_or(false), expected_start_secs)
}

/// 进程分页（19）：返回总数 + 截断标记，搜索在截断前全量过滤。
#[tauri::command]
pub(crate) async fn monitor_processes_page(
    state: State<'_, AppState>,
    limit: Option<usize>,
    sort_by: Option<String>,
    search: Option<String>,
) -> Result<serde_json::Value, String> {
    let all = monitor_processes(state, None, sort_by, search).await?;
    let total = all.len();
    let limit = limit.filter(|l| *l > 0).unwrap_or(100);
    let truncated = total > limit;
    Ok(serde_json::json!({ "total": total, "truncated": truncated,
        "processes": all.into_iter().take(limit).collect::<Vec<_>>() }))
}

#[tauri::command]
pub(crate) fn monitor_process_priority(pid: u32, nice: i32) -> Result<(), String> {
    lm_monitor::set_process_priority(pid, nice)
}

#[tauri::command]
pub(crate) fn monitor_capabilities() -> lm_monitor::MonitorCapabilities {
    lm_monitor::capabilities()
}

// ---------- 一期：远程扩展 ----------

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RemoteSample {
    pub source: String,
    pub sampled_at_ms: i64,
    pub metrics: lm_ssh::ServerMetrics,
    /// 与上次采集差分的速率；首次采集 cpu_percent 为 None
    pub rates: lm_ssh::RemoteRates,
    pub has_previous: bool,
}

pub(crate) async fn remote_sample_inner(
    state: &AppState,
    asset: &Asset,
) -> Result<RemoteSample, String> {
    let conn = ssh_conn_state(state, asset).await?;
    let metrics = conn.collect_metrics().await.map_err(friendly)?;
    let source = remote_source(asset);
    let now = std::time::Instant::now();
    let (rates, has_previous) = {
        let mut guard = state.monitor.remote_prev.lock().map_err(friendly)?;
        let prev = guard.insert(source.clone(), (metrics.clone(), now));
        match prev {
            Some((prev_metrics, prev_at)) => (
                lm_ssh::remote_rates(
                    &prev_metrics,
                    &metrics,
                    now.duration_since(prev_at).as_secs_f64(),
                ),
                true,
            ),
            None => (lm_ssh::RemoteRates::default(), false),
        }
    };
    let sampled_at_ms = lm_monitor::now_ms();
    // 历史落盘（5 秒节流）：远程帧与本机同表，source 区分
    let point = lm_monitor::HistoryPoint {
        source: source.clone(),
        ts_ms: sampled_at_ms,
        cpu_percent: rates.cpu_percent.unwrap_or(0.0),
        memory_percent: metrics.mem_used_percent,
        memory_used_bytes: metrics
            .mem_total_kb
            .saturating_sub(metrics.mem_available_kb)
            * 1024,
        disk_read_bytes_per_sec: rates.disk_read_bytes_per_sec,
        disk_write_bytes_per_sec: rates.disk_write_bytes_per_sec,
        net_rx_bytes_per_sec: rates.net_rx_bytes_per_sec,
        net_tx_bytes_per_sec: rates.net_tx_bytes_per_sec,
        load1: metrics.load1,
        gpu_percent: metrics.gpus.iter()
            .filter_map(|g| g.usage_percent).reduce(f64::max),
        top_processes: metrics
            .processes
            .iter()
            .take(8)
            .map(|p| lm_monitor::TopProcess {
                pid: p.pid,
                name: p.name.clone(),
                cpu_percent: p.cpu_percent,
                memory_bytes: p.rss_kb * 1024,
            })
            .collect(),
    };
    if has_previous {
        state.monitor.record_history(&point, 5000);
    }
    Ok(RemoteSample { source, sampled_at_ms, metrics, rates, has_previous })
}

#[tauri::command]
pub(crate) async fn monitor_remote_sample(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<RemoteSample, String> {
    remote_sample_inner(state.inner(), &asset).await
}

#[tauri::command]
pub(crate) async fn monitor_remote_connections(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<lm_monitor::ConnectionReport, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.collect_connections().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn monitor_remote_file_holders(
    state: State<'_, AppState>,
    asset: Asset,
    path: String,
) -> Result<lm_monitor::FileHolderReport, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.collect_file_holders(&path).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn monitor_remote_gpu(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<lm_monitor::GpuReport, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.collect_gpu().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn monitor_remote_smart(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<lm_monitor::SmartReport, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.collect_smart().await.map_err(friendly)
}

// ---------- 二期：连接/总览/托盘 ----------

#[tauri::command]
pub(crate) async fn monitor_connections() -> Result<lm_monitor::ConnectionReport, String> {
    tokio::task::spawn_blocking(lm_monitor::collect_connections)
        .await
        .map_err(friendly)
}


/// Docker 容器指标（13）：list + 逐容器 stats 聚合，速率靠累计差分，
/// 历史按 source=连接 id 落盘；失败带原因不假在线。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct DockerContainerMetric {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub cpu_percent: Option<f64>,
    pub memory_used_bytes: u64,
    pub memory_limit_bytes: u64,
    pub memory_percent: Option<f64>,
    pub net_rx_bytes_per_sec: Option<f64>,
    pub net_tx_bytes_per_sec: Option<f64>,
    pub blk_read_bytes_per_sec: Option<f64>,
    pub blk_write_bytes_per_sec: Option<f64>,
    pub error: Option<String>,
}
fn json_u64(v: &serde_json::Value, path: &[&str]) -> u64 {
    let mut cur = v;
    for key in path {
        match cur.get(key) { Some(next) => cur = next, None => return 0 }
    }
    cur.as_u64().unwrap_or(0)
}
pub(crate) async fn docker_containers_inner(state: &AppState, asset: &Asset)
    -> Result<Vec<DockerContainerMetric>, String> {
    let client = docker_client_cached(state, asset).await?;
    let list = tokio::time::timeout(std::time::Duration::from_secs(10),
        client.list_containers(true)).await
        .map_err(|_| "Docker 容器列表超时（10 秒）".to_string())?
        .map_err(friendly)?;
    let containers = list.as_array().cloned().unwrap_or_default();
    let now = lm_monitor::now_ms();
    let mut out = Vec::new();
    // 并发上限 8（20）：分批采集 stats
    for chunk in containers.chunks(8) {
        let mut join_set = tokio::task::JoinSet::new();
        for c in chunk {
            let client = client.clone();
            let c = c.clone();
            join_set.spawn(async move {
                let id = c.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let name = c.get("Names").and_then(|v| v.as_array())
                    .and_then(|a| a.first()).and_then(|v| v.as_str())
                    .unwrap_or("").trim_start_matches('/').to_string();
                let state_str = c.get("State").and_then(|v| v.as_str())
                    .unwrap_or("").to_string();
                let mut metric = DockerContainerMetric {
                    id: id.clone(), name,
                    image: c.get("Image").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    state: state_str.clone(),
                    status: c.get("Status").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    cpu_percent: None, memory_used_bytes: 0,
                    memory_limit_bytes: 0, memory_percent: None,
                    net_rx_bytes_per_sec: None, net_tx_bytes_per_sec: None,
                    blk_read_bytes_per_sec: None,
                    blk_write_bytes_per_sec: None, error: None,
                };
                if state_str != "running" {
                    return (metric, None);
                }
                match tokio::time::timeout(std::time::Duration::from_secs(8),
                    client.container_stats(&id)).await {
                    Ok(Ok(stats)) => {
                        let cpu_delta = json_u64(&stats,
                            &["cpu_stats", "cpu_usage", "total_usage"])
                            .saturating_sub(json_u64(&stats,
                                &["precpu_stats", "cpu_usage", "total_usage"]));
                        let sys_delta = json_u64(&stats,
                            &["cpu_stats", "system_cpu_usage"])
                            .saturating_sub(json_u64(&stats,
                                &["precpu_stats", "system_cpu_usage"]));
                        let online = json_u64(&stats, &["cpu_stats", "online_cpus"])
                            .max(1);
                        if sys_delta > 0 {
                            metric.cpu_percent = Some(
                                cpu_delta as f64 / sys_delta as f64
                                    * online as f64 * 100.0);
                        }
                        metric.memory_used_bytes =
                            json_u64(&stats, &["memory_stats", "usage"]);
                        metric.memory_limit_bytes =
                            json_u64(&stats, &["memory_stats", "limit"]);
                        if metric.memory_limit_bytes > 0 {
                            metric.memory_percent = Some(
                                metric.memory_used_bytes as f64
                                    / metric.memory_limit_bytes as f64 * 100.0);
                        }
                        let (mut rx, mut tx) = (0u64, 0u64);
                        if let Some(nets) = stats.get("networks")
                            .and_then(|v| v.as_object()) {
                            for net in nets.values() {
                                rx += net.get("rx_bytes").and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                tx += net.get("tx_bytes").and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                            }
                        }
                        let (mut blk_r, mut blk_w) = (0u64, 0u64);
                        if let Some(entries) = stats.get("blkio_stats")
                            .and_then(|v| v.get("io_service_bytes_recursive"))
                            .and_then(|v| v.as_array()) {
                            for e in entries {
                                let value = e.get("value")
                                    .and_then(|v| v.as_u64()).unwrap_or(0);
                                match e.get("op").and_then(|v| v.as_str())
                                    .unwrap_or("").to_ascii_lowercase().as_str() {
                                    "read" => blk_r += value,
                                    "write" => blk_w += value,
                                    _ => {}
                                }
                            }
                        }
                        (metric, Some((rx, tx, blk_r, blk_w)))
                    }
                    Ok(Err(e)) => {
                        metric.error = Some(friendly(e));
                        (metric, None)
                    }
                    Err(_) => {
                        metric.error = Some("容器 stats 超时（8 秒）".into());
                        (metric, None)
                    }
                }
            });
        }
        while let Some(joined) = join_set.join_next().await {
            if let Ok((mut metric, counters)) = joined {
                if let Some((rx, tx, blk_r, blk_w)) = counters {
                    if let Ok(mut prev) = state.monitor.docker_prev.lock() {
                        if let Some((prx, ptx, pbr, pbw, pts)) =
                            prev.insert(metric.id.clone(), (rx, tx, blk_r, blk_w, now)) {
                            let dt = ((now - pts) as f64 / 1000.0).max(0.001);
                            metric.net_rx_bytes_per_sec =
                                Some(rx.saturating_sub(prx) as f64 / dt);
                            metric.net_tx_bytes_per_sec =
                                Some(tx.saturating_sub(ptx) as f64 / dt);
                            metric.blk_read_bytes_per_sec =
                                Some(blk_r.saturating_sub(pbr) as f64 / dt);
                            metric.blk_write_bytes_per_sec =
                                Some(blk_w.saturating_sub(pbw) as f64 / dt);
                        }
                    }
                }
                out.push(metric);
            }
        }
    }
    out.sort_by(|a, b| b.cpu_percent.unwrap_or(0.0)
        .partial_cmp(&a.cpu_percent.unwrap_or(0.0))
        .unwrap_or(std::cmp::Ordering::Equal));
    // 历史落盘（13）：聚合帧 source=连接 id
    let running: Vec<&DockerContainerMetric> = out.iter()
        .filter(|c| c.state == "running").collect();
    if !running.is_empty() {
        let cpu = running.iter().filter_map(|c| c.cpu_percent).sum::<f64>()
            / running.len() as f64;
        let mem_used: u64 = running.iter().map(|c| c.memory_used_bytes).sum();
        let mem_limit: u64 = running.iter().map(|c| c.memory_limit_bytes).sum();
        let point = lm_monitor::HistoryPoint {
            source: remote_source(asset),
            ts_ms: now,
            cpu_percent: cpu,
            memory_percent: if mem_limit > 0 {
                mem_used as f64 / mem_limit as f64 * 100.0
            } else { 0.0 },
            memory_used_bytes: mem_used,
            disk_read_bytes_per_sec: running.iter()
                .filter_map(|c| c.blk_read_bytes_per_sec).sum(),
            disk_write_bytes_per_sec: running.iter()
                .filter_map(|c| c.blk_write_bytes_per_sec).sum(),
            net_rx_bytes_per_sec: running.iter()
                .filter_map(|c| c.net_rx_bytes_per_sec).sum(),
            net_tx_bytes_per_sec: running.iter()
                .filter_map(|c| c.net_tx_bytes_per_sec).sum(),
            load1: 0.0,
            gpu_percent: None,
            top_processes: running.iter().take(8).map(|c| lm_monitor::TopProcess {
                pid: 0, name: c.name.clone(),
                cpu_percent: c.cpu_percent.unwrap_or(0.0),
                memory_bytes: c.memory_used_bytes,
            }).collect(),
        };
        state.monitor.record_history(&point, 5000);
    }
    Ok(out)
}
#[tauri::command]
pub(crate) async fn monitor_docker_containers(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<Vec<DockerContainerMetric>, String> {
    docker_containers_inner(state.inner(), &asset).await
}

/// 多机总览：本机 + SSH/Docker 连接（并发上限 8，单台超时）；

#[tauri::command]
pub(crate) async fn monitor_overview(
    state: State<'_, AppState>,
    assets: Vec<Asset>,
) -> Result<lm_monitor::Overview, String> {
    let monitor = state.monitor.clone();
    let local = tokio::task::spawn_blocking(move || {
        monitor.sample_local(lm_monitor::SampleOptions {
            include_processes: false,
            ..Default::default()
        })
    })
    .await
    .map_err(friendly)??;
    let mut entries = vec![lm_monitor::OverviewEntry {
        source_id: LOCAL_SOURCE.into(),
        name: local.host_name.clone().unwrap_or_else(|| "本机".into()),
        kind: "local".into(),
        online: true,
        cpu_percent: Some(local.cpu_usage_percent),
        memory_percent: Some(local.memory.used_percent),
        disk_percent: local
            .disks
            .iter()
            .find(|d| d.mount_point == "/" || d.mount_point.ends_with(":\\"))
            .map(|d| d.used_percent),
        net_rx_bytes_per_sec: Some(local.net_rx_bytes_per_sec),
        net_tx_bytes_per_sec: Some(local.net_tx_bytes_per_sec),
        load1: Some(local.load_average[0]),
        uptime_secs: Some(local.uptime_secs as f64),
        updated_at_ms: local.sampled_at_ms,
        error: None,
    }];

    let mut join_set = tokio::task::JoinSet::new();
    let semaphore = Arc::new(tokio::sync::Semaphore::new(8));
    for asset in assets {
        let semaphore = semaphore.clone();
        let state = state.inner().clone();
        join_set.spawn(async move {
            let _permit = semaphore.acquire().await;
            let entry = match asset.kind {
                AssetKind::Ssh => {
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(8),
                        remote_sample_inner(&state, &asset),
                    )
                    .await
                    {
                        Ok(Ok(sample)) => lm_monitor::OverviewEntry {
                            source_id: sample.source.clone(),
                            name: asset.name.clone(),
                            kind: "ssh".into(),
                            online: true,
                            cpu_percent: sample.rates.cpu_percent,
                            memory_percent: Some(sample.metrics.mem_used_percent),
                            disk_percent: Some(sample.metrics.disk_used_percent),
                            net_rx_bytes_per_sec: Some(sample.rates.net_rx_bytes_per_sec),
                            net_tx_bytes_per_sec: Some(sample.rates.net_tx_bytes_per_sec),
                            load1: Some(sample.metrics.load1),
                            uptime_secs: Some(sample.metrics.uptime_secs),
                            updated_at_ms: sample.sampled_at_ms,
                            error: if sample.has_previous {
                                None
                            } else {
                                Some("首次采集，CPU/速率需第二次差分".into())
                            },
                        },
                        Ok(Err(e)) => offline_entry(&asset, "ssh", e),
                        Err(_) => offline_entry(&asset, "ssh", "采集超时（8 秒）".into()),
                    }
                }
                AssetKind::Docker => {
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(20),
                        docker_containers_inner(&state, &asset),
                    ).await {
                        Ok(Ok(containers)) => {
                            let running: Vec<&DockerContainerMetric> = containers
                                .iter().filter(|c| c.state == "running").collect();
                            let mem_used: u64 = running.iter()
                                .map(|c| c.memory_used_bytes).sum();
                            let mem_limit: u64 = running.iter()
                                .map(|c| c.memory_limit_bytes).sum();
                            lm_monitor::OverviewEntry {
                                source_id: remote_source(&asset),
                                name: asset.name.clone(),
                                kind: "docker".into(),
                                online: true,
                                cpu_percent: if running.is_empty() { Some(0.0) }
                                    else { Some(running.iter()
                                        .filter_map(|c| c.cpu_percent).sum::<f64>()
                                        / running.len() as f64) },
                                memory_percent: if mem_limit > 0 {
                                    Some(mem_used as f64 / mem_limit as f64 * 100.0)
                                } else { None },
                                disk_percent: None,
                                net_rx_bytes_per_sec: Some(running.iter()
                                    .filter_map(|c| c.net_rx_bytes_per_sec).sum()),
                                net_tx_bytes_per_sec: Some(running.iter()
                                    .filter_map(|c| c.net_tx_bytes_per_sec).sum()),
                                load1: None,
                                uptime_secs: None,
                                updated_at_ms: lm_monitor::now_ms(),
                                error: Some(format!(
                                    "{} 个容器（{} 运行中）；磁盘为宿主机口径未透传",
                                    containers.len(), running.len())),
                            }
                        }
                        Ok(Err(e)) => offline_entry(&asset, "docker", e),
                        Err(_) => offline_entry(&asset, "docker",
                            "Docker 采集超时（20 秒）".into()),
                    }
                }
                other => offline_entry(
                    &asset,
                    other.as_str(),
                    format!("{} 连接不支持资源监控总览", other.as_str()),
                ),
            };
            entry
        });
    }
    while let Some(joined) = join_set.join_next().await {
        if let Ok(entry) = joined {
            entries.push(entry);
        }
    }
    Ok(lm_monitor::overview(entries))
}

fn offline_entry(asset: &Asset, kind: &str, error: String) -> lm_monitor::OverviewEntry {
    lm_monitor::OverviewEntry {
        source_id: remote_source(asset),
        name: asset.name.clone(),
        kind: kind.into(),
        online: false,
        updated_at_ms: lm_monitor::now_ms(),
        error: Some(error),
        ..Default::default()
    }
}

#[tauri::command]
pub(crate) async fn monitor_tray_metrics(
    state: State<'_, AppState>,
) -> Result<lm_monitor::TrayMetrics, String> {
    let monitor = state.monitor.clone();
    tokio::task::spawn_blocking(move || {
        let sample = monitor.sample_local(lm_monitor::SampleOptions {
            include_processes: false,
            ..Default::default()
        })?;
        Ok(lm_monitor::tray_metrics(&sample))
    })
    .await
    .map_err(friendly)?
}

/// 更新托盘读数：标题（Mac/Linux）+ 悬停（Win/Mac，Linux 视宿主）。
/// 托盘不可用时静默（返回 false），不报错打扰。
pub(crate) fn apply_tray_metrics<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    tray: Option<&lm_monitor::TrayMetrics>,
) -> bool {
    let Some(icon) = app.tray_by_id("lmdesk-tray") else {
        return false;
    };
    match tray {
        Some(tray) => {
            let _ = icon.set_title(Some(tray.text.as_str()));
            let _ = icon.set_tooltip(Some(tray.tooltip.as_str()));
        }
        None => {
            let _ = icon.set_title(None::<&str>);
            let _ = icon.set_tooltip(Some("LmDesk"));
        }
    }
    true
}

/// 开/关托盘读数：开启时若采样器未跑则以轻量配置启动（2 秒、无进程
/// 列表）；关闭只清托盘文字，采样器是否继续由 monitor_sampler_stop 决定。
#[tauri::command]
pub(crate) fn monitor_tray_set_enabled(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    interval_ms: Option<u64>,
) -> Result<SamplerStatus, String> {
    let interval_ms = interval_ms.unwrap_or(2000).clamp(500, 60_000);
    if enabled {
        let mut cfg = restore_sampler_config(state.inner()).unwrap_or_default();
        cfg.interval_ms = interval_ms;
        cfg.include_processes = false;
        cfg.tray_enabled = true;
        start_sampler_sub(app, state.inner(), cfg, "tray")
    } else {
        if let Ok(mut subs) = state.monitor.subscribers.lock() {
            subs.remove("tray");
        }
        apply_tray_metrics(&app, None);
        persist_sampler_config(state.inner(), None);
        stop_sampler_if_no_subscribers(&app, state.inner())
    }
}

/// 订阅者配置合并（15）：间隔取最小、进程任一需要就采、历史任一开启、
/// 托盘任一开启；关面板不误关托盘/告警采样。
fn effective_sampler_config(state: &AppState) -> SamplerConfig {
    let guard = match state.monitor.subscribers.lock() {
        Ok(g) => g,
        Err(_) => return SamplerConfig::default(),
    };
    let mut iter = guard.values();
    let Some(first) = iter.next() else { return SamplerConfig::default() };
    let mut eff = first.clone();
    for cfg in iter {
        eff.interval_ms = eff.interval_ms.min(cfg.interval_ms);
        eff.include_processes |= cfg.include_processes;
        eff.process_limit = if eff.process_limit == 0 || cfg.process_limit == 0 {
            0
        } else { eff.process_limit.max(cfg.process_limit) };
        eff.history_enabled |= cfg.history_enabled;
        eff.history_interval_ms = eff.history_interval_ms.min(cfg.history_interval_ms);
        eff.tray_enabled |= cfg.tray_enabled;
    }
    eff.normalized()
}
/// 采样配置持久化（15）：加密库 monitor_sampler_config，重启恢复。
pub(crate) fn persist_sampler_config(state: &AppState, config: Option<&SamplerConfig>) {
    let cfg = config.cloned().unwrap_or_else(|| effective_sampler_config(state));
    let _ = with_store_state(state, |s| {
        s.guard_state_set("monitor_sampler_config",
            serde_json::to_value(&cfg).unwrap_or_default(), None).map_err(friendly)
    });
}
fn restore_sampler_config(state: &AppState) -> Option<SamplerConfig> {
    with_store_state(state, |s| s.guard_state_get("monitor_sampler_config")
        .map_err(friendly)).ok().flatten()
        .and_then(|g| serde_json::from_value(g.value).ok())
}
fn stop_sampler_if_no_subscribers(app: &tauri::AppHandle, state: &AppState)
    -> Result<SamplerStatus, String> {
    let empty = state.monitor.subscribers.lock()
        .map(|g| g.is_empty()).unwrap_or(true);
    if empty {
        if let Some(handle) = state.monitor.sampler.lock().map_err(friendly)?.take() {
            handle.stop.store(true, Ordering::SeqCst);
        }
        apply_tray_metrics(app, None);
    } else if let Some(handle) = state.monitor.sampler.lock().map_err(friendly)?.as_ref() {
        *handle.config.lock().map_err(friendly)? = effective_sampler_config(state);
    }
    sampler_status(state)
}

// ---------- 采样器（事件推送） ----------

fn sampler_status(state: &AppState) -> Result<SamplerStatus, String> {
    let guard = state.monitor.sampler.lock().map_err(friendly)?;
    Ok(match guard.as_ref() {
        Some(handle) => SamplerStatus {
            running: true,
            config: Some(handle.config.lock().map_err(friendly)?.clone()),
            last_sampled_at_ms: handle.last_sampled_at_ms.load(Ordering::SeqCst),
            samples_emitted: handle.samples_emitted.load(Ordering::SeqCst),
            history_rows_written: handle.history_rows_written.load(Ordering::SeqCst),
            subscribers: state.monitor.subscribers.lock()
                .map(|g| g.keys().cloned().collect()).unwrap_or_default(),
        },
        None => SamplerStatus::default(),
    })
}

fn start_sampler(
    app: tauri::AppHandle,
    state: &AppState,
    config: SamplerConfig,
) -> Result<SamplerStatus, String> {
    start_sampler_sub(app, state, config, "panel")
}
fn start_sampler_sub(
    app: tauri::AppHandle,
    state: &AppState,
    config: SamplerConfig,
    subscriber: &str,
) -> Result<SamplerStatus, String> {
    config.validate()?;
    if let Ok(mut subs) = state.monitor.subscribers.lock() {
        subs.insert(subscriber.to_string(), config.normalized());
    }
    let config = effective_sampler_config(state);
    persist_sampler_config(state, Some(&config));
    state
        .monitor
        .history_enabled
        .store(config.history_enabled, Ordering::SeqCst);
    state
        .monitor
        .retention_days
        .store(config.retention_days.max(0) as u64, Ordering::SeqCst);
    // 已在跑：只更新配置（间隔/开关下一帧生效），不重启线程
    {
        let guard = state.monitor.sampler.lock().map_err(friendly)?;
        if let Some(handle) = guard.as_ref() {
            *handle.config.lock().map_err(friendly)? = config;
            drop(guard);
            return sampler_status(state);
        }
    }
    let handle = SamplerHandle {
        stop: Arc::new(AtomicBool::new(false)),
        config: Arc::new(Mutex::new(config)),
        last_sampled_at_ms: Arc::new(AtomicI64::new(0)),
        samples_emitted: Arc::new(AtomicU64::new(0)),
        history_rows_written: Arc::new(AtomicU64::new(0)),
    };
    let stop = handle.stop.clone();
    let config_ref = handle.config.clone();
    let last_at = handle.last_sampled_at_ms.clone();
    let emitted = handle.samples_emitted.clone();
    let written = handle.history_rows_written.clone();
    let monitor = state.monitor.clone();
    std::thread::Builder::new()
        .name("lmdesk-monitor-sampler".into())
        .spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let config = match config_ref.lock() {
                    Ok(g) => g.clone(),
                    Err(_) => break,
                };
                let started = std::time::Instant::now();
                if let Ok(sample) = monitor.sample_local(lm_monitor::SampleOptions {
                    include_processes: config.include_processes,
                    process_limit: config.process_limit,
                    sort: lm_monitor::ProcessSort::Cpu,
                }) {
                    let point = lm_monitor::HistoryPoint::from_local(LOCAL_SOURCE, &sample);
                    if let Ok(mut ring) = monitor.ring.lock() {
                        ring.push(point.clone());
                    }
                    if config.history_enabled {
                        let before = monitor
                            .last_history_write_ms
                            .lock()
                            .ok()
                            .and_then(|g| g.get(LOCAL_SOURCE).copied());
                        monitor.record_history(&point, config.history_interval_ms as i64);
                        let after = monitor
                            .last_history_write_ms
                            .lock()
                            .ok()
                            .and_then(|g| g.get(LOCAL_SOURCE).copied());
                        if after != before {
                            written.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    if config.tray_enabled {
                        apply_tray_metrics(&app, Some(&lm_monitor::tray_metrics(&sample)));
                    }
                    last_at.store(sample.sampled_at_ms, Ordering::SeqCst);
                    emitted.fetch_add(1, Ordering::SeqCst);
                    let _ = app.emit("monitor-sample", &sample);
                }
                let interval = std::time::Duration::from_millis(config.interval_ms);
                let elapsed = started.elapsed();
                if elapsed < interval {
                    // 分段睡，stop 时尽快退出
                    let mut remaining = interval - elapsed;
                    while remaining > std::time::Duration::ZERO
                        && !stop.load(Ordering::SeqCst)
                    {
                        let step = remaining.min(std::time::Duration::from_millis(100));
                        std::thread::sleep(step);
                        remaining -= step;
                    }
                }
            }
        })
        .map_err(|e| format!("启动监控采样线程失败：{e}"))?;
    *state.monitor.sampler.lock().map_err(friendly)? = Some(handle);
    sampler_status(state)
}

/// 启动/更新采样器：按 interval_ms 推送 `monitor-sample` 事件，
/// 历史按 history_interval_ms 落盘。重复调用只更新配置。
#[tauri::command]
pub(crate) fn monitor_sampler_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config: Option<SamplerConfig>,
    subscriber: Option<String>,
) -> Result<SamplerStatus, String> {
    let config = config
        .or_else(|| restore_sampler_config(state.inner()))
        .unwrap_or_default();
    start_sampler_sub(app, state.inner(), config,
        subscriber.as_deref().unwrap_or("panel"))
}

#[tauri::command]
pub(crate) fn monitor_sampler_stop(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    subscriber: Option<String>,
) -> Result<SamplerStatus, String> {
    if let Ok(mut subs) = state.monitor.subscribers.lock() {
        subs.remove(subscriber.as_deref().unwrap_or("panel"));
    }
    stop_sampler_if_no_subscribers(&app, state.inner())
}

#[tauri::command]
pub(crate) fn monitor_sampler_status(
    state: State<'_, AppState>,
) -> Result<SamplerStatus, String> {
    sampler_status(state.inner())
}

// ---------- 二期：历史 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct HistoryConfig {
    pub enabled: bool,
    pub retention_days: i64,
}

#[tauri::command]
pub(crate) fn monitor_history_config(
    state: State<'_, AppState>,
    enabled: Option<bool>,
    retention_days: Option<i64>,
) -> Result<HistoryConfig, String> {
    if let Some(days) = retention_days {
        if days < 0 { return Err("历史保留天数不能为负数（0 表示永久保留）".into()); }
    }
    if let Some(enabled) = enabled {
        state.monitor.history_enabled.store(enabled, Ordering::SeqCst);
    }
    if let Some(days) = retention_days {
        state
            .monitor
            .retention_days
            .store(days.min(3650) as u64, Ordering::SeqCst);
    }
    let config = HistoryConfig {
        enabled: state.monitor.history_enabled.load(Ordering::SeqCst),
        retention_days: state.monitor.retention_days.load(Ordering::SeqCst) as i64,
    };
    persist_sampler_config(state.inner(), None);
    Ok(config)
}

/// 历史区间查询（超 max_points 自动降采样）；source 缺省本机。
#[tauri::command]
pub(crate) fn monitor_history_query(
    state: State<'_, AppState>,
    source: Option<String>,
    from_ms: i64,
    to_ms: i64,
    max_points: Option<usize>,
) -> Result<Vec<lm_monitor::HistoryPoint>, String> {
    let source = source.unwrap_or_else(|| LOCAL_SOURCE.into());
    state.monitor.with_history(|store| {
        store.query(&source, from_ms, to_ms, max_points.unwrap_or(1000))
    })
}

/// 点击时刻回溯：离 ts 最近一帧（含当时 Top 进程）。
#[tauri::command]
pub(crate) fn monitor_history_at(
    state: State<'_, AppState>,
    source: Option<String>,
    ts_ms: i64,
) -> Result<Option<lm_monitor::HistoryPoint>, String> {
    let source = source.unwrap_or_else(|| LOCAL_SOURCE.into());
    state.monitor.with_history(|store| store.nearest(&source, ts_ms))
}

#[tauri::command]
pub(crate) fn monitor_history_events(
    state: State<'_, AppState>,
    source: Option<String>,
    from_ms: i64,
    to_ms: i64,
    thresholds: Option<lm_monitor::EventThresholds>,
) -> Result<Vec<lm_monitor::HistoryEvent>, String> {
    let source = source.unwrap_or_else(|| LOCAL_SOURCE.into());
    state.monitor.with_history(|store| {
        store.events(&source, from_ms, to_ms, &thresholds.unwrap_or_default())
    })
}

/// 内存环形缓冲最近帧（采样器运行期间的 5 分钟曲线，未落盘部分）。
#[tauri::command]
pub(crate) fn monitor_recent_points(
    state: State<'_, AppState>,
) -> Result<Vec<lm_monitor::HistoryPoint>, String> {
    Ok(state.monitor.ring.lock().map_err(friendly)?.points())
}

#[tauri::command]
pub(crate) fn monitor_history_stats(
    state: State<'_, AppState>,
) -> Result<lm_monitor::HistoryStats, String> {
    state.monitor.with_history(|store| store.stats())
}

#[tauri::command]
pub(crate) fn monitor_history_prune(
    state: State<'_, AppState>,
    retention_days: Option<i64>,
) -> Result<usize, String> {
    let days = retention_days
        .unwrap_or_else(|| state.monitor.retention_days.load(Ordering::SeqCst) as i64);
    if days < 0 { return Err("历史保留天数不能为负数（0 表示永久保留）".into()); }
    state.monitor.with_history(|store| {
        store.prune(days, 500_000, lm_monitor::now_ms())
    })
}

// ---------- 三期：GPU/SMART/文件占用（本机） ----------

#[tauri::command]
pub(crate) async fn monitor_gpu() -> Result<lm_monitor::GpuReport, String> {
    tokio::task::spawn_blocking(lm_monitor::collect_gpu)
        .await
        .map_err(friendly)
}

#[tauri::command]
pub(crate) async fn monitor_smart() -> Result<lm_monitor::SmartReport, String> {
    tokio::task::spawn_blocking(lm_monitor::collect_smart)
        .await
        .map_err(friendly)
}

/// SMART 手动刷新（18）：绕过缓存/退避立即重采。
#[tauri::command]
pub(crate) async fn monitor_smart_refresh() -> Result<lm_monitor::SmartReport, String> {
    tokio::task::spawn_blocking(lm_monitor::collect_smart_refresh)
        .await
        .map_err(friendly)
}

/// 手动清理预计删除量（14）。
#[tauri::command]
pub(crate) fn monitor_history_prune_preview(
    state: State<'_, AppState>,
    retention_days: Option<i64>,
) -> Result<usize, String> {
    let days = retention_days
        .unwrap_or_else(|| state.monitor.retention_days.load(Ordering::SeqCst) as i64);
    state.monitor.with_history(|store| {
        store.prune_preview(days, lm_monitor::now_ms())
    })
}

#[tauri::command]
pub(crate) async fn monitor_file_holders(
    path: String,
) -> Result<lm_monitor::FileHolderReport, String> {
    tokio::task::spawn_blocking(move || lm_monitor::collect_file_holders(&path))
        .await
        .map_err(friendly)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_config_normalizes() {
        let config = SamplerConfig {
            interval_ms: 10,
            history_interval_ms: 1,
            retention_days: 9999,
            ..Default::default()
        }
        .normalized();
        assert_eq!(config.interval_ms, 500);
        assert_eq!(config.history_interval_ms, 1000);
        assert_eq!(config.retention_days, 3650);
        // 前端只传部分字段也能反序列化
        let partial: SamplerConfig =
            serde_json::from_str(r#"{"interval_ms":2000}"#).unwrap();
        assert_eq!(partial.interval_ms, 2000);
        assert!(partial.include_processes);
        assert_eq!(partial.retention_days, 7);
    }

    #[test]
    fn evict_source_clears_monitor_caches() {
        // MON-03：删源清差分基线/节流，Docker 过期差分一并清、新的留
        let state = MonitorState::new();
        state.remote_prev.lock().unwrap().insert(
            "a1".into(),
            (lm_ssh::ServerMetrics::default(), std::time::Instant::now()),
        );
        state.last_history_write_ms.lock().unwrap()
            .insert("a1".into(), 123);
        let now = lm_monitor::now_ms();
        state.docker_prev.lock().unwrap()
            .insert("old".into(), (0, 0, 0, 0, now - 601_000));
        state.docker_prev.lock().unwrap()
            .insert("new".into(), (0, 0, 0, 0, now));
        state.evict_source("a1");
        assert!(state.remote_prev.lock().unwrap().is_empty());
        assert!(state.last_history_write_ms.lock().unwrap().is_empty());
        let docker = state.docker_prev.lock().unwrap();
        assert!(!docker.contains_key("old"));
        assert!(docker.contains_key("new"));
    }

    #[test]
    fn remote_source_prefers_asset_id() {
        let mut asset = Asset {
            id: "a1".into(),
            name: "srv".into(),
            kind: AssetKind::Ssh,
            group: None,
            host: Some("10.0.0.1".into()),
            port: None,
            username: None,
            password: None,
            database: None,
            extra: serde_json::json!({}),
            created_at: 0,
            updated_at: 0,
            last_connected_at: None,
            deleted_at: None,
            favorite: false,
            tags: Vec::new(),
        };
        assert_eq!(remote_source(&asset), "a1");
        asset.id = String::new();
        assert_eq!(remote_source(&asset), "ssh:10.0.0.1");
    }
}
