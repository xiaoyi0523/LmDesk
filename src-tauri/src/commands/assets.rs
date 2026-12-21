//! 命令层分组：assets（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

#[tauri::command]
pub(crate) fn asset_export(state: State<'_, AppState>, password: Option<String>) -> Result<String, String> {
    let pw = password.as_deref().filter(|p| !p.is_empty());
    with_store(&state, |s| s.export_json_encrypted(pw).map_err(friendly))
}

#[tauri::command]
pub(crate) fn asset_import(state: State<'_, AppState>, json: String, password: Option<String>) -> Result<usize, String> {
    let pw = password.as_deref().filter(|p| !p.is_empty());
    let count = with_store(&state, |s| s.import_json_encrypted(&json, pw).map_err(friendly))?;
    // 导入可能覆盖已有连接参数，全部连接失效重连
    clear_connection_caches(&state);
    Ok(count)
}

#[tauri::command]
pub(crate) fn asset_trash_list(state: State<'_, AppState>) -> Result<Vec<Asset>, String> {
    with_store(&state, |s| s.trash_list().map_err(friendly))
}
#[tauri::command]
pub(crate) fn asset_restore(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| s.restore(&id).map_err(friendly))
}
#[tauri::command]
pub(crate) fn asset_purge(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let purged = with_store(&state, |s| s.purge(&id).map_err(friendly))?;
    if purged {
        evict_asset_caches(&state, &id, None);
    }
    Ok(purged)
}
#[tauri::command]
pub(crate) fn asset_empty_trash(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| s.empty_trash().map_err(friendly))
}


// ---- 最近打开 ----
#[tauri::command]
pub(crate) fn recent_record(state: State<'_, AppState>, asset_id: String) -> Result<bool, String> {
    with_store(&state, |s| s.recent_record(&asset_id).map_err(friendly))
}
#[tauri::command]
pub(crate) fn recent_list(state: State<'_, AppState>, limit: i64) -> Result<Vec<lm_core::RecentAsset>, String> {
    with_store(&state, |s| s.recent_list(limit).map_err(friendly))
}
#[tauri::command]
pub(crate) fn recent_remove(state: State<'_, AppState>, asset_id: String) -> Result<bool, String> {
    with_store(&state, |s| s.recent_remove(&asset_id).map_err(friendly))
}
#[tauri::command]
pub(crate) fn recent_clear(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| s.recent_clear().map_err(friendly))
}


#[tauri::command]
pub(crate) fn tunnel_list(state: State<'_, AppState>) -> Result<Vec<lm_core::TunnelConfig>, String> {
    with_store(&state, |s| s.tunnel_list().map_err(friendly))
}

#[tauri::command]
pub(crate) fn tunnel_create(
    state: State<'_, AppState>,
    config: lm_core::TunnelConfig,
) -> Result<lm_core::TunnelConfig, String> {
    with_store(&state, |s| s.tunnel_create(config).map_err(friendly))
}

#[tauri::command]
pub(crate) fn tunnel_update(
    state: State<'_, AppState>,
    config: lm_core::TunnelConfig,
) -> Result<lm_core::TunnelConfig, String> {
    with_store(&state, |s| s.tunnel_update(config).map_err(friendly))
}

#[tauri::command]
pub(crate) fn tunnel_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    if let Ok(mut guard) = state.tunnels.lock() {
        if let Some(handle) = guard.remove(&id) {
            handle.stop();
        }
    }
    with_store(&state, |s| s.tunnel_delete(&id).map_err(friendly))
}

#[derive(Serialize)]
pub struct TunnelStatus {
    pub id: String,
    pub running: bool,
    pub local_addr: Option<String>,
    pub stats: lm_ssh::TunnelStats,
}

