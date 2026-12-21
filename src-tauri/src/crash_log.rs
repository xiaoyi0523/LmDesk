//! 崩溃日志：Rust panic hook + 前端错误收集，本地落盘，不自动上传。
//!
//! 日志写到应用数据目录 `~/.lmdesk/logs/crash-*.log`（与连接库同目录），
//! 写盘前脱敏（密码/令牌/密钥/Bearer/URL 凭据/PEM 等），轮转保留最近
//! [`MAX_LOG_FILES`] 份，单份截断 [`MAX_LOG_BYTES`]。用户在设置页主动
//! 查看/复制/导出/清空；任何路径都不会联网上报。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::Serialize;

pub const MAX_LOG_FILES: usize = 20;
pub const MAX_LOG_BYTES: usize = 256 * 1024;
const REDACTED: &str = "***已脱敏***";

/// 应用数据目录（与 store_path 同源：~/.lmdesk；Windows 回退 USERPROFILE）。
pub fn data_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".lmdesk")
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

// ---------------- 脱敏 ----------------

/// 敏感键名片段（小写匹配）：`key=value` / `key: value` / `"key": "value"`
/// 形式的值整体替换。覆盖密码、令牌、密钥、Authorization 等。
const SENSITIVE_KEYS: &[&str] = &[
    "password", "passwd", "pwd", "passphrase",
    "token", "secret", "api_key", "apikey", "api-key",
    "access_key", "secret_key", "private_key", "privatekey",
    "authorization", "auth_token", "refresh_token", "access_token",
    "session_key", "cookie", "credential", "master_password",
    "tauri_signing_private_key", "signing_key",
];

fn is_value_char(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '"' | '\'' | ',' | ';' | '}' | ']' | ')' | '&')
}

/// 脱敏一段文本。纯函数，便于单测；宁可多脱不可漏脱。
pub fn redact(input: &str) -> String {
    let mut s = redact_pem(input);
    s = redact_bearer(&s);
    s = redact_url_credentials(&s);
    s = redact_known_tokens(&s);
    s = redact_key_values(&s);
    s
}

/// -----BEGIN ... PRIVATE KEY----- ... -----END ...----- 整块替换。
fn redact_pem(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let Some(begin) = rest.find("-----BEGIN") else {
            out.push_str(rest);
            return out;
        };
        // 只处理私钥块，证书等公开块保留（跳过开头的 ----- 再找头部结尾）
        let header_end = rest[begin + 10..]
            .find("-----")
            .map(|i| begin + 10 + i + 5);
        let is_private = header_end
            .map(|e| rest[begin..e].to_uppercase().contains("PRIVATE KEY"))
            .unwrap_or(false);
        if !is_private {
            out.push_str(&rest[..begin + 10]);
            rest = &rest[begin + 10..];
            continue;
        }
        out.push_str(&rest[..begin]);
        out.push_str(REDACTED);
        match rest[begin..].find("-----END") {
            Some(end_rel) => {
                let after = begin + end_rel;
                match rest[after + 10..].find("-----") {
                    Some(close_rel) => rest = &rest[after + 10 + close_rel + 5..],
                    None => return out,
                }
            }
            None => return out,
        }
    }
}

/// `Bearer <token>` 替换 token 部分。
fn redact_bearer(input: &str) -> String {
    let lower = input.to_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    while let Some(rel) = lower[idx..].find("bearer ") {
        let start = idx + rel + "bearer ".len();
        out.push_str(&input[idx..start]);
        let tail = &input[start..];
        let token_len: usize = tail
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~' | '+' | '/' | '='))
            .map(|c| c.len_utf8())
            .sum();
        if token_len >= 8 {
            out.push_str(REDACTED);
            idx = start + token_len;
        } else {
            idx = start;
        }
    }
    out.push_str(&input[idx..]);
    out
}

/// `scheme://user:pass@host` 替换 user:pass 部分。
fn redact_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let Some(scheme_end) = rest.find("://") else {
            out.push_str(rest);
            return out;
        };
        let after = &rest[scheme_end + 3..];
        // authority 到第一个 / ? # 或空白为止
        let auth_len = after
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(after.len());
        let authority = &after[..auth_len];
        match authority.rfind('@') {
            Some(at) if authority[..at].contains(':') => {
                out.push_str(&rest[..scheme_end + 3]);
                out.push_str(REDACTED);
                out.push('@');
                rest = &after[at + 1..];
            }
            _ => {
                out.push_str(&rest[..scheme_end + 3]);
                rest = after;
            }
        }
    }
}

