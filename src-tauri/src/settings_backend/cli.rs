use super::*;

mod lease;
mod path_env;
#[cfg(test)]
mod tests;

pub use lease::*;
pub use path_env::{
    dir_on_current_path, parse_reg_path_output, path_value_remove, path_value_upsert,
    pathext_candidates, which_cli,
};

/* ---------- CLI 配置（config.json 为权威，审计 C15） ---------- */
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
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

/// 配置读取结果：读不到/损坏时给默认值并标注来源，不静默冒充已保存配置。
#[derive(Serialize, Clone)]
pub struct CliConfigLoad {
    pub config: CliConfig,
    /// true=config.json 读到并解析成功；false=用的默认值。
    pub from_file: bool,
    pub note: Option<String>,
}

fn cli_dir() -> PathBuf {
    lmdesk_home().join("cli")
}

fn load_config_at(dir: &std::path::Path) -> CliConfigLoad {
    let path = dir.join("config.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<CliConfig>(&text) {
            Ok(config) => CliConfigLoad { config, from_file: true, note: None },
            Err(e) => CliConfigLoad {
                config: CliConfig::default(),
                from_file: false,
                note: Some(format!("CLI 配置文件损坏（{e}），已使用默认配置")),
            },
        },
        Err(_) => CliConfigLoad {
            config: CliConfig::default(),
            from_file: false,
            note: Some("CLI 配置文件不存在，使用默认配置".into()),
        },
    }
}

pub fn cli_config_load() -> CliConfigLoad {
    load_config_at(&cli_dir())
}

pub fn cli_config() -> CliConfig {
    cli_config_load().config
}

/* ---------- 稳定 bin 目录与 shim 路径（审计 C06） ---------- */

/// shim 固定安装目录：Unix 恒为 ~/.local/bin（不再绑数据目录父级，
/// 数据目录迁移不影响入口）；Windows 为数据目录下 bin（注册表 PATH 指向它）。
pub fn cli_bin_dir() -> PathBuf {
    #[cfg(windows)]
    {
        lmdesk_home().join("bin")
    }
    #[cfg(not(windows))]
    {
        home_dir()
            .map(|h| h.join(".local").join("bin"))
            .unwrap_or_else(|| lmdesk_home().join("bin"))
    }
}

fn shim_file_name(alias: &str) -> String {
    #[cfg(windows)]
    {
        format!("{alias}.cmd")
    }
    #[cfg(not(windows))]
    {
        alias.to_string()
    }
}

/// CLI 命令入口（shim）安装路径：cli_status 展示与 cli_apply 安装共用。
pub fn shim_path(alias: &str) -> PathBuf {
    cli_bin_dir().join(shim_file_name(alias))
}

/// 旧版 shim 可能所在目录（数据目录父级/.local/bin 等），成功安装后
/// 只清理其中带 SHIM_MARKER 的自有 shim（迁移清理，审计 C06）。
fn legacy_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(parent) = lmdesk_home().parent() {
        dirs.push(parent.join(".local").join("bin"));
    }
    #[cfg(not(windows))]
    dirs.push(lmdesk_home().join("bin"));
    dirs.retain(|d| *d != cli_bin_dir());
    dirs.sort();
    dirs.dedup();
    dirs
}

pub const SHIM_MARKER: &str = "LmDesk CLI shim";

/// 文件是否为本应用拥有的 shim（含标记的普通文件）。
/// 第三方同名文件、目录、读不到的文件都不是自有 shim，绝不删除/覆盖。
pub fn is_owned_shim(path: &std::path::Path) -> bool {
    path.is_file()
        && std::fs::read_to_string(path)
            .map(|t| t.contains(SHIM_MARKER))
            .unwrap_or(false)
}

