//! 远程与容器扩展命令：主机密钥信任库、Agent 身份、SFTP 属性/多选压缩、
//! 传输暂停/续传/限速/持久化任务、Telnet/串口长连接会话、
//! Docker 长任务进度与日志 follow。

use crate::*;

// ---------- 主机密钥信任库 ----------

#[tauri::command]
pub(crate) fn host_key_list() -> Vec<lm_ssh::HostKeyRecord> {
    load_host_key_store().records
}

#[tauri::command]
pub(crate) fn host_key_trust(info: lm_ssh::HostKeyInfo, note: Option<String>) -> Result<serde_json::Value, String> {
    let mut store = load_host_key_store();
    let old = store.trust(&info, "user_confirm", note.as_deref().unwrap_or(""));
    store.save(&host_key_store_path()).map_err(friendly)?;
    lm_ssh::append_host_key_audit(
        &host_key_audit_path(),
        if old.is_some() { "update" } else { "trust" },
        &info,
        old.as_ref().map(|r| r.fingerprint.as_str()),
    );
    Ok(serde_json::json!({"ok": true, "replaced": old}))
}

#[tauri::command]
pub(crate) fn host_key_revoke(host: String, port: u16) -> Result<bool, String> {
    let mut store = load_host_key_store();
    let record = store.find(&host, port).cloned();
    let removed = store.revoke(&host, port);
    if removed {
        store.save(&host_key_store_path()).map_err(friendly)?;
        if let Some(r) = record {
            lm_ssh::append_host_key_audit(&host_key_audit_path(), "revoke", &lm_ssh::HostKeyInfo {
                host: r.host, port: r.port, algorithm: r.algorithm,
                fingerprint: r.fingerprint, key_openssh: r.key_openssh,
            }, None);
        }
    }
    Ok(removed)
}

#[tauri::command]
pub(crate) fn host_key_import(text: String) -> Result<serde_json::Value, String> {
    let mut store = load_host_key_store();
    let (imported, skipped) = store.import_known_hosts(&text);
    store.save(&host_key_store_path()).map_err(friendly)?;
    Ok(serde_json::json!({"imported": imported, "skipped": skipped}))
}

#[tauri::command]
pub(crate) fn host_key_export() -> serde_json::Value {
    let (text, skipped) = load_host_key_store().export_known_hosts();
    serde_json::json!({"text": text, "skipped": skipped})
}

/// 认证前探测主机密钥（不发凭据），返回信任判定供弹窗。
#[tauri::command]
pub(crate) async fn host_key_probe(asset: Asset) -> Result<serde_json::Value, String> {
    let params = ssh_params(&asset)?;
    let info = lm_ssh::SshConnection::probe_host_key(&params).await.map_err(friendly)?;
    let decision = load_host_key_store().decide(&info);
    serde_json::to_value(decision).map_err(friendly)
}

// ---------- SSH Agent 身份详情 / 测试签名 ----------

