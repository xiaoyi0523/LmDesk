//! 命令层分组：remote（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

#[tauri::command]
pub(crate) fn serial_ports() -> Result<Vec<lm_remote::SerialPortInfo>, String> {
    lm_remote::list_serial_ports().map_err(friendly)
}

/// SSH 终端会话句柄：写句柄 + 当前字符编码状态（增量解码器与编码名）。
/// 读循环与写命令共享同一状态，切换编码后新数据按新编码转码。
#[derive(Clone)]
pub(crate) struct TerminalHandle {
    pub(crate) writer: lm_ssh::TerminalWriter,
    pub(crate) codec: Arc<Mutex<lm_remote::charset::CharsetDecoder>>,
}

impl TerminalHandle {
    pub(crate) fn charset(&self) -> lm_remote::charset::Charset {
        self.codec.lock().map(|d| d.charset()).unwrap_or(lm_remote::charset::Charset::Utf8)
    }
}

/// 解析终端编码：显式参数优先，其次连接 extra.config.encoding / extra.encoding，
/// 缺省 UTF-8；未知编码名明确报错。
pub(crate) fn resolve_charset(
    explicit: Option<&str>,
    asset: Option<&Asset>,
) -> Result<lm_remote::charset::Charset, String> {
    let from_asset = asset.and_then(|a| {
        a.extra
            .get("config")
            .and_then(|c| c.get("encoding"))
            .or_else(|| a.extra.get("encoding"))
            .and_then(|v| v.as_str())
            .map(|t| t.to_string())
    });
    let name = explicit
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_string())
        .or(from_asset);
    match name {
        None => Ok(lm_remote::charset::Charset::Utf8),
        Some(n) => lm_remote::charset::Charset::parse(&n)
            .ok_or_else(|| format!("不支持的字符编码: {n}（支持 UTF-8/GBK/GB2312/GB18030/ISO-8859-1/ASCII）")),
    }
}

#[derive(Serialize, Clone)]
pub(crate) struct TerminalData {
    pub(crate) session_id: String,
    /// R03：建链请求携带的 clientSessionId 原样回带，前端只缓冲
    /// 与本次打开请求有关的输出，其他会话事件直接丢弃。
    pub(crate) client_session_id: String,
    pub(crate) data: String,
}

/// 打开 SSH 终端：输出经 Tauri event `ssh-terminal-data` 流式推送前端 xterm。
/// 远端字节按所选 charset 增量解码为字符串再推送（分包不乱码）；
/// charset 缺省取连接配置 encoding，再缺省 UTF-8。
#[tauri::command]
pub(crate) async fn ssh_terminal_open(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    cols: u32,
    rows: u32,
    charset: Option<String>,
    client_session_id: Option<String>,
) -> Result<String, String> {
    let client_session_id = client_session_id.unwrap_or_default();
    let cs = resolve_charset(charset.as_deref(), Some(&asset))?;
    let conn = ssh_conn(&state, &asset).await?;
    let mut session = conn
        .open_terminal("xterm-256color", cols.max(1), rows.max(1))
        .await
        .map_err(friendly)?;
    // B17: 毫秒 + 原子序号，避免并发打开同键覆盖
    static TERM_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let session_id = format!(
        "term-{}-{}",
        millis,
        TERM_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let handle = TerminalHandle {
        writer: session.writer(),
        codec: Arc::new(Mutex::new(cs.decoder())),
    };
    state
        .terminals
        .lock()
        .map_err(friendly)?
        .insert(session_id.clone(), handle.clone());
    // C14：登记 session->asset，写入口据此校验 CLI 认领
    super::cli_ipc::register_terminal_session(&session_id, &asset.id);
    let sid = session_id.clone();
    let client_sid = client_session_id.clone();
    let state_for_cleanup = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        // conn 需保活到会话结束
        let _conn = conn;
        loop {
            match session.read().await {
                Ok(Some(bytes)) => {
                    let text = handle
                        .codec
                        .lock()
                        .map(|mut d| d.decode_chunk(&bytes))
                        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
                    if !text.is_empty() {
                        let _ = app.emit(
                            "ssh-terminal-data",
                            TerminalData { session_id: sid.clone(), client_session_id: client_sid.clone(), data: text },
                        );
                    }
                }
                _ => {
                    let tail = handle
                        .codec
                        .lock()
                        .map(|mut d| d.finish())
                        .unwrap_or_default();
                    let _ = app.emit(
                        "ssh-terminal-data",
                        TerminalData { session_id: sid.clone(), client_session_id: client_sid.clone(), data: format!("{tail}\r\n[会话已结束]\r\n") },
                    );
                    // B17: 读循环结束同步清映射，避免句柄残留
                    if let Ok(mut map) = state_for_cleanup.terminals.lock() {
                        map.remove(&sid);
                    }
                    super::cli_ipc::unregister_terminal_session(&sid);
                    break;
                }
            }
        }
    });
    Ok(session_id)
}

