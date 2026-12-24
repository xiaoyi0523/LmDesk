use super::*;

/* ---------- CLI ---------- */
#[derive(Serialize, Deserialize, Clone)]
pub struct CliConfig {
    pub enabled: bool,
    pub alias: String,
    pub claim: bool,
    pub log_level: String,
}
impl Default for CliConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            alias: "lmdesk".into(),
            claim: false,
            log_level: "info".into(),
        }
    }
}
pub fn cli_config() -> CliConfig {
    std::fs::read_to_string(lmdesk_home().join("cli").join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}
/// CLI 命令入口（shim）安装路径：cli_status 展示与 cli_apply 安装共用。
pub fn shim_path(alias: &str) -> PathBuf {
    #[cfg(windows)]
    {
        return lmdesk_home().join("bin").join(format!("{alias}.cmd"));
    }
    #[cfg(not(windows))]
    {
        let home = lmdesk_home();
        home.parent()
            .map(|p| p.join(".local").join("bin").join(alias))
            .unwrap_or_else(|| PathBuf::from(alias))
    }
}
pub fn cli_apply(cfg: CliConfig) -> Result<String, String> {
    let alias = cfg.alias.trim().to_string();
    if alias.is_empty()
        || !alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("命令别名只能包含字母、数字、- 和 _".into());
    }
    let old = cli_config();
    let dir = lmdesk_home().join("cli");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let cfg = CliConfig { alias: alias.clone(), ..cfg };
    std::fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(&cfg).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("log-level"), &cfg.log_level).map_err(|e| e.to_string())?;
    // 别名变更/禁用时移除旧 shim
    if old.alias != alias || !cfg.enabled {
        let _ = std::fs::remove_file(shim_path(&old.alias));
    }
    if !cfg.enabled {
        let _ = std::fs::remove_file(shim_path(&alias));
        remove_shim_path_entries();
        return Ok("CLI 已禁用，命令入口与 PATH 条目已移除".into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("获取应用路径失败：{e}"))?;
    let shim = shim_path(&alias);
    // 覆盖同名文件前校验：已存在且非 LmDesk shim（无标记）不静默覆盖
    if shim.exists() {
        let existing = std::fs::read_to_string(&shim).unwrap_or_default();
        if !existing.contains(SHIM_MARKER) {
            return Err(format!(
                "{} 已存在且不是 LmDesk 命令入口，未覆盖；请换个命令别名，或备份/移走该文件后重试",
                shim.display()
            ));
        }
    }
    if let Some(parent) = shim.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    let content = format!("@echo off\r\nrem {SHIM_MARKER} v{}\r\n\"{}\" --cli %*\r\n", env!("CARGO_PKG_VERSION"), exe.display());
    #[cfg(not(windows))]
    let content = format!("#!/bin/sh\n# {SHIM_MARKER} v{}\nexec \"{}\" --cli \"$@\"\n", env!("CARGO_PKG_VERSION"), exe.display());
    std::fs::write(&shim, content).map_err(|e| format!("安装 CLI 入口失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755));
    }
    let path_note = ensure_shim_on_path(&shim);
    // 自检：新 shell 语义下解析命令并跑 version，通过才报可用
    let check = cli_self_check(&shim);
    Ok(format!(
        "CLI 已启用：{}（日志级别 {}，认领{}）{}{}",
        shim.display(),
        cfg.log_level,
        if cfg.claim { "允许" } else { "禁止" },
        path_note,
        check
    ))
}


pub const SHIM_MARKER: &str = "LmDesk CLI shim";
pub(super) const PATH_MARKER: &str = "# LmDesk CLI PATH (managed)";

/// shim 所在目录是否已在当前进程 PATH 中。
pub fn shim_dir_on_path(shim: &std::path::Path) -> bool {
    let Some(dir) = shim.parent() else { return false };
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|p| p == dir))
        .unwrap_or(false)
}