/// 已知令牌前缀：GitHub / OpenAI 风格 / AWS AccessKeyId 等。
fn redact_known_tokens(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_",
        "sk-proj-", "sk-ant-", "sk-", "xoxb-", "xoxp-", "AKIA", "ASIA",
    ];
    let mut s = input.to_string();
    for prefix in PREFIXES {
        let mut out = String::with_capacity(s.len());
        let mut rest = s.as_str();
        while let Some(pos) = rest.find(prefix) {
            // sk- 太泛：要求后面至少 16 位令牌字符才脱，避免误伤普通文本
            let tail = &rest[pos + prefix.len()..];
            let token_len: usize = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .map(|c| c.len_utf8())
                .sum();
            let min = if *prefix == "sk-" { 16 } else { 8 };
            if token_len < min {
                out.push_str(&rest[..pos + prefix.len()]);
                rest = &rest[pos + prefix.len()..];
                continue;
            }
            out.push_str(&rest[..pos]);
            out.push_str(REDACTED);
            rest = &tail[token_len..];
        }
        out.push_str(rest);
        s = out;
    }
    s
}

/// `key=value` / `key: value` / `"key": "value"`：键名含敏感片段时脱值。
fn redact_key_values(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut i = 0usize; // chars 下标
    let mut copied = 0usize; // 已复制到的字节位置
    while i < chars.len() {
        // 找一段键名字符 [A-Za-z0-9_.-]
        let start = i;
        while i < chars.len() {
            let c = chars[i].1;
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                i += 1;
            } else {
                break;
            }
        }
        if i == start {
            i += 1;
            continue;
        }
        let key_start_byte = chars[start].0;
        let key_end_byte = if i < chars.len() { chars[i].0 } else { input.len() };
        let key = &input[key_start_byte..key_end_byte];
        let key_lower = key.to_lowercase();
        if !SENSITIVE_KEYS.iter().any(|k| key_lower.contains(k)) {
            continue;
        }
        // 键后允许引号/空白，再跟 = 或 :
        let mut j = i;
        while j < chars.len() && matches!(chars[j].1, '"' | '\'' | ' ' | '\t') {
            j += 1;
        }
        if j >= chars.len() || !matches!(chars[j].1, '=' | ':') {
            continue;
        }
        j += 1;
        while j < chars.len() && matches!(chars[j].1, ' ' | '\t') {
            j += 1;
        }
        // 值：可选引号包裹，否则到分隔符为止
        let (value_start, value_end, next_i) = if j < chars.len()
            && matches!(chars[j].1, '"' | '\'')
        {
            let quote = chars[j].1;
            let vs = j + 1;
            let mut k = vs;
            while k < chars.len() && chars[k].1 != quote && chars[k].1 != '\n' {
                k += 1;
            }
            let vs_byte = if vs < chars.len() { chars[vs].0 } else { input.len() };
            let ve_byte = if k < chars.len() { chars[k].0 } else { input.len() };
            (vs_byte, ve_byte, k)
        } else {
            let mut k = j;
            while k < chars.len() && is_value_char(chars[k].1) {
                k += 1;
            }
            let vs_byte = if j < chars.len() { chars[j].0 } else { input.len() };
            let ve_byte = if k < chars.len() { chars[k].0 } else { input.len() };
            (vs_byte, ve_byte, k)
        };
        if value_end <= value_start {
            continue;
        }
        out.push_str(&input[copied..value_start]);
        out.push_str(REDACTED);
        copied = value_end;
        i = next_i;
    }
    out.push_str(&input[copied..]);
    out
}

// ---------------- 落盘 / 轮转 ----------------

static SEQ: AtomicU64 = AtomicU64::new(0);

fn now_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    crate::timestamp_stamp(secs)
}

fn truncate_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…（日志过长已截断，原始 {} 字节）\n", &s[..end], s.len())
}

/// 写一份崩溃日志到指定目录（脱敏+截断+轮转），返回文件名。
pub fn write_log_in(dir: &Path, source: &str, body: &str) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建日志目录失败：{e}"))?;
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let name = format!(
        "crash-{}-{}-{:03}.log",
        now_stamp(),
        std::process::id(),
        seq % 1000
    );
    let header = format!(
        "LmDesk 崩溃日志\n来源：{source}\n版本：{}\n系统：{} / {}\n时间（UTC）：{}\n----\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        now_stamp(),
    );
    let content = truncate_bytes(&format!("{header}{}", redact(body)), MAX_LOG_BYTES);
    std::fs::write(dir.join(&name), content).map_err(|e| format!("写崩溃日志失败：{e}"))?;
    rotate_in(dir, MAX_LOG_FILES);
    Ok(name)
}

pub fn write_log(source: &str, body: &str) -> Result<String, String> {
    write_log_in(&log_dir(), source, body)
}