/// 只删除自有 shim：不存在返回 Ok(false)；第三方文件原样保留 Ok(false)；
/// 自有 shim 删除失败才 Err。
fn remove_owned_shim(path: &std::path::Path) -> Result<bool, String> {
    if std::fs::symlink_metadata(path).is_err() {
        return Ok(false);
    }
    if !is_owned_shim(path) {
        return Ok(false);
    }
    std::fs::remove_file(path)
        .map(|_| true)
        .map_err(|e| format!("移除旧命令入口 {} 失败：{e}", path.display()))
}

/* ---------- shim 目标解析（审计 C09） ---------- */

/// shim 目标候选（exe, 是否传 --cli），按优先级：
/// 1. 同目录独立 lmdesk-cli 二进制（不传 --cli；若它实际要求 --cli，
///    自检会落到下一候选）；
/// 2. 同上但传 --cli；
/// 3. 应用本体（Linux AppImage 用 $APPIMAGE 而非临时挂载路径）传 --cli。
/// 安装时逐个真实执行 version 自检，第一个通过的才提交。
pub fn cli_target_candidates() -> Result<Vec<(PathBuf, bool)>, String> {
    let current = std::env::current_exe().map_err(|e| format!("获取应用路径失败：{e}"))?;
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| current.clone());
    #[cfg(not(target_os = "linux"))]
    let base = current.clone();

    let standalone_name = if cfg!(windows) { "lmdesk-cli.exe" } else { "lmdesk-cli" };
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for dir in [current.parent(), base.parent()].into_iter().flatten() {
        let cand = dir.join(standalone_name);
        if cand.is_file() && cand != base && !out.iter().any(|(p, _)| *p == cand) {
            out.push((cand.clone(), false));
            out.push((cand, true));
        }
    }
    out.push((base, true));
    Ok(out)
}

/// 首选 shim 目标（状态展示用）。
pub fn cli_target_exe() -> Result<PathBuf, String> {
    cli_target_candidates().map(|v| v[0].0.clone())
}

fn shim_content(target: &std::path::Path, pass_cli_arg: bool) -> String {
    #[cfg(windows)]
    {
        // batch 文件里 % 会展开变量，路径中的字面 % 需写成 %%
        let p = target.display().to_string().replace('%', "%%");
        let args = if pass_cli_arg { "--cli %*" } else { "%*" };
        format!("@echo off\r\nrem {SHIM_MARKER} v{}\r\n\"{p}\" {args}\r\n", env!("CARGO_PKG_VERSION"))
    }
    #[cfg(not(windows))]
    {
        let p = target
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`");
        let args = if pass_cli_arg { "--cli \"$@\"" } else { "\"$@\"" };
        format!("#!/bin/sh\n# {SHIM_MARKER} v{}\nexec \"{p}\" {args}\n", env!("CARGO_PKG_VERSION"))
    }
}

/// 从 shim 内容解析它指向的目标路径（第一个引号串），状态校验用。
pub fn shim_target_of(content: &str) -> Option<PathBuf> {
    let start = content.find('"')? + 1;
    let rest = &content[start..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                #[cfg(windows)]
                let out = out.replace("%%", "%");
                return Some(PathBuf::from(out));
            }
            '\\' if !cfg!(windows) => match chars.next() {
                Some(n @ ('"' | '\\' | '$' | '`')) => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => break,
            },
            _ => out.push(c),
        }
    }
    None
}

/* ---------- 自检与原子写入 ---------- */