#[tauri::command]
pub(crate) async fn ssh_terminal_write(state: State<'_, AppState>, session_id: String, data: String) -> Result<(), String> {
    // C14 后端强制：资产被 CLI 认领时 GUI 写入拒绝（CLI prefill 精确匹配放行一次）
    super::cli_ipc::check_terminal_write(&session_id, &data)?;
    let handle = state
        .terminals
        .lock()
        .map_err(friendly)?
        .get(&session_id)
        .cloned()
        .ok_or("终端会话不存在")?;
    // 输入按会话当前编码编码后发送（GBK 终端发中文不再是 UTF-8 字节）
    let bytes = handle.charset().encode(&data);
    handle.writer.write(&bytes).await.map_err(friendly)
}

/// 切换 SSH 终端编码：重置增量解码器，后续收发按新编码转码。
#[tauri::command]
pub(crate) async fn ssh_terminal_set_charset(state: State<'_, AppState>, session_id: String, charset: String) -> Result<String, String> {
    let cs = resolve_charset(Some(&charset), None)?;
    let handle = state
        .terminals
        .lock()
        .map_err(friendly)?
        .get(&session_id)
        .cloned()
        .ok_or("终端会话不存在")?;
    let mut codec = handle.codec.lock().map_err(friendly)?;
    *codec = cs.decoder();
    Ok(cs.name().to_string())
}

/// 终端会话日志文件名清洗：只留字母数字._-，防路径穿越。
pub(crate) fn sanitize_log_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    if cleaned.is_empty() { "terminal.log".to_string() } else { cleaned }
}

/// 保存终端会话日志：追加写 ~/.lmdesk/logs/<file_name>，返回完整路径。
#[tauri::command]
pub(crate) fn terminal_log_append(file_name: String, content: String) -> Result<String, String> {
    use std::io::Write;
    let dir = crate::settings_backend::lmdesk_home().join("logs");
    std::fs::create_dir_all(&dir).map_err(friendly)?;
    let path = dir.join(sanitize_log_name(&file_name));
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(friendly)?;
    f.write_all(content.as_bytes()).map_err(friendly)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) async fn ssh_terminal_resize(state: State<'_, AppState>, session_id: String, cols: u32, rows: u32) -> Result<(), String> {
    let handle = state
        .terminals
        .lock()
        .map_err(friendly)?
        .get(&session_id)
        .cloned()
        .ok_or("终端会话不存在")?;
    handle.writer.resize(cols, rows).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn ssh_terminal_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    super::cli_ipc::unregister_terminal_session(&session_id);
    let handle = state
        .terminals
        .lock()
        .map_err(friendly)?
        .remove(&session_id);
    if let Some(h) = handle {
        h.writer.close().await.map_err(friendly)?;
    }
    Ok(())
}

// ---- 本地终端真 PTY（lm-remote::local_terminal）----

/// 打开本地终端：按连接配置 shell/workDir/initCommands 在 PTY 中启动 Shell，
/// 输出经 Tauri event `local-terminal-data` 流式推送前端 xterm，
/// Shell 退出时推送 `[进程已完成]` 并从会话表移除。
/// 返回 {session_id, shell, work_dir}（实际生效的 Shell 与工作路径）。
#[tauri::command]
pub(crate) fn local_terminal_open(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    cols: u32,
    rows: u32,
    client_session_id: Option<String>,
) -> Result<serde_json::Value, String> {
    local_terminal_open_client(state.inner(), &asset, cols, rows,
        client_session_id.unwrap_or_default(), move |data| {
            let _ = app.emit("local-terminal-data", data);
        })
}

pub(crate) fn local_terminal_open_inner(
    state: &AppState,
    asset: &Asset,
    cols: u32,
    rows: u32,
    emit: impl Fn(TerminalData) + Send + 'static,
) -> Result<serde_json::Value, String> {
    local_terminal_open_client(state, asset, cols, rows, String::new(), emit)
}

