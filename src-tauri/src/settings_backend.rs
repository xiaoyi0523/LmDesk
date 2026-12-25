//! 设置页后端消费：锁屏密码、CLI 安装/请求处理、自动备份调度、更新通道。
//! 配置文件在 ~/.lmdesk/ 下（锁屏哈希独立于加密连接库，启动未解锁也能验证）。
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 用户主目录：HOME 优先，Windows 回退 USERPROFILE；都没有返回 None，
/// 绝不回退当前工作目录（换启动方式丢数据，审计四-1）。
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// 旧版数据目录 ~/.lmdesk（存量用户与指针文件位置）。
pub fn legacy_data_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".lmdesk"))
}

/// 平台标准数据目录（纯函数，三平台口径可单测）：
/// Windows %APPDATA%\LmDesk（无 APPDATA 时 USERPROFILE\AppData\Roaming）、
/// macOS ~/Library/Application Support/LmDesk、Linux $XDG_DATA_HOME/LmDesk
/// 或 ~/.local/share/LmDesk。
pub fn platform_data_dir_from(
    os: &str,
    home: Option<&std::path::Path>,
    appdata: Option<&std::path::Path>,
    xdg_data: Option<&std::path::Path>,
) -> Option<PathBuf> {
    match os {
        "windows" => appdata
            .map(|a| a.join("LmDesk"))
            .or_else(|| home.map(|h| h.join("AppData").join("Roaming").join("LmDesk"))),
        "macos" => home.map(|h| h.join("Library").join("Application Support").join("LmDesk")),
        _ => xdg_data
            .map(|x| x.join("LmDesk"))
            .or_else(|| home.map(|h| h.join(".local").join("share").join("LmDesk"))),
    }
}

pub fn standard_data_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    platform_data_dir_from(
        std::env::consts::OS,
        home_dir().as_deref(),
        appdata.as_deref(),
        xdg.as_deref(),
    )
}

/// 自定义数据目录指针：存旧目录下 data-dir.txt（任何情况下都找得到）。
fn data_dir_pointer() -> Option<PathBuf> {
    let legacy = legacy_data_dir()?;
    let text = std::fs::read_to_string(legacy.join("data-dir.txt")).ok()?;
    let path = PathBuf::from(text.trim());
    (!path.as_os_str().is_empty()).then_some(path)
}

/// 数据目录解析（全仓唯一口径）：环境变量 LMDESK_DATA_DIR > 自定义指针 >
/// 标准目录（已有连接库或旧目录无连接库时）> 旧目录（存量用户迁移前继续用，
/// 不新建空库冒充）。主目录都解析不到时返回临时目录占位，启动路径由
/// run() 先行报错阻止（见 lib.rs），不会以工作目录启动。
pub fn lmdesk_home() -> PathBuf {
    if let Some(dir) = std::env::var_os("LMDESK_DATA_DIR").map(PathBuf::from) {
        if !dir.as_os_str().is_empty() {
            return dir;
        }
    }
    if let Some(dir) = data_dir_pointer() {
        return dir;
    }
    let standard = standard_data_dir();
    let legacy = legacy_data_dir();
    match (standard, legacy) {
        (Some(std_dir), Some(leg)) => {
            if std_dir.join("assets.db").exists() || !leg.join("assets.db").exists() {
                std_dir
            } else {
                leg
            }
        }
        (Some(std_dir), None) => std_dir,
        (None, Some(leg)) => leg,
        (None, None) => std::env::temp_dir().join("LmDesk-unresolved-home"),
    }
}

#[derive(Serialize)]
pub struct DataDirStatus {
    pub current: String,
    pub standard: String,
    pub legacy: String,
    /// 旧目录有连接库、标准目录没有且用户未拒绝迁移：前端应提示迁移。
    pub needs_migration: bool,
    pub custom: bool,
}

