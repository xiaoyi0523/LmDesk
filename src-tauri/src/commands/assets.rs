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
pub(crate) async fn tunnel_update<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    config: lm_core::TunnelConfig,
) -> Result<lm_core::TunnelConfig, String> {
    let old_config = with_store(&state, |s| {
        s.tunnel_list().map_err(friendly)?.into_iter().find(|c| c.id == config.id)
            .ok_or_else(|| "隧道配置不存在".to_string())
    })?;
    let was_running = state.tunnels.lock().map(|g| g.contains_key(&config.id)).unwrap_or(false);
    let saved = with_store(&state, |s| s.tunnel_update(config.clone()).map_err(friendly))?;
    if was_running {
        // 热编辑：停旧起新；新配置启动失败回滚旧配置并重启旧隧道
        stop_tunnel_inner(state.inner(), &config.id);
        match start_tunnel_inner(&app, state.inner(), &config.id).await {
            Ok(_) => {}
            Err(e) => {
                let _ = with_store(&state, |s| s.tunnel_update(old_config).map_err(friendly));
                let rollback = start_tunnel_inner(&app, state.inner(), &config.id).await;
                return Err(match rollback {
                    Ok(_) => format!("新隧道配置启动失败已回滚旧配置并恢复运行: {e}"),
                    Err(re) => format!("新隧道配置启动失败: {e}；回滚旧配置重启也失败: {re}"),
                });
            }
        }
    }
    Ok(saved)
}

#[tauri::command]
pub(crate) fn tunnel_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    stop_tunnel_inner(state.inner(), &id);
    with_store(&state, |s| s.tunnel_delete(&id).map_err(friendly))
}

#[derive(Serialize, Clone)]
pub struct TunnelStatus {
    pub id: String,
    pub running: bool,
    pub local_addr: Option<String>,
    pub stats: lm_ssh::TunnelStats,
    pub state: String,
    pub active_connections: u64,
    pub reconnects: u64,
    pub last_error: Option<String>,
    pub last_probe_unix: u64,
}

pub(crate) fn tunnel_status_of(state: &State<'_, AppState>, id: &str) -> TunnelStatus {
    if let Ok(guard) = state.tunnels.lock() {
        if let Some(handle) = guard.get(id) {
            let status = handle.status();
            return TunnelStatus {
                id: id.to_string(),
                running: !handle.is_stopped(),
                local_addr: handle.local_addr().map(|a| a.to_string()),
                stats: status.stats,
                state: format!("{:?}", status.state).to_ascii_lowercase(),
                active_connections: status.active_connections,
                reconnects: status.reconnects,
                last_error: status.last_error,
                last_probe_unix: status.last_probe_unix,
            };
        }
    }
    TunnelStatus {
        id: id.to_string(),
        running: false,
        local_addr: None,
        stats: lm_ssh::TunnelStats::default(),
        state: "stopped".into(),
        active_connections: 0,
        reconnects: 0,
        last_error: None,
        last_probe_unix: 0,
    }
}

