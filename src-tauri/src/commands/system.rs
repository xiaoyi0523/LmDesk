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
    pub available: bool,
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

/// 跑一条版本命令，2 秒超时强杀，取首行非空输出（stdout 优先，ssh 走 stderr）。
pub(crate) fn cli_version(path: &PathBuf, args: &[&str]) -> Result<String, String> {
    let mut child = std::process::Command::new(path)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(friendly)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("版本检测超时（2 秒）".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(friendly)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let text = if text.trim().is_empty() {
        String::from_utf8_lossy(&out.stderr).into_owned()
    } else {
        text.into_owned()
    };
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        Err("无版本输出".into())
    } else {
        Ok(line.chars().take(120).collect())
    }
}

/// LmDesk CLI 本身的状态行（cli_status 首行）：别名/启用状态/shim 路径。
pub(crate) fn own_cli_status() -> CliStatus {
    let cfg = settings_backend::cli_config();
    let shim = settings_backend::shim_path(&cfg.alias);
    let installed = shim.is_file();
    CliStatus {
        name: format!("LmDesk CLI（{}）", cfg.alias),
        available: cfg.enabled && installed,
        path: Some(shim.to_string_lossy().into_owned()),
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        error: if !cfg.enabled {
            Some("已在设置中禁用 CLI".into())
        } else if !installed {
            Some("命令入口未安装，在设置中启用 CLI 后自动安装".into())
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
                    scope.spawn(move || match which_cli(name) {
                        None => CliStatus {
                            name: name.into(),
                            available: false,
                            path: None,
                            version: None,
                            error: Some("PATH 中未找到".into()),
                        },
                        Some(path) => {
                            let (version, error) = match cli_version(&path, args) {
                                Ok(v) => (Some(v), None),
                                Err(e) => (None, Some(e)),
                            };
                            CliStatus {
                                name: name.into(),
                                available: true,
                                path: Some(path.to_string_lossy().into_owned()),
                                version,
                                error,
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
    LockPasswordVerify {
        ok: settings_backend::lock_password_verify(&password),
    }
}

/// 应用 CLI 设置：保存配置并安装/移除命令入口 shim，返回中文说明。
#[tauri::command]
pub(crate) fn cli_apply(
    enabled: bool,
    alias: String,
    claim: bool,
    log_level: String,
) -> Result<String, String> {
    settings_backend::cli_apply(settings_backend::CliConfig {
        enabled,
        alias,
        claim,
        log_level,
    })
}

/// 处理一条 CLI 请求（list/open/claim/status），返回响应 JSON。
/// CLI 未启用时拒绝 list/open/claim；status 恒可查（报告运行与启用状态）。
/// list 只回连接名/类型/主机，绝不带密码等凭证。
pub(crate) fn handle_cli_request<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    kind: &str,
    arg: Option<&str>,
) -> serde_json::Value {
    let cfg = settings_backend::cli_config();
    let err = |msg: String| serde_json::json!({ "ok": false, "error": msg });
    if kind == "status" {
        let unlocked = state
            .store
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        return serde_json::json!({
            "ok": true,
            "message": format!(
                "LmDesk 运行中（版本 {}，CLI {}，别名 {}，连接库{}）",
                env!("CARGO_PKG_VERSION"),
                if cfg.enabled { "已启用" } else { "已禁用" },
                cfg.alias,
                if unlocked { "已解锁" } else { "未解锁" }
            ),
        });
    }
    if !matches!(kind, "list" | "open" | "claim") {
        return err(format!("未知 CLI 请求：{kind}"));
    }
    if !cfg.enabled {
        return err("CLI 已在 LmDesk 设置中禁用，请先在设置里启用 CLI".into());
    }
    let assets = match with_store_state(state, |s| s.list(None).map_err(friendly)) {
        Ok(a) => a,
        Err(e) => return err(e),
    };
    if kind == "list" {
        let items: Vec<serde_json::Value> = assets
            .iter()
            .map(|a| {
                serde_json::json!({
                    "id": a.id,
                    "name": a.name,
                    "type": a.kind.as_str(),
                    "host": a.host.clone().unwrap_or_default(),
                })
            })
            .collect();
        return serde_json::json!({ "ok": true, "items": items });
    }
    // open / claim
    if kind == "claim" && !cfg.claim {
        return err("CLI 认领未在 LmDesk 设置中允许，请先开启「允许 CLI 认领连接」".into());
    }
    let Some(target) = arg.map(str::trim).filter(|s| !s.is_empty()) else {
        return err(format!("用法：{} {kind} <连接名>", cfg.alias));
    };
    let by_id: Vec<&Asset> = assets.iter().filter(|a| a.id == target).collect();
    let found = if !by_id.is_empty() {
        by_id
    } else {
        assets.iter().filter(|a| a.name == target).collect()
    };
    let asset = match found.as_slice() {
        [one] => *one,
        [] => return err(format!("找不到连接「{target}」，先用 {} list 查看连接名", cfg.alias)),
        many => {
            return err(format!(
                "有 {} 个连接同名「{target}」，请改用连接 id 打开（{} list 可查看）",
                many.len(),
                cfg.alias
            ))
        }
    };
    let claim = kind == "claim";
    // 窗口被销毁（destroy 档）时先重建再 emit：前端挂载注册监听需要时间，
    // 立即 emit 会丢事件，故重建路径延迟发送；窗口已存在则直接发。
    let window_existed = app.get_webview_window("main").is_some();
    show_main_window(app);
    if !window_existed {
        std::thread::sleep(std::time::Duration::from_millis(1200));
    }
    let payload = serde_json::json!({
        "id": asset.id,
        "name": asset.name,
        "kind": asset.kind.as_str(),
        "claim": claim,
    });
    if let Err(e) = app.emit("cli-open", payload) {
        return err(format!("通知应用打开连接失败：{e}"));
    }
    serde_json::json!({
        "ok": true,
        "message": if claim {
            format!("已认领连接「{}」，已在 LmDesk 中打开", asset.name)
        } else {
            format!("已在 LmDesk 中打开连接「{}」", asset.name)
        },
    })
}

/// CLI 请求轮询线程：读 ~/.lmdesk/cli/requests/*.json，处理后写
/// responses/<id>.json 并删除请求。应用常驻（含隐藏到托盘）期间一直跑。
pub(crate) fn spawn_cli_request_poller<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    std::thread::spawn(move || loop {
        let req_dir = lm_cli::cli_dir().join("requests");
        let resp_dir = lm_cli::cli_dir().join("responses");
        if let Ok(entries) = std::fs::read_dir(&req_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                // 先删请求再处理：处理中途崩溃也不重复执行 open/claim
                let _ = std::fs::remove_file(&path);
                let Ok(req) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                let Some(id) = req.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                // id 进响应文件名，只接受 uuid 形态字符防路径穿越
                if id.is_empty()
                    || !id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    continue;
                }
                // 过期请求（CLI 已超时放弃/应用重启前的残留）不执行，防误打开连接
                if let Some(ts) = req.get("ts").and_then(|v| v.as_i64()) {
                    if chrono::Local::now().timestamp() - ts > 60 {
                        continue;
                    }
                }
                let kind = req.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                let arg = req.get("arg").and_then(|v| v.as_str());
                let resp = handle_cli_request(&app, &state, kind, arg);
                if std::fs::create_dir_all(&resp_dir).is_ok() {
                    let tmp = resp_dir.join(format!("{id}.json.tmp"));
                    if std::fs::write(&tmp, resp.to_string()).is_ok() {
                        let _ = std::fs::rename(&tmp, resp_dir.join(format!("{id}.json")));
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    });
}

/// 自动备份一次检查：启用且今天（本地日期）未备份则备份 + 按保留份数清理
/// + 记录日期。store 未解锁时 backup_to_dir 走 VACUUM INTO 一致性快照（B11）。返回备份路径。
pub(crate) fn backup_schedule_tick(state: &AppState) -> Result<Option<String>, String> {
    // 启动检查/每分钟检查/apply 后检查可能撞车，串行化防同日重复备份
    static TICK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TICK_LOCK.lock().map_err(friendly)?;
    let mut cfg = settings_backend::backup_config();
    if !cfg.enabled {
        return Ok(None);
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if cfg.last_run_date == today {
        return Ok(None);
    }
    let path = backup_to_dir(state, &cfg.dir)?;
    let _ = AssetStore::prune_backups(&settings_backend::expand_home(&cfg.dir), cfg.keep);
    cfg.last_run_date = today;
    settings_backend::backup_config_save(&cfg)?;
    Ok(Some(path))
}

/// 自动备份调度线程：启动即检查一次，之后每分钟检查。
pub(crate) fn spawn_backup_scheduler(state: AppState) {
    std::thread::spawn(move || loop {
        match backup_schedule_tick(&state) {
            Ok(Some(path)) => eprintln!("[LmDesk] 自动备份完成：{path}"),
            Ok(None) => {}
            // 库文件还不存在（从未解锁）等情况：不记日期，下分钟重试
            Err(e) => eprintln!("[LmDesk] 自动备份未执行：{e}"),
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    });
}

/// 应用自动备份设置：保存配置（保留上次备份日期）并立即检查一次。
#[tauri::command]
pub(crate) fn backup_schedule_apply(
    state: State<'_, AppState>,
    enabled: bool,
    keep: usize,
    dir: String,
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
    settings_backend::backup_config_save(&cfg)?;
    if enabled {
        let state = state.inner().clone();
        std::thread::spawn(move || {
            if let Err(e) = backup_schedule_tick(&state) {
                eprintln!("[LmDesk] 自动备份未执行：{e}");
            }
        });
        Ok(format!(
            "自动备份已启用：每天备份到 {}，保留 {} 份",
            cfg.dir, cfg.keep
        ))
    } else {
        Ok("自动备份已关闭".into())
    }
}

#[derive(Serialize)]
pub struct UpdateInfo {
    pub message: String,
    pub has_update: bool,
    pub url: Option<String>,
}

/// 版本号解析：`v1.2.3-beta.1` -> ([1,2,3], Some("beta.1"))。
pub(crate) fn parse_version(raw: &str) -> Option<(Vec<u64>, Option<String>)> {
    let raw = raw.trim().trim_start_matches(['v', 'V']);
    if raw.is_empty() {
        return None;
    }
    let (core, pre) = match raw.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (raw, None),
    };
    let mut parts = Vec::new();
    for seg in core.split('.') {
        parts.push(seg.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        return None;
    }
    Some((parts, pre))
}

/// remote 是否比 current 新（核心版本优先；同核心时正式版 > 预发布版）。
pub(crate) fn version_newer(remote: &str, current: &str) -> bool {
    let (Some((r, r_pre)), Some((c, c_pre))) = (parse_version(remote), parse_version(current))
    else {
        return false;
    };
    let len = r.len().max(c.len());
    for i in 0..len {
        let (rv, cv) = (
            r.get(i).copied().unwrap_or(0),
            c.get(i).copied().unwrap_or(0),
        );
        if rv != cv {
            return rv > cv;
        }
    }
    match (r_pre, c_pre) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(a), Some(b)) => a > b,
        (None, None) => false,
    }
}

/// 由一条 GitHub release JSON 组装检查结果（纯函数，便于单测）。
pub(crate) fn update_info_from_release(channel_label: &str, release: &serde_json::Value) -> UpdateInfo {
    let current = env!("CARGO_PKG_VERSION");
    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let url = release
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if tag.is_empty() || parse_version(tag).is_none() {
        return UpdateInfo {
            message: format!("{channel_label}：最新发布版本信息不完整（当前 v{current}）"),
            has_update: false,
            url,
        };
    }
    if version_newer(tag, current) {
        UpdateInfo {
            message: format!("{channel_label}：发现新版本 {tag}（当前 v{current}）"),
            has_update: true,
            url,
        }
    } else {
        UpdateInfo {
            message: format!("{channel_label}：已是最新版本（当前 v{current}，最新 {tag}）"),
            has_update: false,
            url,
        }
    }
}

/// 按更新通道查 GitHub releases：稳定通道取 latest（不含预发布），
/// 测试通道取 releases 列表首个非草稿（含预发布）。网络失败如实报错并带通道。
#[tauri::command]
pub(crate) async fn check_update(channel: String) -> Result<UpdateInfo, String> {
    let beta = channel.contains("测试") || channel.eq_ignore_ascii_case("beta");
    let label = if channel.trim().is_empty() {
        if beta { "测试通道" } else { "稳定通道" }.to_string()
    } else {
        channel.trim().to_string()
    };
    let url = if beta {
        "https://api.github.com/repos/xiaoyi0523/LmDesk/releases?per_page=20"
    } else {
        "https://api.github.com/repos/xiaoyi0523/LmDesk/releases/latest"
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(format!("LmDesk/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("检查更新失败（{label}）：{e}"))?;
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("检查更新失败（{label}）：网络请求失败：{e}"))?;
    let status = resp.status();
    if status.as_u16() == 404 {
        // 仓库尚无发布（latest 无结果）：如实说明，不算网络失败
        return Ok(UpdateInfo {
            message: format!(
                "{label}：暂无已发布版本（当前 v{}）",
                env!("CARGO_PKG_VERSION")
            ),
            has_update: false,
            url: Some("https://github.com/xiaoyi0523/LmDesk/releases".into()),
        });
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let snippet: String = body.chars().take(200).collect();
        return Err(format!(
            "检查更新失败（{label}）：GitHub 返回 {status}：{snippet}"
        ));
    }
    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("检查更新失败（{label}）：响应解析失败：{e}"))?;
    if beta {
        let Some(list) = data.as_array() else {
            return Err(format!("检查更新失败（{label}）：响应格式不正确"));
        };
        match list
            .iter()
            .find(|r| r.get("draft").and_then(|d| d.as_bool()) != Some(true))
        {
            Some(release) => Ok(update_info_from_release(&label, release)),
            None => Ok(UpdateInfo {
                message: format!(
                    "{label}：暂无已发布版本（当前 v{}）",
                    env!("CARGO_PKG_VERSION")
                ),
                has_update: false,
                url: Some("https://github.com/xiaoyi0523/LmDesk/releases".into()),
            }),
        }
    } else {
        Ok(update_info_from_release(&label, &data))
    }
}