#[tauri::command]
pub fn data_dir_status() -> DataDirStatus {
    let current = lmdesk_home();
    let standard = standard_data_dir().unwrap_or_default();
    let legacy = legacy_data_dir().unwrap_or_default();
    let needs_migration = legacy.join("assets.db").exists()
        && !standard.join("assets.db").exists()
        && current == legacy
        && !legacy.join(".migration-declined").exists();
    DataDirStatus {
        current: current.display().to_string(),
        standard: standard.display().to_string(),
        legacy: legacy.display().to_string(),
        needs_migration,
        custom: data_dir_pointer().is_some()
            || std::env::var_os("LMDESK_DATA_DIR").is_some(),
    }
}

/// 递归复制目录（跳过 CLI 请求/响应临时文件）；目标已存在同名文件时报错不覆盖。
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> Result<u64, String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("创建目标目录失败：{e}"))?;
    let mut bytes = 0u64;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "data-dir.txt" || name_str == ".migration-declined" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        if meta.is_dir() {
            if name_str == "requests" || name_str == "responses" {
                continue;
            }
            bytes += copy_dir_recursive(&from, &to)?;
        } else {
            if to.exists() {
                return Err(format!("目标已存在同名文件，未覆盖：{}", to.display()));
            }
            bytes += std::fs::copy(&from, &to).map_err(|e| format!("复制 {} 失败：{e}", from.display()))?;
        }
    }
    Ok(bytes)
}

