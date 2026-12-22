//! LmDesk CLI 本体：`lmdesk list|open <连接名>|claim <连接名>|status|version`。
//! 与桌面应用通过 ~/.lmdesk/cli/ 下请求/响应文件通信（应用侧轮询处理），
//! 不直接读加密连接库、不接触任何密码。认领（claim）需应用设置允许。
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 数据目录解析与桌面端 settings_backend::lmdesk_home 同口径：
/// LMDESK_DATA_DIR > 自定义指针 > 平台标准目录 > 旧 ~/.lmdesk。
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LMDESK_DATA_DIR").map(PathBuf::from) {
        if !dir.as_os_str().is_empty() {
            return dir;
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(home) = &home {
        let legacy = home.join(".lmdesk");
        if let Ok(text) = std::fs::read_to_string(legacy.join("data-dir.txt")) {
            let path = PathBuf::from(text.trim());
            if !path.as_os_str().is_empty() {
                return path;
            }
        }
        let standard = match std::env::consts::OS {
            "windows" => std::env::var_os("APPDATA")
                .map(|a| PathBuf::from(a).join("LmDesk"))
                .unwrap_or_else(|| home.join("AppData").join("Roaming").join("LmDesk")),
            "macos" => home.join("Library").join("Application Support").join("LmDesk"),
            _ => std::env::var_os("XDG_DATA_HOME")
                .map(|x| PathBuf::from(x).join("LmDesk"))
                .unwrap_or_else(|| home.join(".local").join("share").join("LmDesk")),
        };
        if standard.join("assets.db").exists() || !legacy.join("assets.db").exists() {
            return standard;
        }
        return legacy;
    }
    std::env::temp_dir().join("LmDesk-unresolved-home")
}

pub fn cli_dir() -> PathBuf {
    data_dir().join("cli")
}
pub fn log_path() -> PathBuf {
    cli_dir().join("cli.log")
}
fn log_line(level: &str, msg: &str) {
    let configured = std::fs::read_to_string(cli_dir().join("log-level"))
        .unwrap_or_else(|_| "info".into());
    let rank = |l: &str| match l.trim() {
        "debug" => 0,
        "info" => 1,
        "warn" => 2,
        "error" => 3,
        _ => 1,
    };
    if rank(level) < rank(&configured) {
        return;
    }
    let _ = std::fs::create_dir_all(cli_dir());
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(
            f,
            "{} [{}] {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            level,
            msg
        );
    }
}

