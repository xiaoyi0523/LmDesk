//! 命令层分组：transfer（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

// ---- 本地文件 + FTP/SFTP 传输（进度 event transfer-progress）----
#[derive(Serialize, Clone)]
pub(crate) struct TransferProgress { transferred: u64, total: u64, transfer_id: Option<String> }
#[tauri::command]
pub(crate) fn local_list_dir(path: Option<String>) -> Result<Vec<lm_transfer::LocalEntry>, String> {
    let p = match path.filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => crate::settings_backend::home_dir().unwrap_or_else(|| crate::settings_backend::lmdesk_home()),
    };
    lm_transfer::list_local_dir(&p).map_err(friendly)
}
#[tauri::command]
pub(crate) fn local_mkdir(path: String) -> Result<(), String> { lm_transfer::create_local_dir(std::path::Path::new(&path)).map_err(friendly) }
#[tauri::command]
pub(crate) fn local_remove(path: String, recursive: Option<bool>) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if recursive.unwrap_or(false) { lm_transfer::remove_local_recursive(p).map_err(friendly) }
    else { lm_transfer::remove_local(p).map_err(friendly) }
}
#[tauri::command]
pub(crate) fn local_read_file(path: String) -> Result<String, String> {
    let meta = std::fs::metadata(&path).map_err(friendly)?;
    if meta.len() > 10 * 1024 * 1024 { return Err("文件超过 10MB，编辑器不打开".into()); }
    let bytes = std::fs::read(&path).map_err(friendly)?;
    String::from_utf8(bytes).map_err(|_| "文件不是 UTF-8 文本，编辑器无法打开".to_string())
}
#[tauri::command]
pub(crate) fn local_write_file(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(friendly)
}
/// 本地路径属性：大小（目录递归求和）/类型/修改时间/权限，供右键「属性/计算文件夹大小」。
#[tauri::command]
pub(crate) fn local_path_info(path: String) -> Result<serde_json::Value, String> {
    let p = std::path::Path::new(&path);
    let meta = std::fs::metadata(p).map_err(friendly)?;
    let is_dir = meta.is_dir();
    let size = if is_dir { dir_size(p) } else { meta.len() };
    let modified = meta.modified().ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let mode: Option<u32> = None;
    Ok(serde_json::json!({
        "path": path, "is_dir": is_dir, "size": size,
        "modified_unix": modified, "mode": mode,
        "readonly": meta.permissions().readonly(),
    }))
}
/// 在系统文件管理器中显示（定位到文件/打开目录）。
#[tauri::command]
pub(crate) fn local_reveal(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() { return Err(format!("路径不存在: {path}")); }
    #[cfg(target_os = "macos")]
    let mut cmd = { let mut c = std::process::Command::new("open"); c.arg("-R").arg(p); c };
    #[cfg(target_os = "windows")]
    let mut cmd = { let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", p.display())); c };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = { let mut c = std::process::Command::new("xdg-open");
        c.arg(if p.is_dir() { p } else { p.parent().unwrap_or(p) }); c };
    cmd.spawn().map_err(friendly)?;
    Ok(())
}
#[tauri::command]
pub(crate) fn local_copy(from: String, to: String) -> Result<(), String> { lm_transfer::copy_local(std::path::Path::new(&from), std::path::Path::new(&to)).map_err(friendly) }
#[tauri::command]
pub(crate) fn local_create_file(path: String) -> Result<(), String> { lm_transfer::create_local_file(std::path::Path::new(&path)).map_err(friendly) }
#[tauri::command]
pub(crate) fn local_chmod(path: String, mode: u32, recursive: bool) -> Result<(), String> { lm_transfer::chmod_local(std::path::Path::new(&path), mode, recursive).map_err(friendly) }
#[tauri::command]
pub(crate) fn local_compress(path: String, format: Option<String>, level: Option<u32>) -> Result<String, String> {
    let fmt = match format.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(f) => lm_transfer::ArchiveFormat::parse(f).map_err(friendly)?,
        None => lm_transfer::ArchiveFormat::TarGz,
    };
    lm_transfer::compress_local_with_format(std::path::Path::new(&path), fmt, level)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(friendly)
}

