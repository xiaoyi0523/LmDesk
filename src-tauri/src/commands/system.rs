//! 命令层分组：system（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

// ---- 设置页按钮：数据目录/清缓存/打开目录 ----
#[tauri::command]
pub(crate) fn app_data_dir() -> Result<String, String> {
    Ok(store_path().parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}
#[tauri::command]
pub(crate) fn clear_cache() -> Result<u64, String> {
    let dir = store_path().parent().map(|p| p.join("cache")).ok_or("无法确定缓存目录")?;
    if !dir.exists() { return Ok(0); }
    let mut freed = 0u64;
    for entry in std::fs::read_dir(&dir).map_err(friendly)? {
        let entry = entry.map_err(friendly)?;
        let path = entry.path();
        if path.is_dir() { std::fs::remove_dir_all(&path).map_err(friendly)?; }
        else { freed += entry.metadata().map(|m| m.len()).unwrap_or(0); std::fs::remove_file(&path).map_err(friendly)?; }
    }
    Ok(freed)
}
#[tauri::command]
pub(crate) fn open_data_dir() -> Result<(), String> {
    let dir = store_path().parent().map(|p| p.to_path_buf()).ok_or("无法确定数据目录")?;
    std::fs::create_dir_all(&dir).map_err(friendly)?;
    #[cfg(target_os = "macos")]
    let mut cmd = { let mut c = std::process::Command::new("open"); c.arg(&dir); c };
    #[cfg(target_os = "windows")]
    let mut cmd = { let mut c = std::process::Command::new("explorer"); c.arg(&dir); c };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = { let mut c = std::process::Command::new("xdg-open"); c.arg(&dir); c };
    cmd.spawn().map_err(friendly)?;
    Ok(())
}


// ---- 设置页按钮：驱动管理/立即备份/CLI 状态/占用空间 ----

#[derive(Serialize)]
pub struct DriverInfo {
    pub name: String,
    pub kind: String,
    pub version: String,
}

/// 已编译进应用的数据库驱动列表（与 `driver_for` 一一对应）。
#[tauri::command]
pub(crate) fn driver_list() -> Vec<DriverInfo> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    [
        ("MySQL", AssetKind::Mysql),
        ("PostgreSQL", AssetKind::Postgres),
        ("SQLite", AssetKind::Sqlite),
        ("DuckDB", AssetKind::Duckdb),
        ("SQL Server", AssetKind::SqlServer),
        ("MongoDB", AssetKind::Mongo),
        ("Redis", AssetKind::Redis),
        ("ClickHouse", AssetKind::Clickhouse),
        ("Elasticsearch", AssetKind::Elasticsearch),
        ("Cassandra", AssetKind::Cassandra),
        ("Doris", AssetKind::Doris),
        ("StarRocks", AssetKind::Starrocks),
        ("TDengine", AssetKind::Tdengine),
    ]
    .into_iter()
    .map(|(name, kind)| DriverInfo {
        name: name.into(),
        kind: kind.as_str().into(),
        version: version.clone(),
    })
    .collect()
}

/// Unix 秒 -> `YYYYMMDD-HHMMSS`（UTC），不引入日期库。
pub(crate) fn timestamp_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    )
}

/// 立即备份：把连接库备份到 `dir` 下带时间戳的文件，返回完整路径。
/// 已解锁时走 SQLite 一致性备份（VACUUM INTO）；未解锁但库文件已存在时
/// 直接复制文件；库文件不存在则报错。`dir` 支持 `~` 前缀，不存在自动创建。
#[tauri::command]
pub(crate) fn backup_now(state: State<'_, AppState>, dir: String) -> Result<String, String> {
    backup_to_dir(state.inner(), &dir)
}

/// backup_now 的实现（命令与自动备份调度共用，调度线程没有命令层 State）。
pub(crate) fn backup_to_dir(state: &AppState, dir: &str) -> Result<String, String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return Err("请先填写备份目录".into());
    }
    let dir_path = settings_backend::expand_home(dir);
    if dir_path.exists() && !dir_path.is_dir() {
        return Err(format!("备份目录不是文件夹: {}", dir_path.display()));
    }
    std::fs::create_dir_all(&dir_path).map_err(|e| format!("创建备份目录失败: {e}"))?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = timestamp_stamp(secs);
    let mut dest = dir_path.join(format!("assets-backup-{stamp}.db"));
    let mut n = 1;
    while dest.exists() {
        dest = dir_path.join(format!("assets-backup-{stamp}-{n}.db"));
        n += 1;
    }
    let guard = state.store.lock().map_err(friendly)?;
    match guard.as_ref() {
        Some(store) => store.backup_to(&dest).map_err(friendly)?,
        None => {
            // B11: 未解锁也走 VACUUM INTO 快照，失败不留下半成品、不轮换旧备份
            let src = store_path();
            if let Err(e) = AssetStore::backup_file_to(&src, &dest) {
                let _ = std::fs::remove_file(&dest);
                return Err(friendly(e));
            }
        }
    }
    Ok(dest.to_string_lossy().into_owned())
}