pub(crate) fn stop_tunnel_inner(state: &AppState, id: &str) {
    if let Ok(mut guard) = state.tunnel_supervisors.lock() {
        if let Some(flag) = guard.remove(id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    if let Ok(mut guard) = state.tunnels.lock() {
        if let Some(handle) = guard.remove(id) {
            handle.stop();
        }
    }
}

async fn build_tunnel_handle(
    state: &AppState,
    config: &lm_core::TunnelConfig,
    ssh_asset: &Asset,
) -> Result<lm_ssh::TunnelHandle, String> {
    let conn = ssh_conn_state(state, ssh_asset).await?;
    let bind = format!("{}:{}", config.bind_host, config.bind_port);
    match config.kind.as_str() {
        "local" => conn.start_local_tunnel(
            &bind,
            config.target_host.as_deref().unwrap_or_default(),
            config.target_port.unwrap_or(0),
        ).await,
        "dynamic" => conn.start_dynamic_tunnel(&bind).await,
        "remote" => conn.start_remote_tunnel(
            &config.bind_host,
            config.bind_port,
            config.target_host.as_deref().unwrap_or_default(),
            config.target_port.unwrap_or(0),
        ).await,
        other => return Err(format!("未知隧道类型: {other}")),
    }
    .map_err(friendly)
}

fn tunnel_config_and_asset(
    state: &AppState,
    id: &str,
) -> Result<(lm_core::TunnelConfig, Asset), String> {
    with_store_state(state, |s| {
        let config = s.tunnel_list().map_err(friendly)?.into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "隧道配置不存在".to_string())?;
        let ssh_id = config.ssh_asset_id.clone()
            .ok_or_else(|| "隧道未绑定 SSH 连接，请先编辑绑定".to_string())?;
        let asset = s.get(&ssh_id).map_err(friendly)?
            .ok_or_else(|| "绑定的 SSH 连接不存在".to_string())?;
        Ok((config, asset))
    })
}

/// 启动隧道 + 监督任务：探活发现 Degraded/Failed/句柄停止后指数退避重连，
/// 手动停止（stop_tunnel_inner 置位）不再拉起；状态变化 emit tunnel-status。
pub(crate) async fn start_tunnel_inner<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    id: &str,
) -> Result<TunnelStatus, String> {
    let already = state.tunnels.lock().map(|g| g.contains_key(id)).unwrap_or(false);
    if already {
        return Ok(tunnel_status_of_state(state, id));
    }
    let (config, ssh_asset) = tunnel_config_and_asset(state, id)?;
    let handle = build_tunnel_handle(state, &config, &ssh_asset).await?;
    state.tunnels.lock().map_err(friendly)?.insert(id.to_string(), handle);
    // 监督任务
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Ok(mut guard) = state.tunnel_supervisors.lock() {
        guard.insert(id.to_string(), stop_flag.clone());
    }
    let app2 = app.clone();
    let state2 = state.clone();
    let id2 = id.to_string();
    tauri::async_runtime::spawn(async move {
        let mut attempt: u32 = 0;
        let mut last_state = String::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if stop_flag.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let status = tunnel_status_of_state(&state2, &id2);
            if status.state != last_state {
                last_state = status.state.clone();
                let _ = app2.emit("tunnel-status", status.clone());
            }
            let unhealthy = matches!(status.state.as_str(), "degraded" | "failed" | "stopped")
                && state2.tunnels.lock().map(|g| g.contains_key(&id2)).unwrap_or(false);
            if !unhealthy {
                if status.state == "running" {
                    attempt = 0;
                }
                continue;
            }
            // 重连：退避后重建（新 SSH 连接 + 新隧道）
            attempt += 1;
            let backoff = lm_ssh::tunnel_backoff_ms(attempt);
            tokio::time::sleep(std::time::Duration::from_millis(backoff)).await;
            if stop_flag.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            if let Ok(mut guard) = state2.tunnels.lock() {
                if let Some(old) = guard.remove(&id2) {
                    old.stop();
                }
            }
            match tunnel_config_and_asset(&state2, &id2) {
                Ok((config, asset)) => {
                    // 淘汰可能已死的缓存连接，强制新建
                    if let Ok(mut guard) = state2.ssh_conns.lock() {
                        guard.remove(&format!("asset:{}", asset.id));
                    }
                    match build_tunnel_handle(&state2, &config, &asset).await {
                        Ok(handle) => {
                            if let Ok(mut guard) = state2.tunnels.lock() {
                                guard.insert(id2.clone(), handle);
                            }
                            let _ = app2.emit("tunnel-status", tunnel_status_of_state(&state2, &id2));
                        }
                        Err(e) => {
                            eprintln!("[LmDesk] 隧道 {id2} 第 {attempt} 次重连失败: {e}");
                        }
                    }
                }
                Err(e) => {
                    eprintln!("[LmDesk] 隧道 {id2} 重连配置读取失败: {e}");
                    break;
                }
            }
        }
    });
    Ok(tunnel_status_of_state(state, id))
}

pub(crate) fn tunnel_status_of_state(state: &AppState, id: &str) -> TunnelStatus {
    if let Ok(guard) = state.tunnels.lock() {
        if let Some(handle) = guard.get(id) {
            let status = handle.status();
            return TunnelStatus {
                id: id.to_string(),
                running: !handle.is_stopped(),
                local_addr: handle.local_addr().map(|a| a.to_string()),
                stats: status.stats,
                state: format!("{:?}", status.state).to_ascii_lowercase(),
                active_connections: status.active_connections,
                reconnects: status.reconnects,
                last_error: status.last_error,
                last_probe_unix: status.last_probe_unix,
            };
        }
    }
    TunnelStatus {
        id: id.to_string(), running: false, local_addr: None,
        stats: lm_ssh::TunnelStats::default(), state: "stopped".into(),
        active_connections: 0, reconnects: 0, last_error: None, last_probe_unix: 0,
    }
}