#[tauri::command]
pub(crate) fn local_rename(from: String, to: String) -> Result<(), String> { lm_transfer::rename_local(std::path::Path::new(&from), std::path::Path::new(&to)).map_err(friendly) }
/// 本地解压到 dest_dir（缺省为归档所在目录），返回结果路径
/// （打包格式为目录，gz/bz2/xz 为解出文件）。
#[tauri::command]
pub(crate) fn local_decompress(path: String, dest_dir: Option<String>) -> Result<String, String> {
    let archive = std::path::Path::new(&path);
    let dest = match dest_dir.filter(|s| !s.trim().is_empty()) {
        Some(d) => PathBuf::from(d),
        None => archive
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    lm_transfer::decompress_local(archive, &dest)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(friendly)
}

pub(crate) fn ftp_params(asset: &Asset) -> Result<lm_transfer::FtpParams, String> {
    // FTPS 显式 TLS 约定 extra：tls/ftps = true|"explicit" 开启 AUTH TLS，
    // tls_server_name（SNI/校验名）、tls_ca_cert_path（自签 CA PEM）、
    // tls_insecure=true 跳过证书校验；缺省明文 FTP，兼容旧连接。
    let extra = &asset.extra;
    let tls_mode = lm_transfer::FtpTlsMode::from_extra_value(
        extra.get("tls").or_else(|| extra.get("ftps")),
    )
    .map_err(friendly)?;
    let extra_str = |key: &str| {
        extra
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let cfg = extra.get("config");
    let cfg_str = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| {
            cfg.and_then(|c| c.get(k)).or_else(|| extra.get(k))
                .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
                .map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    let cfg_u64 = |keys: &[&str], default: u64| -> u64 {
        cfg_str(keys).and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(default)
    };
    // TLS 模式也认 config.tlsMode（explicit/implicit/none）
    let tls_mode = match cfg_str(&["ftpTlsMode", "tlsMode", "tls_mode", "ftpsMode"]) {
        Some(mode) => lm_transfer::FtpTlsMode::parse(&mode).map_err(friendly)?,
        None => tls_mode,
    };
    let mode = match cfg_str(&["ftpMode", "mode", "passiveMode"]) {
        Some(m) => lm_transfer::FtpMode::parse(&m).map_err(friendly)?,
        None => lm_transfer::FtpMode::Auto,
    };
    let proxy = {
        let kind = cfg_str(&["proxyMode", "proxy_mode"]).unwrap_or_default().to_ascii_lowercase();
        if matches!(kind.as_str(), "socks5" | "http") {
            Some(lm_transfer::FtpProxy {
                kind,
                host: cfg_str(&["proxyHost", "proxy_host"]).unwrap_or_default(),
                port: cfg_str(&["proxyPort", "proxy_port"]).and_then(|v| v.parse().ok()).unwrap_or(0),
                username: cfg_str(&["proxyUser", "proxy_user"]),
                password: cfg_str(&["proxyPassword", "proxy_password"]),
            })
        } else { None }
    };
    let params = lm_transfer::FtpParams {
        host: asset.host.clone().ok_or("FTP 连接缺少主机")?,
        port: asset.port.unwrap_or(21),
        username: asset.username.clone().unwrap_or_else(|| "anonymous".into()),
        password: asset.password.clone().unwrap_or_default(),
        tls_mode,
        tls_server_name: extra_str("tls_server_name").or_else(|| cfg_str(&["tlsServerName"])),
        tls_ca_cert_path: extra_str("tls_ca_cert_path").or_else(|| cfg_str(&["tlsCaCertPath"])),
        tls_insecure_skip_verify: extra
            .get("tls_insecure")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        connect_timeout_secs: cfg_u64(&["connectTimeout", "connect_timeout_secs", "timeout"], 15),
        read_timeout_secs: cfg_u64(&["readTimeout", "read_timeout_secs"], 30),
        write_timeout_secs: cfg_u64(&["writeTimeout", "write_timeout_secs"], 30),
        mode,
        proxy,
        encoding: cfg_str(&["encoding", "charset"]).unwrap_or_else(|| "auto".into()),
    };
    params.validate().map_err(friendly)?;
    Ok(params)
}

/// 传输取消注册守卫：transfer_id 非空时登记到全局注册表，
/// drop 时注销。重复 id（已有同名传输在跑）直接报错，避免误取消。
pub(crate) struct TransferGuard {
    pub(crate) state: AppState,
    pub(crate) id: Option<String>,
    pub(crate) cancel: Option<lm_ssh::TransferCancel>,
}

impl TransferGuard {
    pub(crate) fn register(state: &AppState, transfer_id: Option<String>) -> Result<Self, String> {
        let id = transfer_id.filter(|s| !s.trim().is_empty());
        let cancel = match &id {
            Some(id) => {
                let cancel = lm_ssh::TransferCancel::new();
                let mut map = state.transfer_cancels.lock().map_err(friendly)?;
                if map.contains_key(id) {
                    return Err(format!("transfer_id 已有传输在运行: {id}"));
                }
                map.insert(id.clone(), cancel.clone());
                // 持久化任务的限速真下发；状态置 running 落盘（崩溃恢复 interrupted）
                if let Ok(mut queue) = state.transfer_queue.lock() {
                    if let Some(task) = queue.get(id).cloned() {
                        if task.rate_bps > 0 {
                            cancel.set_rate_bps(task.rate_bps);
                        }
                    }
                    let _ = queue.start(id);
                }
                save_transfer_queue(state);
                Some(cancel)
            }
            None => None,
        };
        Ok(Self {
            state: state.clone(),
            id,
            cancel,
        })
    }
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        if let Some(id) = &self.id {
            if let Ok(mut map) = self.state.transfer_cancels.lock() {
                map.remove(id);
            }
        }
    }
}

/// 取消一个正在运行的传输（sftp/ftp/scp 单文件与目录均可）。
/// 返回 true 表示找到并已发出取消信号（传输会在下一块边界中止、
/// 清理半成品、原命令以「传输已取消」报错）；false 表示无此传输。
#[tauri::command]
pub(crate) fn transfer_cancel(state: State<'_, AppState>, transfer_id: String) -> Result<bool, String> {
    let map = state.transfer_cancels.lock().map_err(friendly)?;
    match map.get(&transfer_id) {
        Some(cancel) => {
            cancel.cancel();
            Ok(true)
        }
        None => Ok(false),
    }
}

pub(crate) fn progress_emitter<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    transfer_id: &Option<String>,
) -> impl FnMut(u64, u64) + Send {
    progress_emitter_state(app, None, transfer_id)
}

pub(crate) fn progress_emitter_state<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: Option<AppState>,
    transfer_id: &Option<String>,
) -> impl FnMut(u64, u64) + Send {
    let app = app.clone();
    let transfer_id = transfer_id.clone();
    let mut last_save = std::time::Instant::now();
    move |t, total| {
        if let (Some(state), Some(id)) = (&state, &transfer_id) {
            if let Ok(mut queue) = state.transfer_queue.lock() {
                let _ = queue.report_progress(id, t);
                if let Some(task) = queue.tasks_mut().iter_mut().find(|x| &x.id == id) {
                    if total > 0 { task.total_bytes = Some(total); }
                }
            }
            if last_save.elapsed() > std::time::Duration::from_secs(2) {
                last_save = std::time::Instant::now();
                save_transfer_queue(state);
            }
        }
        let _ = app.emit(
            "transfer-progress",
            TransferProgress {
                transferred: t,
                total,
                transfer_id: transfer_id.clone(),
            },
        );
    }
}

