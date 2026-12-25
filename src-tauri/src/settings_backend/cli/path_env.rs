//! CLI 命令目录进 PATH（审计 C07）。
//!
//! Unix：按 $SHELL 选实际 shell 的 rc（zsh 尊重 ZDOTDIR、fish 用
//! set -gx 并正确引用含空格路径），标记行指向旧目录时原地更新，
//! 不再"标记存在就跳过"。Windows：注册表 Path 保留完整值与类型
//! （REG_EXPAND_SZ 等），按分号分段增删只动本应用项，写后广播
//! WM_SETTINGCHANGE。分段增删/注册表解析抽纯函数，可单测。

use std::path::{Path, PathBuf};

use super::super::home_dir;

pub(crate) const PATH_MARKER: &str = "# LmDesk CLI PATH (managed)";

/* ---------- 纯函数：PATH 分段增删（Windows 注册表与通用） ---------- */

/// 路径段规范化比较键：去空白、去尾部分隔符、Windows 语义大小写不敏感。
fn segment_key(seg: &str) -> String {
    let s = seg.trim().trim_end_matches(['\\', '/']);
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

/// 把 dir 作为一段加入分号分隔的 PATH 值：已有等价段则原样返回
/// (值, false)；否则追加且逐字保留既有段（含空格项不截断不重排）。
pub fn path_value_upsert(value: &str, dir: &str) -> (String, bool) {
    let key = segment_key(dir);
    if value.split(';').any(|s| !s.trim().is_empty() && segment_key(s) == key) {
        return (value.to_string(), false);
    }
    if value.is_empty() {
        (dir.to_string(), true)
    } else if value.ends_with(';') {
        (format!("{value}{dir}"), true)
    } else {
        (format!("{value};{dir}"), true)
    }
}

/// 从分号分隔 PATH 值中只移除与 dir 等价的段，其余段逐字保留
/// （含空格项、%VAR% 展开项都不动）。返回 (新值, 是否有变化)。
pub fn path_value_remove(value: &str, dir: &str) -> (String, bool) {
    let key = segment_key(dir);
    let mut changed = false;
    let kept: Vec<&str> = value
        .split(';')
        .filter(|s| {
            if !s.trim().is_empty() && segment_key(s) == key {
                changed = true;
                false
            } else {
                true
            }
        })
        .collect();
    // 去掉因移除产生的首尾空段，中间空段（用户原有）保留。
    let mut kept: Vec<&str> = kept;
    while kept.first().map(|s| s.is_empty()).unwrap_or(false) {
        kept.remove(0);
    }
    while kept.last().map(|s| s.is_empty()).unwrap_or(false) {
        kept.pop();
    }
    (kept.join(";"), changed)
}

/// 解析 `reg query HKCU\Environment /v Path` 输出，返回 (类型, 完整值)。
/// 值含空格时完整保留（旧实现 split_whitespace().nth(2) 会截断）。
pub fn parse_reg_path_output(output: &str) -> Option<(String, String)> {
    for line in output.lines() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("Path") else { continue };
        // "Path" 后必须是空白，避免误匹配 PathExtra 之类值名
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        let mut parts = rest.splitn(2, char::is_whitespace);
        let ty = parts.next()?.to_string();
        if !ty.starts_with("REG_") {
            continue;
        }
        let value = parts.next().unwrap_or("").trim_start().to_string();
        return Some((ty, value));
    }
    None
}

/// Windows which 候选文件名：按 PATHEXT 展开（.exe/.cmd/.bat 等），
/// name 已带扩展名时只查自身。纯函数，三平台可测。
pub fn pathext_candidates(name: &str, pathext: Option<&str>) -> Vec<String> {
    if Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }
    let exts = pathext.unwrap_or(".COM;.EXE;.BAT;.CMD");
    let mut out = vec![name.to_string()];
    for e in exts.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let e = if e.starts_with('.') { e.to_string() } else { format!(".{e}") };
        out.push(format!("{name}{}", e.to_lowercase()));
        out.push(format!("{name}{}", e.to_uppercase()));
    }
    out.sort();
    out.dedup();
    out
}