pub(crate) fn local_terminal_open_client(
    state: &AppState,
    asset: &Asset,
    cols: u32,
    rows: u32,
    client_session_id: String,
    emit: impl Fn(TerminalData) + Send + 'static,
) -> Result<serde_json::Value, String> {
    use std::io::Read as _;
    let params = lm_remote::local_terminal::LocalTerminalParams::from_extra(
        &asset.extra,
        cols.clamp(1, u32::from(u16::MAX)) as u16,
        rows.clamp(1, u32::from(u16::MAX)) as u16,
    );
    let session = Arc::new(
        lm_remote::local_terminal::LocalTerminalSession::spawn(&params).map_err(friendly)?,
    );
    let session_id = format!(
        "local-term-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
        session.pid().unwrap_or(0)
    );
    static LOCAL_TERM_SEQ: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(1);
    let session_id = format!("{}-{}", session_id,
        LOCAL_TERM_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut reader = session
        .take_reader()
        .ok_or_else(|| "本地终端读端不可用".to_string())?;
    state
        .local_terminals
        .lock()
        .map_err(friendly)?
        .insert(session_id.clone(), session.clone());
    super::cli_ipc::register_terminal_session(&session_id, &asset.id);
    let sid = session_id.clone();
    let client_sid = client_session_id.clone();
    let sessions = state.local_terminals.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        // 增量 UTF-8 解码：多字节字符被分包时留尾巴拼下一包，不出乱码
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let valid = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) => e.valid_up_to(),
                    };
                    if valid > 0 {
                        let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                        pending.drain(..valid);
                        emit(TerminalData { session_id: sid.clone(), client_session_id: client_sid.clone(), data: text });
                    }
                    // 残留若已明显不是 UTF-8 前缀（超长），原样有损输出防积压
                    if pending.len() > 64 {
                        let text = String::from_utf8_lossy(&pending).into_owned();
                        pending.clear();
                        emit(TerminalData { session_id: sid.clone(), client_session_id: client_sid.clone(), data: text });
                    }
                }
            }
        }
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending).into_owned();
            emit(TerminalData { session_id: sid.clone(), client_session_id: client_sid.clone(), data: text });
        }
        emit(TerminalData {
            session_id: sid.clone(),
            client_session_id: client_session_id.clone(),
            data: "\r\n[进程已完成]\r\n".to_string(),
        });
        if let Ok(mut guard) = sessions.lock() {
            guard.remove(&sid);
        }
    });
    Ok(serde_json::json!({
        "session_id": session_id,
        "shell": session.shell(),
        "work_dir": session.work_dir().to_string_lossy(),
    }))
}

pub(crate) fn local_terminal_session(
    state: &State<'_, AppState>,
    session_id: &str,
) -> Result<Arc<lm_remote::local_terminal::LocalTerminalSession>, String> {
    state
        .local_terminals
        .lock()
        .map_err(friendly)?
        .get(session_id)
        .cloned()
        .ok_or_else(|| "本地终端会话不存在（可能已退出）".to_string())
}

#[tauri::command]
pub(crate) fn local_terminal_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    super::cli_ipc::check_terminal_write(&session_id, &data)?;
    local_terminal_session(&state, &session_id)?
        .write(data.as_bytes())
        .map_err(friendly)
}

#[tauri::command]
pub(crate) fn local_terminal_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    local_terminal_session(&state, &session_id)?
        .resize(
            cols.clamp(1, u32::from(u16::MAX)) as u16,
            rows.clamp(1, u32::from(u16::MAX)) as u16,
        )
        .map_err(friendly)
}

#[tauri::command]
pub(crate) fn local_terminal_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    super::cli_ipc::unregister_terminal_session(&session_id);
    let session = state
        .local_terminals
        .lock()
        .map_err(friendly)?
        .remove(&session_id);
    if let Some(s) = session {
        s.kill();
    }
    Ok(())
}

/// 文件面板「在文件管理器中打开目录」：Finder / 资源管理器 / xdg-open。
#[tauri::command]
pub(crate) fn local_terminal_open_dir(path: String) -> Result<(), String> {
    let dir = lm_remote::local_terminal::expand_home(&path);
    lm_remote::local_terminal::open_dir_in_file_manager(&dir).map_err(friendly)
}