#[tauri::command]
pub(crate) async fn ftp_upload<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, asset: Asset, local_path: String, remote_path: String, transfer_id: Option<String>) -> Result<u64, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let n = client
        .upload_cancellable(
            std::path::Path::new(&local_path),
            &remote_path,
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly);
    let _ = client.quit().await;
    n
}
#[tauri::command]
pub(crate) async fn ftp_download<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, asset: Asset, remote_path: String, local_path: String, transfer_id: Option<String>) -> Result<u64, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let n = client
        .download_cancellable(
            &remote_path,
            std::path::Path::new(&local_path),
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly);
    let _ = client.quit().await;
    n
}
/// FTP 目录递归上传，返回 {files, dirs, bytes}；进度事件为总口径。
#[tauri::command]
pub(crate) async fn ftp_upload_dir(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, local_path: String, remote_path: String, transfer_id: Option<String>) -> Result<lm_transfer::DirTransferStats, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let r = client
        .upload_dir_cancellable(
            std::path::Path::new(&local_path),
            &remote_path,
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly);
    let _ = client.quit().await;
    r
}
/// FTP 目录递归下载，返回 {files, dirs, bytes}；进度事件为总口径。
#[tauri::command]
pub(crate) async fn ftp_download_dir(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, remote_path: String, local_path: String, transfer_id: Option<String>) -> Result<lm_transfer::DirTransferStats, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let r = client
        .download_dir_cancellable(
            &remote_path,
            std::path::Path::new(&local_path),
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly);
    let _ = client.quit().await;
    r
}
#[tauri::command]
pub(crate) async fn sftp_upload<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, asset: Asset, local_path: String, remote_path: String, transfer_id: Option<String>) -> Result<u64, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_upload_cancellable(
        std::path::Path::new(&local_path),
        &remote_path,
        guard.cancel.clone(),
        progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
    )
    .await
    .map_err(friendly)
}
#[tauri::command]
pub(crate) async fn sftp_download<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, asset: Asset, remote_path: String, local_path: String, transfer_id: Option<String>) -> Result<u64, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_download_cancellable(
        &remote_path,
        std::path::Path::new(&local_path),
        guard.cancel.clone(),
        progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
    )
    .await
    .map_err(friendly)
}
/// SFTP 目录递归上传（远端目录自动创建/合并），返回 {files, dirs, bytes}。
#[tauri::command]
pub(crate) async fn sftp_upload_dir(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, local_path: String, remote_path: String, transfer_id: Option<String>) -> Result<lm_ssh::DirTransferStats, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_upload_dir_cancellable(
        std::path::Path::new(&local_path),
        &remote_path,
        guard.cancel.clone(),
        progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
    )
    .await
    .map_err(friendly)
}
/// SFTP 目录递归下载，返回 {files, dirs, bytes}；进度事件为总口径。
#[tauri::command]
pub(crate) async fn sftp_download_dir(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, remote_path: String, local_path: String, transfer_id: Option<String>) -> Result<lm_ssh::DirTransferStats, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_download_dir_cancellable(
        &remote_path,
        std::path::Path::new(&local_path),
        guard.cancel.clone(),
        progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
    )
    .await
    .map_err(friendly)
}
/// SCP 上传本地文件/目录（自动识别，目录递归），复用已认证 SSH 连接
/// 在远端跑 `scp -t`，返回 {bytes, files}。remote 为已存在目录时
/// 落到 remote/<本地名>。
#[tauri::command]
pub(crate) async fn scp_upload(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, local_path: String, remote_path: String, transfer_id: Option<String>) -> Result<lm_transfer::ScpTransferResult, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    let client = lm_transfer::ScpClient::from_arc_connection(conn);
    client
        .upload_cancellable(
            std::path::Path::new(&local_path),
            &remote_path,
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly)
}
/// SCP 下载：recursive=false 时 local_path 为目标文件；
/// recursive=true 时 local_path 为目标目录，内容落到 local_path/<远端名>。
/// 返回 {bytes, files}。
#[tauri::command]
pub(crate) async fn scp_download(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, remote_path: String, local_path: String, recursive: Option<bool>, transfer_id: Option<String>) -> Result<lm_transfer::ScpTransferResult, String> {
    let guard = TransferGuard::register(state.inner(), transfer_id)?;
    let conn = ssh_conn(&state, &asset).await?;
    let client = lm_transfer::ScpClient::from_arc_connection(conn);
    client
        .download_cancellable(
            &remote_path,
            std::path::Path::new(&local_path),
            recursive.unwrap_or(false),
            guard.cancel.clone(),
            progress_emitter_state(&app, Some(state.inner().clone()), &guard.id),
        )
        .await
        .map_err(friendly)
}
#[tauri::command]
pub(crate) async fn sftp_mkdir(state: State<'_, AppState>, asset: Asset, remote_path: String) -> Result<(), String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_mkdir(&remote_path).await.map_err(friendly)
}
/// 删除远端文件或目录（目录递归清空后删除；拒绝删 / 与 . ..）。
#[tauri::command]
pub(crate) async fn sftp_remove(state: State<'_, AppState>, asset: Asset, remote_path: String) -> Result<(), String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_remove(&remote_path).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn sftp_rename(state: State<'_, AppState>, asset: Asset, from: String, to: String) -> Result<(), String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_rename(&from, &to).await.map_err(friendly)
}