/// 迁移/切换数据目录：复制当前数据到目标（默认标准目录），校验连接库
/// 文件大小一致后写指针（目标为标准目录时靠 assets.db 存在自动生效，
/// 自定义目录写指针），重启后生效；旧目录保留备份不删除。
/// 返回说明文案。target 为空字符串表示标准目录。
#[tauri::command]
pub fn data_dir_migrate(target: String) -> Result<String, String> {
    let src = lmdesk_home();
    let dst = if target.trim().is_empty() {
        standard_data_dir().ok_or("无法解析平台标准数据目录")?
    } else {
        expand_home(target.trim())
    };
    if src == dst {
        return Err("目标目录与当前数据目录相同".into());
    }
    if dst.join("assets.db").exists() {
        return Err(format!(
            "目标目录已有连接库（{}），为避免覆盖已取消；请先备份后手动处理",
            dst.display()
        ));
    }
    let src_db = src.join("assets.db");
    let src_size = std::fs::metadata(&src_db).map(|m| m.len()).unwrap_or(0);
    let bytes = copy_dir_recursive(&src, &dst)?;
    let dst_size = std::fs::metadata(dst.join("assets.db")).map(|m| m.len()).unwrap_or(0);
    if src_size > 0 && src_size != dst_size {
        return Err("迁移校验失败：连接库大小不一致，旧目录数据未动".into());
    }
    // 自定义目录写指针；标准目录无需指针（assets.db 存在即优先）
    if Some(&dst) != standard_data_dir().as_ref() {
        if let Some(legacy) = legacy_data_dir() {
            std::fs::create_dir_all(&legacy).map_err(|e| e.to_string())?;
            std::fs::write(legacy.join("data-dir.txt"), dst.display().to_string())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(format!(
        "已复制 {} 字节到 {}，重启 LmDesk 后使用新目录；旧目录 {} 保留作备份",
        bytes,
        dst.display(),
        src.display()
    ))
}

/// 用户拒绝迁移：记标记不再提示，继续使用旧目录（不丢数据、不建空库）。
#[tauri::command]
pub fn data_dir_decline_migration() -> Result<(), String> {
    let legacy = legacy_data_dir().ok_or("无法解析主目录")?;
    std::fs::create_dir_all(&legacy).map_err(|e| e.to_string())?;
    std::fs::write(legacy.join(".migration-declined"), "1").map_err(|e| e.to_string())
}
pub fn expand_home(dir: &str) -> PathBuf {
    let dir = dir.trim();
    if dir == "~" {
        return lmdesk_home().parent().map(|p| p.to_path_buf()).unwrap_or_default();
    }
    if let Some(rest) = dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) {
        if let Some(parent) = lmdesk_home().parent() {
            return parent.join(rest);
        }
    }
    PathBuf::from(dir)
}

/* ---------- 锁屏密码与锁屏配置（argon2 PHC 哈希） ----------
   lock.json 结构：{ hash?, startup, auto_minutes }。
   启动时锁屏/自动锁屏配置与哈希同文件存 ~/.lmdesk/（不进加密连接库），
   这样连接库未解锁、localStorage 镜像丢失时启动锁屏也能真生效；
   设置页双写连接库 setting: 键仅为 UI 回显，消费以本文件为准。 */
fn lock_file() -> PathBuf {
    lmdesk_home().join("lock.json")
}

fn read_lock_json_at(path: &std::path::Path) -> serde_json::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|v: &serde_json::Value| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn write_lock_json_at(path: &std::path::Path, v: &serde_json::Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, v.to_string()).map_err(|e| format!("保存锁屏配置失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 哈希存在且可解析才算已设密码；文件损坏/哈希残缺按未设处理，
/// 避免 status=true 但永远验证不过把人锁死在锁屏外。
fn lock_hash_at(path: &std::path::Path) -> Option<String> {
    use argon2::password_hash::PasswordHash;
    let v = read_lock_json_at(path);
    let hash = v.get("hash")?.as_str()?.to_string();
    PasswordHash::new(&hash).ok()?;
    Some(hash)
}

fn lock_password_set_at(path: &std::path::Path, password: &str) -> Result<(), String> {
    if password.chars().count() < 8 {
        return Err("锁屏密码至少 8 位，建议字母+数字混合".into());
    }
    use argon2::password_hash::{PasswordHasher, SaltString};
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    let hash = argon2::Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| format!("锁屏密码哈希失败：{e}"))?
        .to_string();
    // 合并写：保留已存的 startup/auto_minutes，不因改密码把锁屏配置冲掉
    let mut v = read_lock_json_at(path);
    v["hash"] = serde_json::Value::String(hash);
    write_lock_json_at(path, &v)
}

pub fn lock_password_set(password: &str) -> Result<(), String> {
    lock_password_set_at(&lock_file(), password)
}

pub fn lock_password_status() -> bool {
    lock_hash_at(&lock_file()).is_some()
}

#[derive(Serialize)]
pub struct LockVerifyResult {
    pub ok: bool,
    /// 失败退避剩余秒数（>0 时本次未真正校验）。
    pub retry_after_secs: u64,
    /// 存量短密码（<8 位）验证通过时提示升级，不锁死用户。
    pub weak_password: bool,
}

/// 失败退避：连续失败递增等待 2/5/15/30/60 秒封顶，状态存 lock.json
/// 跨重启保留；成功清零。argon2 校验本身保留。
fn lock_verify_at(path: &std::path::Path, password: &str) -> LockVerifyResult {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    let mut v = read_lock_json_at(path);
    let now = chrono::Local::now().timestamp();
    let locked_until = v.get("locked_until").and_then(|x| x.as_i64()).unwrap_or(0);
    if locked_until > now {
        return LockVerifyResult { ok: false, retry_after_secs: (locked_until - now) as u64, weak_password: false };
    }
    let Some(hash) = lock_hash_at(path) else {
        return LockVerifyResult { ok: false, retry_after_secs: 0, weak_password: false };
    };
    let ok = PasswordHash::new(&hash)
        .map(|parsed| argon2::Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
        .unwrap_or(false);
    if ok {
        v["fail_count"] = serde_json::json!(0);
        v["locked_until"] = serde_json::json!(0);
        let _ = write_lock_json_at(path, &v);
        LockVerifyResult { ok: true, retry_after_secs: 0, weak_password: password.chars().count() < 8 }
    } else {
        let fails = v.get("fail_count").and_then(|x| x.as_u64()).unwrap_or(0) + 1;
        let backoff: i64 = match fails { 0..=2 => 0, 3 => 2, 4 => 5, 5 => 15, 6 => 30, _ => 60 };
        v["fail_count"] = serde_json::json!(fails);
        // 退避从失败时刻起算（argon2 校验耗时不吃掉退避窗口）
        v["locked_until"] = serde_json::json!(chrono::Local::now().timestamp() + backoff);
        let _ = write_lock_json_at(path, &v);
        eprintln!("[LmDesk] 锁屏验证失败（连续 {fails} 次，退避 {backoff} 秒）");
        LockVerifyResult { ok: false, retry_after_secs: backoff as u64, weak_password: false }
    }
}

pub fn lock_password_verify(password: &str) -> LockVerifyResult {
    lock_verify_at(&lock_file(), password)
}

/// 全局锁定状态（审计四-11）：锁屏不再只是 UI 遮罩，CLI/MCP/巡检/备份
/// 等后台通道在锁定期间暂停数据操作。前端 LockScreen 锁定/解锁时同步。
pub static APP_LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn app_locked() -> bool {
    APP_LOCKED.load(std::sync::atomic::Ordering::SeqCst)
}

#[tauri::command]
pub fn lock_state_set(locked: bool) {
    APP_LOCKED.store(locked, std::sync::atomic::Ordering::SeqCst);
}

/// 清除锁屏密码（禁用锁屏）；保留 startup/auto 配置，重新设密码后恢复。
/// 返回此前是否设过密码。
fn lock_password_clear_at(path: &std::path::Path) -> Result<bool, String> {
    let existed = lock_hash_at(path).is_some();
    let mut v = read_lock_json_at(path);
    if let Some(obj) = v.as_object_mut() {
        obj.remove("hash");
    }
    write_lock_json_at(path, &v)?;
    Ok(existed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockConfig {
    pub has_password: bool,
    pub startup: bool,
    /// 0 = 关闭自动锁屏；其余为分钟数（5/15/30/60）。
    pub auto_minutes: u64,
}

fn lock_config_at(path: &std::path::Path) -> LockConfig {
    let v = read_lock_json_at(path);
    LockConfig {
        has_password: lock_hash_at(path).is_some(),
        startup: v.get("startup").and_then(|x| x.as_bool()).unwrap_or(false),
        auto_minutes: v.get("auto_minutes").and_then(|x| x.as_u64()).unwrap_or(0),
    }
}

fn lock_config_set_at(
    path: &std::path::Path,
    startup: bool,
    auto_minutes: u64,
) -> Result<LockConfig, String> {
    if !matches!(auto_minutes, 0 | 5 | 15 | 30 | 60) {
        return Err("自动锁屏只支持关闭/5/15/30/60 分钟".into());
    }
    let mut v = read_lock_json_at(path);
    v["startup"] = serde_json::Value::Bool(startup);
    v["auto_minutes"] = serde_json::Value::from(auto_minutes);
    write_lock_json_at(path, &v)?;
    Ok(lock_config_at(path))
}

/// 读锁屏配置（启动未解锁也能读，LockScreen 启动/自动锁以此为准）。
#[tauri::command]
pub fn lock_config_get() -> LockConfig {
    lock_config_at(&lock_file())
}

/// 写锁屏配置（设置页改启动时锁屏/自动锁屏时双写到这里）。
#[tauri::command]
pub fn lock_config_set(startup: bool, auto_minutes: u64) -> Result<LockConfig, String> {
    lock_config_set_at(&lock_file(), startup, auto_minutes)
}

/// 清除锁屏密码（设置页清空密码框确认后调用）。
#[tauri::command]
pub fn lock_password_clear() -> Result<bool, String> {
    lock_password_clear_at(&lock_file())
}


/* ---------- 开机自启（审计四-27） ----------
   状态以系统实际注册为准回读：Windows HKCU Run、macOS LaunchAgent、
   Linux XDG autostart。静默启动带 --hidden（等价 LMDESK_START_HIDDEN）。 */
#[derive(Serialize, Deserialize, Clone)]
pub struct AutostartStatus {
    pub enabled: bool,
    pub hidden: bool,
    pub detail: String,
}

fn autostart_file() -> Option<PathBuf> {
    let home = home_dir()?;
    #[cfg(target_os = "macos")]
    return Some(home.join("Library/LaunchAgents/app.lmdesk.autostart.plist"));
    #[cfg(target_os = "linux")]
    return Some(home.join(".config/autostart/lmdesk.desktop"));
    #[cfg(windows)]
    return None;
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    return None;
}

#[tauri::command]
pub fn autostart_status() -> AutostartStatus {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("reg")
            .args(["query", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "LmDesk"])
            .output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        let enabled = text.contains("LmDesk");
        return AutostartStatus {
            enabled,
            hidden: text.contains("--hidden"),
            detail: if enabled { "已注册到当前用户 Run 项".into() } else { "未注册".into() },
        };
    }
    #[cfg(not(windows))]
    {
        let Some(file) = autostart_file() else {
            return AutostartStatus { enabled: false, hidden: false, detail: "当前平台不支持".into() };
        };
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        AutostartStatus {
            enabled: file.exists(),
            hidden: text.contains("--hidden"),
            detail: file.display().to_string(),
        }
    }
}

#[tauri::command]
pub fn autostart_set(enabled: bool, hidden: bool) -> Result<AutostartStatus, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        if enabled {
            let value = format!("\"{}\"{}", exe.display(), if hidden { " --hidden" } else { "" });
            let out = std::process::Command::new("reg")
                .args(["add", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "LmDesk", "/t", "REG_SZ", "/d", &value, "/f"])
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err("写入开机自启注册表失败".into());
            }
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "LmDesk", "/f"])
                .output();
        }
        return Ok(autostart_status());
    }
    #[cfg(not(windows))]
    {
        let file = autostart_file().ok_or("当前平台不支持开机自启")?;
        if enabled {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let hidden_arg = if hidden { " --hidden" } else { "" };
            #[cfg(target_os = "macos")]
            let content = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>app.lmdesk.autostart</string>\n<key>ProgramArguments</key><array><string>{}</string>{}</array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n",
                exe.display(),
                if hidden { "<string>--hidden</string>" } else { "" }
            );
            #[cfg(not(target_os = "macos"))]
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=LmDesk\nExec={}{}\nX-GNOME-Autostart-enabled=true\n",
                exe.display(), hidden_arg
            );
            std::fs::write(&file, content).map_err(|e| format!("写入自启文件失败：{e}"))?;
        } else {
            let _ = std::fs::remove_file(&file);
        }
        Ok(autostart_status())
    }
}

