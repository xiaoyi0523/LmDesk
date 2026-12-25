//! LmDesk CLI 本体：`lmdesk list|open|claim|prefill|release|status|doctor|version`。
//! 与桌面应用通过数据目录 cli/ 下请求/响应文件通信（应用侧轮询处理），
//! 不直接读加密连接库、不接触任何密码。认领（claim）需应用设置允许。
//!
//! IPC 协议 v1：请求 `{cmd,arg,asset_id,lease_id,request_id,ts,token,v:1}`，
//! 响应 `{ok,request_id,status:"delivered|pending|failed",data?,error?}`。
//! 日志只记 request_id、命令类别、目标 id、耗时与结果码，绝不记
//! send/prefill 文本或任何参数原文（审计 C05）。
mod args;
mod doctor;

pub use args::{help_text, parse_args, subcommand_help, Parsed, HELP};
use args::{usage_err, COMMANDS};
pub use doctor::doctor;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: u64 = 1;
/// 退出码：0 成功，2 用法错误，3 连接失败（未运行/token 失效/目录不对/
/// 无响应/协议结构错误），4 被应用拒绝（含 pending 未送达）。
pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_CONNECTION: i32 = 3;
pub const EXIT_REJECTED: i32 = 4;

const LOG_MAX_BYTES: u64 = 1024 * 1024;
const DEFAULT_TIMEOUT_SECS: f64 = 8.0;
const STATUS_TIMEOUT_SECS: f64 = 3.0;

// ---------- 数据目录解析（与设置端 settings_backend 同口径，审计 C11） ----------

fn non_empty_env(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// 用户主目录：HOME 优先（空值视为未设置），Windows 回退 USERPROFILE。
pub fn home_dir() -> Option<PathBuf> {
    non_empty_env("HOME").or_else(|| non_empty_env("USERPROFILE"))
}

/// 平台标准数据目录（纯函数，三平台口径可单测）：
/// Windows %APPDATA%\LmDesk（无 APPDATA 时 USERPROFILE\AppData\Roaming）、
/// macOS ~/Library/Application Support/LmDesk、Linux $XDG_DATA_HOME/LmDesk
/// 或 ~/.local/share/LmDesk。HOME 与 XDG/APPDATA 均缺失时返回 None，
/// 不拼相对路径冒充。
pub fn platform_data_dir_from(
    os: &str,
    home: Option<&Path>,
    appdata: Option<&Path>,
    xdg_data: Option<&Path>,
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

/// 数据目录解析：LMDESK_DATA_DIR > 自定义指针 > 平台标准目录 > 旧 ~/.lmdesk。
/// 返回 (目录, 来源说明)，doctor 用来源说明定位「目录不对」。
pub fn data_dir_with_source() -> (PathBuf, &'static str) {
    if let Some(dir) = non_empty_env("LMDESK_DATA_DIR") {
        return (dir, "环境变量 LMDESK_DATA_DIR");
    }
    let home = home_dir();
    let legacy = home.as_ref().map(|h| h.join(".lmdesk"));
    if let Some(legacy) = &legacy {
        if let Ok(text) = std::fs::read_to_string(legacy.join("data-dir.txt")) {
            let path = PathBuf::from(text.trim());
            if !path.as_os_str().is_empty() {
                return (path, "自定义数据目录指针 data-dir.txt");
            }
        }
    }
    let standard = platform_data_dir_from(
        std::env::consts::OS,
        home.as_deref(),
        non_empty_env("APPDATA").as_deref(),
        non_empty_env("XDG_DATA_HOME").as_deref(),
    );
    match (standard, legacy) {
        (Some(std_dir), Some(leg)) => {
            if std_dir.join("assets.db").exists() || !leg.join("assets.db").exists() {
                (std_dir, "平台标准数据目录")
            } else {
                (leg, "旧版数据目录 ~/.lmdesk")
            }
        }
        (Some(std_dir), None) => (std_dir, "平台标准数据目录"),
        (None, Some(leg)) => (leg, "旧版数据目录 ~/.lmdesk"),
        (None, None) => (
            std::env::temp_dir().join("LmDesk-unresolved-home"),
            "无法解析主目录（HOME/USERPROFILE 均未设置）",
        ),
    }
}

pub fn data_dir() -> PathBuf {
    data_dir_with_source().0
}
pub fn cli_dir() -> PathBuf {
    data_dir().join("cli")
}
pub fn log_path() -> PathBuf {
    cli_dir().join("cli.log")
}

// ---------- 日志（C05 脱敏 + 轮转 + 0600） ----------

/// 错误信息脱敏：截断并抹掉 token/password/secret 等键值与长随机串，
/// 避免后端错误原文把敏感内容带进终端与日志。
pub fn sanitize_error(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len().min(320));
    let mut redact_next = false;
    for token in msg.split_whitespace() {
        if redact_next {
            redact_next = false;
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str("***");
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let sensitive_key = ["token", "password", "passwd", "secret", "authorization"]
            .iter()
            .any(|k| lower.starts_with(k));
        let long_random = token.len() >= 32
            && token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | '='));
        if !out.is_empty() {
            out.push(' ');
        }
        if sensitive_key {
            match token.find(['=', ':']) {
                Some(i) => {
                    out.push_str(&token[..=i]);
                    out.push_str("***");
                    // `password: value` 形式：值在下一个词，一并抹掉
                    redact_next = i + 1 == token.len();
                }
                None => {
                    out.push_str("***");
                    redact_next = true;
                }
            }
        } else if long_random {
            out.push_str("***");
        } else {
            out.push_str(token);
        }
        if out.len() > 300 {
            break;
        }
    }
    if out.chars().count() > 300 {
        out = out.chars().take(300).collect::<String>() + "…";
    }
    out
}

