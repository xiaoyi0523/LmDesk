//! 设置页后端消费：锁屏密码、CLI 安装/请求处理、自动备份调度、更新通道。
//! 配置文件在 ~/.lmdesk/ 下（锁屏哈希独立于加密连接库，启动未解锁也能验证）。
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub fn lmdesk_home() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".lmdesk")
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
    if password.chars().count() < 4 {
        return Err("锁屏密码至少 4 位".into());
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

pub fn lock_password_verify(password: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    let Some(hash) = lock_hash_at(&lock_file()) else {
        return false;
    };
    let Ok(parsed) = PasswordHash::new(&hash) else {
        return false;
    };
    argon2::Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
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
        return Ok("CLI 已禁用，命令入口已移除".into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("获取应用路径失败：{e}"))?;
    let shim = shim_path(&alias);
    if let Some(parent) = shim.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    let content = format!("@echo off\r\n\"{}\" --cli %*\r\n", exe.display());
    #[cfg(not(windows))]
    let content = format!("#!/bin/sh\nexec \"{}\" --cli \"$@\"\n", exe.display());
    std::fs::write(&shim, content).map_err(|e| format!("安装 CLI 入口失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755));
    }
    Ok(format!(
        "CLI 已启用：{}（日志级别 {}，认领{}）",
        shim.display(),
        cfg.log_level,
        if cfg.claim { "允许" } else { "禁止" }
    ))
}

/* ---------- 自动备份 ---------- */
#[derive(Serialize, Deserialize, Clone)]
pub struct BackupConfig {
    pub enabled: bool,
    pub keep: usize,
    pub dir: String,
    pub last_run_date: String,
}
impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keep: 7,
            dir: "~/Downloads".into(),
            last_run_date: String::new(),
        }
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
mod tests {
    use super::*;
    #[test]
    fn lock_password_and_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lmdesk-lock-test-{}", std::process::id()));
        let path = dir.join("lock.json");
        let _ = std::fs::remove_dir_all(&dir);

        // 未设密码：禁用态
        let cfg = lock_config_at(&path);
        assert!(!cfg.has_password && !cfg.startup && cfg.auto_minutes == 0);

        // 先存配置，再设密码：配置不被冲掉
        lock_config_set_at(&path, true, 15).unwrap();
        assert!(lock_password_set_at(&path, "abc").is_err(), "少于 4 位应拒绝");
        lock_password_set_at(&path, "s3cret-lock").unwrap();
        let cfg = lock_config_at(&path);
        assert!(cfg.has_password && cfg.startup && cfg.auto_minutes == 15);

        // 改配置保留哈希；非法自动锁分钟数拒绝
        assert!(lock_config_set_at(&path, false, 7).is_err());
        lock_config_set_at(&path, false, 0).unwrap();
        assert!(lock_config_at(&path).has_password);

        // 清除密码后禁用，配置保留
        assert!(lock_password_clear_at(&path).unwrap());
        let cfg = lock_config_at(&path);
        assert!(!cfg.has_password && cfg.auto_minutes == 0);
        assert!(!lock_password_clear_at(&path).unwrap(), "重复清除返回 false");

        // 损坏文件按未设密码处理，不锁死
        std::fs::write(&path, "{\"hash\":\"not-a-phc\"}").unwrap();
        assert!(!lock_config_at(&path).has_password);
        std::fs::write(&path, "not json").unwrap();
        assert!(!lock_config_at(&path).has_password);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expand_and_alias_validation() {
        assert!(expand_home("~/Downloads").ends_with("Downloads"));
        let bad = CliConfig {
            alias: "a/b".into(),
            ..Default::default()
        };
        assert!(cli_apply(bad).is_err());
    }
}