/// 向运行中的应用发请求并等响应（默认 8 秒）。应用未运行/未解锁时超时报错。
pub fn request(kind: &str, arg: Option<&str>, timeout: Duration) -> Result<Value, String> {
    let dir = cli_dir();
    let req_dir = dir.join("requests");
    let resp_dir = dir.join("responses");
    std::fs::create_dir_all(&req_dir).map_err(|e| format!("创建 CLI 目录失败：{e}"))?;
    std::fs::create_dir_all(&resp_dir).map_err(|e| format!("创建 CLI 目录失败：{e}"))?;
    let id = uuid::Uuid::new_v4().to_string();
    // 鉴权令牌：应用启动时生成存 cli/token（0600），无令牌请求会被拒绝
    let token = std::fs::read_to_string(dir.join("token"))
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let payload = json!({ "id": id, "kind": kind, "arg": arg, "token": token,
        "pid": std::process::id(),
        "ts": chrono::Local::now().timestamp() });
    let tmp = req_dir.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, payload.to_string()).map_err(|e| format!("写入请求失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::set_permissions(&req_dir, std::fs::Permissions::from_mode(0o700));
    }
    std::fs::rename(&tmp, req_dir.join(format!("{id}.json")))
        .map_err(|e| format!("提交请求失败：{e}"))?;
    log_line("info", &format!("request {kind} {}", arg.unwrap_or("")));
    let resp_path = resp_dir.join(format!("{id}.json"));
    let start = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(&resp_path) {
            let _ = std::fs::remove_file(&resp_path);
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("应用响应解析失败：{e}"))?;
            if v.get("ok").and_then(|b| b.as_bool()) == Some(true) {
                return Ok(v);
            }
            return Err(v
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("应用拒绝了该请求")
                .to_string());
        }
        if start.elapsed() > timeout {
            let _ = std::fs::remove_file(req_dir.join(format!("{id}.json")));
            return Err("LmDesk 应用未响应：请先打开 LmDesk 并解锁连接库，再重试".into());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

pub const HELP: &str = "LmDesk CLI\n用法：\n  lmdesk list              列出连接（名称/类型/主机）\n  lmdesk open <连接名>     在应用中打开连接\n  lmdesk claim <连接名>    认领连接会话（需在设置中允许；认领后应用内标签只读镜像，输入走 send）\n  lmdesk send <连接名> <文本>  向已认领会话发送输入（文本后自动回车）\n  lmdesk release <连接名>  释放认领，应用恢复控制\n  lmdesk status            查看应用与 CLI 状态\n  lmdesk version           版本\n  lmdesk help              帮助\n退出码：0 成功，1 应用拒绝/未响应，2 用法错误\n";

/// CLI 入口：args 为子命令及参数。返回进程退出码。
pub fn run(args: &[String]) -> i32 {
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    let arg = args.get(1).map(|s| s.as_str());
    let timeout = Duration::from_secs(8);
    match cmd {
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            0
        }
        "version" | "-V" | "--version" => {
            println!("lmdesk {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "list" => match request("list", None, timeout) {
            Ok(v) => {
                if let Some(items) = v.get("items").and_then(|i| i.as_array()) {
                    if items.is_empty() {
                        println!("（暂无连接）");
                    }
                    for it in items {
                        println!(
                            "{}\t{}\t{}",
                            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                            it.get("type").and_then(|x| x.as_str()).unwrap_or(""),
                            it.get("host").and_then(|x| x.as_str()).unwrap_or("")
                        );
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("{e}");
                log_line("error", &e);
                1
            }
        },
        "send" => {
            let (Some(name), Some(text)) = (arg.filter(|s| !s.trim().is_empty()), args.get(2)) else {
                eprintln!("用法：lmdesk send <连接名> <文本>");
                return 2;
            };
            match request("send", Some(&format!("{name}\n{text}")), timeout) {
                Ok(v) => {
                    println!("{}", v.get("message").and_then(|m| m.as_str()).unwrap_or("已发送"));
                    0
                }
                Err(e) => { eprintln!("{e}"); log_line("error", &e); 1 }
            }
        }
        "open" | "claim" | "release" => {
            let Some(name) = arg.filter(|s| !s.trim().is_empty()) else {
                eprintln!("用法：lmdesk {cmd} <连接名>");
                return 2;
            };
            match request(cmd, Some(name), timeout) {
                Ok(v) => {
                    println!(
                        "{}",
                        v.get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("已打开")
                    );
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    log_line("error", &e);
                    1
                }
            }
        }
        "status" => match request("status", None, timeout) {
            Ok(v) => {
                println!(
                    "{}",
                    v.get("message").and_then(|m| m.as_str()).unwrap_or("运行中")
                );
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        other => {
            eprintln!("未知命令：{other}\n{HELP}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn help_and_version() {
        assert_eq!(run(&["help".into()]), 0);
        assert_eq!(run(&["version".into()]), 0);
        assert_eq!(run(&["nope".into()]), 2);
        assert_eq!(run(&["open".into()]), 2);
    }
    #[test]
    fn request_timeout_without_app() {
        // 指向临时 HOME，避免污染真实目录
        let dir = std::env::temp_dir().join(format!("lm-cli-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("HOME", &dir);
        let err = request("status", None, Duration::from_millis(300)).unwrap_err();
        assert!(err.contains("未响应"), "{err}");
    }
}