/// 在 PATH 中查找命令（Windows 考虑 PATHEXT，Unix 要求可执行位）。
pub fn which_cli(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let pathext = std::env::var("PATHEXT").ok();
    for dir in std::env::split_paths(&path_var) {
        let candidates: Vec<PathBuf> = if cfg!(windows) {
            pathext_candidates(name, pathext.as_deref())
                .iter()
                .map(|c| dir.join(c))
                .collect()
        } else {
            vec![dir.join(name)]
        };
        for cand in candidates {
            if !cand.is_file() {
                continue;
            }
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
    None
}

/* ---------- Unix：shell rc 标记行 ---------- */

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ShellKind {
    Zsh,
    Bash,
    Fish,
}

/// 按 $SHELL 判断实际 shell；无法判断时回退：macOS 默认 zsh，
/// 其余看已有 rc（.zshrc 存在用 zsh，否则 bash）。
pub(crate) fn detect_shell() -> ShellKind {
    if let Ok(shell) = std::env::var("SHELL") {
        let base = Path::new(&shell)
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if base.contains("fish") {
            return ShellKind::Fish;
        }
        if base.contains("zsh") {
            return ShellKind::Zsh;
        }
        if base.contains("bash") || base == "sh" {
            return ShellKind::Bash;
        }
    }
    if cfg!(target_os = "macos") {
        return ShellKind::Zsh;
    }
    match home_dir() {
        Some(h) if h.join(".zshrc").exists() => ShellKind::Zsh,
        _ => ShellKind::Bash,
    }
}

/// 某 shell 的 rc 文件路径：zsh 尊重 ZDOTDIR，fish 尊重 XDG_CONFIG_HOME。
pub(crate) fn rc_path(kind: ShellKind) -> Option<PathBuf> {
    let home = home_dir()?;
    Some(match kind {
        ShellKind::Zsh => std::env::var_os("ZDOTDIR")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| home.clone())
            .join(".zshrc"),
        ShellKind::Bash => home.join(".bashrc"),
        ShellKind::Fish => std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| home.join(".config"))
            .join("fish")
            .join("config.fish"),
    })
}

/// 单引号引用（POSIX 与 fish 通用转义：' -> '\''；fish 里 \' 也可，
/// 但 '\'' 形式 fish 同样支持）。
fn single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 生成写入 rc 的 PATH 行（含标记注释）。含空格路径被正确引用。
pub(crate) fn path_rc_line(kind: ShellKind, dir: &Path) -> String {
    let d = dir.display().to_string();
    match kind {
        // 不用 fish_add_path：它写 universal 变量，删标记行撤不干净；
        // set -gx 行随标记行删除即完整撤销。
        ShellKind::Fish => format!("set -gx PATH {} $PATH {PATH_MARKER}", single_quote(&d)),
        _ => format!("export PATH={}:\"$PATH\" {PATH_MARKER}", single_quote(&d)),
    }
}

/// 把标记行 upsert 进 rc 文本：已有标记行（哪怕指向旧目录）原地替换
/// 为新行并去掉重复标记行；没有则追加。返回 (新文本, 是否变化)。
pub(crate) fn upsert_rc_path_line(text: &str, line: &str) -> (String, bool) {
    let mut replaced = false;
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        if l.contains(PATH_MARKER) {
            if !replaced {
                out.push(line.to_string());
                replaced = true;
            }
            // 重复标记行直接丢弃
        } else {
            out.push(l.to_string());
        }
    }
    if !replaced {
        if out.last().map(|l| !l.is_empty()).unwrap_or(false) {
            out.push(String::new());
        }
        out.push(line.to_string());
    }
    let mut next = out.join("\n");
    next.push('\n');
    let changed = next != text;
    (next, changed)
}

/// 从 rc 文本移除全部标记行。返回 (新文本, 是否变化)。
pub(crate) fn remove_rc_path_lines(text: &str) -> (String, bool) {
    if !text.contains(PATH_MARKER) {
        return (text.to_string(), false);
    }
    let kept: Vec<&str> = text.lines().filter(|l| !l.contains(PATH_MARKER)).collect();
    let mut next = kept.join("\n");
    if !next.is_empty() {
        next.push('\n');
    }
    (next, true)
}

/* ---------- 平台入口：ensure / remove / configured ---------- */

/// dir 是否已在当前进程 PATH 中。
pub fn dir_on_current_path(dir: &Path) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|p| p == dir))
        .unwrap_or(false)
}

/// PATH 是否已配置指向 dir（Unix 查实际 shell rc 标记行；
/// Windows 查注册表段）。与当前进程 PATH 分开报告（审计 C07）。
pub(crate) fn path_configured_for(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        return windows_read_path()
            .map(|(_, v)| !path_value_upsert(&v, &dir.display().to_string()).1)
            .unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        let Some(rc) = rc_path(detect_shell()) else { return false };
        let text = std::fs::read_to_string(&rc).unwrap_or_default();
        text.lines()
            .any(|l| l.contains(PATH_MARKER) && l.contains(&dir.display().to_string()))
    }
}