fn log_level_rank(l: &str) -> u8 {
    match l.trim() {
        "debug" => 0,
        "warn" => 2,
        "error" => 3,
        _ => 1, // info 与未知级别
    }
}

#[cfg(unix)]
fn chmod_600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}
#[cfg(not(unix))]
fn chmod_600(_path: &Path) {}

/// 写一行脱敏日志：只含时间、级别、request_id、命令类别、目标 id、
/// 耗时与结果码。超 1MB 滚动保留 1 份（cli.log.1），文件权限 0600。
fn write_log(
    dir: &Path,
    level: &str,
    request_id: &str,
    cmd: &str,
    target_id: Option<&str>,
    elapsed_ms: u128,
    result: &str,
) {
    let configured =
        std::fs::read_to_string(dir.join("log-level")).unwrap_or_else(|_| "info".into());
    if log_level_rank(level) < log_level_rank(&configured) {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("cli.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > LOG_MAX_BYTES {
            let rotated = dir.join("cli.log.1");
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(&path, &rotated);
            chmod_600(&rotated);
        }
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        chmod_600(&path);
        let _ = writeln!(
            f,
            "{} [{}] request_id={} cmd={} target={} elapsed_ms={} result={}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            level,
            request_id,
            cmd,
            target_id.unwrap_or("-"),
            elapsed_ms,
            result
        );
    }
}

// ---------- lease 文件（claim 后落盘，send/release 自动带上） ----------

fn lease_file_name(asset_id: &str) -> String {
    let mut name = String::new();
    for b in asset_id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            name.push(b as char);
        } else {
            name.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{name}.json")
}

pub fn lease_path_in(dir: &Path, asset_id: &str) -> PathBuf {
    dir.join("leases").join(lease_file_name(asset_id))
}