pub(crate) fn tunnel_status_of(state: &State<'_, AppState>, id: &str) -> TunnelStatus {
    if let Ok(guard) = state.tunnels.lock() {
        if let Some(handle) = guard.get(id) {
            return TunnelStatus {
                id: id.to_string(),
                running: true,
                local_addr: handle.local_addr().map(|a| a.to_string()),
                stats: handle.stats(),
            };
        }
    }
    TunnelStatus {
        id: id.to_string(),
        running: false,
        local_addr: None,
        stats: lm_ssh::TunnelStats::default(),
    }
}

/// 启动隧道：按配置绑定的 SSH 连接建连接，三种类型分别启动。
#[tauri::command]
pub(crate) async fn tunnel_start(state: State<'_, AppState>, id: String) -> Result<TunnelStatus, String> {
    let (config, ssh_asset) = with_store(&state, |s| {
        let config = s
            .tunnel_list()
            .map_err(friendly)?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "隧道配置不存在".to_string())?;
        let ssh_id = config
            .ssh_asset_id
            .clone()
            .ok_or_else(|| "隧道未绑定 SSH 连接，请先编辑绑定".to_string())?;
        let asset = s
            .get(&ssh_id)
            .map_err(friendly)?
            .ok_or_else(|| "绑定的 SSH 连接不存在".to_string())?;
        Ok((config, asset))
    })?;
    let already_running = state
        .tunnels
        .lock()
        .map(|g| g.contains_key(&id))
        .unwrap_or(false);
    if already_running {
        return Ok(tunnel_status_of(&state, &id));
    }
    let conn = ssh_conn(&state, &ssh_asset).await?;
    let bind = format!("{}:{}", config.bind_host, config.bind_port);
    let handle = match config.kind.as_str() {
        "local" => {
            conn.start_local_tunnel(
                &bind,
                config.target_host.as_deref().unwrap_or_default(),
                config.target_port.unwrap_or(0),
            )
            .await
        }
        "dynamic" => conn.start_dynamic_tunnel(&bind).await,
        "remote" => {
            conn.start_remote_tunnel(
                &config.bind_host,
                config.bind_port,
                config.target_host.as_deref().unwrap_or_default(),
                config.target_port.unwrap_or(0),
            )
            .await
        }
        other => return Err(format!("未知隧道类型: {other}")),
    }
    .map_err(friendly)?;
    state
        .tunnels
        .lock()
        .map_err(friendly)?
        .insert(id.clone(), handle);
    Ok(tunnel_status_of(&state, &id))
}

#[tauri::command]
pub(crate) fn tunnel_stop(state: State<'_, AppState>, id: String) -> Result<TunnelStatus, String> {
    if let Ok(mut guard) = state.tunnels.lock() {
        if let Some(handle) = guard.remove(&id) {
            handle.stop();
        }
    }
    Ok(tunnel_status_of(&state, &id))
}

#[tauri::command]
pub(crate) fn tunnel_status(state: State<'_, AppState>) -> Result<Vec<TunnelStatus>, String> {
    let configs = with_store(&state, |s| s.tunnel_list().map_err(friendly))?;
    Ok(configs
        .iter()
        .map(|c| tunnel_status_of(&state, &c.id))
        .collect())
}

#[tauri::command]
pub(crate) fn history_list(
    state: State<'_, AppState>,
    search: Option<String>,
    asset_id: Option<String>,
    only_favorite: bool,
    limit: usize,
) -> Result<Vec<lm_core::QueryHistory>, String> {
    with_store(&state, |s| {
        s.history_list(search.as_deref(), asset_id.as_deref(), only_favorite, limit)
            .map_err(friendly)
    })
}

#[tauri::command]
pub(crate) fn history_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    with_store(&state, |s| s.history_delete(&id).map_err(friendly))
}

#[tauri::command]
pub(crate) fn history_clear(state: State<'_, AppState>, keep_favorites: bool) -> Result<usize, String> {
    with_store(&state, |s| s.history_clear(keep_favorites).map_err(friendly))
}