/// 启动隧道：按配置绑定的 SSH 连接建连接，三种类型分别启动（带监督重连）。
#[tauri::command]
pub(crate) async fn tunnel_start<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, id: String) -> Result<TunnelStatus, String> {
    start_tunnel_inner(&app, state.inner(), &id).await
}

#[tauri::command]
pub(crate) fn tunnel_stop(state: State<'_, AppState>, id: String) -> Result<TunnelStatus, String> {
    stop_tunnel_inner(state.inner(), &id);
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
) -> Result<Vec<lm_core::QueryHistorySummary>, String> {
    with_store(&state, |s| {
        s.history_list(search.as_deref(), asset_id.as_deref(), only_favorite, limit)
            .map_err(friendly)
    })
}

/// 历史详情懒加载（P04）：展开一条时按 ID 取完整记录（含 result_json）。
#[tauri::command]
pub(crate) fn history_get(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<lm_core::QueryHistory>, String> {
    with_store(&state, |s| s.history_get(&id).map_err(friendly))
}

/// 标签全局管理（审计四-32）：列表含引用计数、改名合并、删除。
#[tauri::command]
pub(crate) fn tag_list(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    with_store(&state, |s| {
        let rows = s.tag_list().map_err(friendly)?;
        Ok(serde_json::json!(rows
            .into_iter()
            .map(|(name, color, count)| serde_json::json!({"name": name, "color": color, "count": count}))
            .collect::<Vec<_>>()))
    })
}
#[tauri::command]
pub(crate) fn tag_rename(
    state: State<'_, AppState>,
    old: String,
    new: String,
) -> Result<usize, String> {
    with_store(&state, |s| s.tag_rename(&old, &new).map_err(friendly))
}
#[tauri::command]
pub(crate) fn tag_delete(state: State<'_, AppState>, name: String) -> Result<usize, String> {
    with_store(&state, |s| s.tag_delete(&name).map_err(friendly))
}
/// 空分组入连接库（审计四-32）+ 分组改名/删除。
#[tauri::command]
pub(crate) fn empty_groups_get(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    with_store(&state, |s| s.empty_groups().map_err(friendly))
}
#[tauri::command]
pub(crate) fn empty_groups_set(
    state: State<'_, AppState>,
    groups: Vec<String>,
) -> Result<(), String> {
    with_store(&state, |s| s.empty_groups_set(&groups).map_err(friendly))
}
#[tauri::command]
pub(crate) fn group_rename(
    state: State<'_, AppState>,
    old: String,
    new: String,
) -> Result<usize, String> {
    with_store(&state, |s| s.group_rename(&old, &new).map_err(friendly))
}
#[tauri::command]
pub(crate) fn group_delete(state: State<'_, AppState>, name: String) -> Result<usize, String> {
    with_store(&state, |s| s.group_delete(&name).map_err(friendly))
}

/// 查询历史分页（审计四-16）：offset/limit/总数/时间范围。
#[tauri::command]
pub(crate) fn history_page(
    state: State<'_, AppState>,
    search: Option<String>,
    asset_id: Option<String>,
    only_favorite: bool,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, String> {
    with_store(&state, |s| {
        let (rows, total) = s
            .history_page(
                search.as_deref(),
                asset_id.as_deref(),
                only_favorite,
                from_ts,
                to_ts,
                offset,
                limit,
            )
            .map_err(friendly)?;
        Ok(serde_json::json!({"rows": rows, "total": total, "offset": offset, "limit": limit}))
    })
}

/// 导出符合筛选的查询历史为文本（前端保存对话框落盘）。
#[tauri::command]
pub(crate) fn history_export(
    state: State<'_, AppState>,
    search: Option<String>,
    asset_id: Option<String>,
    only_favorite: bool,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    dest: Option<String>,
) -> Result<serde_json::Value, String> {
    let text = with_store(&state, |s| {
        let mut out = String::new();
        let mut offset = 0usize;
        loop {
            let (rows, total) = s
                .history_page(
                    search.as_deref(),
                    asset_id.as_deref(),
                    only_favorite,
                    from_ts,
                    to_ts,
                    offset,
                    500,
                )
                .map_err(friendly)?;
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                out.push_str(&format!(
                    "-- {} | {} | {} | {}ms | {}\n{};\n\n",
                    r.created_at,
                    r.asset_name,
                    r.kind,
                    r.duration_ms,
                    if r.success { "成功" } else { "失败" },
                    r.sql.trim_end_matches(';')
                ));
            }
            offset += rows.len();
            if offset as i64 >= total {
                break;
            }
        }
        Ok(out)
    })?;
    match dest.filter(|d| !d.trim().is_empty()) {
        Some(path) => {
            std::fs::write(&path, &text).map_err(|e| format!("写入导出文件失败：{e}"))?;
            Ok(serde_json::json!({"path": path, "bytes": text.len()}))
        }
        None => Ok(serde_json::json!({"text": text, "bytes": text.len()})),
    }
}

/// 批量删除查询历史。
#[tauri::command]
pub(crate) fn history_delete_many(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<usize, String> {
    with_store(&state, |s| s.history_delete_many(&ids).map_err(friendly))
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
                    ..Default::default()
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

/// P09 全量巡检共享并发预算：手动单检/全检/定时巡检共用同一
/// semaphore（6），与全局搜索等叠加时不再一次 spawn 全部资产
/// 形成连接风暴；超额探活排队等待而非并发放大。
fn health_probe_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::LazyLock<tokio::sync::Semaphore> =
        std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(6));
    &SEM
}

/// 巡检 jitter：按资产 id 哈希错峰 0–300ms，避免整批同刻建连。
fn health_probe_jitter(asset_id: &str) -> std::time::Duration {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in asset_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    std::time::Duration::from_millis(hash % 300)
}

/// 离线退避（仅定时巡检）：离线越久复检间隔越长，120 秒起、
/// 每离线 1 小时翻倍、封顶 30 分钟；从未成功过按 5 分钟。
/// 手动全检不退避（用户点了就全查）。
fn health_patrol_backoff_secs(health: &lm_core::AssetHealth, now: i64) -> i64 {
    if health.status != "offline" {
        return 0;
    }
    match health.last_success_at {
        Some(last) if last > 0 => {
            let offline_hours = ((now - last).max(0) / 3600).min(4);
            (120i64 << offline_hours).min(1800)
        }
        _ => 300,
    }
}

/// 单连接探活+记录（命令层与后端巡检共用同一份逻辑）。
pub(crate) async fn health_check_one_state(
    state: &AppState,
    asset: &Asset,
) -> Result<lm_core::AssetHealth, String> {
    let _permit = health_probe_semaphore().acquire().await.ok();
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
    health_check_all_state(state.inner(), false).await
}

/// 全量并发探活+逐个记录（手动检测与后端定时巡检共用）。
/// 已有全量检测在跑时不重复探活，直接返回现有记录（防巡检与手动撞车）。
pub(crate) async fn health_check_all_state(
    state: &AppState,
    patrol: bool,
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
    // 定时巡检离线退避：未到复检时间的离线资产本轮跳过探活，
    // 直接带回现有记录（手动全检 patrol=false 不跳过）。
    let mut out = Vec::new();
    let assets = if patrol {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let previous: std::collections::HashMap<String, lm_core::AssetHealth> =
            with_store_state(state, |s| s.health_list().map_err(friendly))?
                .into_iter()
                .map(|h| (h.asset_id.clone(), h))
                .collect();
        assets
            .into_iter()
            .filter(|asset| match previous.get(&asset.id) {
                Some(health)
                    if now - health.checked_at
                        < health_patrol_backoff_secs(health, now) =>
                {
                    out.push(health.clone());
                    false
                }
                _ => true,
            })
            .collect::<Vec<_>>()
    } else {
        assets
    };
    let mut set = tokio::task::JoinSet::new();
    for asset in assets {
        let state = state.clone();
        set.spawn(async move {
            // jitter 错峰 + 共享 semaphore 分批（P09）
            tokio::time::sleep(health_probe_jitter(&asset.id)).await;
            let _permit = health_probe_semaphore().acquire().await.ok();
            let started = std::time::Instant::now();
            let result = probe_asset(&state, &asset).await;
            (asset, result, started.elapsed().as_millis() as i64)
        });
    }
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

/// 后端健康巡检循环（托盘常驻时窗口隐藏也继续跑）。
/// 审计四-17：解锁后首轮立即巡检（不等一个间隔）；未解锁/已锁定时
/// 明确上报暂停状态，解锁后自动补检一轮，之后按间隔周期执行。
pub(crate) async fn health_patrol_loop<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    let mut last_run: Option<std::time::Instant> = None;
    let mut last_status = String::new();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let interval_minutes = match with_store_state(&state, |s| {
            s.setting_get("health_check_interval_minutes").map_err(friendly)
        }) {
            Ok(Some(v)) => v.trim().parse::<i64>().unwrap_or(0),
            _ => {
                // 未解锁：上报暂停原因（变化时才 emit，避免刷屏）
                if last_status != "locked-store" {
                    last_status = "locked-store".into();
                    let _ = app.emit("health-patrol-status", serde_json::json!({
                        "state": "paused", "reason": "连接库未解锁，巡检暂停，解锁后立即执行"
                    }));
                }
                continue;
            }
        };
        if interval_minutes <= 0 {
            continue;
        }
        if crate::settings_backend::app_locked() {
            if last_status != "app-locked" {
                last_status = "app-locked".into();
                let _ = app.emit("health-patrol-status", serde_json::json!({
                    "state": "paused", "reason": "应用已锁定，巡检暂停，解锁后立即补检"
                }));
            }
            // 锁定期间错过的周期解锁后合并补检一次：清 last_run 触发首检
            last_run = None;
            continue;
        }
        let due = match last_run {
            None => true, // 首检/解锁补检立即执行
            Some(t) => t.elapsed() >= std::time::Duration::from_secs((interval_minutes as u64) * 60),
        };
        if !due {
            continue;
        }
        last_run = Some(std::time::Instant::now());
        last_status = "running".into();
        let _ = app.emit("health-patrol-status", serde_json::json!({
            "state": "running", "reason": "", "interval_minutes": interval_minutes
        }));
        match health_check_all_state(&state, true).await {
            Ok(records) => {
                let _ = app.emit("health-patrol-done", records);
                let _ = app.emit("health-patrol-status", serde_json::json!({
                    "state": "idle", "reason": "", "interval_minutes": interval_minutes,
                    "next_in_minutes": interval_minutes
                }));
            }
            Err(e) => eprintln!("[LmDesk] 后端健康巡检失败：{e}"),
        }
    }
}

