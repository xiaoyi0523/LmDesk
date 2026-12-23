//! lm-cli 全路径补充测试：data_dir 解析各分支、request 成功/拒绝/坏响应/
//! 超时/建目录失败、run() 各子命令成功与失败。环境变量是进程级的，
//! 本文件只有一个测试函数串行跑，避免并行改 env 互相污染；
//! 假应用用线程轮询 requests 目录并写 responses。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm_cli::{cli_dir, data_dir, log_path, request, run, HELP};

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "lm-cli-cov-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 假应用：按 kind 返回预设响应 JSON；记录收到的 payload。
struct FakeApp {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<serde_json::Value>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn start_fake_app(
    data: &PathBuf,
    replies: Arc<Mutex<std::collections::HashMap<String, String>>>,
) -> FakeApp {
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (stop2, seen2) = (stop.clone(), seen.clone());
    let cli = data.join("cli");
    let handle = std::thread::spawn(move || {
        let mut done: HashSet<String> = HashSet::new();
        while !stop2.load(Ordering::Relaxed) {
            let req_dir = cli.join("requests");
            if let Ok(entries) = std::fs::read_dir(&req_dir) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if !name.ends_with(".json") || done.contains(&name) {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                    done.insert(name);
                    let id = v["id"].as_str().unwrap_or("").to_string();
                    let kind = v["kind"].as_str().unwrap_or("").to_string();
                    seen2.lock().unwrap().push(v);
                    let resp = replies
                        .lock()
                        .unwrap()
                        .get(&kind)
                        .cloned()
                        .unwrap_or_else(|| "{\"ok\":true}".to_string());
                    let resp_dir = cli.join("responses");
                    let _ = std::fs::create_dir_all(&resp_dir);
                    let _ = std::fs::write(resp_dir.join(format!("{id}.json")), resp);
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    FakeApp { stop, seen, handle: Some(handle) }
}

impl Drop for FakeApp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn cli_all_paths() {
    let saved: Vec<(&str, Option<std::ffi::OsString>)> =
        ["LMDESK_DATA_DIR", "HOME", "USERPROFILE", "XDG_DATA_HOME", "APPDATA"]
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect();
    let clear = || {
        for k in ["LMDESK_DATA_DIR", "HOME", "USERPROFILE", "XDG_DATA_HOME", "APPDATA"] {
            std::env::remove_var(k);
        }
    };

    // ---- data_dir：LMDESK_DATA_DIR 优先，空值忽略 ----
    clear();
    let explicit = tmpdir("explicit");
    std::env::set_var("LMDESK_DATA_DIR", &explicit);
    assert_eq!(data_dir(), explicit);
    assert_eq!(cli_dir(), explicit.join("cli"));
    assert_eq!(log_path(), explicit.join("cli").join("cli.log"));
    std::env::set_var("LMDESK_DATA_DIR", "");
    // 空值 + 无 HOME/USERPROFILE -> temp 兜底
    assert_eq!(data_dir(), std::env::temp_dir().join("LmDesk-unresolved-home"));

    // ---- data_dir：自定义指针文件 ----
    clear();
    let home = tmpdir("home");
    let pointed = tmpdir("pointed");
    std::fs::create_dir_all(home.join(".lmdesk")).unwrap();
    std::fs::write(
        home.join(".lmdesk").join("data-dir.txt"),
        format!("  {}  \n", pointed.display()),
    )
    .unwrap();
    std::env::set_var("HOME", &home);
    assert_eq!(data_dir(), pointed);
    // 指针为空白 -> 走标准目录（XDG）
    std::fs::write(home.join(".lmdesk").join("data-dir.txt"), "  \n").unwrap();
    let xdg = tmpdir("xdg");
    std::env::set_var("XDG_DATA_HOME", &xdg);
    assert_eq!(data_dir(), xdg.join("LmDesk"));
    // 标准目录无 assets.db、旧目录有 -> 用旧目录
    std::fs::write(home.join(".lmdesk").join("assets.db"), b"x").unwrap();
    assert_eq!(data_dir(), home.join(".lmdesk"));
    // 标准目录也有 assets.db -> 用标准目录
    std::fs::create_dir_all(xdg.join("LmDesk")).unwrap();
    std::fs::write(xdg.join("LmDesk").join("assets.db"), b"x").unwrap();
    assert_eq!(data_dir(), xdg.join("LmDesk"));
    // 无 XDG -> ~/.local/share/LmDesk（旧目录有 db 时仍优先旧目录，
    // 删掉旧 db 后走默认标准目录）
    std::env::remove_var("XDG_DATA_HOME");
    assert_eq!(data_dir(), home.join(".lmdesk"));
    std::fs::remove_file(home.join(".lmdesk").join("assets.db")).unwrap();
    assert_eq!(data_dir(), home.join(".local").join("share").join("LmDesk"));
    // HOME 缺失时 USERPROFILE 兜底
    clear();
    std::env::set_var("USERPROFILE", &home);
    assert_eq!(data_dir(), home.join(".local").join("share").join("LmDesk"));

    // ---- request/run：假应用应答 ----
    clear();
    let data = tmpdir("data");
    std::env::set_var("LMDESK_DATA_DIR", &data);
    std::fs::create_dir_all(data.join("cli")).unwrap();
    std::fs::write(data.join("cli").join("token"), "tok-123\n").unwrap();
    let replies = Arc::new(Mutex::new(std::collections::HashMap::from([
        (
            "list".to_string(),
            "{\"ok\":true,\"items\":[{\"name\":\"生产库\",\"type\":\"mysql\",\"host\":\"db1\"},{}]}"
                .to_string(),
        ),
        ("open".to_string(), "{\"ok\":true,\"message\":\"已打开生产库\"}".to_string()),
        ("claim".to_string(), "{\"ok\":true}".to_string()),
        ("release".to_string(), "{\"ok\":true,\"message\":\"已释放\"}".to_string()),
        ("send".to_string(), "{\"ok\":true}".to_string()),
        ("status".to_string(), "{\"ok\":true}".to_string()),
    ])));
    let app = start_fake_app(&data, replies.clone());

    let v = request("list", None, Duration::from_secs(5)).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    // payload 带 token/pid/ts/kind/arg
    {
        let seen = app.seen.lock().unwrap();
        let p = &seen[0];
        assert_eq!(p["kind"], "list");
        assert_eq!(p["token"], "tok-123");
        assert!(p["pid"].as_u64().unwrap() > 0);
        assert!(p["ts"].as_i64().unwrap() > 0);
        assert!(p["arg"].is_null());
    }
    assert_eq!(run(&args(&["list"])), 0);
    assert_eq!(run(&args(&["open", "生产库"])), 0);
    assert_eq!(run(&args(&["claim", "生产库"])), 0); // 无 message 走默认文案
    assert_eq!(run(&args(&["release", "生产库"])), 0);
    assert_eq!(run(&args(&["send", "生产库", "select 1"])), 0);
    assert_eq!(run(&args(&["status"])), 0);
    // send 的 arg 是 "name\ntext"
    {
        let seen = app.seen.lock().unwrap();
        let send = seen.iter().find(|p| p["kind"] == "send").unwrap();
        assert_eq!(send["arg"], "生产库\nselect 1");
    }
    // list 空 items / 无 items 字段
    replies.lock().unwrap().insert("list".into(), "{\"ok\":true,\"items\":[]}".into());
    assert_eq!(run(&args(&["list"])), 0);
    replies.lock().unwrap().insert("list".into(), "{\"ok\":true}".into());
    assert_eq!(run(&args(&["list"])), 0);

    // ---- 应用拒绝：带 error / 不带 error ----
    replies
        .lock()
        .unwrap()
        .insert("open".into(), "{\"ok\":false,\"error\":\"连接不存在\"}".into());
    let err = request("open", Some("x"), Duration::from_secs(5)).unwrap_err();
    assert_eq!(err, "连接不存在");
    assert_eq!(run(&args(&["open", "x"])), 1);
    replies.lock().unwrap().insert("status".into(), "{\"ok\":false}".into());
    assert_eq!(request("status", None, Duration::from_secs(5)).unwrap_err(), "应用拒绝了该请求");
    assert_eq!(run(&args(&["status"])), 1);
    // 各命令失败分支
    for (kind, argv) in [
        ("list", vec!["list"]),
        ("send", vec!["send", "a", "b"]),
        ("claim", vec!["claim", "a"]),
    ] {
        replies
            .lock()
            .unwrap()
            .insert(kind.into(), "{\"ok\":false,\"error\":\"拒绝\"}".into());
        assert_eq!(run(&args(&argv)), 1, "{kind}");
    }
    // 坏 JSON 响应
    replies.lock().unwrap().insert("status".into(), "not-json{".into());
    let err = request("status", None, Duration::from_secs(5)).unwrap_err();
    assert!(err.contains("应用响应解析失败"), "{err}");
    drop(app);

    // ---- 无应用：超时并清理请求文件 ----
    let err = request("status", None, Duration::from_millis(250)).unwrap_err();
    assert!(err.contains("未响应"), "{err}");
    let leftovers: Vec<_> = std::fs::read_dir(data.join("cli").join("requests"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .collect();
    // 之前成功/失败的请求文件应用侧不删（由应用清理），超时那条应已被删：
    // 总数 = 之前发出的请求数（seen 已随 app drop，这里只断言不新增 tmp）
    assert!(leftovers.iter().all(|e| !e.file_name().to_string_lossy().contains(".tmp")));

    // ---- log-level 过滤：error 级别时 info 不落盘、error 落盘 ----
    let log = data.join("cli").join("cli.log");
    let _ = std::fs::remove_file(&log);
    std::fs::write(data.join("cli").join("log-level"), "error").unwrap();
    let _ = request("status", None, Duration::from_millis(150)); // info 级 request 日志被滤
    assert!(!log.exists() || std::fs::read_to_string(&log).unwrap().is_empty());
    // debug 级别 + 未知级别（按 info）都放行 info
    std::fs::write(data.join("cli").join("log-level"), "debug").unwrap();
    let _ = request("status", None, Duration::from_millis(150));
    assert!(std::fs::read_to_string(&log).unwrap().contains("request status"));
    std::fs::write(data.join("cli").join("log-level"), "bogus").unwrap();
    let _ = request("status", None, Duration::from_millis(150));
    std::fs::write(data.join("cli").join("log-level"), "warn").unwrap();
    let _ = request("status", None, Duration::from_millis(150));

    // ---- 建目录失败：data_dir 指向一个文件 ----
    let file = tmpdir("file").join("afile");
    std::fs::write(&file, b"x").unwrap();
    std::env::set_var("LMDESK_DATA_DIR", &file);
    let err = request("status", None, Duration::from_millis(100)).unwrap_err();
    assert!(err.contains("创建 CLI 目录失败"), "{err}");
    // requests 是文件、responses 可建：第二个 create_dir_all 失败分支
    let data2 = tmpdir("data2");
    std::fs::create_dir_all(data2.join("cli")).unwrap();
    std::fs::write(data2.join("cli").join("requests"), b"x").unwrap();
    std::env::set_var("LMDESK_DATA_DIR", &data2);
    let err = request("status", None, Duration::from_millis(100)).unwrap_err();
    assert!(err.contains("创建 CLI 目录失败"), "{err}");

    // ---- run() 用法分支（不依赖应用）----
    for argv in [
        vec![],
        vec!["help"],
        vec!["-h"],
        vec!["--help"],
        vec!["version"],
        vec!["-V"],
        vec!["--version"],
    ] {
        assert_eq!(run(&args(&argv)), 0, "{argv:?}");
    }
    assert!(HELP.contains("lmdesk list"));
    for argv in [
        vec!["open"],
        vec!["open", "  "],
        vec!["claim"],
        vec!["release", ""],
        vec!["send"],
        vec!["send", "only-name"],
        vec!["send", " ", "text"],
        vec!["unknown-cmd"],
    ] {
        assert_eq!(run(&args(&argv)), 2, "{argv:?}");
    }

    // 恢复环境
    clear();
    for (k, v) in saved {
        if let Some(v) = v {
            std::env::set_var(k, v);
        }
    }
    for d in [explicit, home, pointed, xdg, data, data2] {
        let _ = std::fs::remove_dir_all(d);
    }
}
