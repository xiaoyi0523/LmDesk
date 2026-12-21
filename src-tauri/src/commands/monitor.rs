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
    pub retention_days: u32,
    #[serde(default)]
    pub tray_enabled: bool,
}

fn default_interval_ms() -> u64 { 1000 }
fn default_history_interval_ms() -> u64 { 5000 }
fn default_retention_days() -> u32 { 7 }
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
        self.retention_days = self.retention_days.min(365);
        self
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct SamplerStatus {
    pub running: bool,
    pub config: Option<SamplerConfig>,
    pub last_sampled_at_ms: i64,
    pub samples_emitted: u64,
    pub history_rows_written: u64,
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
        let retention = self.retention_days.load(Ordering::SeqCst) as u32;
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
) -> Result<(), String> {
    let mut collector = state.monitor.collector.lock().map_err(friendly)?;
    collector.kill_process(pid, force.unwrap_or(false))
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

/// 多机总览：本机 + 传入的 SSH 连接（并发采集，单台 8 秒超时）；
/// Docker 主机指标未接入（容器指标走 docker_stats），条目明确标注。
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
    for asset in assets {
        let state = state.inner().clone();
        join_set.spawn(async move {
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
                AssetKind::Docker => offline_entry(
                    &asset,
                    "docker",
                    "Docker 主机指标未接入（容器指标见 docker_stats）".into(),
                ),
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
) -> Result<SamplerStatus, String> {
    if enabled {
        let running = state
            .monitor
            .sampler
            .lock()
            .map_err(friendly)?
            .is_some();
        if running {
            if let Some(handle) = state.monitor.sampler.lock().map_err(friendly)?.as_ref() {
                handle.config.lock().map_err(friendly)?.tray_enabled = true;
            }
        } else {
            start_sampler(
                app,
                state.inner(),
                SamplerConfig {
                    interval_ms: 2000,
                    include_processes: false,
                    tray_enabled: true,
                    ..Default::default()
                },
            )?;
        }
    } else {
        if let Some(handle) = state.monitor.sampler.lock().map_err(friendly)?.as_ref() {
            handle.config.lock().map_err(friendly)?.tray_enabled = false;
        }
        apply_tray_metrics(&app, None);
    }
    sampler_status(state.inner())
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
        },
        None => SamplerStatus::default(),
    })
}

fn start_sampler(
    app: tauri::AppHandle,
    state: &AppState,
    config: SamplerConfig,
) -> Result<SamplerStatus, String> {
    let config = config.normalized();
    state
        .monitor
        .history_enabled
        .store(config.history_enabled, Ordering::SeqCst);
    state
        .monitor
        .retention_days
        .store(config.retention_days as u64, Ordering::SeqCst);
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
) -> Result<SamplerStatus, String> {
    start_sampler(app, state.inner(), config.unwrap_or_default())
}

#[tauri::command]
pub(crate) fn monitor_sampler_stop(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<SamplerStatus, String> {
    if let Some(handle) = state.monitor.sampler.lock().map_err(friendly)?.take() {
        handle.stop.store(true, Ordering::SeqCst);
    }
    apply_tray_metrics(&app, None);
    sampler_status(state.inner())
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
    pub retention_days: u32,
}

#[tauri::command]
pub(crate) fn monitor_history_config(
    state: State<'_, AppState>,
    enabled: Option<bool>,
    retention_days: Option<u32>,
) -> HistoryConfig {
    if let Some(enabled) = enabled {
        state.monitor.history_enabled.store(enabled, Ordering::SeqCst);
    }
    if let Some(days) = retention_days {
        state
            .monitor
            .retention_days
            .store(days.min(365) as u64, Ordering::SeqCst);
    }
    HistoryConfig {
        enabled: state.monitor.history_enabled.load(Ordering::SeqCst),
        retention_days: state.monitor.retention_days.load(Ordering::SeqCst) as u32,
    }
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
    retention_days: Option<u32>,
) -> Result<usize, String> {
    let days = retention_days
        .unwrap_or_else(|| state.monitor.retention_days.load(Ordering::SeqCst) as u32);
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
        assert_eq!(config.retention_days, 365);
        // 前端只传部分字段也能反序列化
        let partial: SamplerConfig =
            serde_json::from_str(r#"{"interval_ms":2000}"#).unwrap();
        assert_eq!(partial.interval_ms, 2000);
        assert!(partial.include_processes);
        assert_eq!(partial.retention_days, 7);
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
