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
        available: cfg.enabled && installed && settings_backend::shim_dir_on_path(&shim),
        path: Some(shim.to_string_lossy().into_owned()),
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        error: if !cfg.enabled {
            Some("已在设置中禁用 CLI".into())
        } else if !installed {
            Some("命令入口未安装，在设置中启用 CLI 后自动安装".into())
        } else if !settings_backend::shim_dir_on_path(&shim) {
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

/// 界面释放 CLI 认领（横幅「释放」按钮，frontend cli-claim.js）：
/// 按连接名（或 id）找连接并强制释放注册表认领，广播 cli-release
/// 让各窗口同步清只读镜像。找不到连接/未被认领回 Ok(false) 不报错，
/// 前端据此照常清本地状态，不会因 reject 卡住横幅。
#[tauri::command]
pub(crate) fn cli_claim_release(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<bool, String> {
    let target = name.trim();
    if target.is_empty() {
        return Ok(false);
    }
    let assets = with_store_state(state.inner(), |s| s.list(None).map_err(friendly))?;
    let asset = assets
        .iter()
        .find(|a| a.id == target)
        .or_else(|| assets.iter().find(|a| a.name == target));
    let Some(asset) = asset else {
        return Ok(false);
    };
    let released = settings_backend::claim_release(&asset.id, 0);
    if released {
        let _ = app.emit(
            "cli-release",
            serde_json::json!({ "id": asset.id, "name": asset.name }),
        );
    }
    Ok(released)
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

/// 处理一条 CLI 请求（list/open/claim/status），返回响应 JSON。
/// CLI 未启用时拒绝 list/open/claim；status 恒可查（报告运行与启用状态）。
/// list 只回连接名/类型/主机，绝不带密码等凭证。
pub(crate) fn handle_cli_request<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    kind: &str,
    arg: Option<&str>,
    holder_pid: u64,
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
    if !matches!(kind, "list" | "open" | "claim" | "release" | "send") {
        return err(format!("未知 CLI 请求：{kind}"));
    }
    // 全局锁定：锁定期间 CLI 数据操作暂停（status 上面已放行报告状态）
    if settings_backend::app_locked() {
        return err("LmDesk 已锁定，CLI 操作暂停；请先在应用中解锁".into());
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
    // open / claim / release / send（send 的 arg 为「连接名\n文本」）
    if matches!(kind, "claim" | "release" | "send") && !cfg.claim {
        return err("CLI 认领未在 LmDesk 设置中允许，请先开启「允许 CLI 认领连接」".into());
    }
    let (target_raw, send_text) = if kind == "send" {
        match arg.and_then(|a| a.split_once('\n')) {
            Some((name, text)) => (Some(name), Some(text.to_string())),
            None => (None, None),
        }
    } else {
        (arg, None)
    };
    let Some(target) = target_raw.map(str::trim).filter(|s| !s.is_empty()) else {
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
    if kind == "release" {
        if settings_backend::claim_release(&asset.id, 0) {
            let _ = app.emit("cli-release", serde_json::json!({ "id": asset.id, "name": asset.name }));
            return serde_json::json!({ "ok": true, "message": format!("已释放连接「{}」的认领，应用恢复控制", asset.name) });
        }
        return err(format!("连接「{}」未被认领", asset.name));
    }
    if kind == "send" {
        if settings_backend::claim_holder(&asset.id).is_none() {
            return err(format!("连接「{}」未被认领，先用 {} claim {} 认领", asset.name, cfg.alias, asset.name));
        }
        let text = send_text.unwrap_or_default();
        if let Err(e) = app.emit("cli-send", serde_json::json!({ "id": asset.id, "name": asset.name, "text": text })) {
            return err(format!("发送输入失败：{e}"));
        }
        return serde_json::json!({ "ok": true, "message": format!("已向连接「{}」发送输入", asset.name) });
    }
    if kind == "claim" {
        if let Err(e) = settings_backend::claim_acquire(&asset.id, holder_pid) {
            return err(e);
        }
    }
    if kind == "open" {
        if let Some(holder) = settings_backend::claim_holder(&asset.id) {
            return err(format!("连接「{}」已被 CLI 进程 {} 认领，请先 release", asset.name, holder.holder_pid));
        }
    }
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
                let holder_pid = req.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
                // 鉴权：无令牌/错令牌拒绝并记审计日志（本机任意进程写文件不能冒充 CLI）
                let resp = if !settings_backend::cli_token_valid(req.get("token").and_then(|v| v.as_str())) {
                    eprintln!("[LmDesk] CLI 请求鉴权失败已拒绝：kind={kind} pid={holder_pid}");
                    serde_json::json!({ "ok": false, "error": "CLI 鉴权失败：令牌无效，请确认 LmDesk 正在运行后重试" })
                } else {
                    eprintln!("[LmDesk] CLI 请求：kind={kind} pid={holder_pid}");
                    handle_cli_request(&app, &state, kind, arg, holder_pid)
                };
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

#[derive(Serialize)]
pub struct UpdateInfo {
    pub message: String,
    pub has_update: bool,
    pub url: Option<String>,
    pub current_version: String,
    pub latest_version: String,
    pub channel: String,
    pub prerelease: bool,
    pub notes: String,
    /// 与当前安装形态匹配的资产下载地址（deb/AppImage/msi/dmg），无则 None。
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    /// 当前安装形态：deb / appimage / macos / windows / linux-other。
    pub install_kind: String,
    /// 发布 tag（如 v0.2.0-beta.1），beta 通道拼 manifest 地址用。
    pub tag: String,
}

/// 识别安装形态（审计四-14）：AppImage 环境变量、dpkg 记录、平台。
pub(crate) fn install_kind() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() {
        return "appimage";
    }
    #[cfg(target_os = "macos")]
    return "macos";
    #[cfg(windows)]
    return "windows";
    #[cfg(target_os = "linux")]
    {
        let dpkg = std::process::Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", "lmdesk"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"))
            .unwrap_or(false);
        if dpkg { return "deb"; }
        "linux-other"
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    "other"
}

/// 从 release assets 里挑与安装形态匹配的包。
pub(crate) fn pick_update_asset(release: &serde_json::Value, kind: &str) -> (Option<String>, Option<String>) {
    let Some(assets) = release.get("assets").and_then(|a| a.as_array()) else {
        return (None, None);
    };
    let exts: &[&str] = match kind {
        "deb" => &[".deb"],
        "appimage" => &[".AppImage"],
        "macos" => &[".dmg"],
        "windows" => &[".msi", "-setup.exe", ".exe"],
        _ => &[".AppImage", ".deb"],
    };
    for ext in exts {
        for asset in assets {
            let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.ends_with(ext) {
                return (
                    asset.get("browser_download_url").and_then(|u| u.as_str()).map(str::to_string),
                    Some(name.to_string()),
                );
            }
        }
    }
    (None, None)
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
    let tag = release.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let url = release.get("html_url").and_then(|v| v.as_str()).map(str::to_string);
    let kind = install_kind();
    let (asset_url, asset_name) = pick_update_asset(release, kind);
    let base = |message: String, has_update: bool| UpdateInfo {
        message,
        has_update,
        url: url.clone(),
        current_version: current.to_string(),
        latest_version: tag.trim_start_matches('v').to_string(),
        channel: channel_label.to_string(),
        prerelease: release.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false),
        notes: release.get("body").and_then(|v| v.as_str()).unwrap_or("").chars().take(4000).collect(),
        asset_url: asset_url.clone(),
        asset_name: asset_name.clone(),
        install_kind: kind.to_string(),
        tag: tag.to_string(),
    };
    if tag.is_empty() || parse_version(tag).is_none() {
        return base(format!("{channel_label}：最新发布版本信息不完整（当前 v{current}）"), false);
    }
    if version_newer(tag, current) {
        base(format!("{channel_label}：发现新版本 {tag}（当前 v{current}）"), true)
    } else if version_newer(current, tag) {
        // 当前高于该通道最新（如预发布切回正式）：明确不降级
        base(format!("{channel_label}：当前 v{current} 已高于该通道最新 {tag}，不降级"), false)
    } else {
        base(format!("{channel_label}：已是最新版本（当前 v{current}，最新 {tag}）"), false)
    }
}

/// 按更新通道查 GitHub releases：稳定通道取 latest（不含预发布），
/// 测试通道取 releases 列表首个非草稿（含预发布）。网络失败如实报错并带通道。

// ---- 按通道下载安装（审计四-5/14）----
// stable 走 latest.json，beta 走该预发布 tag 下的 latest-beta.json；
// 签名校验由 updater 插件按 pubkey 做。deb 形态不走插件（面板引导包管理器）。
static UPDATE_INSTALL_TASK: std::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>> =
    std::sync::Mutex::new(None);

pub(crate) fn update_manifest_url(channel: &str, tag: &str) -> Result<String, String> {
    let beta = channel.contains("测试")
        || channel.eq_ignore_ascii_case("beta")
        || channel.eq_ignore_ascii_case("test");
    if beta {
        if tag.trim().is_empty() {
            return Err("测试通道缺少发布 tag，请先检查更新".into());
        }
        Ok(format!(
            "https://github.com/xiaoyi0523/LmDesk/releases/download/{}/latest-beta.json",
            tag.trim()
        ))
    } else {
        Ok("https://github.com/xiaoyi0523/LmDesk/releases/latest/download/latest.json".into())
    }
}

/// 下载并安装指定通道更新；进度经 update-progress 事件推送，可取消。
#[tauri::command]
pub(crate) async fn update_install_channel(
    app: tauri::AppHandle,
    channel: String,
    tag: String,
) -> Result<serde_json::Value, String> {
    use tauri::Emitter;
    use tauri_plugin_updater::UpdaterExt;
    if install_kind() == "deb" {
        return Err("deb 安装形态请下载 .deb 后用包管理器安装（sudo apt install ./文件.deb），不走应用内覆盖".into());
    }
    let url = update_manifest_url(&channel, &tag)?;
    let endpoint = url.parse().map_err(|e| format!("更新清单地址无效：{e}"))?;
    let updater = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("检查更新清单失败：{e}"))?
        .ok_or("该通道清单未提供可安装的新版本（可能已是最新）")?;
    let version = update.version.clone();
    let app2 = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut downloaded = 0usize;
        let app_progress = app2.clone();
        let result = update
            .download_and_install(
                move |chunk, total| {
                    downloaded += chunk;
                    let _ = app_progress.emit(
                        "update-progress",
                        serde_json::json!({"downloaded": downloaded, "total": total}),
                    );
                },
                || {},
            )
            .await;
        let _ = app2.emit(
            "update-install-done",
            match result {
                Ok(()) => serde_json::json!({"ok": true, "version": version}),
                Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}),
            },
        );
    });
    *UPDATE_INSTALL_TASK.lock().unwrap() = Some(task);
    Ok(serde_json::json!({"ok": true, "started": true}))
}

/// 取消进行中的更新下载（中止任务；已进入安装阶段时请勿取消）。
#[tauri::command]
pub(crate) fn update_install_cancel() -> serde_json::Value {
    if let Some(task) = UPDATE_INSTALL_TASK.lock().unwrap().take() {
        task.abort();
        serde_json::json!({"ok": true, "cancelled": true})
    } else {
        serde_json::json!({"ok": true, "cancelled": false})
    }
}

#[tauri::command]
pub(crate) async fn check_update(channel: String) -> Result<UpdateInfo, String> {
    let beta = channel.contains("测试") || channel.eq_ignore_ascii_case("beta") || channel.eq_ignore_ascii_case("test");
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
        return Ok(update_info_from_release(&label, &serde_json::json!({
            "html_url": "https://github.com/xiaoyi0523/LmDesk/releases"
        })));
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
            None => Ok(update_info_from_release(&label, &serde_json::json!({
                "html_url": "https://github.com/xiaoyi0523/LmDesk/releases"
            }))),
        }
    } else {
        Ok(update_info_from_release(&label, &data))
    }
}