/// 确保 dir 进用户 PATH，返回说明（空串=无需动作）。
/// 标记行指向旧目录时更新为新目录；当前 PATH 已含且无标记行时
/// 视为用户自管，不重复写。
pub(crate) fn ensure_dir_on_path(dir: &Path) -> String {
    #[cfg(windows)]
    {
        return windows_ensure_path(dir);
    }
    #[cfg(not(windows))]
    {
        let kind = detect_shell();
        let Some(rc) = rc_path(kind) else {
            return format!("；未能定位 shell 配置，请手动把 {} 加入 PATH", dir.display());
        };
        let line = path_rc_line(kind, dir);
        let existing = std::fs::read_to_string(&rc).unwrap_or_default();
        if !existing.contains(PATH_MARKER) && dir_on_current_path(dir) {
            return String::new();
        }
        let (next, changed) = upsert_rc_path_line(&existing, &line);
        if !changed {
            return format!("；PATH 条目已在 {}，新开终端生效", rc.display());
        }
        if let Some(parent) = rc.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&rc, next) {
            Ok(()) => format!("；已把命令目录写入 {} 的 PATH，新开终端生效", rc.display()),
            Err(e) => format!(
                "；写入 {} 失败（{e}），请手动把 {} 加入 PATH",
                rc.display(),
                dir.display()
            ),
        }
    }
}

/// 移除本应用写入的 PATH 条目（Unix 全部候选 rc 的标记行；
/// Windows 注册表里本应用目录段）。返回说明（空串=无条目）。
pub(crate) fn remove_dir_from_path(dir: &Path) -> String {
    #[cfg(windows)]
    {
        return windows_remove_path(dir);
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        let mut notes = Vec::new();
        for kind in [ShellKind::Zsh, ShellKind::Bash, ShellKind::Fish] {
            let Some(rc) = rc_path(kind) else { continue };
            if let Ok(text) = std::fs::read_to_string(&rc) {
                let (next, changed) = remove_rc_path_lines(&text);
                if changed {
                    match std::fs::write(&rc, next) {
                        Ok(()) => notes.push(format!("已移除 {} 中的 PATH 条目", rc.display())),
                        Err(e) => notes.push(format!("移除 {} 中 PATH 条目失败（{e}）", rc.display())),
                    }
                }
            }
        }
        notes.join("；")
    }
}

/* ---------- Windows 注册表（cfg windows；本机 Linux 未编译验证） ---------- */

#[cfg(windows)]
fn windows_read_path() -> Option<(String, String)> {
    let out = std::process::Command::new("reg")
        .args(["query", "HKCU\\Environment", "/v", "Path"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_reg_path_output(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(windows)]
fn windows_write_path(ty: &str, value: &str) -> bool {
    // 保留原类型写回（REG_EXPAND_SZ 里的 %VAR% 不被展开固化）
    let ok = std::process::Command::new("reg")
        .args(["add", "HKCU\\Environment", "/v", "Path", "/t", ty, "/d", value, "/f"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok {
        broadcast_env_change();
    }
    ok
}

/// 广播 WM_SETTINGCHANGE 让新进程/资源管理器刷新环境。
/// 无 windows-sys 依赖，直接声明 user32 导出（未真机验证）。
#[cfg(windows)]
fn broadcast_env_change() {
    #[link(name = "user32")]
    extern "system" {
        fn SendMessageTimeoutW(
            hwnd: *mut std::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: *const u16,
            flags: u32,
            timeout: u32,
            result: *mut usize,
        ) -> isize;
    }
    let env_wide: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        // HWND_BROADCAST=0xFFFF, WM_SETTINGCHANGE=0x001A, SMTO_ABORTIFHUNG=0x0002
        SendMessageTimeoutW(
            0xFFFFusize as *mut std::ffi::c_void,
            0x001A,
            0,
            env_wide.as_ptr(),
            0x0002,
            5000,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(windows)]
fn windows_ensure_path(dir: &Path) -> String {
    let dir_s = dir.display().to_string();
    match windows_read_path() {
        Some((ty, value)) => {
            let (next, changed) = path_value_upsert(&value, &dir_s);
            if !changed {
                return "；PATH 已含命令目录，新开终端生效".into();
            }
            if windows_write_path(&ty, &next) {
                "；已写入用户 PATH，新开终端后可直接运行命令".into()
            } else {
                format!("；未能自动写入 PATH，请把 {dir_s} 加入用户 PATH")
            }
        }
        None => {
            // 注册表尚无 Path 值：新建 REG_EXPAND_SZ
            if windows_write_path("REG_EXPAND_SZ", &dir_s) {
                "；已写入用户 PATH，新开终端后可直接运行命令".into()
            } else {
                format!("；未能自动写入 PATH，请把 {dir_s} 加入用户 PATH")
            }
        }
    }
}

#[cfg(windows)]
fn windows_remove_path(dir: &Path) -> String {
    let Some((ty, value)) = windows_read_path() else {
        return String::new();
    };
    let (next, changed) = path_value_remove(&value, &dir.display().to_string());
    if !changed {
        return String::new();
    }
    if windows_write_path(&ty, &next) {
        "已移除注册表 PATH 中的命令目录".into()
    } else {
        "移除注册表 PATH 条目失败，请手动在环境变量中删除命令目录".into()
    }
}