/// Telnet 一次性命令：连接、按所选 charset 编码发送、增量解码收集输出（最多等 3 秒）。
#[tauri::command]
pub(crate) async fn telnet_exec(asset: Asset, command: String, charset: Option<String>) -> Result<String, String> {
    let cs = resolve_charset(charset.as_deref(), Some(&asset))?;
    let timeout = asset
        .extra
        .get("config")
        .and_then(|c| c.get("timeout"))
        .and_then(|v| v.as_u64())
        .unwrap_or(10);
    let params = telnet_params(&asset)?;
    let _ = timeout;
    let mut conn = lm_remote::TelnetConnection::connect(&params)
        .await
        .map_err(friendly)?;
    if !command.is_empty() {
        let mut bytes = cs.encode(&command);
        bytes.extend_from_slice(b"\r\n");
        conn.send(&bytes).await.map_err(friendly)?;
    }
    let mut decoder = cs.decoder();
    let mut out = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(std::time::Duration::from_millis(500), conn.recv()).await {
            Ok(Ok(Some(bytes))) => out.push_str(&decoder.decode_chunk(&bytes)),
            Ok(Ok(None)) => break,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => {
                if !out.is_empty() {
                    break;
                }
            }
        }
    }
    out.push_str(&decoder.finish());
    Ok(out)
}

#[tauri::command]
pub(crate) async fn ftp_list(asset: Asset, path: Option<String>) -> Result<Vec<String>, String> {
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?)
        .await
        .map_err(friendly)?;
    let list = client.list(path.as_deref()).await.map_err(friendly)?;
    let _ = client.quit().await;
    Ok(list)
}

#[tauri::command]
pub(crate) async fn ftp_list_entries(asset: Asset, path: Option<String>)
    -> Result<Vec<lm_transfer::FtpListEntry>, String> {
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?)
        .await
        .map_err(friendly)?;
    let list = client.list_entries(path.as_deref()).await.map_err(friendly)?;
    let _ = client.quit().await;
    Ok(list)
}

#[tauri::command]
pub(crate) async fn ftp_mkdir(asset: Asset, remote_path: String) -> Result<(), String> {
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let r = client.mkdir(&remote_path).await.map_err(friendly);
    let _ = client.quit().await;
    r
}

#[tauri::command]
pub(crate) async fn ftp_rename(asset: Asset, from: String, to: String) -> Result<(), String> {
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let r = client.rename(&from, &to).await.map_err(friendly);
    let _ = client.quit().await;
    r
}

/// 删除 FTP 远端条目：is_dir 区分文件/目录，recursive 时递归清空目录。
#[tauri::command]
pub(crate) async fn ftp_remove(asset: Asset, remote_path: String, is_dir: bool, recursive: bool) -> Result<(), String> {
    let mut client = lm_transfer::FtpClient::connect(&ftp_params(&asset)?).await.map_err(friendly)?;
    let r = client.remove(&remote_path, is_dir, recursive).await.map_err(friendly);
    let _ = client.quit().await;
    r
}

/// 串口一次性发送并读回（阻塞 IO 放 spawn_blocking）。
/// 波特率/数据位/停止位/校验位从连接 extra 读取真下发驱动；
/// 收发按所选 charset 转码（HEX 发送时前端传 ISO-8859-1 保字节原样）。
#[tauri::command]
pub(crate) async fn serial_send(asset: Asset, data: String, charset: Option<String>) -> Result<String, String> {
    let cs = resolve_charset(charset.as_deref(), Some(&asset))?;
    let port_name = asset.host.clone().ok_or("串口连接缺少端口名")?;
    let params = lm_remote::SerialParams::from_extra(&port_name, &asset.extra).map_err(friendly)?;
    tokio::task::spawn_blocking(move || {
        let mut conn = lm_remote::SerialConnection::open(&params).map_err(friendly)?;
        if !data.is_empty() {
            conn.write(&cs.encode(&data)).map_err(friendly)?;
        }
        // 增量解码逐块读，直到读超时无数据或达上限（分包边界不乱码）
        let mut decoder = cs.decoder();
        let mut out = String::new();
        let mut buf = [0u8; 4096];
        for _ in 0..64 {
            let n = conn.read(&mut buf).map_err(friendly)?;
            if n == 0 {
                break;
            }
            out.push_str(&decoder.decode_chunk(&buf[..n]));
            if out.len() > 256 * 1024 {
                break;
            }
        }
        out.push_str(&decoder.finish());
        Ok::<String, String>(out)
    })
    .await
    .map_err(friendly)?
}