/// 只保留最近 keep 份 crash-*.log（按文件名时间戳排序，旧的删除）。
pub fn rotate_in(dir: &Path, keep: usize) {
    let mut names = list_names_in(dir);
    if names.len() <= keep {
        return;
    }
    names.sort(); // 文件名含时间戳，字典序即时间序
    let remove_count = names.len() - keep;
    for name in names.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

fn is_crash_log_name(name: &str) -> bool {
    name.starts_with("crash-")
        && name.ends_with(".log")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name.len() > "crash-.log".len()
}

fn list_names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_crash_log_name(n))
        .collect()
}

#[derive(Serialize)]
pub struct CrashLogInfo {
    pub name: String,
    pub size: u64,
    /// 修改时间 Unix 秒（取不到为 0）
    pub modified: u64,
}

pub fn list_in(dir: &Path) -> Vec<CrashLogInfo> {
    let mut out: Vec<CrashLogInfo> = list_names_in(dir)
        .into_iter()
        .map(|name| {
            let meta = std::fs::metadata(dir.join(&name)).ok();
            CrashLogInfo {
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                modified: meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                name,
            }
        })
        .collect();
    out.sort_by(|a, b| b.name.cmp(&a.name)); // 新的在前
    out
}

pub fn read_in(dir: &Path, name: &str) -> Result<String, String> {
    if !is_crash_log_name(name) {
        return Err("日志文件名不合法".into());
    }
    std::fs::read_to_string(dir.join(name)).map_err(|e| format!("读取崩溃日志失败：{e}"))
}

/// 导出：name 给定导单份，None 导全部（合并）。写到 dest，返回字节数。
/// dest 扩展名限 .log/.txt，父目录须存在——路径由用户经保存对话框选定。
pub fn export_in(dir: &Path, name: Option<&str>, dest: &Path) -> Result<u64, String> {
    let ext_ok = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt"))
        .unwrap_or(false);
    if !ext_ok {
        return Err("导出文件扩展名须为 .log 或 .txt".into());
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err("导出目录不存在".into());
        }
    }
    let content = match name {
        Some(n) => read_in(dir, n)?,
        None => {
            let mut parts = Vec::new();
            for info in list_in(dir).into_iter().rev() {
                if let Ok(text) = read_in(dir, &info.name) {
                    parts.push(format!("===== {} =====\n{}", info.name, text));
                }
            }
            if parts.is_empty() {
                return Err("暂无崩溃日志可导出".into());
            }
            parts.join("\n")
        }
    };
    std::fs::write(dest, &content).map_err(|e| format!("导出崩溃日志失败：{e}"))?;
    Ok(content.len() as u64)
}

pub fn clear_in(dir: &Path) -> Result<usize, String> {
    let mut removed = 0usize;
    for name in list_names_in(dir) {
        std::fs::remove_file(dir.join(&name))
            .map_err(|e| format!("删除崩溃日志失败：{e}"))?;
        removed += 1;
    }
    Ok(removed)
}

// ---------------- panic hook ----------------

static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// 安装 panic hook：panic 时把信息+回溯脱敏落盘，再走原 hook 输出。
/// 只装一次；落盘失败静默（崩溃路径不能再 panic）。
pub fn install_panic_hook() {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "（非字符串 panic payload）".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "未知位置".into());
        let thread = std::thread::current()
            .name()
            .unwrap_or("未命名线程")
            .to_string();
        let backtrace = std::backtrace::Backtrace::force_capture();
        let body = format!(
            "Rust panic\n线程：{thread}\n位置：{location}\n信息：{payload}\n回溯：\n{backtrace}\n"
        );
        let _ = write_log("rust-panic", &body);
        previous(info);
    }));
}

// ---------------- Tauri 命令 ----------------

#[tauri::command]
pub(crate) fn crash_log_list() -> Vec<CrashLogInfo> {
    list_in(&log_dir())
}

#[tauri::command]
pub(crate) fn crash_log_read(name: String) -> Result<String, String> {
    read_in(&log_dir(), &name)
}

#[tauri::command]
pub(crate) fn crash_log_export(name: Option<String>, dest: String) -> Result<u64, String> {
    export_in(&log_dir(), name.as_deref(), Path::new(&dest))
}

#[tauri::command]
pub(crate) fn crash_log_clear() -> Result<usize, String> {
    clear_in(&log_dir())
}

/// 前端 error / unhandledrejection / Vue errorHandler 上报入口。
/// 只落本地盘，不联网；内容写盘前统一脱敏。
#[tauri::command]
pub(crate) fn crash_log_report_frontend(
    kind: String,
    message: String,
    stack: Option<String>,
    url: Option<String>,
) -> Result<String, String> {
    let kind: String = kind.chars().take(64).collect();
    let body = format!(
        "前端错误\n类型：{kind}\n信息：{message}\n页面：{}\n堆栈：\n{}\n",
        url.unwrap_or_default(),
        stack.unwrap_or_default()
    );
    write_log("frontend", &body)
}