#[tauri::command]
pub(crate) async fn ssh_agent_identities_detailed(socket: Option<String>) -> Result<Vec<lm_ssh::AgentIdentity>, String> {
    let socket = socket.as_deref().map(str::trim).filter(|v| !v.is_empty());
    lm_ssh::agent_identities_detailed(socket).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn ssh_agent_test_sign(socket: Option<String>, fingerprint: Option<String>) -> Result<serde_json::Value, String> {
    let socket = socket.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let fp = fingerprint.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let identity = lm_ssh::agent_test_sign(socket, fp).await.map_err(friendly)?;
    Ok(serde_json::json!({"identity": identity, "verified": true}))
}

// ---------- SFTP 属性 / 权限 / 属主 / 复制 / 多选压缩 ----------

#[tauri::command]
pub(crate) async fn sftp_stat(state: State<'_, AppState>, asset: Asset, remote_path: String) -> Result<lm_ssh::SftpEntry, String> {
    ssh_conn(&state, &asset).await?.sftp_stat(&remote_path).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn sftp_chmod(state: State<'_, AppState>, asset: Asset, remote_path: String, mode: u32) -> Result<u32, String> {
    ssh_conn(&state, &asset).await?.sftp_chmod(&remote_path, mode).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn sftp_chown(state: State<'_, AppState>, asset: Asset, remote_path: String, uid: Option<u32>, gid: Option<u32>) -> Result<serde_json::Value, String> {
    let (uid, gid) = ssh_conn(&state, &asset).await?.sftp_chown(&remote_path, uid, gid).await.map_err(friendly)?;
    Ok(serde_json::json!({"uid": uid, "gid": gid}))
}
#[tauri::command]
pub(crate) async fn sftp_copy(state: State<'_, AppState>, asset: Asset, from: String, to: String) -> Result<u64, String> {
    ssh_conn(&state, &asset).await?.sftp_copy_remote(&from, &to, None, |_, _| {}).await.map_err(friendly)
}

/// 多选压缩：本地/FTP/SFTP 三路，paths 多选、dest 归档路径。
#[tauri::command]
pub(crate) async fn compress_multi(
    state: State<'_, AppState>,
    asset: Option<Asset>,
    paths: Vec<String>,
    dest: String,
    format: Option<String>,
    level: Option<u32>,
    dirs: Option<Vec<bool>>,
) -> Result<String, String> {
    let fmt = match format.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(f) => lm_transfer::ArchiveFormat::parse(f).map_err(friendly)?,
        None => lm_transfer::ArchiveFormat::TarGz,
    };
    match asset {
        None => {
            let local: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            lm_transfer::compress_local_multi(&local, std::path::Path::new(&dest), fmt, level, None)
                .map(|p| p.to_string_lossy().into_owned()).map_err(friendly)
        }
        Some(asset) if matches!(asset.kind, AssetKind::Ftp) => {
            let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
            let dirs = dirs.unwrap_or_default();
            let remotes: Vec<(String, bool)> = paths.iter().enumerate()
                .map(|(i, p)| (p.clone(), dirs.get(i).copied().unwrap_or(false))).collect();
            let r = client.compress_multi(&remotes, &dest, fmt, level, None, |_, _| {}).await.map_err(friendly);
            let _ = client.quit().await;
            r
        }
        Some(asset) => {
            // SFTP：远端 shell 多选打包（tar/zip），路径逐个引用
            let conn = ssh_conn(&state, &asset).await?;
            let quoted: Vec<String> = paths.iter().map(|p| shell_quote(p)).collect();
            use lm_transfer::ArchiveFormat as F;
            if matches!(fmt, F::Gz | F::Bz2 | F::Xz) && paths.len() > 1 {
                return Err("gz/bz2/xz 只能压缩单个文件，多选请用 tar.gz/zip 等打包格式".into());
            }
            let lvl = level.map(|l| l.min(9)).map(|l| format!("-{l} ")).unwrap_or_default();
            let cmd = match fmt {
                F::Zip => format!("zip -r {lvl}{} {}", shell_quote(&dest), quoted.join(" ")),
                F::Tar => format!("tar -cf {} {}", shell_quote(&dest), quoted.join(" ")),
                F::TarBz2 => format!("tar -cjf {} {}", shell_quote(&dest), quoted.join(" ")),
                F::TarXz => format!("tar -cJf {} {}", shell_quote(&dest), quoted.join(" ")),
                F::Gz => format!("gzip -c {lvl}{} > {}", quoted.join(" "), shell_quote(&dest)),
                F::Bz2 => format!("bzip2 -c {lvl}{} > {}", quoted.join(" "), shell_quote(&dest)),
                F::Xz => format!("xz -c {lvl}{} > {}", quoted.join(" "), shell_quote(&dest)),
                F::TarGz => format!("tar -czf {} {}", shell_quote(&dest), quoted.join(" ")),
            };
            let out = conn.exec_command(&cmd).await.map_err(friendly)?;
            if out.exit_code != Some(0) {
                return Err(format!("多选压缩失败（exit={:?}）：{}{}", out.exit_code, out.stderr, out.stdout));
            }
            Ok(dest)
        }
    }
}

// ---------- 传输控制：暂停/恢复/限速/取消(半成品去留)/持久化任务 ----------

#[tauri::command]
pub(crate) fn transfer_pause(state: State<'_, AppState>, transfer_id: String) -> Result<bool, String> {
    let hit = state.transfer_cancels.lock().map_err(friendly)?
        .get(&transfer_id).map(|c| { c.pause(); true }).unwrap_or(false);
    if hit {
        if let Ok(mut q) = state.transfer_queue.lock() { let _ = q.pause(&transfer_id); }
        save_transfer_queue(state.inner());
    }
    Ok(hit)
}
#[tauri::command]
pub(crate) fn transfer_resume(state: State<'_, AppState>, transfer_id: String) -> Result<bool, String> {
    let hit = state.transfer_cancels.lock().map_err(friendly)?
        .get(&transfer_id).map(|c| { c.resume(); true }).unwrap_or(false);
    if hit {
        if let Ok(mut q) = state.transfer_queue.lock() { let _ = q.resume(&transfer_id); }
        save_transfer_queue(state.inner());
    }
    Ok(hit)
}
#[tauri::command]
pub(crate) fn transfer_set_rate(state: State<'_, AppState>, transfer_id: String, rate_bps: u64) -> Result<bool, String> {
    let hit = state.transfer_cancels.lock().map_err(friendly)?
        .get(&transfer_id).map(|c| { c.set_rate_bps(rate_bps); true }).unwrap_or(false);
    if let Ok(mut q) = state.transfer_queue.lock() {
        if let Some(task) = q.tasks_mut().iter_mut().find(|t| t.id == transfer_id) {
            task.rate_bps = rate_bps;
        }
    }
    save_transfer_queue(state.inner());
    Ok(hit)
}
/// 全局限速（所有运行中传输生效，0=不限）。
#[tauri::command]
pub(crate) fn transfer_set_global_rate(state: State<'_, AppState>, rate_bps: u64) -> Result<usize, String> {
    let map = state.transfer_cancels.lock().map_err(friendly)?;
    for cancel in map.values() {
        cancel.set_global_rate_bps(rate_bps);
    }
    Ok(map.len())
}
/// 取消并决定半成品去留（delete_part=true 删除 .part，失败如实报错于传输结果）。
#[tauri::command]
pub(crate) fn transfer_cancel2(state: State<'_, AppState>, transfer_id: String, delete_part: bool) -> Result<bool, String> {
    let hit = state.transfer_cancels.lock().map_err(friendly)?
        .get(&transfer_id).map(|c| {
            if delete_part { c.cancel_deleting_part(); } else { c.cancel(); }
            true
        }).unwrap_or(false);
    if hit {
        if let Ok(mut q) = state.transfer_queue.lock() { let _ = q.cancel(&transfer_id); }
        save_transfer_queue(state.inner());
    }
    Ok(hit)
}

#[tauri::command]
pub(crate) fn transfer_tasks(state: State<'_, AppState>) -> Result<Vec<lm_transfer::TransferTask>, String> {
    Ok(state.transfer_queue.lock().map_err(friendly)?.list().to_vec())
}
#[tauri::command]
pub(crate) fn transfer_task_upsert(state: State<'_, AppState>, task: lm_transfer::TransferTask) -> Result<(), String> {
    // 镜像进任务中心（32）：同一 id，详情/取消/历史统一入口
    let status = match task.status {
        lm_transfer::TransferStatus::Pending => lm_core::TaskStatus::Queued,
        lm_transfer::TransferStatus::Running
        | lm_transfer::TransferStatus::Verifying => lm_core::TaskStatus::Running,
        lm_transfer::TransferStatus::Paused
        | lm_transfer::TransferStatus::Interrupted => lm_core::TaskStatus::Paused,
        lm_transfer::TransferStatus::Done => lm_core::TaskStatus::Completed,
        lm_transfer::TransferStatus::Failed => lm_core::TaskStatus::Failed,
        lm_transfer::TransferStatus::Cancelled => lm_core::TaskStatus::Cancelled,
    };
    let progress = match task.total_bytes {
        Some(total) if total > 0 => task.transferred_bytes as f64 / total as f64,
        _ => -1.0,
    };
    crate::commands::safety_tasks::record_external_task(state.inner(), lm_core::TaskRecord {
        id: task.id.clone(), kind: "transfer".into(),
        title: format!("{} {}", task.protocol, task.remote_path),
        source: "transfer".into(), project: String::new(),
        asset_id: task.asset_id.clone(), target: task.remote_path.clone(),
        status, progress, started_at: 0, finished_at: 0,
        error: task.error.clone().unwrap_or_default(), detail: String::new(),
        supports_pause: true, supports_cancel: true, supports_retry: true,
        is_write: true, resume_offset: Some(task.transferred_bytes as i64),
        payload: serde_json::json!({ "action": "transfer",
            "target_asset_id": task.asset_id,
            "local_path": task.local_path.to_string_lossy(),
            "remote_path": task.remote_path }),
        log: String::new(), attempt: 1, parent_id: String::new(), schedule_id: String::new(),
    });
    state.transfer_queue.lock().map_err(friendly)?.upsert(task);
    save_transfer_queue(state.inner());
    Ok(())
}
#[tauri::command]
pub(crate) fn transfer_task_remove(state: State<'_, AppState>, transfer_id: String) -> Result<(), String> {
    state.transfer_queue.lock().map_err(friendly)?.remove(&transfer_id).map_err(friendly)?;
    save_transfer_queue(state.inner());
    Ok(())
}
#[tauri::command]
pub(crate) fn transfer_tasks_clear_finished(state: State<'_, AppState>) -> Result<(), String> {
    state.transfer_queue.lock().map_err(friendly)?.clear_finished();
    save_transfer_queue(state.inner());
    Ok(())
}

// ---------- Telnet 长连接会话 ----------

pub(crate) fn telnet_params(asset: &Asset) -> Result<lm_remote::TelnetParams, String> {
    let cfg = asset.extra.get("config");
    let cfg_str = |keys: &[&str]| keys.iter().find_map(|k| {
        cfg.and_then(|c| c.get(k)).or_else(|| asset.extra.get(k))
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
            .map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    });
    let cfg_bool = |keys: &[&str]| keys.iter().find_map(|k| {
        cfg.and_then(|c| c.get(k)).or_else(|| asset.extra.get(k)).and_then(|v| v.as_bool())
    }).unwrap_or(false);
    Ok(lm_remote::TelnetParams {
        host: asset.host.clone().ok_or("Telnet 连接缺少主机")?,
        port: asset.port.unwrap_or(23),
        connect_timeout_secs: cfg_str(&["timeout"]).and_then(|v| v.parse().ok()).unwrap_or(10),
        terminal_type: cfg_str(&["termType", "terminalType"]).unwrap_or_else(|| "xterm-256color".into()),
        cols: cfg_str(&["cols"]).and_then(|v| v.parse().ok()).unwrap_or(80),
        rows: cfg_str(&["rows"]).and_then(|v| v.parse().ok()).unwrap_or(24),
        local_echo: cfg_bool(&["localEcho", "local_echo"]),
        line_ending: cfg_str(&["lineEnding", "line_ending"]).unwrap_or_else(|| "crlf".into()),
        charset: cfg_str(&["encoding", "charset"]).unwrap_or_else(|| "utf-8".into()),
        keepalive_secs: cfg_str(&["keepAlive", "keepaliveSecs"]).and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

/// 自动登录步骤：config.autoLoginSteps [{expect,send,secret}]，
/// 或简写 autoLoginUser/autoLoginPassword（login:/password: 提示）。
pub(crate) fn auto_login_steps(asset: &Asset) -> Vec<lm_remote::sessions::AutoLoginStep> {
    let cfg = asset.extra.get("config");
    if let Some(steps) = cfg.and_then(|c| c.get("autoLoginSteps")).and_then(|v| v.as_array()) {
        return steps.iter().filter_map(|s| {
            Some(lm_remote::sessions::AutoLoginStep {
                expect: s.get("expect")?.as_str()?.to_string(),
                send: s.get("send")?.as_str()?.to_string(),
                secret: s.get("secret").and_then(|v| v.as_bool()).unwrap_or(false),
            })
        }).collect();
    }
    // 配置页字段：autoLoginUserMatch/Send + autoLoginPassMatch/Send
    let get = |k: &str| cfg.and_then(|c| c.get(k)).and_then(|v| v.as_str())
        .map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    if get("autoLoginUserMatch").is_some() || get("autoLoginPassMatch").is_some() {
        let mut steps = Vec::new();
        if let (Some(expect), Some(send)) = (get("autoLoginUserMatch"), get("autoLoginUserSend")) {
            steps.push(lm_remote::sessions::AutoLoginStep { expect, send, secret: false });
        }
        if let (Some(expect), Some(send)) = (get("autoLoginPassMatch"), get("autoLoginPassSend")) {
            steps.push(lm_remote::sessions::AutoLoginStep { expect, send, secret: true });
        }
        return steps;
    }
    let enabled = cfg.and_then(|c| c.get("autoLogin")).and_then(|v| v.as_bool()).unwrap_or(false);
    if !enabled {
        return Vec::new();
    }
    let mut steps = Vec::new();
    if let Some(user) = asset.username.clone().filter(|u| !u.trim().is_empty()) {
        steps.push(lm_remote::sessions::AutoLoginStep { expect: "login:".into(), send: user, secret: false });
    }
    if let Some(pass) = asset.password.clone().filter(|p| !p.is_empty()) {
        steps.push(lm_remote::sessions::AutoLoginStep { expect: "password:".into(), send: pass, secret: true });
    }
    steps
}

pub(crate) fn session_log_for(asset: &Asset, kind: &str, secrets: Vec<String>) -> Option<lm_remote::sessions::SessionLog> {
    let cfg = asset.extra.get("config");
    let enabled = cfg.and_then(|c| c.get("sessionLog")).and_then(|v| v.as_bool()).unwrap_or(false)
        || cfg.and_then(|c| c.get("recordLog")).and_then(|v| v.as_bool()).unwrap_or(false);
    if !enabled {
        return None;
    }
    let custom = cfg.and_then(|c| c.get("sessionLogPath")).and_then(|v| v.as_str())
        .map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from);
    let path = custom.unwrap_or_else(|| {
        crate::settings_backend::lmdesk_home()
            .join("session-logs")
            .join(format!("{}-{}.log", kind, sanitize_log_name(&asset.name)))
    });
    let max = cfg.and_then(|c| c.get("sessionLogMaxMb")).and_then(|v| v.as_u64())
        .map(|mb| mb * 1024 * 1024).unwrap_or(10 * 1024 * 1024);
    Some(lm_remote::sessions::SessionLog::open(path, max, secrets))
}

fn new_session_id(prefix: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{prefix}-{millis}-{}", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

#[tauri::command]
pub(crate) async fn telnet_open(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    charset: Option<String>,
) -> Result<String, String> {
    let params = telnet_params(&asset)?;
    let cs = resolve_charset(charset.as_deref().or(Some(params.charset.as_str())), Some(&asset))?;
    let session_id = new_session_id("telnet");
    let steps = auto_login_steps(&asset);
    let secrets: Vec<String> = steps.iter().filter(|s| s.secret).map(|s| s.send.clone()).collect();
    let log = session_log_for(&asset, "telnet", secrets);
    let decoder = Arc::new(Mutex::new(cs.decoder()));
    let app_data = app.clone();
    let sid = session_id.clone();
    let on_data: lm_remote::sessions::DataCallback = Arc::new(move |bytes| {
        let text = decoder.lock().map(|mut d| d.decode_chunk(&bytes)).unwrap_or_default();
        let _ = app_data.emit("telnet-data", serde_json::json!({
            "session_id": sid, "data": text,
            "hex": lm_remote::sessions::to_hex(&bytes),
        }));
    });
    let app_close = app.clone();
    let sid2 = session_id.clone();
    let state2 = state.inner().clone();
    let on_close: lm_remote::sessions::CloseCallback = Arc::new(move |reason| {
        if let Ok(mut map) = state2.telnet_sessions.lock() { map.remove(&sid2); }
        let _ = app_close.emit("telnet-closed", serde_json::json!({
            "session_id": sid2, "reason": reason,
        }));
    });
    let session = lm_remote::sessions::TelnetSession::open(params, on_data, on_close, steps, log)
        .await.map_err(friendly)?;
    state.telnet_sessions.lock().map_err(friendly)?.insert(session_id.clone(), session);
    Ok(session_id)
}

#[tauri::command]
pub(crate) async fn telnet_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
    hex: Option<bool>,
    charset: Option<String>,
) -> Result<(), String> {
    let session = state.telnet_sessions.lock().map_err(friendly)?
        .get(&session_id).cloned().ok_or("Telnet 会话不存在或已断开")?;
    session.cancel_auto_login();
    let bytes = if hex.unwrap_or(false) {
        lm_remote::sessions::parse_hex(&data).map_err(friendly)?
    } else {
        resolve_charset(charset.as_deref(), None)?.encode(&data)
    };
    session.write_raw(&bytes).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn telnet_resize(state: State<'_, AppState>, session_id: String, cols: u16, rows: u16) -> Result<(), String> {
    let session = state.telnet_sessions.lock().map_err(friendly)?
        .get(&session_id).cloned().ok_or("Telnet 会话不存在")?;
    session.resize(cols, rows).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn telnet_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let session = { state.telnet_sessions.lock().map_err(friendly)?.remove(&session_id) };
    if let Some(session) = session {
        session.close().await;
    }
    Ok(())
}

// ---------- 串口长连接会话 ----------

#[tauri::command]
pub(crate) async fn serial_open(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    charset: Option<String>,
) -> Result<String, String> {
    let port_name = asset.host.clone().ok_or("串口连接缺少端口名")?;
    let params = lm_remote::SerialParams::from_extra(&port_name, &asset.extra).map_err(friendly)?;
    let cs = resolve_charset(charset.as_deref(), Some(&asset))?;
    let session_id = new_session_id("serial");
    let steps = auto_login_steps(&asset);
    let secrets: Vec<String> = steps.iter().filter(|s| s.secret).map(|s| s.send.clone()).collect();
    let log = session_log_for(&asset, "serial", secrets);
    let decoder = Arc::new(Mutex::new(cs.decoder()));
    let app_data = app.clone();
    let sid = session_id.clone();
    let on_data: lm_remote::sessions::DataCallback = Arc::new(move |bytes| {
        let text = decoder.lock().map(|mut d| d.decode_chunk(&bytes)).unwrap_or_default();
        let _ = app_data.emit("serial-data", serde_json::json!({
            "session_id": sid, "data": text,
            "hex": lm_remote::sessions::to_hex(&bytes),
        }));
    });
    let app_close = app.clone();
    let sid2 = session_id.clone();
    let state2 = state.inner().clone();
    let on_close: lm_remote::sessions::CloseCallback = Arc::new(move |reason| {
        if let Ok(mut map) = state2.serial_sessions.lock() { map.remove(&sid2); }
        let _ = app_close.emit("serial-closed", serde_json::json!({
            "session_id": sid2, "reason": reason,
        }));
    });
    let session = lm_remote::sessions::SerialSession::open(params, on_data, on_close, steps, log)
        .map_err(friendly)?;
    state.serial_sessions.lock().map_err(friendly)?.insert(session_id.clone(), session);
    Ok(session_id)
}

#[tauri::command]
pub(crate) fn serial_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
    hex: Option<bool>,
    charset: Option<String>,
) -> Result<usize, String> {
    let session = state.serial_sessions.lock().map_err(friendly)?
        .get(&session_id).cloned().ok_or("串口会话不存在或已断开")?;
    session.cancel_auto_login();
    let bytes = if hex.unwrap_or(false) {
        lm_remote::sessions::parse_hex(&data).map_err(friendly)?
    } else {
        resolve_charset(charset.as_deref(), None)?.encode(&data)
    };
    session.write_raw(&bytes).map_err(friendly)
}

#[tauri::command]
pub(crate) fn serial_set_signals(
    state: State<'_, AppState>,
    session_id: String,
    dtr: Option<bool>,
    rts: Option<bool>,
) -> Result<lm_remote::SerialSignals, String> {
    let session = state.serial_sessions.lock().map_err(friendly)?
        .get(&session_id).cloned().ok_or("串口会话不存在")?;
    session.set_signals(dtr, rts).map_err(friendly)
}

#[tauri::command]
pub(crate) fn serial_signals(state: State<'_, AppState>, session_id: String) -> Result<lm_remote::SerialSignals, String> {
    let session = state.serial_sessions.lock().map_err(friendly)?
        .get(&session_id).cloned().ok_or("串口会话不存在")?;
    Ok(session.signals())
}

#[tauri::command]
pub(crate) fn serial_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    if let Some(session) = state.serial_sessions.lock().map_err(friendly)?.remove(&session_id) {
        session.close();
    }
    Ok(())
}

// ---------- Docker 长任务进度 / 日志 follow / 取消 ----------

fn docker_task_flag(state: &AppState, task_id: &str) -> Result<Arc<std::sync::atomic::AtomicBool>, String> {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    state.docker_task_cancels.lock().map_err(friendly)?
        .insert(task_id.to_string(), flag.clone());
    Ok(flag)
}
fn docker_task_done(state: &AppState, task_id: &str) {
    if let Ok(mut map) = state.docker_task_cancels.lock() {
        map.remove(task_id);
    }
}
fn progress_callback(app: &tauri::AppHandle, task_id: &str) -> lm_docker::ProgressCallback {
    let app = app.clone();
    let task_id = task_id.to_string();
    Arc::new(move |progress| {
        let _ = app.emit("docker-task-progress", serde_json::json!({
            "task_id": task_id, "progress": progress,
        }));
    })
}

#[tauri::command]
pub(crate) fn docker_task_cancel(state: State<'_, AppState>, task_id: String) -> Result<bool, String> {
    let map = state.docker_task_cancels.lock().map_err(friendly)?;
    match map.get(&task_id) {
        Some(flag) => { flag.store(true, std::sync::atomic::Ordering::SeqCst); Ok(true) }
        None => Ok(false),
    }
}

/// 长任务统一入口：pull/push/build/import/export/volume_backup/volume_restore，
/// 进度事件 docker-task-progress，可 docker_task_cancel。
#[tauri::command]
pub(crate) async fn docker_long_task(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    task_id: String,
    kind: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    let flag = docker_task_flag(state.inner(), &task_id)?;
    let on_progress = Some(progress_callback(&app, &task_id));
    let cancel = Some(flag);
    let str_of = |key: &str| payload[key].as_str().unwrap_or("").to_string();
    let result = match kind.as_str() {
        "pull" => client.pull_image_progress(&str_of("image"), cancel, on_progress).await,
        "push" => {
            let auth: Option<lm_docker::RegistryAuth> =
                serde_json::from_value(payload["auth"].clone()).ok();
            client.push_image_progress(&str_of("image"), auth.as_ref(), cancel, on_progress).await
        }
        "build" => {
            let auth: Option<lm_docker::RegistryAuth> =
                serde_json::from_value(payload["auth"].clone()).ok();
            client.build_image_progress(&str_of("dockerfile"), &str_of("tag"), &[], auth.as_ref(), cancel, on_progress).await
        }
        "import" => client.import_image_progress(&str_of("path"), cancel, on_progress).await,
        "export" => client.export_image_progress(&str_of("image"), &str_of("path"), cancel, on_progress)
            .await.map(|n| serde_json::json!({"bytes": n})),
        "volume_backup" => client.volume_backup_progress(
            &str_of("volume"), &str_of("path"), &str_of("helper_image"), cancel, on_progress).await,
        "volume_restore" => client.volume_restore_progress(
            &str_of("path"), &str_of("volume"), &str_of("helper_image"), cancel, on_progress).await,
        other => Err(lm_docker::DockerError::InvalidParams(format!("未知长任务类型: {other}"))),
    };
    docker_task_done(state.inner(), &task_id);
    result.map_err(friendly)
}

/// 容器日志流：follow/tail/since/until/keyword，逐行事件 docker-log-line，
/// 返回最后时间戳（断线续接 since 用）。
#[tauri::command]
pub(crate) async fn docker_logs_stream(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    task_id: String,
    container_id: String,
    options: lm_docker::LogStreamOptions,
) -> Result<String, String> {
    let client = docker_client_cached(&state, &asset).await?;
    let flag = docker_task_flag(state.inner(), &task_id)?;
    let app2 = app.clone();
    let task2 = task_id.clone();
    let on_line: Arc<dyn Fn(String, String) + Send + Sync> = Arc::new(move |kind, line| {
        let _ = app2.emit("docker-log-line", serde_json::json!({
            "task_id": task2, "kind": kind, "line": line,
        }));
    });
    let result = client.container_logs_stream(&container_id, &options, Some(flag), on_line).await;
    docker_task_done(state.inner(), &task_id);
    result.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_cleanup_helpers(state: State<'_, AppState>, asset: Asset) -> Result<u32, String> {
    docker_client_cached(&state, &asset).await?.cleanup_volume_helpers().await.map_err(friendly)
}