/* ---------- 托盘语言（审计四-25） ---------- */
/// 托盘菜单文案按语言返回 (打开主窗口, 退出, 锁定/解锁提示)。
pub fn tray_labels(lang: &str) -> (&'static str, &'static str) {
    if lang.starts_with("en") {
        ("Open LmDesk", "Quit")
    } else {
        ("打开主窗口", "退出")
    }
}

/// 托盘事故/审批摘要文案：(事故前缀, 审批前缀, 连接库未解锁)。
pub fn tray_summary_labels(lang: &str) -> (&'static str, &'static str, &'static str) {
    if lang.starts_with("en") {
        ("Incidents (24h)", "Approvals waiting", "vault locked")
    } else {
        ("事故（近24小时）", "等待审批", "连接库未解锁")
    }
}


/* ---------- 安装 ID 与托盘语言（审计四-31/25） ---------- */
/// 本地匿名安装 ID：首次生成后持久化，重启不变；不含个人信息，
/// 仅供反馈定位。关于弹窗显示真实值，不再出现 None。
#[tauri::command]
pub fn install_id() -> String {
    let path = lmdesk_home().join("install-id.txt");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim().to_string();
        if existing.len() >= 8 {
            return existing;
        }
    }
    use rand::RngCore;
    let mut buf = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let id = format!(
        "lm-{}",
        buf.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let _ = std::fs::create_dir_all(lmdesk_home());
    let _ = std::fs::write(&path, &id);
    id
}