/// 保存 lease 到 cli/leases/<asset_id>.json（0600，原子写）。
pub fn save_lease_in(
    dir: &Path,
    asset_id: &str,
    lease_id: &str,
    expires_at: Option<&Value>,
) -> Result<PathBuf, String> {
    let path = lease_path_in(dir, asset_id);
    let parent = path.parent().expect("lease path has parent");
    std::fs::create_dir_all(parent).map_err(|e| format!("创建 lease 目录失败：{e}"))?;
    let body = json!({
        "asset_id": asset_id,
        "lease_id": lease_id,
        "expires_at": expires_at.cloned().unwrap_or(Value::Null),
    });
    let tmp = parent.join(format!(".{}.tmp", lease_file_name(asset_id)));
    std::fs::write(&tmp, body.to_string()).map_err(|e| format!("写入 lease 失败：{e}"))?;
    chmod_600(&tmp);
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存 lease 失败：{e}"))?;
    chmod_600(&path);
    Ok(path)
}

/// 读取已保存的 lease_id；文件不存在/损坏/asset_id 不符时返回 None。
pub fn load_lease_in(dir: &Path, asset_id: &str) -> Option<String> {
    let text = std::fs::read_to_string(lease_path_in(dir, asset_id)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    if v.get("asset_id").and_then(|a| a.as_str()) != Some(asset_id) {
        return None;
    }
    v.get("lease_id")
        .and_then(|l| l.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn delete_lease_in(dir: &Path, asset_id: &str) {
    let _ = std::fs::remove_file(lease_path_in(dir, asset_id));
}

// ---------- IPC 请求 ----------

#[derive(Debug, Clone)]
pub struct CliError {
    pub exit: i32,
    /// 分类：usage / not_running / token / no_response / protocol / rejected / pending
    pub category: &'static str,
    pub message: String,
}

impl CliError {
    fn new(exit: i32, category: &'static str, message: impl Into<String>) -> Self {
        CliError {
            exit,
            category,
            message: sanitize_error(&message.into()),
        }
    }
    fn connection(category: &'static str, message: impl Into<String>) -> Self {
        Self::new(EXIT_CONNECTION, category, message)
    }
    fn rejected(message: impl Into<String>) -> Self {
        Self::new(EXIT_REJECTED, "rejected", message)
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

/// 向运行中的应用发协议 v1 请求并等响应。失败按类别区分：
/// token 缺失（应用未运行或数据目录不对，立即返回）、无响应（超时）、
/// 协议结构错误、应用拒绝、pending 未送达。
pub fn request_full(
    cmd: &str,
    arg: Option<&str>,
    asset_id: Option<&str>,
    lease_id: Option<&str>,
    timeout: Duration,
) -> Result<Value, CliError> {
    let dir = cli_dir();
    let start = Instant::now();
    let request_id = uuid::Uuid::new_v4().to_string();
    let finish = |result: Result<Value, CliError>| -> Result<Value, CliError> {
        let (level, code) = match &result {
            Ok(_) => ("info", "ok".to_string()),
            Err(e) => ("error", e.category.to_string()),
        };
        write_log(
            &dir,
            level,
            &request_id,
            cmd,
            asset_id,
            start.elapsed().as_millis(),
            &code,
        );
        result
    };

    let token = std::fs::read_to_string(dir.join("token"))
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    if token.is_empty() {
        return finish(Err(CliError::connection(
            "token",
            format!(
                "未找到 CLI 令牌（{}）：应用未运行，或数据目录解析不对。\
                 先打开 LmDesk，再用 doctor 子命令离线诊断",
                dir.join("token").display()
            ),
        )));
    }
    let req_dir = dir.join("requests");
    let resp_dir = dir.join("responses");
    for d in [&req_dir, &resp_dir] {
        if let Err(e) = std::fs::create_dir_all(d) {
            return finish(Err(CliError::connection(
                "io",
                format!("创建 CLI 目录失败：{e}"),
            )));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&req_dir, std::fs::Permissions::from_mode(0o700));
    }
    let payload = json!({
        "cmd": cmd,
        "arg": arg,
        "asset_id": asset_id,
        "lease_id": lease_id,
        "request_id": request_id,
        "ts": chrono::Local::now().timestamp(),
        "token": token,
        "v": PROTOCOL_VERSION,
    });
    let tmp = req_dir.join(format!("{request_id}.json.tmp"));
    if let Err(e) = std::fs::write(&tmp, payload.to_string()) {
        return finish(Err(CliError::connection(
            "io",
            format!("写入请求失败：{e}"),
        )));
    }
    chmod_600(&tmp);
    if let Err(e) = std::fs::rename(&tmp, req_dir.join(format!("{request_id}.json"))) {
        return finish(Err(CliError::connection(
            "io",
            format!("提交请求失败：{e}"),
        )));
    }
    let resp_path = resp_dir.join(format!("{request_id}.json"));
    loop {
        if let Ok(text) = std::fs::read_to_string(&resp_path) {
            let _ = std::fs::remove_file(&resp_path);
            let v: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => {
                    return finish(Err(CliError::connection(
                        "protocol",
                        format!("应用响应解析失败：{e}"),
                    )))
                }
            };
            if let Some(rid) = v.get("request_id").and_then(|r| r.as_str()) {
                if rid != request_id {
                    return finish(Err(CliError::connection(
                        "protocol",
                        "应用响应 request_id 与请求不匹配",
                    )));
                }
            }
            return finish(match v.get("ok").and_then(|b| b.as_bool()) {
                Some(true) => match v.get("status").and_then(|s| s.as_str()) {
                    Some("pending") => Err(CliError::new(
                        EXIT_REJECTED,
                        "pending",
                        v.get("data")
                            .and_then(|d| d.get("message"))
                            .and_then(|m| m.as_str())
                            .unwrap_or("请求已被接收但尚未送达（pending），请确认应用窗口与终端就绪后重试"),
                    )),
                    Some("failed") => Err(CliError::rejected(
                        v.get("error")
                            .and_then(|e| e.as_str())
                            .unwrap_or("应用处理失败"),
                    )),
                    _ => Ok(v),
                },
                Some(false) => Err(CliError::rejected(
                    v.get("error")
                        .and_then(|e| e.as_str())
                        .unwrap_or("应用拒绝了该请求"),
                )),
                None => Err(CliError::connection(
                    "protocol",
                    "应用响应结构错误：缺少 ok 字段",
                )),
            });
        }
        if start.elapsed() > timeout {
            let _ = std::fs::remove_file(req_dir.join(format!("{request_id}.json")));
            let hint = if cmd == "status" {
                "status 不需要解锁连接库；请确认 LmDesk 正在运行，或用 doctor 离线诊断"
            } else {
                "请确认 LmDesk 正在运行且窗口已就绪，或用 doctor 离线诊断"
            };
            return finish(Err(CliError::connection(
                "no_response",
                format!(
                    "LmDesk 应用未响应（{} 秒无回执）：{hint}",
                    timeout.as_secs_f64()
                ),
            )));
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// 兼容旧签名：kind 即 cmd，arg 原样传递，错误只回文案。
pub fn request(kind: &str, arg: Option<&str>, timeout: Duration) -> Result<Value, String> {
    request_full(kind, arg, None, None, timeout).map_err(|e| e.message)
}

// ---------- 命令执行 ----------

fn timeout_of(p: &Parsed) -> Duration {
    p.timeout.unwrap_or_else(|| {
        Duration::from_secs_f64(if p.cmd == "status" {
            STATUS_TIMEOUT_SECS
        } else {
            DEFAULT_TIMEOUT_SECS
        })
    })
}

fn fail(err: &CliError, json_out: bool, prog: &str, cmd: &str) -> i32 {
    if json_out {
        eprintln!(
            "{}",
            json!({"ok": false, "category": err.category, "error": err.message})
        );
    } else {
        eprintln!("{}", err.message);
        if err.exit == EXIT_USAGE && !cmd.is_empty() {
            eprint!("{}", subcommand_help(prog, cmd));
        }
    }
    err.exit
}

fn data_of(v: &Value) -> Value {
    v.get("data").cloned().unwrap_or_else(|| v.clone())
}

fn message_of(v: &Value, fallback: &str) -> String {
    v.get("data")
        .and_then(|d| d.get("message"))
        .and_then(|m| m.as_str())
        .or_else(|| v.get("message").and_then(|m| m.as_str()))
        .unwrap_or(fallback)
        .to_string()
}

/// list 响应取 items；协议 ok 但缺 items 是结构错误（C12）。
fn items_of(v: &Value) -> Result<Vec<Value>, CliError> {
    v.get("data")
        .and_then(|d| d.get("items"))
        .or_else(|| v.get("items"))
        .and_then(|i| i.as_array())
        .cloned()
        .ok_or_else(|| {
            CliError::connection("protocol", "应用响应结构错误：list 缺少 items 数组")
        })
}

/// 按名精确解析 asset_id（经 list）；同名列候选 id 报错，绝不猜。
fn resolve_target(p: &Parsed, name: Option<&str>) -> Result<String, CliError> {
    if let Some(id) = &p.id {
        return Ok(id.clone());
    }
    let name = name.unwrap_or_default();
    let v = request_full("list", None, None, None, timeout_of(p))?;
    let items = items_of(&v)?;
    let matches: Vec<&Value> = items
        .iter()
        .filter(|it| it.get("name").and_then(|n| n.as_str()) == Some(name))
        .collect();
    match matches.len() {
        0 => Err(CliError::rejected(format!(
            "连接「{name}」不存在，用 list 查看可用连接"
        ))),
        1 => matches[0]
            .get("id")
            .and_then(|i| i.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                CliError::connection("protocol", "应用响应结构错误：list 条目缺少 id")
            }),
        _ => {
            let candidates: Vec<String> = matches
                .iter()
                .map(|it| {
                    format!(
                        "{}（{}）",
                        it.get("id").and_then(|i| i.as_str()).unwrap_or("?"),
                        it.get("host").and_then(|h| h.as_str()).unwrap_or("")
                    )
                })
                .collect();
            Err(CliError::rejected(format!(
                "连接名「{name}」重复，候选 ID：{}；请用 --id 精确指定",
                candidates.join("、")
            )))
        }
    }
}

fn print_success(p: &Parsed, v: &Value, fallback_msg: &str) {
    if p.json {
        println!(
            "{}",
            json!({"ok": true, "status": v.get("status").cloned().unwrap_or(json!("delivered")),
                   "request_id": v.get("request_id").cloned().unwrap_or(Value::Null),
                   "data": data_of(v)})
        );
    } else {
        println!("{}", message_of(v, fallback_msg));
    }
}

/// CLI 入口：prog 为 argv0 实际别名，args 为子命令及参数。返回退出码。
pub fn run_with_prog(prog: &str, args: &[String]) -> i32 {
    let prog = if prog.trim().is_empty() { "lmdesk" } else { prog };
    let p = match parse_args(args) {
        Ok(p) => p,
        Err(e) => {
            let cmd = args
                .iter()
                .find(|a| COMMANDS.contains(&a.as_str()))
                .cloned()
                .unwrap_or_default();
            let json_out = args.iter().any(|a| a == "--json");
            return fail(&e, json_out, prog, &cmd);
        }
    };
    if let Some(help_for) = &p.help_for {
        if help_for.is_empty() {
            print!("{}", help_text(prog));
        } else {
            print!("{}", subcommand_help(prog, help_for));
        }
        return EXIT_OK;
    }
    match p.cmd.as_str() {
        "help" => {
            match p.positional.first() {
                Some(cmd) => print!("{}", subcommand_help(prog, cmd)),
                None => print!("{}", help_text(prog)),
            }
            EXIT_OK
        }
        "version" => {
            if p.json {
                println!(
                    "{}",
                    json!({"ok": true, "version": env!("CARGO_PKG_VERSION"),
                           "protocol": PROTOCOL_VERSION})
                );
            } else {
                println!("{prog} {}", env!("CARGO_PKG_VERSION"));
            }
            EXIT_OK
        }
        "doctor" => {
            let (report, all_ok) = doctor();
            if p.json {
                println!("{report}");
            } else {
                if let Some(checks) = report["checks"].as_array() {
                    for c in checks {
                        println!(
                            "{} {}：{}",
                            if c["ok"].as_bool() == Some(true) { "✓" } else { "✗" },
                            c["name"].as_str().unwrap_or(""),
                            c["detail"].as_str().unwrap_or("")
                        );
                    }
                }
            }
            if all_ok {
                EXIT_OK
            } else {
                EXIT_CONNECTION
            }
        }
        "list" => match request_full("list", None, None, None, timeout_of(&p)) {
            Ok(v) => match items_of(&v) {
                Ok(items) => {
                    if p.json {
                        println!(
                            "{}",
                            json!({"ok": true, "status": "delivered",
                                   "request_id": v.get("request_id").cloned().unwrap_or(Value::Null),
                                   "data": {"items": items}})
                        );
                    } else if items.is_empty() {
                        println!("（暂无连接）");
                    } else {
                        println!("ID\t名称\t类型\t主机\t已认领");
                        for it in &items {
                            println!(
                                "{}\t{}\t{}\t{}\t{}",
                                it.get("id").and_then(|x| x.as_str()).unwrap_or(""),
                                it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                                it.get("kind")
                                    .or_else(|| it.get("type"))
                                    .and_then(|x| x.as_str())
                                    .unwrap_or(""),
                                it.get("host").and_then(|x| x.as_str()).unwrap_or(""),
                                if it.get("claimed").and_then(|x| x.as_bool()) == Some(true) {
                                    "是"
                                } else {
                                    "否"
                                }
                            );
                        }
                    }
                    EXIT_OK
                }
                Err(e) => fail(&e, p.json, prog, &p.cmd),
            },
            Err(e) => fail(&e, p.json, prog, &p.cmd),
        },
        "status" => match request_full("status", None, None, None, timeout_of(&p)) {
            Ok(v) => {
                let data = data_of(&v);
                if data.get("version").is_none() && v.get("data").is_none() {
                    return fail(
                        &CliError::connection(
                            "protocol",
                            "应用响应结构错误：status 缺少 data",
                        ),
                        p.json,
                        prog,
                        &p.cmd,
                    );
                }
                if p.json {
                    print_success(&p, &v, "");
                } else {
                    let yn = |b: Option<bool>| match b {
                        Some(true) => "是",
                        Some(false) => "否",
                        None => "未知",
                    };
                    println!(
                        "版本：{}\n连接库锁定：{}\n允许 CLI 认领：{}\n前端就绪：{}",
                        data.get("version").and_then(|x| x.as_str()).unwrap_or("未知"),
                        yn(data.get("locked").and_then(|x| x.as_bool())),
                        yn(data.get("claim_enabled").and_then(|x| x.as_bool())),
                        yn(data.get("frontend_ready").and_then(|x| x.as_bool()))
                    );
                }
                EXIT_OK
            }
            Err(e) => fail(&e, p.json, prog, &p.cmd),
        },
        "open" | "claim" | "release" => {
            let name = p.positional.first().map(|s| s.as_str());
            let asset_id = match resolve_target(&p, name) {
                Ok(id) => id,
                Err(e) => return fail(&e, p.json, prog, &p.cmd),
            };
            let lease = if p.cmd == "release" {
                load_lease_in(&cli_dir(), &asset_id)
            } else {
                None
            };
            match request_full(
                &p.cmd,
                name,
                Some(&asset_id),
                lease.as_deref(),
                timeout_of(&p),
            ) {
                Ok(v) => {
                    if p.cmd == "claim" {
                        let data = data_of(&v);
                        let Some(lease_id) =
                            data.get("lease_id").and_then(|l| l.as_str())
                        else {
                            return fail(
                                &CliError::connection(
                                    "protocol",
                                    "应用响应结构错误：claim 缺少 lease_id",
                                ),
                                p.json,
                                prog,
                                &p.cmd,
                            );
                        };
                        if let Err(e) = save_lease_in(
                            &cli_dir(),
                            &asset_id,
                            lease_id,
                            data.get("expires_at"),
                        ) {
                            return fail(
                                &CliError::connection("io", e),
                                p.json,
                                prog,
                                &p.cmd,
                            );
                        }
                    }
                    if p.cmd == "release" {
                        delete_lease_in(&cli_dir(), &asset_id);
                    }
                    let fallback = match p.cmd.as_str() {
                        "open" => "已打开",
                        "claim" => "已认领",
                        _ => "已释放",
                    };
                    print_success(&p, &v, fallback);
                    EXIT_OK
                }
                Err(e) => fail(&e, p.json, prog, &p.cmd),
            }
        }
        "send" | "prefill" => {
            let (name, words): (Option<&str>, &[String]) = if p.id.is_some() {
                (None, &p.positional)
            } else {
                (
                    p.positional.first().map(|s| s.as_str()),
                    &p.positional[1.min(p.positional.len())..],
                )
            };
            let text = if p.stdin {
                use std::io::Read;
                let mut buf = String::new();
                if std::io::stdin().read_to_string(&mut buf).is_err() {
                    return fail(
                        &usage_err("读取标准输入失败"),
                        p.json,
                        prog,
                        &p.cmd,
                    );
                }
                buf.trim_end_matches(['\n', '\r']).to_string()
            } else {
                words.join(" ")
            };
            if text.is_empty() {
                return fail(
                    &usage_err("要预填的文本为空"),
                    p.json,
                    prog,
                    &p.cmd,
                );
            }
            let asset_id = match resolve_target(&p, name) {
                Ok(id) => id,
                Err(e) => return fail(&e, p.json, prog, &p.cmd),
            };
            let lease = load_lease_in(&cli_dir(), &asset_id);
            // 协议命令统一 prefill：只填入终端不回车（send 为兼容别名）
            match request_full(
                "prefill",
                Some(&text),
                Some(&asset_id),
                lease.as_deref(),
                timeout_of(&p),
            ) {
                Ok(v) => {
                    print_success(&p, &v, "已预填（未回车，请在应用内核对后回车）");
                    EXIT_OK
                }
                Err(e) => fail(&e, p.json, prog, &p.cmd),
            }
        }
        _ => unreachable!(),
    }
}

/// CLI 入口（args 不含 argv0；别名取自当前进程 argv0 的文件名）。
pub fn run(args: &[String]) -> i32 {
    let prog = std::env::args()
        .next()
        .map(|a| {
            Path::new(&a)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(a)
        })
        .map(|n| n.strip_suffix(".exe").map(str::to_string).unwrap_or(n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "lmdesk".into());
    run_with_prog(&prog, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn help_and_version() {
        assert_eq!(run_with_prog("myalias", &args(&["help"])), 0);
        assert_eq!(run_with_prog("myalias", &args(&["version"])), 0);
        assert_eq!(run_with_prog("myalias", &args(&["nope"])), EXIT_USAGE);
        assert_eq!(run_with_prog("myalias", &args(&["open"])), EXIT_USAGE);
        assert!(help_text("myalias").contains("myalias prefill"));
        assert!(!help_text("myalias").contains("lmdesk prefill"));
        assert!(subcommand_help("myalias", "send").contains("不自动回车"));
    }

    #[test]
    fn parse_strict() {
        // send 多词全部拼接（positional 保留全部词）
        let p = parse_args(&args(&["send", "ssh-1", "echo", "hello", "world"])).unwrap();
        assert_eq!(p.positional, args(&["ssh-1", "echo", "hello", "world"]));
        // --id + 文本
        let p = parse_args(&args(&["prefill", "--id", "a1", "ls", "-la"])).unwrap();
        assert_eq!(p.id.as_deref(), Some("a1"));
        assert_eq!(p.positional, args(&["ls", "-la"]));
        // 多余/缺失/未知一律用法错误
        for bad in [
            vec!["list", "extra"],
            vec!["open", "a", "b"],
            vec!["open", "--id", "a1", "name"],
            vec!["send", "ssh-1"],
            vec!["send", "ssh-1", "--stdin", "text"],
            vec!["status", "--bogus"],
            vec!["status", "--timeout"],
            vec!["status", "--timeout", "abc"],
            vec!["status", "--timeout", "-1"],
            vec!["list", "--id", "a1"],
            vec!["claim"],
        ] {
            assert_eq!(
                parse_args(&args(&bad)).unwrap_err().exit,
                EXIT_USAGE,
                "{bad:?}"
            );
        }
        let p = parse_args(&args(&["status", "--json", "--timeout=1.5"])).unwrap();
        assert!(p.json);
        assert_eq!(p.timeout, Some(Duration::from_secs_f64(1.5)));
        let p = parse_args(&args(&["send", "--help"])).unwrap();
        assert_eq!(p.help_for.as_deref(), Some("send"));
    }

    #[test]
    fn log_never_contains_text_and_rotates() {
        let dir = std::env::temp_dir().join(format!("lm-cli-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        write_log(&dir, "info", "req-1", "prefill", Some("asset-9"), 12, "ok");
        let text = std::fs::read_to_string(dir.join("cli.log")).unwrap();
        assert!(text.contains("request_id=req-1"));
        assert!(text.contains("cmd=prefill"));
        assert!(text.contains("target=asset-9"));
        assert!(!text.contains("SYNTHETIC_SECRET"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("cli.log"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        // 超 1MB 滚动保留 1 份
        std::fs::write(dir.join("cli.log"), vec![b'x'; (LOG_MAX_BYTES + 1) as usize]).unwrap();
        write_log(&dir, "info", "req-2", "list", None, 1, "ok");
        assert!(dir.join("cli.log.1").exists());
        assert!(std::fs::metadata(dir.join("cli.log")).unwrap().len() < 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_redacts() {
        let s = sanitize_error("failed token=abc123 password: hunter2 ok");
        assert!(!s.contains("abc123"), "{s}");
        assert!(!s.contains("hunter2"), "{s}");
    }

    #[test]
    fn lease_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lm-cli-lease-{}", uuid::Uuid::new_v4()));
        save_lease_in(&dir, "asset/1", "lease-xyz", Some(&json!(123))).unwrap();
        assert_eq!(load_lease_in(&dir, "asset/1").as_deref(), Some("lease-xyz"));
        assert_eq!(load_lease_in(&dir, "other"), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(lease_path_in(&dir, "asset/1"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        delete_lease_in(&dir, "asset/1");
        assert_eq!(load_lease_in(&dir, "asset/1"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn platform_dir_branches() {
        let home = Path::new("/home/u");
        // XDG 无 HOME 仍可解析；两者皆无返回 None 不拼相对路径
        assert_eq!(
            platform_data_dir_from("linux", None, None, Some(Path::new("/xdg"))),
            Some(PathBuf::from("/xdg/LmDesk"))
        );
        assert_eq!(platform_data_dir_from("linux", None, None, None), None);
        assert_eq!(
            platform_data_dir_from("windows", None, Some(Path::new("C:/Roaming")), None),
            Some(PathBuf::from("C:/Roaming/LmDesk"))
        );
        assert_eq!(platform_data_dir_from("windows", None, None, None), None);
        assert_eq!(
            platform_data_dir_from("macos", Some(home), None, None),
            Some(PathBuf::from("/home/u/Library/Application Support/LmDesk"))
        );
    }

    #[test]
    fn request_without_token_fails_fast() {
        let dir = std::env::temp_dir().join(format!("lm-cli-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("LMDESK_DATA_DIR", &dir);
        let err = request_full("status", None, None, None, Duration::from_secs(3)).unwrap_err();
        assert_eq!(err.exit, EXIT_CONNECTION);
        assert_eq!(err.category, "token");
        assert!(!err.message.contains("解锁连接库，再重试"), "{}", err.message);
        std::env::remove_var("LMDESK_DATA_DIR");
    }
}