#[derive(Serialize)]
pub struct CliStatus {
    pub name: String,
    /// 仅 status == "ready" 时为 true（C08：文件存在不等于可用）。
    pub available: bool,
    /// ready / not_found / not_executable / version_failed / timeout；
    /// LmDesk 自身行另有 disabled / not_installed / not_on_path。
    pub status: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub error: Option<String>,
}

pub(crate) fn which_cli(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        #[allow(unused_mut)] // Windows 下还要 push .exe 候选
        let mut candidates = vec![dir.join(name)];
        #[cfg(windows)]
        candidates.push(dir.join(format!("{name}.exe")));
        for cand in candidates {
            if cand.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let executable = cand
                        .metadata()
                        .map(|m| m.permissions().mode() & 0o111 != 0)
                        .unwrap_or(false);
                    if !executable {
                        continue;
                    }
                }
                return Some(cand);
            }
        }
    }
    None
}

/// PATH 中同名文件（不查可执行位）：区分 not_found 与 not_executable 用。
pub(crate) fn which_cli_any(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        #[allow(unused_mut)]
        let mut candidates = vec![dir.join(name)];
        #[cfg(windows)]
        candidates.push(dir.join(format!("{name}.exe")));
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// 外部 CLI 探测结果（C08）：状态与版本/错误分离，available 只认 ready。
pub(crate) struct CliProbe {
    pub status: &'static str,
    pub version: Option<String>,
    pub error: Option<String>,
}

fn summarize_output(stdout: &[u8], stderr: &[u8]) -> String {
    // stderr 优先（失败诊断多在 stderr；ssh -V 也走 stderr），首行非空限长
    for bytes in [stderr, stdout] {
        let text = String::from_utf8_lossy(bytes);
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return line.chars().take(200).collect();
        }
    }
    String::new()
}

/// 跑一条版本命令：先起线程读 pipe 再等退出（大输出不阻塞），
/// 2 秒超时强杀，尊重退出码——非零即 version_failed 并带 stderr 摘要。
pub(crate) fn cli_probe(path: &PathBuf, args: &[&str]) -> CliProbe {
    use std::io::Read as _;
    let mut child = match std::process::Command::new(path)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            let status = match e.kind() {
                std::io::ErrorKind::NotFound => "not_found",
                std::io::ErrorKind::PermissionDenied => "not_executable",
                _ => "version_failed",
            };
            return CliProbe { status, version: None, error: Some(friendly(e)) };
        }
    };
    // 并发读 stdout/stderr（各保留前 64KB，其余排空防 pipe 塞满阻塞子进程）
    let mut readers = Vec::new();
    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ] {
        if let Some(mut pipe) = pipe {
            readers.push(std::thread::spawn(move || {
                let mut kept = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    match pipe.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if kept.len() < 64 * 1024 {
                                kept.extend_from_slice(&buf[..n.min(64 * 1024 - kept.len())]);
                            }
                        }
                    }
                }
                kept
            }));
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => {
                return CliProbe {
                    status: "version_failed",
                    version: None,
                    error: Some(e.to_string()),
                }
            }
        }
    };
    let mut outputs = readers.into_iter().map(|r| r.join().unwrap_or_default());
    let stdout = outputs.next().unwrap_or_default();
    let stderr = outputs.next().unwrap_or_default();
    let Some(status) = exit else {
        return CliProbe {
            status: "timeout",
            version: None,
            error: Some("版本检测超时（2 秒）".into()),
        };
    };
    if !status.success() {
        let summary = summarize_output(&stdout, &stderr);
        let code = status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "信号终止".into());
        return CliProbe {
            status: "version_failed",
            version: None,
            error: Some(if summary.is_empty() {
                format!("版本命令退出码 {code}")
            } else {
                format!("版本命令退出码 {code}：{summary}")
            }),
        };
    }
    // 成功：版本行 stdout 优先（ssh -V 走 stderr 时回退）
    let line = {
        let out_text = String::from_utf8_lossy(&stdout);
        let first = out_text.lines().map(str::trim).find(|l| !l.is_empty());
        match first {
            Some(l) => l.chars().take(120).collect::<String>(),
            None => summarize_output(&[], &stderr).chars().take(120).collect(),
        }
    };
    if line.is_empty() {
        CliProbe { status: "version_failed", version: None, error: Some("无版本输出".into()) }
    } else {
        CliProbe { status: "ready", version: Some(line), error: None }
    }
}