/// 界面语言持久化（托盘菜单启动时读取，未解锁也能用）。
pub fn ui_language() -> String {
    std::fs::read_to_string(lmdesk_home().join("ui-lang.txt"))
        .map(|t| t.trim().to_string())
        .unwrap_or_else(|_| "zh-CN".into())
}

#[tauri::command]
pub fn tray_set_language(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let _ = std::fs::create_dir_all(lmdesk_home());
    std::fs::write(lmdesk_home().join("ui-lang.txt"), &lang).map_err(|e| e.to_string())?;
    crate::rebuild_tray_menu(&app, &lang)
}

/* ---------- 自动备份 ---------- */
#[derive(Serialize, Deserialize, Clone)]
pub struct BackupConfig {
    pub enabled: bool,
    pub keep: usize,
    pub dir: String,
    pub last_run_date: String,
    /// 每日定时备份时刻 HH:MM（默认凌晨 03:00，审计四-33）。
    #[serde(default = "default_backup_time")]
    pub time: String,
    #[serde(default)]
    pub last_run_at: String,
    #[serde(default)]
    pub last_result: String,
    /// 上次是定时执行还是启动补做。
    #[serde(default)]
    pub last_kind: String,
}
fn default_backup_time() -> String { "03:00".into() }
impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keep: 7,
            dir: "~/Downloads".into(),
            last_run_date: String::new(),
            time: default_backup_time(),
            last_run_at: String::new(),
            last_result: String::new(),
            last_kind: String::new(),
        }
    }
}