#[tauri::command]
pub(crate) fn history_set_favorite(
    state: State<'_, AppState>,
    id: String,
    favorite: bool,
) -> Result<bool, String> {
    with_store(&state, |s| {
        s.history_set_favorite(&id, favorite).map_err(friendly)
    })
}

/// 按设置 query_history_retention_days 清理过期历史，返回删除条数。
#[tauri::command]
pub(crate) fn history_cleanup(state: State<'_, AppState>) -> Result<usize, String> {
    with_store(&state, |s| {
        let days = s
            .setting_get("query_history_retention_days")
            .map_err(friendly)?
            .and_then(|v| v.trim().parse::<i64>().ok());
        s.history_cleanup(days).map_err(friendly)
    })
}

/// 单连接探活：各类型用各自连接测试，8 秒超时。
pub(crate) async fn probe_asset(state: &AppState, asset: &Asset) -> Result<(), String> {
    let probe = async {
        match asset.kind {
            AssetKind::Ssh => {
                let conn = lm_ssh::SshConnection::connect(&ssh_params_with_settings_state(state, asset)?)
                    .await
                    .map_err(friendly)?;
                let out = conn.exec_command("true").await.map_err(friendly)?;
                let _ = conn.disconnect().await;
                if out.exit_code.unwrap_or(1) == 0 {
                    Ok(())
                } else {
                    Err("SSH 探活命令执行失败".to_string())
                }
            }
            AssetKind::Docker => {
                let client = lm_docker::DockerClient::connect(&docker_params(asset))
                    .await
                    .map_err(friendly)?;
                client.ping().await.map(|_| ()).map_err(friendly)
            }
            AssetKind::Ftp => {
                let mut client = lm_transfer::FtpClient::connect(&ftp_params(asset)?)
                    .await
                    .map_err(friendly)?;
                let _ = client.quit().await;
                Ok(())
            }
            AssetKind::Telnet => {
                let params = lm_remote::TelnetParams {
                    host: asset.host.clone().ok_or("Telnet 连接缺少主机")?,
                    port: asset.port.unwrap_or(23),
                    connect_timeout_secs: 8,
                };
                lm_remote::TelnetConnection::connect(&params)
                    .await
                    .map(|_| ())
                    .map_err(friendly)
            }
            AssetKind::LocalTerminal => {
                let params = lm_remote::local_terminal::LocalTerminalParams::from_extra(
                    &asset.extra,
                    80,
                    24,
                );
                lm_remote::local_terminal::validate_local_terminal(&params)
                    .map(|_| ())
                    .map_err(friendly)
            }
            AssetKind::Serial => {
                let want = asset
                    .extra
                    .get("port")
                    .and_then(|v| v.as_str())
                    .or(asset.host.as_deref())
                    .unwrap_or_default()
                    .to_string();
                let ports = lm_remote::list_serial_ports().map_err(friendly)?;
                if ports.iter().any(|p| p.port_name == want) {
                    Ok(())
                } else {
                    Err(format!("串口 {want} 不存在或未插入"))
                }
            }
            kind => {
                let driver = driver_for(kind)?;
                let params = resolve_db_params(state, asset).await?;
                driver.test_connection(&params).await.map_err(friendly)
            }
        }
    };
    match tokio::time::timeout(std::time::Duration::from_secs(8), probe).await {
        Ok(r) => r,
        Err(_) => Err("健康检查超时（8 秒）".to_string()),
    }
}

pub(crate) async fn health_check_one(
    state: &State<'_, AppState>,
    asset: &Asset,
) -> Result<lm_core::AssetHealth, String> {
    health_check_one_state(state.inner(), asset).await
}

/// 单连接探活+记录（命令层与后端巡检共用同一份逻辑）。
pub(crate) async fn health_check_one_state(
    state: &AppState,
    asset: &Asset,
) -> Result<lm_core::AssetHealth, String> {
    let started = std::time::Instant::now();
    let result = probe_asset(state, asset).await;
    let latency = started.elapsed().as_millis() as i64;
    with_store_state(state, |s| {
        s.health_record(
            &asset.id,
            result.is_ok(),
            Some(latency),
            result.as_ref().err().map(|e| e.as_str()),
        )
        .map_err(friendly)
    })
}