#[tauri::command]
pub(crate) fn asset_health_list(state: State<'_, AppState>) -> Result<Vec<lm_core::AssetHealth>, String> {
    with_store(&state, |s| s.health_list().map_err(friendly))
}

#[cfg(test)]
mod health_perf_tests {
    use super::{health_patrol_backoff_secs, health_probe_jitter};

    fn health(status: &str, last_success_at: Option<i64>) -> lm_core::AssetHealth {
        lm_core::AssetHealth {
            asset_id: "a".into(),
            status: status.into(),
            latency_ms: None,
            error: None,
            checked_at: 0,
            last_success_at,
        }
    }

    #[test]
    fn patrol_backoff_grows_and_caps() {
        let now = 1_000_000;
        assert_eq!(health_patrol_backoff_secs(&health("online", Some(now)), now), 0);
        assert_eq!(health_patrol_backoff_secs(&health("offline", None), now), 300);
        assert_eq!(
            health_patrol_backoff_secs(&health("offline", Some(now - 60)), now),
            120
        );
        assert_eq!(
            health_patrol_backoff_secs(&health("offline", Some(now - 7200)), now),
            480
        );
        assert_eq!(
            health_patrol_backoff_secs(&health("offline", Some(now - 86400)), now),
            1800
        );
    }

    #[test]
    fn probe_jitter_bounded_and_stable() {
        for id in ["a", "asset-1", "资产-x"] {
            let jitter = health_probe_jitter(id);
            assert!(jitter.as_millis() < 300);
            assert_eq!(jitter, health_probe_jitter(id));
        }
    }
}