/// 确保 shim 目录进用户 PATH：已在则无操作；不在则按平台写入
/// （Unix 写 shell 配置标记行、Windows 写 HKCU Environment），返回说明。
/// 写入幂等（标记行只加一次），禁用时只删自己加的行。
pub(super) fn ensure_shim_on_path(shim: &std::path::Path) -> String {
    if shim_dir_on_path(shim) {
        return String::new();
    }
    let Some(dir) = shim.parent() else { return String::new() };
    #[cfg(windows)]
    {
        // 读 HKCU\Environment 的 Path，追加目录后写回（新开终端生效）
        let query = std::process::Command::new("reg")
            .args(["query", "HKCU\\Environment", "/v", "Path"])
            .output();
        let current = query
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        if current.contains(&dir.display().to_string()) {
            return "；PATH 已含命令目录，新开终端生效".into();
        }
        let existing = current
            .lines()
            .find(|l| l.contains("REG_"))
            .and_then(|l| l.split_whitespace().nth(2).map(|s| s.to_string()))
            .unwrap_or_default();
        let next = if existing.is_empty() {
            dir.display().to_string()
        } else {
            format!("{existing};{}", dir.display())
        };
        match std::process::Command::new("reg")
            .args(["add", "HKCU\\Environment", "/v", "Path", "/t", "REG_EXPAND_SZ", "/d", &next, "/f"])
            .output()
        {
            Ok(o) if o.status.success() => "；已写入用户 PATH，新开终端后可直接运行命令".into(),
            _ => format!("；未能自动写入 PATH，请把 {} 加入用户 PATH", dir.display()),
        }
    }
    #[cfg(not(windows))]
    {
        let Some(home) = home_dir() else { return String::new() };
        // zsh 优先（macOS 默认），其次 bash；fish 用其配置语法
        let (rc, line) = if home.join(".config/fish/config.fish").exists()
            && std::env::var("SHELL").map(|s| s.contains("fish")).unwrap_or(false)
        {
            (
                home.join(".config/fish/config.fish"),
                format!("fish_add_path {} {PATH_MARKER}", dir.display()),
            )
        } else if home.join(".zshrc").exists() || cfg!(target_os = "macos") {
            (
                home.join(".zshrc"),
                format!("export PATH=\"{}:$PATH\" {PATH_MARKER}", dir.display()),
            )
        } else {
            (
                home.join(".bashrc"),
                format!("export PATH=\"{}:$PATH\" {PATH_MARKER}", dir.display()),
            )
        };
        let existing = std::fs::read_to_string(&rc).unwrap_or_default();
        if existing.contains(PATH_MARKER) {
            return format!("；PATH 条目已在 {}，新开终端生效", rc.display());
        }
        use std::io::Write;
        match std::fs::OpenOptions::new().create(true).append(true).open(&rc) {
            Ok(mut f) => {
                let _ = writeln!(f, "\n{line}");
                format!("；已把命令目录写入 {} 的 PATH，新开终端生效", rc.display())
            }
            Err(e) => format!("；写入 {} 失败（{e}），请手动把 {} 加入 PATH", rc.display(), dir.display()),
        }
    }
}

/// 禁用 CLI 时移除本应用写入的 PATH 标记行（只删自己加的）。
pub(super) fn remove_shim_path_entries() {
    #[cfg(not(windows))]
    {
        let Some(home) = home_dir() else { return };
        for rc in [
            home.join(".zshrc"),
            home.join(".bashrc"),
            home.join(".config/fish/config.fish"),
        ] {
            if let Ok(text) = std::fs::read_to_string(&rc) {
                if text.contains(PATH_MARKER) {
                    let kept: Vec<&str> = text.lines().filter(|l| !l.contains(PATH_MARKER)).collect();
                    let _ = std::fs::write(&rc, kept.join("\n") + "\n");
                }
            }
        }
    }
}