/// 兼容旧签名：ready 回版本行，其余 Err 带诊断（测试与旧调用方用）。
pub(crate) fn cli_version(path: &PathBuf, args: &[&str]) -> Result<String, String> {
    let probe = cli_probe(path, args);
    match probe.version {
        Some(v) => Ok(v),
        None => Err(probe.error.unwrap_or_else(|| "版本检测失败".into())),
    }
}

/// LmDesk CLI 本身的状态行（cli_status 首行）：别名/启用状态/shim 路径。
pub(crate) fn own_cli_status() -> CliStatus {
    let cfg = settings_backend::cli_config();
    let shim = settings_backend::shim_path(&cfg.alias);
    let installed = shim.is_file();
    let on_path = settings_backend::shim_dir_on_path(&shim);
    CliStatus {
        name: format!("LmDesk CLI（{}）", cfg.alias),
        available: cfg.enabled && installed && on_path,
        status: if !cfg.enabled {
            "disabled".into()
        } else if !installed {
            "not_installed".into()
        } else if !on_path {
            "not_on_path".into()
        } else {
            "ready".into()
        },
        path: Some(shim.to_string_lossy().into_owned()),
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        error: if !cfg.enabled {
            Some("已在设置中禁用 CLI".into())
        } else if !installed {
            Some("命令入口未安装，在设置中启用 CLI 后自动安装".into())
        } else if !on_path {
            Some("命令目录不在当前 PATH 中，新开终端或重新启用 CLI 后生效".into())
        } else {
            None
        },
    }
}

/// 检测常用 CLI 是否可用（PATH 查找 + 版本命令，带超时），并行检测。
/// 首行恒为 LmDesk CLI 本身（别名/启用状态/shim 路径）。
#[tauri::command]
pub(crate) async fn cli_status() -> Result<Vec<CliStatus>, String> {
    let own = own_cli_status();
    let mut statuses: Vec<CliStatus> = tokio::task::spawn_blocking(|| {
        let tools: [(&str, &[&str]); 5] = [
            ("docker", &["--version"]),
            ("ssh", &["-V"]),
            ("git", &["--version"]),
            ("kubectl", &["version", "--client"]),
            ("curl", &["--version"]),
        ];
        std::thread::scope(|scope| {
            let handles: Vec<_> = tools
                .into_iter()
                .map(|(name, args)| {
                    scope.spawn(move || match which_cli_any(name) {
                        None => CliStatus {
                            name: name.into(),
                            available: false,
                            status: "not_found".into(),
                            path: None,
                            version: None,
                            error: Some("PATH 中未找到".into()),
                        },
                        Some(path) => {
                            // 文件在但不可执行与版本命令失败分开报（C08）
                            #[cfg(unix)]
                            let executable = {
                                use std::os::unix::fs::PermissionsExt;
                                path.metadata()
                                    .map(|m| m.permissions().mode() & 0o111 != 0)
                                    .unwrap_or(false)
                            };
                            #[cfg(not(unix))]
                            let executable = true;
                            if !executable {
                                return CliStatus {
                                    name: name.into(),
                                    available: false,
                                    status: "not_executable".into(),
                                    path: Some(path.to_string_lossy().into_owned()),
                                    version: None,
                                    error: Some("文件存在但不可执行（缺少执行权限）".into()),
                                };
                            }
                            let probe = cli_probe(&path, args);
                            CliStatus {
                                name: name.into(),
                                available: probe.status == "ready",
                                status: probe.status.into(),
                                path: Some(path.to_string_lossy().into_owned()),
                                version: probe.version,
                                error: probe.error,
                            }
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| CliStatus {
                        name: "?".into(),
                        available: false,
                        status: "version_failed".into(),
                        path: None,
                        version: None,
                        error: Some("检测线程异常".into()),
                    })
                })
                .collect()
        })
    })
    .await
    .map_err(friendly)?;
    statuses.insert(0, own);
    Ok(statuses)
}

#[derive(Serialize)]
pub struct StorageStats {
    pub data_dir_bytes: u64,
    pub cache_bytes: u64,
}

pub(crate) fn dir_size(path: &std::path::Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|e| dir_size(&e.path())).sum())
        .unwrap_or(0)
}

