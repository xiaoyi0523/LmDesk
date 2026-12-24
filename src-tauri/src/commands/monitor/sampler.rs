use super::*;

/// 订阅者配置合并（15）：间隔取最小、进程任一需要就采、历史任一开启、
/// 托盘任一开启；关面板不误关托盘/告警采样。
pub(super) fn effective_sampler_config(state: &AppState) -> SamplerConfig {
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
pub(super) fn restore_sampler_config(state: &AppState) -> Option<SamplerConfig> {
    with_store_state(state, |s| s.guard_state_get("monitor_sampler_config")
        .map_err(friendly)).ok().flatten()
        .and_then(|g| serde_json::from_value(g.value).ok())
}
pub(super) fn stop_sampler_if_no_subscribers(app: &tauri::AppHandle, state: &AppState)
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

pub(super) fn sampler_status(state: &AppState) -> Result<SamplerStatus, String> {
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

pub(super) fn start_sampler(
    app: tauri::AppHandle,
    state: &AppState,
    config: SamplerConfig,
) -> Result<SamplerStatus, String> {
    start_sampler_sub(app, state, config, "panel")
}
pub(super) fn start_sampler_sub(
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