/// 自检：直接运行 shim version（等价新终端解析到该命令），带超时。
pub(super) fn cli_self_check(shim: &std::path::Path) -> String {
    let child = std::process::Command::new(shim)
        .arg("version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    match child {
        Ok(mut c) => {
            for _ in 0..30 {
                match c.try_wait() {
                    Ok(Some(status)) if status.success() => return "；自检通过，命令可用".into(),
                    Ok(Some(_)) => return "；自检未通过：命令入口运行失败".into(),
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                    Err(_) => break,
                }
            }
            let _ = c.kill();
            "；自检超时".into()
        }
        Err(e) => format!("；自检未通过：{e}"),
    }
}

/* ---------- CLI 请求通道鉴权（审计四-10） ----------
   应用启动生成随机令牌存 cli/token（0600），CLI 读取后随请求提交；
   无令牌/错令牌拒绝并记日志。请求目录 0700、文件 0600。 */
pub fn cli_token_path() -> PathBuf {
    lmdesk_home().join("cli").join("token")
}

pub(super) fn set_private_permissions(path: &std::path::Path, dir: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if dir { 0o700 } else { 0o600 };
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, dir);
}

/// 启动时轮换令牌（旧令牌随重启失效），收紧目录权限。
pub fn ensure_cli_token() -> String {
    let dir = lmdesk_home().join("cli");
    let _ = std::fs::create_dir_all(dir.join("requests"));
    let _ = std::fs::create_dir_all(dir.join("responses"));
    set_private_permissions(&dir, true);
    set_private_permissions(&dir.join("requests"), true);
    set_private_permissions(&dir.join("responses"), true);
    use rand::RngCore;
    let mut buf = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let token: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    let path = cli_token_path();
    if std::fs::write(&path, &token).is_ok() {
        set_private_permissions(&path, false);
    }
    token
}

pub fn cli_token_valid(provided: Option<&str>) -> bool {
    let Some(provided) = provided.filter(|t| !t.is_empty()) else { return false };
    let Ok(expected) = std::fs::read_to_string(cli_token_path()) else { return false };
    let expected = expected.trim();
    // 等长逐字节异或，避免短路比较
    provided.len() == expected.len()
        && provided.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/* ---------- CLI claim 注册表（审计四-9） ---------- */
#[derive(Clone, Serialize)]
pub struct ClaimInfo {
    pub asset_id: String,
    pub holder_pid: u64,
    pub since: i64,
}

pub(super) static CLAIMS: std::sync::Mutex<Option<std::collections::HashMap<String, ClaimInfo>>> =
    std::sync::Mutex::new(None);

pub(super) fn with_claims<T>(f: impl FnOnce(&mut std::collections::HashMap<String, ClaimInfo>) -> T) -> T {
    let mut guard = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Default::default))
}

/// 认领会话：已被他人认领返回冲突错误（含占用方 pid）。
pub fn claim_acquire(asset_id: &str, holder_pid: u64) -> Result<ClaimInfo, String> {
    with_claims(|map| {
        if let Some(existing) = map.get(asset_id) {
            if existing.holder_pid != holder_pid {
                return Err(format!(
                    "该连接已被 CLI 进程 {} 认领（自 {} 起），请先 release 或等其退出",
                    existing.holder_pid,
                    chrono::DateTime::from_timestamp(existing.since, 0)
                        .map(|t| t.format("%H:%M:%S").to_string())
                        .unwrap_or_default()
                ));
            }
            return Ok(existing.clone());
        }
        let info = ClaimInfo {
            asset_id: asset_id.to_string(),
            holder_pid,
            since: chrono::Local::now().timestamp(),
        };
        map.insert(asset_id.to_string(), info.clone());
        Ok(info)
    })
}

pub fn claim_release(asset_id: &str, holder_pid: u64) -> bool {
    with_claims(|map| match map.get(asset_id) {
        Some(info) if holder_pid == 0 || info.holder_pid == holder_pid => {
            map.remove(asset_id);
            true
        }
        _ => false,
    })
}

pub fn claim_holder(asset_id: &str) -> Option<ClaimInfo> {
    with_claims(|map| map.get(asset_id).cloned())
}