pub(crate) fn shell_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }
/// 远程文件操作。op 取值：
/// - `copy`：from -> to（SSH `cp -a` / FTP 下载-上传）
/// - `move`（别名 `rename`）：from -> to（SSH `mv --` / FTP RNFR-RNTO）
/// - `newfile`：在 from 新建空文件（已存在报错）
/// - `chmod`：mode 八进制权限值，recursive 时递归
/// - `compress`：format（tar.gz/tgz/tar/zip/tar.bz2/tar.xz/gz/bz2/xz，
///   缺省 tar.gz）+ level（可选 1-9，zip 可 0）；归档落源同目录，
///   返回归档路径。gz/bz2/xz 仅单文件。
/// - `decompress`：按扩展名识别（同上格式集），to 为目标目录（可空，
///   缺省归档所在目录）；打包格式返回解压目录，单文件格式返回解出文件。
/// SSH/SFTP 连接走远程 shell 执行并回结果/真实 stderr；FTP 连接走
/// FTP 协议（压缩/解压为下载-本地处理-上传）。
#[tauri::command]
pub(crate) async fn remote_file_op(state: State<'_, AppState>, asset: Asset, op: String, from: String, to: Option<String>, mode: Option<u32>, recursive: Option<bool>, is_dir: Option<bool>, format: Option<String>, level: Option<u32>) -> Result<String, String> {
    // 连接前先校验参数，错误快速返回不白连服务器。
    let compress_fmt = match op.as_str() {
        "copy" | "move" | "rename" => {
            if to.as_deref().filter(|t| !t.trim().is_empty()).is_none() {
                return Err("缺少目标路径".into());
            }
            None
        }
        "chmod" => {
            if mode.is_none() {
                return Err("chmod 缺少权限值".into());
            }
            None
        }
        "compress" => {
            let fmt = match format.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(f) => lm_transfer::ArchiveFormat::parse(f).map_err(friendly)?,
                None => lm_transfer::ArchiveFormat::TarGz,
            };
            fmt.validate_level(level).map_err(friendly)?;
            if fmt.is_single_file() && is_dir.unwrap_or(false) {
                return Err(format!(
                    "{} 只能压缩单个文件，目录请用 tar.gz/zip 等打包格式",
                    fmt.extension()
                ));
            }
            Some(fmt)
        }
        "decompress" => {
            if lm_transfer::archive_format_from_path(&from).is_none() {
                return Err(format!(
                    "无法识别归档格式: {from}（支持 tar.gz/tgz/tar/zip/tar.bz2/tar.xz/gz/bz2/xz）"
                ));
            }
            None
        }
        "newfile" | "size" | "stat" => None,
        other => return Err(format!("未知文件操作 {other}")),
    };
    let is_ftp = matches!(asset.kind, lm_core::AssetKind::Ftp);
    if is_ftp {
        let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
        let result = match op.as_str() {
            "copy" => client.copy(&from, to.as_deref().ok_or("复制缺少目标路径")?, is_dir.unwrap_or(false)).await.map(|_| to.clone().unwrap_or_default()),
            "move" | "rename" => client.move_remote(&from, to.as_deref().ok_or("移动缺少目标路径")?).await.map(|_| to.clone().unwrap_or_default()),
            "newfile" => client.create_file(&from).await.map(|_| from.clone()),
            "size" => client.dir_size(&from, is_dir.unwrap_or(false)).await.map(|n| n.to_string()),
            "stat" => client.stat_text(&from, is_dir.unwrap_or(false)).await,
            "chmod" => client.chmod(&from, mode.ok_or("chmod 缺少权限值")?).await.map(|_| from.clone()),
            "compress" => client
                .compress_with_format(&from, is_dir.unwrap_or(false), compress_fmt.unwrap(), level)
                .await,
            "decompress" => client.decompress(&from, to.as_deref()).await,
            other => Err(lm_transfer::TransferError::InvalidParams(format!("未知文件操作 {other}"))),
        }.map_err(friendly);
        let _ = client.quit().await;
        return result;
    }
    let conn = ssh_conn(&state, &asset).await?;
    // 能力层：优先 SFTP 协议（不依赖 POSIX shell，Windows OpenSSH 可用）
    match op.as_str() {
        "copy" if !is_dir.unwrap_or(false) => {
            let to = to.clone().ok_or("复制缺少目标路径")?;
            return conn.sftp_copy_remote(&from, &to, None, |_, _| {}).await
                .map(|_| to).map_err(friendly);
        }
        "move" | "rename" => {
            let to = to.clone().ok_or("移动缺少目标路径")?;
            return conn.sftp_rename(&from, &to).await.map(|_| to).map_err(friendly);
        }
        "chmod" if !recursive.unwrap_or(false) => {
            let mode = mode.ok_or("chmod 缺少权限值")?;
            return conn.sftp_chmod(&from, mode).await.map(|_| from.clone()).map_err(friendly);
        }
        "stat" => {
            return match conn.sftp_stat(&from).await {
                Ok(entry) => Ok(serde_json::to_string(&entry).unwrap_or_default()),
                Err(e) => Err(friendly(e)),
            };
        }
        "size" if !is_dir.unwrap_or(false) => {
            return match conn.sftp_stat(&from).await {
                Ok(entry) => Ok(entry.size.unwrap_or(0).to_string()),
                Err(e) => Err(friendly(e)),
            };
        }
        _ => {}
    }
    let (cmd, result_path) = match op.as_str() {
        "copy" => {
            let to = to.ok_or("复制缺少目标路径")?;
            (format!("cp -a {} {}", shell_quote(&from), shell_quote(&to)), to)
        }
        "move" | "rename" => {
            let to = to.ok_or("移动缺少目标路径")?;
            let cmd = lm_transfer::build_remote_move_command(&from, &to).map_err(friendly)?;
            (cmd, to)
        }
        "newfile" => (format!("set -C; : > {}", shell_quote(&from)), from.clone()),
        "size" => (format!("du -sb {} 2>/dev/null | cut -f1", shell_quote(&from)), from.clone()),
        "stat" => (format!("stat -c '%n|%s|%F|%a|%U:%G|%y' {} 2>/dev/null || stat {}", shell_quote(&from), shell_quote(&from)), from.clone()),
        "chmod" => (
            format!("chmod {}{:o} {}", if recursive.unwrap_or(false) { "-R " } else { "" }, mode.ok_or("chmod 缺少权限值")?, shell_quote(&from)),
            from.clone(),
        ),
        "compress" => lm_transfer::build_remote_compress_command(
            &from,
            compress_fmt.unwrap(),
            level,
            is_dir.unwrap_or(false),
        )
        .map_err(friendly)?,
        "decompress" => lm_transfer::build_remote_decompress_command(&from, to.as_deref())
            .map_err(friendly)?,
        other => return Err(format!("未知文件操作 {other}")),
    };
    let out = conn.exec_command(&cmd).await.map_err(friendly)?;
    if out.exit_code != Some(0) {
        return Err(format!("远程文件操作失败（exit={:?}）：{}{}", out.exit_code, out.stderr, out.stdout));
    }
    if op == "size" || op == "stat" {
        return Ok(out.stdout.trim().to_string());
    }
    Ok(result_path)
}