/// 真实执行 shim version：退出码成功且有版本输出才算通过，带超时。
pub fn run_version_check(shim: &std::path::Path) -> Result<String, String> {
    let mut child = std::process::Command::new(shim)
        .arg("version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("命令入口无法运行：{e}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("命令入口 version 自检超时".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(format!("命令入口自检失败：{e}")),
        }
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    if !status.success() {
        return Err(format!("命令入口 version 退出码异常（{status}）"));
    }
    if line.is_empty() {
        return Err("命令入口 version 无输出".into());
    }
    Ok(line.chars().take(120).collect())
}

fn unique_temp_path(dir: &std::path::Path, stem: &str) -> PathBuf {
    use rand::RngCore;
    let mut buf = [0u8; 6];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let suffix: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    #[cfg(windows)]
    let name = format!(".{stem}.lmdesk-tmp-{}-{suffix}.cmd", std::process::id());
    #[cfg(not(windows))]
    let name = format!(".{stem}.lmdesk-tmp-{}-{suffix}", std::process::id());
    dir.join(name)
}

fn set_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// 原子写入：同目录临时文件 + rename，失败不留半截文件。
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or_else(|| "目标路径无父目录".to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stem = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = unique_temp_path(dir, &stem);
    let result = (|| -> Result<(), String> {
        std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 事务快照恢复：Some(字节)=写回原内容，None=原本不存在则移除
/// （只对本次事务自己动过的文件调用）。
fn restore_snapshot(path: &std::path::Path, snapshot: &Option<Vec<u8>>) {
    match snapshot {
        Some(bytes) => {
            let _ = write_atomic(path, bytes);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn snapshot_of(path: &std::path::Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/* ---------- 安装事务（审计 C01/C15） ---------- */

/// cli_apply / ensure_installed 的结构化结果：成功与否、失败原因、
/// shim 路径与说明分开给，界面不再靠猜字符串（审计 C15）。
#[derive(Serialize, Clone)]
pub struct CliApplyResult {
    pub ok: bool,
    pub message: String,
    pub shim_path: Option<String>,
    pub note: Option<String>,
    pub error: Option<String>,
}

impl CliApplyResult {
    fn fail(error: String, shim: Option<&std::path::Path>) -> Self {
        Self {
            ok: false,
            message: error.clone(),
            shim_path: shim.map(|p| p.display().to_string()),
            note: None,
            error: Some(error),
        }
    }
}

/// 安装操作串行化：并发 apply/ensure 不互相踩事务。
static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct InstallEnv {
    config_dir: PathBuf,
    bin_dir: PathBuf,
    legacy_bin_dirs: Vec<PathBuf>,
    target_candidates: Vec<(PathBuf, bool)>,
    /// 测试时关掉真实 PATH/rc/注册表操作。
    path_ops: bool,
}

fn real_install_env() -> Result<InstallEnv, String> {
    Ok(InstallEnv {
        config_dir: cli_dir(),
        bin_dir: cli_bin_dir(),
        legacy_bin_dirs: legacy_bin_dirs(),
        target_candidates: cli_target_candidates()?,
        path_ops: true,
    })
}

fn validate_alias(alias: &str) -> Result<String, String> {
    let alias = alias.trim().to_string();
    if alias.is_empty()
        || !alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("命令别名只能包含字母、数字、- 和 _".into());
    }
    Ok(alias)
}

fn write_config(env: &InstallEnv, cfg: &CliConfig) -> Result<(), String> {
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    write_atomic(&env.config_dir.join("config.json"), text.as_bytes())
        .map_err(|e| format!("保存 CLI 配置失败：{e}"))?;
    write_atomic(&env.config_dir.join("log-level"), cfg.log_level.as_bytes())
        .map_err(|e| format!("保存 CLI 日志级别失败：{e}"))
}

/// 事务核心（调用方持有 INSTALL_LOCK）。任一步失败保留旧 shim 与旧配置；
/// 只有新入口自检通过并落位后才提交 config，最后清理旧入口。
fn apply_inner(
    env: &InstallEnv,
    cfg: CliConfig,
    checker: &dyn Fn(&std::path::Path) -> Result<String, String>,
) -> CliApplyResult {
    let alias = match validate_alias(&cfg.alias) {
        Ok(a) => a,
        Err(e) => return CliApplyResult::fail(e, None),
    };
    let cfg = CliConfig {
        alias: alias.clone(),
        log_level: if cfg.log_level.trim().is_empty() { "info".into() } else { cfg.log_level },
        ..cfg
    };
    let old = load_config_at(&env.config_dir).config;
    let shim = env.bin_dir.join(shim_file_name(&alias));

    if cfg.enabled {
        apply_enable(env, &cfg, &old, &shim, checker)
    } else {
        apply_disable(env, &cfg, &old, &shim)
    }
}

fn apply_enable(
    env: &InstallEnv,
    cfg: &CliConfig,
    old: &CliConfig,
    shim: &std::path::Path,
    checker: &dyn Fn(&std::path::Path) -> Result<String, String>,
) -> CliApplyResult {
    // 1) 先校验新入口：已存在且非自有 shim 绝不覆盖，旧状态原样保留。
    if std::fs::symlink_metadata(shim).is_ok() && !is_owned_shim(shim) {
        return CliApplyResult::fail(
            format!(
                "{} 已存在且不是 LmDesk 命令入口，未覆盖；请换个命令别名，或备份/移走该文件后重试",
                shim.display()
            ),
            Some(shim),
        );
    }
    if let Err(e) = std::fs::create_dir_all(&env.bin_dir) {
        return CliApplyResult::fail(format!("创建命令目录失败：{e}"), Some(shim));
    }
    if let Err(e) = std::fs::create_dir_all(&env.config_dir) {
        return CliApplyResult::fail(format!("创建 CLI 配置目录失败：{e}"), Some(shim));
    }

    // 2) 候选目标逐个写临时 shim 真实自检，全部失败则旧入口/旧配置不动。
    let mut chosen: Option<(PathBuf, String)> = None;
    let mut last_err = String::new();
    for (target, pass_cli_arg) in &env.target_candidates {
        if !target.is_file() {
            last_err = format!("命令目标 {} 不存在", target.display());
            continue;
        }
        let tmp = unique_temp_path(&env.bin_dir, &cfg.alias);
        let content = shim_content(target, *pass_cli_arg);
        if let Err(e) = std::fs::write(&tmp, &content) {
            last_err = format!("写入命令入口失败：{e}");
            continue;
        }
        set_executable(&tmp);
        match checker(&tmp) {
            Ok(version) => {
                chosen = Some((tmp, version));
                break;
            }
            Err(e) => {
                last_err = e;
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    let Some((tmp, version)) = chosen else {
        return CliApplyResult::fail(
            format!("CLI 安装自检未通过，未做任何更改：{last_err}"),
            Some(shim),
        );
    };

    // 3) 原子落位新 shim；失败保留旧 shim。
    let shim_snapshot = snapshot_of(shim);
    if let Err(e) = std::fs::rename(&tmp, shim) {
        let _ = std::fs::remove_file(&tmp);
        return CliApplyResult::fail(format!("安装 CLI 入口失败：{e}"), Some(shim));
    }
    set_executable(shim);

    // 4) 自检通过后才提交 config；提交失败回滚 shim 与配置快照。
    let config_snapshot = snapshot_of(&env.config_dir.join("config.json"));
    let log_snapshot = snapshot_of(&env.config_dir.join("log-level"));
    if let Err(e) = write_config(env, cfg) {
        restore_snapshot(shim, &shim_snapshot);
        if shim_snapshot.is_some() {
            set_executable(shim);
        }
        restore_snapshot(&env.config_dir.join("config.json"), &config_snapshot);
        restore_snapshot(&env.config_dir.join("log-level"), &log_snapshot);
        return CliApplyResult::fail(format!("{e}，已恢复旧命令入口与旧配置"), Some(shim));
    }

    // 5) 提交成功后清理旧入口：旧别名与旧位置，只删自有 shim。
    let mut notes: Vec<String> = Vec::new();
    let mut cleanup: Vec<PathBuf> = Vec::new();
    if old.alias != cfg.alias {
        cleanup.push(env.bin_dir.join(shim_file_name(&old.alias)));
    }
    for dir in &env.legacy_bin_dirs {
        cleanup.push(dir.join(shim_file_name(&old.alias)));
        if old.alias != cfg.alias {
            cleanup.push(dir.join(shim_file_name(&cfg.alias)));
        }
    }
    cleanup.sort();
    cleanup.dedup();
    for path in cleanup {
        if path == shim {
            continue;
        }
        match remove_owned_shim(&path) {
            Ok(true) => notes.push(format!("已清理旧入口 {}", path.display())),
            Ok(false) => {
                if std::fs::symlink_metadata(&path).is_ok() {
                    notes.push(format!("{} 不是 LmDesk 入口，已保留未删", path.display()));
                }
            }
            Err(e) => notes.push(e),
        }
    }

    // 6) PATH（失败只作说明，不回滚已成功的安装）。
    if env.path_ops {
        let note = path_env::ensure_dir_on_path(&env.bin_dir);
        if !note.is_empty() {
            notes.push(note.trim_start_matches('；').to_string());
        }
    }

    CliApplyResult {
        ok: true,
        message: format!(
            "CLI 已启用：{}（{}，日志级别 {}，认领{}）",
            shim.display(),
            version,
            cfg.log_level,
            if cfg.claim { "允许" } else { "禁止" }
        ),
        shim_path: Some(shim.display().to_string()),
        note: if notes.is_empty() { None } else { Some(notes.join("；")) },
        error: None,
    }
}

fn apply_disable(
    env: &InstallEnv,
    cfg: &CliConfig,
    old: &CliConfig,
    shim: &std::path::Path,
) -> CliApplyResult {
    // 只删自有 shim；第三方同名文件保留并说明，绝不误删（审计 C01）。
    let mut targets: Vec<PathBuf> = vec![
        env.bin_dir.join(shim_file_name(&cfg.alias)),
        env.bin_dir.join(shim_file_name(&old.alias)),
    ];
    for dir in &env.legacy_bin_dirs {
        targets.push(dir.join(shim_file_name(&cfg.alias)));
        targets.push(dir.join(shim_file_name(&old.alias)));
    }
    targets.sort();
    targets.dedup();

    let mut notes: Vec<String> = Vec::new();
    let mut removed: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for path in &targets {
        if std::fs::symlink_metadata(path).is_err() {
            continue;
        }
        if !is_owned_shim(path) {
            notes.push(format!("{} 不是 LmDesk 入口，已保留未删", path.display()));
            continue;
        }
        let bytes = snapshot_of(path).unwrap_or_default();
        match std::fs::remove_file(path) {
            Ok(()) => removed.push((path.clone(), bytes)),
            Err(e) => {
                for (p, b) in &removed {
                    restore_snapshot(p, &Some(b.clone()));
                    set_executable(p);
                }
                return CliApplyResult::fail(
                    format!("移除命令入口 {} 失败：{e}，已恢复旧状态", path.display()),
                    Some(shim),
                );
            }
        }
    }

    // shim 移除后提交 config；失败恢复 shim 与旧配置。
    let config_snapshot = snapshot_of(&env.config_dir.join("config.json"));
    let log_snapshot = snapshot_of(&env.config_dir.join("log-level"));
    if let Err(e) = write_config(env, cfg) {
        for (p, b) in &removed {
            restore_snapshot(p, &Some(b.clone()));
            set_executable(p);
        }
        restore_snapshot(&env.config_dir.join("config.json"), &config_snapshot);
        restore_snapshot(&env.config_dir.join("log-level"), &log_snapshot);
        return CliApplyResult::fail(format!("{e}，已恢复旧命令入口与旧配置"), Some(shim));
    }

    if env.path_ops {
        let note = path_env::remove_dir_from_path(&env.bin_dir);
        if !note.is_empty() {
            notes.push(note);
        }
        // 旧位置目录的注册表段一并清（Windows）；Unix 标记行已全清。
        #[cfg(windows)]
        for dir in &env.legacy_bin_dirs {
            let note = path_env::remove_dir_from_path(dir);
            if !note.is_empty() {
                notes.push(note);
            }
        }
    }

    CliApplyResult {
        ok: true,
        message: "CLI 已禁用，命令入口与 PATH 条目已移除".into(),
        shim_path: Some(shim.display().to_string()),
        note: if notes.is_empty() { None } else { Some(notes.join("；")) },
        error: None,
    }
}

/// 应用 CLI 设置（结构化结果版）：安装/禁用事务，失败不写 config、
/// 不改旧入口。串行执行。
pub fn cli_apply_structured(cfg: CliConfig) -> CliApplyResult {
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match real_install_env() {
        Ok(env) => apply_inner(&env, cfg, &run_version_check),
        Err(e) => CliApplyResult::fail(e, None),
    }
}

/// 旧签名兼容：成功返回说明文本，失败 Err(原因)。新代码用
/// cli_apply_structured 拿结构化结果。
pub fn cli_apply(cfg: CliConfig) -> Result<String, String> {
    let r = cli_apply_structured(cfg);
    if r.ok {
        Ok(match r.note {
            Some(n) => format!("{}；{n}", r.message),
            None => r.message,
        })
    } else {
        Err(r.error.unwrap_or(r.message))
    }
}

/// 启动时自动安装（审计 C06）：config enabled=true 时确保 shim 已装且
/// 自检通过；已装、指向当前目标且自检通过则跳过（幂等）。
/// enabled=false 直接返回 ok（不安装、不删文件）。
/// 整合者在 lib.rs 启动路径调用即可，函数内部串行化。
pub fn ensure_installed() -> CliApplyResult {
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let load = cli_config_load();
    let cfg = load.config;
    if !cfg.enabled {
        return CliApplyResult {
            ok: true,
            message: "CLI 已禁用，跳过自动安装".into(),
            shim_path: Some(shim_path(&cfg.alias).display().to_string()),
            note: load.note,
            error: None,
        };
    }
    let env = match real_install_env() {
        Ok(e) => e,
        Err(e) => return CliApplyResult::fail(e, None),
    };
    let shim = env.bin_dir.join(shim_file_name(&cfg.alias));
    // 幂等跳过条件：自有 shim + 指向首选目标 + 真实 version 自检通过。
    if is_owned_shim(&shim) {
        let content = std::fs::read_to_string(&shim).unwrap_or_default();
        let points_current = shim_target_of(&content)
            .map(|t| env.target_candidates.iter().any(|(c, _)| *c == t) && t.is_file())
            .unwrap_or(false);
        if points_current {
            if let Ok(version) = run_version_check(&shim) {
                return CliApplyResult {
                    ok: true,
                    message: format!("CLI 入口已安装：{}（{version}）", shim.display()),
                    shim_path: Some(shim.display().to_string()),
                    note: load.note,
                    error: None,
                };
            }
        }
    }
    apply_inner(&env, cfg, &run_version_check)
}

/// ensure_installed 的别名（命名更明确处可用）。
pub fn ensure_cli_installed() -> CliApplyResult {
    ensure_installed()
}

/* ---------- 结构化状态（审计 C07/C09） ---------- */

/// CLI 安装状态：shim 存在/自有/可执行/目标存在/version 自检/
/// 当前 PATH/已配置 PATH 分开报告，不再一个 bool 糊过去。
#[derive(Serialize, Clone)]
pub struct CliInstallStatus {
    pub enabled: bool,
    pub alias: String,
    pub shim_path: String,
    pub shim_exists: bool,
    pub shim_owned: bool,
    pub executable: bool,
    /// shim 指向的目标路径（解析不到为 None）。
    pub target: Option<String>,
    pub target_exists: bool,
    /// check_version=false 时为 None（未检）。
    pub version_ok: Option<bool>,
    pub version: Option<String>,
    /// 命令目录是否在当前进程 PATH。
    pub on_current_path: bool,
    /// PATH 配置（rc 标记行/注册表）是否已指向命令目录。
    pub path_configured: bool,
    pub config_from_file: bool,
    pub note: Option<String>,
}

pub fn cli_install_status(check_version: bool) -> CliInstallStatus {
    let load = cli_config_load();
    let cfg = &load.config;
    let shim = shim_path(&cfg.alias);
    let shim_exists = std::fs::symlink_metadata(&shim).is_ok();
    let owned = is_owned_shim(&shim);
    let content = if owned {
        std::fs::read_to_string(&shim).unwrap_or_default()
    } else {
        String::new()
    };
    let target = shim_target_of(&content);
    let target_exists = target.as_ref().map(|t| t.is_file()).unwrap_or(false);
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        shim.metadata().map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    };
    #[cfg(not(unix))]
    let executable = shim_exists;

    let (version_ok, version) = if check_version && owned && executable {
        match run_version_check(&shim) {
            Ok(v) => (Some(true), Some(v)),
            Err(_) => (Some(false), None),
        }
    } else if check_version {
        (Some(false), None)
    } else {
        (None, None)
    };

    let bin_dir = cli_bin_dir();
    let on_current_path = path_env::dir_on_current_path(&bin_dir);
    let path_configured = path_env::path_configured_for(&bin_dir);

    let mut notes: Vec<String> = Vec::new();
    if let Some(n) = &load.note {
        notes.push(n.clone());
    }
    if !cfg.enabled {
        notes.push("已在设置中禁用 CLI".into());
    } else if !shim_exists {
        notes.push("命令入口未安装，重新启用 CLI 或重启应用后自动安装".into());
    } else if !owned {
        notes.push("命令路径被非 LmDesk 文件占用，未覆盖".into());
    } else if !target_exists {
        notes.push("命令入口指向的目标已不存在（应用可能已移动/更新），重新启用 CLI 可修复".into());
    } else if version_ok == Some(false) {
        notes.push("命令入口 version 自检未通过，重新启用 CLI 可修复".into());
    } else if !on_current_path && !path_configured {
        notes.push("命令目录不在 PATH 中，新开终端前请重新启用 CLI 写入 PATH".into());
    } else if !on_current_path && path_configured {
        notes.push("PATH 已配置，新开终端生效".into());
    }

    CliInstallStatus {
        enabled: cfg.enabled,
        alias: cfg.alias.clone(),
        shim_path: shim.display().to_string(),
        shim_exists,
        shim_owned: owned,
        executable,
        target: target.map(|t| t.display().to_string()),
        target_exists,
        version_ok,
        version,
        on_current_path,
        path_configured,
        config_from_file: load.from_file,
        note: if notes.is_empty() { None } else { Some(notes.join("；")) },
    }
}

/* ---------- 旧内部接口兼容 ---------- */

/// shim 所在目录是否已在当前进程 PATH 中。
pub fn shim_dir_on_path(shim: &std::path::Path) -> bool {
    shim.parent().map(path_env::dir_on_current_path).unwrap_or(false)
}

#[allow(dead_code)]
pub(super) fn ensure_shim_on_path(shim: &std::path::Path) -> String {
    shim.parent().map(path_env::ensure_dir_on_path).unwrap_or_default()
}

#[allow(dead_code)]
pub(super) fn remove_shim_path_entries() {
    let _ = path_env::remove_dir_from_path(&cli_bin_dir());
}

#[allow(dead_code)]
pub(super) fn cli_self_check(shim: &std::path::Path) -> String {
    match run_version_check(shim) {
        Ok(_) => "；自检通过，命令可用".into(),
        Err(e) => format!("；自检未通过：{e}"),
    }
}

/* ---------- CLI 请求通道鉴权（审计四-10） ----------
   应用启动生成随机令牌存 cli/token（0600），CLI 读取后随请求提交；
   无令牌/错令牌拒绝并记日志。请求目录 0700、文件 0600。 */
pub fn cli_token_path() -> PathBuf {
    cli_dir().join("token")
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
    let dir = cli_dir();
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
