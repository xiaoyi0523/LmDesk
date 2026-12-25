//! lm-cli 集成测试：协议 v1、lease 落盘、日志脱敏、重复名候选、
//! 结构错误与退出码。假应用轮询 requests，按 cmd 返回预设响应。
//! 环境变量是进程级的，本文件只有一个测试函数串行跑。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm_cli::{cli_dir, data_dir, load_lease_in, log_path, request, run_with_prog};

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

struct FakeApp {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<serde_json::Value>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn start_fake_app(data: &PathBuf, replies: Arc<Mutex<HashMap<String, String>>>) -> FakeApp {
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (stop2, seen2) = (stop.clone(), seen.clone());
    let cli = data.join("cli");
    let handle = std::thread::spawn(move || {
        let mut done: HashSet<String> = HashSet::new();
        while !stop2.load(Ordering::Relaxed) {
            if let Ok(entries) = std::fs::read_dir(cli.join("requests")) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if !name.ends_with(".json") || done.contains(&name) {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                    done.insert(name);
                    let rid = v["request_id"].as_str().unwrap_or("").to_string();
                    let cmd = v["cmd"].as_str().unwrap_or("").to_string();
                    seen2.lock().unwrap().push(v);
                    let template = replies
                        .lock()
                        .unwrap()
                        .get(&cmd)
                        .cloned()
                        .unwrap_or_else(|| "{\"ok\":true,\"status\":\"delivered\"}".into());
                    let resp_dir = cli.join("responses");
                    let _ = std::fs::create_dir_all(&resp_dir);
                    let _ = std::fs::write(
                        resp_dir.join(format!("{rid}.json")),
                        template.replace("__RID__", &rid),
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(10));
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
fn cli_protocol_v1_paths() {
    let keys = ["LMDESK_DATA_DIR", "HOME", "USERPROFILE", "XDG_DATA_HOME", "APPDATA"];
    let saved: Vec<(&str, Option<std::ffi::OsString>)> =
        keys.iter().map(|k| (*k, std::env::var_os(k))).collect();
    for k in keys {
        std::env::remove_var(k);
    }

    // data_dir：显式优先；HOME 空 + XDG 有值走 XDG；全无 temp 兜底
    let explicit = tmpdir("explicit");
    std::env::set_var("LMDESK_DATA_DIR", &explicit);
    assert_eq!(data_dir(), explicit);
    assert_eq!(cli_dir(), explicit.join("cli"));
    assert_eq!(log_path(), explicit.join("cli").join("cli.log"));
    std::env::remove_var("LMDESK_DATA_DIR");
    std::env::set_var("HOME", "");
    let xdg = tmpdir("xdg");
    std::env::set_var("XDG_DATA_HOME", &xdg);
    assert_eq!(data_dir(), xdg.join("LmDesk"));
    std::env::remove_var("XDG_DATA_HOME");
    assert_eq!(data_dir(), std::env::temp_dir().join("LmDesk-unresolved-home"));

    let data = tmpdir("data");
    std::env::set_var("LMDESK_DATA_DIR", &data);
    std::fs::create_dir_all(data.join("cli")).unwrap();
    std::fs::write(data.join("cli").join("token"), "tok-123\n").unwrap();
    let replies = Arc::new(Mutex::new(HashMap::from([
        (
            "list".to_string(),
            r#"{"ok":true,"request_id":"__RID__","status":"delivered","data":{"items":[
                {"id":"db-1","name":"生产库","kind":"mysql","host":"db1","claimed":false},
                {"id":"db-2","name":"生产库","kind":"mysql","host":"db2","claimed":true},
                {"id":"ssh-1","name":"跳板机","kind":"ssh","host":"jump","claimed":false}]}}"#
                .to_string(),
        ),
        (
            "claim".to_string(),
            r#"{"ok":true,"request_id":"__RID__","status":"delivered","data":{"lease_id":"lease-1","expires_at":9999999999}}"#
                .to_string(),
        ),
        (
            "status".to_string(),
            r#"{"ok":true,"request_id":"__RID__","status":"delivered","data":{"version":"0.1.5","locked":true,"claim_enabled":true,"frontend_ready":true}}"#
                .to_string(),
        ),
    ])));
    let app = start_fake_app(&data, replies.clone());
    let run = |v: &[&str]| run_with_prog("myalias", &args(v));

    assert_eq!(run(&["list"]), 0);
    assert_eq!(run(&["list", "--json"]), 0);
    assert_eq!(run(&["status"]), 0);
    assert_eq!(run(&["status", "--json", "--timeout", "2"]), 0);
    assert_eq!(run(&["open", "生产库"]), 4); // 重复名拒绝，不猜目标
    assert_eq!(run(&["open", "--id", "db-2"]), 0);
    assert_eq!(run(&["claim", "跳板机"]), 0);
    assert_eq!(load_lease_in(&data.join("cli"), "ssh-1").as_deref(), Some("lease-1"));
    assert_eq!(run(&["send", "跳板机", "echo", "SYNTHETIC_SECRET_DO_NOT_USE", "extra"]), 0);
    assert_eq!(run(&["prefill", "--id", "ssh-1", "ls", "-la"]), 0);
    assert_eq!(run(&["release", "--id", "ssh-1"]), 0);
    assert_eq!(load_lease_in(&data.join("cli"), "ssh-1"), None);

    {
        let seen = app.seen.lock().unwrap();
        let p = &seen[0];
        assert_eq!(p["cmd"], "list");
        assert_eq!(p["v"], 1);
        assert_eq!(p["token"], "tok-123");
        assert!(p["request_id"].as_str().is_some());
        assert!(p["ts"].as_i64().unwrap() > 0);
        let prefill: Vec<_> = seen.iter().filter(|p| p["cmd"] == "prefill").collect();
        assert_eq!(prefill.len(), 2);
        assert_eq!(prefill[0]["arg"], "echo SYNTHETIC_SECRET_DO_NOT_USE extra");
        assert_eq!(prefill[0]["asset_id"], "ssh-1");
        assert_eq!(prefill[0]["lease_id"], "lease-1");
        assert_eq!(prefill[1]["arg"], "ls -la");
        let release = seen.iter().find(|p| p["cmd"] == "release").unwrap();
        assert_eq!(release["lease_id"], "lease-1");
    }
    let log = std::fs::read_to_string(log_path()).unwrap();
    assert!(!log.contains("SYNTHETIC_SECRET"), "{log}");
    assert!(log.contains("cmd=prefill"), "{log}");

    // list 缺 items：结构错误退出 3
    replies.lock().unwrap().insert(
        "list".into(),
        r#"{"ok":true,"request_id":"__RID__","status":"delivered","data":{}}"#.into(),
    );
    assert_eq!(run(&["list"]), 3);
    // 应用拒绝 / pending：退出 4，不假成功
    replies.lock().unwrap().insert(
        "status".into(),
        r#"{"ok":false,"request_id":"__RID__","status":"failed","error":"已禁用"}"#.into(),
    );
    assert_eq!(run(&["status"]), 4);
    replies.lock().unwrap().insert(
        "open".into(),
        r#"{"ok":true,"request_id":"__RID__","status":"pending","data":{}}"#.into(),
    );
    assert_eq!(run(&["open", "--id", "db-1"]), 4);
    // 用法错误：退出 2
    assert_eq!(run(&["list", "extra"]), 2);
    assert_eq!(run(&["send", "跳板机"]), 2);
    drop(app);

    // token 在但无人应答：超时未响应
    let err = request("status", None, Duration::from_millis(250)).unwrap_err();
    assert!(err.contains("未响应"), "{err}");
    // doctor 本地诊断
    let (report, _) = lm_cli::doctor();
    assert_eq!(report["protocol"], 1);
    assert!(report["checks"].as_array().unwrap().len() >= 5);

    for (k, v) in saved {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
}