/// 数据目录与缓存目录的实际占用字节数。
#[tauri::command]
pub(crate) fn storage_stats() -> StorageStats {
    let base = store_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    StorageStats {
        cache_bytes: dir_size(&base.join("cache")),
        data_dir_bytes: dir_size(&base),
    }
}

// ---------------------------------------------------------------------------
// 设置页后端消费：锁屏密码 / CLI / 自动备份调度 / 更新通道
// （实现细节在 settings_backend.rs；此处是命令层与后台线程）
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct LockPasswordStatus {
    pub has_password: bool,
}

#[derive(Serialize)]
pub struct LockPasswordVerify {
    pub ok: bool,
    pub retry_after_secs: u64,
    pub weak_password: bool,
}

/// 设置锁屏密码（argon2 哈希存 ~/.lmdesk/lock.json，不进连接库明文设置）。
#[tauri::command]
pub(crate) fn lock_password_set(password: String) -> Result<(), String> {
    settings_backend::lock_password_set(&password)
}

#[tauri::command]
pub(crate) fn lock_password_status() -> LockPasswordStatus {
    LockPasswordStatus {
        has_password: settings_backend::lock_password_status(),
    }
}

#[tauri::command]
pub(crate) fn lock_password_verify(password: String) -> LockPasswordVerify {
    let r = settings_backend::lock_password_verify(&password);
    LockPasswordVerify { ok: r.ok, retry_after_secs: r.retry_after_secs, weak_password: r.weak_password }
}

/// 应用 CLI 设置：保存配置并安装/移除命令入口 shim，返回结构化结果
/// （C15：前端以 ok 为准更新界面，失败回滚）。action: install|repair|uninstall。
#[tauri::command]
pub(crate) fn cli_apply(
    enabled: bool,
    alias: String,
    claim: bool,
    log_level: String,
    action: Option<String>,
) -> serde_json::Value {
    let enabled = match action.as_deref() {
        Some("uninstall") => false,
        Some("install") | Some("repair") => true,
        _ => enabled,
    };
    let r = settings_backend::cli_apply_structured(settings_backend::CliConfig {
        enabled,
        alias,
        claim,
        log_level,
    });
    serde_json::json!({
        "ok": r.ok,
        "message": r.message,
        "shim_path": r.shim_path,
        "note": r.note,
        "error": r.error,
        "state": if !enabled { "uninstalled" } else if r.ok { "ready" } else { "failed" },
    })
}

/// 界面释放 CLI 认领（横幅「释放」按钮，frontend cli-claim.js）：
/// target 可为 asset_id 或连接名；名字多义报错列候选 id，
/// 绝不按第一个同名释放（C02）。新前端请用 cli_force_release(asset_id)。
#[tauri::command]
pub(crate) fn cli_claim_release(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<bool, String> {
    super::cli_ipc::force_release_by_target(&app, state.inner(), &name)
}

/// 用系统默认浏览器打开外部链接（关于页/更新崩溃面板）。
/// 只放行 http/https，拒绝 file://、自定义协议等，避免被当作
/// 任意程序/文件打开入口；参数经 Command::arg 传递不走 shell。
#[tauri::command]
pub(crate) fn open_external_url(url: String) -> Result<(), String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("只支持打开 http/https 链接".to_string());
    }
    #[cfg(target_os = "macos")]
    let mut cmd = { let mut c = std::process::Command::new("open"); c.arg(url); c };
    #[cfg(target_os = "windows")]
    let mut cmd = { let mut c = std::process::Command::new("explorer"); c.arg(url); c };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = { let mut c = std::process::Command::new("xdg-open"); c.arg(url); c };
    cmd.spawn().map_err(friendly)?;
    Ok(())
}

/// CLI 协议处理与文件 IPC 轮询在 commands::cli_ipc（审计 C02–C04/C10/C13/C14），
/// 此处转发保持 lib.rs 既有引用路径不变。
pub(crate) use super::cli_ipc::{handle_cli_request, spawn_cli_request_poller};