#[tauri::command]
pub(crate) async fn asset_health_check(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<lm_core::AssetHealth, String> {
    health_check_one(&state, &asset).await
}

/// 一键检测全部连接（并发探活，逐个记录）。
#[tauri::command]
pub(crate) async fn asset_health_check_all(
    state: State<'_, AppState>,
) -> Result<Vec<lm_core::AssetHealth>, String> {
    health_check_all_state(state.inner()).await
}

/// 全量并发探活+逐个记录（手动检测与后端定时巡检共用）。
/// 已有全量检测在跑时不重复探活，直接返回现有记录（防巡检与手动撞车）。
pub(crate) async fn health_check_all_state(
    state: &AppState,
) -> Result<Vec<lm_core::AssetHealth>, String> {
    use std::sync::atomic::Ordering;
    if state
        .health_checking_all
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return with_store_state(state, |s| s.health_list().map_err(friendly));
    }
    // 无论成败都复位标志（探活 panic 时 JoinSet 任务独立，主流程仍走到这里）
    struct ResetGuard(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _guard = ResetGuard(state.health_checking_all.clone());

    let assets = with_store_state(state, |s| s.list(None).map_err(friendly))?;
    let mut set = tokio::task::JoinSet::new();
    for asset in assets {
        let state = state.clone();
        set.spawn(async move {
            let started = std::time::Instant::now();
            let result = probe_asset(&state, &asset).await;
            (asset, result, started.elapsed().as_millis() as i64)
        });
    }
    let mut out = Vec::new();
    while let Some(joined) = set.join_next().await {
        let (asset, result, latency) = joined.map_err(friendly)?;
        let health = with_store_state(state, |s| {
            s.health_record(
                &asset.id,
                result.is_ok(),
                Some(latency),
                result.as_ref().err().map(|e| e.as_str()),
            )
            .map_err(friendly)
        })?;
        out.push(health);
    }
    Ok(out)
}

/// 后端健康巡检循环（托盘常驻时窗口隐藏也继续跑，前端定时器在隐藏时会被
/// WebView 节流甚至停摆，所以巡检以这里为准）。
/// 每 30 秒醒一次：重读 setting health_check_interval_minutes（改间隔即时
/// 生效，至多等一轮 30 秒），连接库未解锁或间隔为 0 时跳过；距上次巡检
/// 达到间隔才并发 probe 全部连接并记录，完成后 emit health-patrol-done
/// 让前端只读刷新状态点。首次巡检在启动后一个间隔时（不与解锁/打开自动
/// 检测撞车）；长时间未解锁后解锁，距上次已超间隔，会在 30 秒内补巡一轮。
pub(crate) async fn health_patrol_loop<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    let mut last_run = std::time::Instant::now();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        let interval_minutes = match with_store_state(&state, |s| {
            s.setting_get("health_check_interval_minutes")
                .map_err(friendly)
        }) {
            Ok(Some(v)) => v.trim().parse::<i64>().unwrap_or(0),
            // 未解锁 / 未设置 / 读失败：本轮跳过，下一轮重读
            _ => continue,
        };
        if interval_minutes <= 0 {
            continue;
        }
        if last_run.elapsed() < std::time::Duration::from_secs((interval_minutes as u64) * 60) {
            continue;
        }
        last_run = std::time::Instant::now();
        match health_check_all_state(&state).await {
            Ok(records) => {
                let _ = app.emit("health-patrol-done", records);
            }
            Err(e) => eprintln!("[LmDesk] 后端健康巡检失败：{e}"),
        }
    }
}

#[tauri::command]
pub(crate) fn asset_health_list(state: State<'_, AppState>) -> Result<Vec<lm_core::AssetHealth>, String> {
    with_store(&state, |s| s.health_list().map_err(friendly))
}