/// 解析 HH:MM 为 (时, 分)，非法回退 03:00。
pub fn parse_backup_time(raw: &str) -> (u32, u32) {
    let mut parts = raw.trim().split(':');
    let h = parts.next().and_then(|v| v.parse::<u32>().ok()).filter(|h| *h < 24);
    let m = parts.next().and_then(|v| v.parse::<u32>().ok()).filter(|m| *m < 60);
    match (h, m) { (Some(h), Some(m)) => (h, m), _ => (3, 0) }
}

#[derive(Serialize)]
pub struct BackupStatus {
    pub enabled: bool,
    pub time: String,
    pub last_run_at: String,
    pub last_result: String,
    pub last_kind: String,
    pub next_run: String,
}

#[tauri::command]
pub fn backup_status() -> BackupStatus {
    let cfg = backup_config();
    let (h, m) = parse_backup_time(&cfg.time);
    let now = chrono::Local::now();
    let today = now.date_naive();
    let mut next = today.and_hms_opt(h, m, 0).unwrap_or_else(|| today.and_hms_opt(3, 0, 0).unwrap());
    if cfg.last_run_date == today.format("%Y-%m-%d").to_string() || next <= now.naive_local() {
        if cfg.last_run_date == today.format("%Y-%m-%d").to_string() {
            next += chrono::Duration::days(1);
        } else if next <= now.naive_local() {
            // 已过今日时点且未备份：启动补做，下次为明日
            next += chrono::Duration::days(1);
        }
    }
    BackupStatus {
        enabled: cfg.enabled,
        time: cfg.time.clone(),
        last_run_at: cfg.last_run_at.clone(),
        last_result: cfg.last_result.clone(),
        last_kind: cfg.last_kind.clone(),
        next_run: if cfg.enabled { next.format("%Y-%m-%d %H:%M").to_string() } else { String::new() },
    }
}
pub fn backup_config() -> BackupConfig {
    std::fs::read_to_string(lmdesk_home().join("backup.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}
pub fn backup_config_save(cfg: &BackupConfig) -> Result<(), String> {
    std::fs::create_dir_all(lmdesk_home()).map_err(|e| e.to_string())?;
    std::fs::write(
        lmdesk_home().join("backup.json"),
        serde_json::to_string_pretty(cfg).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;

// —— 以下为拆分出的子模块（保持原有外部路径不变）——
mod cli;
pub use cli::*;
#[allow(unused_imports)] use cli::*;