/// 自动备份一次检查（审计四-33）：每日到设定时刻（默认凌晨 03:00）执行；
/// 应用未运行错过时点时，启动后首次检查补做一次并标注「启动补做」。
/// 锁定期间暂停（审计四-11），解锁后下一轮检查补做。
pub(crate) fn backup_schedule_tick(state: &AppState) -> Result<Option<String>, String> {
    backup_schedule_tick_at(state, chrono::Local::now(), false)
}

pub(crate) fn backup_schedule_tick_at(
    state: &AppState,
    now: chrono::DateTime<chrono::Local>,
    force_catchup: bool,
) -> Result<Option<String>, String> {
    static TICK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TICK_LOCK.lock().map_err(friendly)?;
    if settings_backend::app_locked() {
        return Ok(None);
    }
    let mut cfg = settings_backend::backup_config();
    if !cfg.enabled {
        return Ok(None);
    }
    let today = now.format("%Y-%m-%d").to_string();
    if cfg.last_run_date == today {
        return Ok(None);
    }
    let (h, m) = settings_backend::parse_backup_time(&cfg.time);
    let due_today = now.format("%H:%M").to_string() >= format!("{h:02}:{m:02}");
    // 未到今日时点且昨天已备份：等到点；昨天没备份（错过）或强制补做：立即补
    let yesterday = (now - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
    let missed = cfg.last_run_date != yesterday && !cfg.last_run_date.is_empty();
    let first_ever = cfg.last_run_date.is_empty();
    if !due_today && !missed && !force_catchup {
        return Ok(None);
    }
    let kind = if due_today && !missed && !first_ever { "定时执行" } else { "启动补做" };
    match backup_to_dir(state, &cfg.dir) {
        Ok(path) => {
            let _ = AssetStore::prune_backups(&settings_backend::expand_home(&cfg.dir), cfg.keep);
            cfg.last_run_date = today;
            cfg.last_run_at = now.format("%Y-%m-%d %H:%M:%S").to_string();
            cfg.last_result = format!("成功：{path}");
            cfg.last_kind = kind.to_string();
            settings_backend::backup_config_save(&cfg)?;
            Ok(Some(path))
        }
        Err(e) => {
            cfg.last_result = format!("失败：{e}");
            cfg.last_kind = kind.to_string();
            let _ = settings_backend::backup_config_save(&cfg);
            Err(e)
        }
    }
}

/// 自动备份调度线程：启动检查（错过时点补做）+ 每分钟检查到点执行。
pub(crate) fn spawn_backup_scheduler<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: AppState) {
    std::thread::spawn(move || loop {
        match backup_schedule_tick(&state) {
            Ok(Some(path)) => {
                eprintln!("[LmDesk] 自动备份完成：{path}");
                let _ = app.emit("backup-finished",
                    serde_json::json!({ "ok": true, "path": path }));
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("[LmDesk] 自动备份未执行：{e}");
                let _ = app.emit("backup-finished",
                    serde_json::json!({ "ok": false, "error": e }));
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    });
}

/// 应用自动备份设置：保存配置（保留上次备份记录）并检查一次。
#[tauri::command]
pub(crate) fn backup_schedule_apply(
    state: State<'_, AppState>,
    enabled: bool,
    keep: usize,
    dir: String,
    time: Option<String>,
) -> Result<String, String> {
    let dir = dir.trim().to_string();
    if enabled && dir.is_empty() {
        return Err("请先填写备份目录".into());
    }
    let keep = keep.clamp(1, 365);
    let mut cfg = settings_backend::backup_config();
    cfg.enabled = enabled;
    cfg.keep = keep;
    if !dir.is_empty() {
        cfg.dir = dir;
    }
    if let Some(time) = time.filter(|t| !t.trim().is_empty()) {
        let (h, m) = settings_backend::parse_backup_time(&time);
        cfg.time = format!("{h:02}:{m:02}");
    }
    settings_backend::backup_config_save(&cfg)?;
    if enabled {
        let state = state.inner().clone();
        std::thread::spawn(move || {
            if let Err(e) = backup_schedule_tick(&state) {
                eprintln!("[LmDesk] 自动备份未执行：{e}");
            }
        });
        Ok(format!(
            "自动备份已启用：每天 {} 备份到 {}，保留 {} 份（错过时点将在下次启动补做）",
            cfg.time, cfg.dir, cfg.keep
        ))
    } else {
        Ok("自动备份已关闭".into())
    }
}


// —— 以下为拆分出的子模块（保持原有外部路径不变）——
mod update;
pub(crate) use update::*;
#[allow(unused_imports)] use update::*;
