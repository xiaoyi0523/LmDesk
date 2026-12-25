//! lm-worker：LmDesk 无人值守 Worker 独立二进制。
//!
//! 子命令：
//! - `daemon` 常驻：每 5 秒 tick 按 interval_secs 到期执行已授权/C 档
//!   任务，每 5 分钟跑一轮后台学习，心跳写 worker/heartbeat.json；
//! - `run --once [--force]` 跑一轮到期任务后退出（系统调度冷启动形态）；
//! - `status` 打印 Worker/任务/最近结果状态（JSON）；
//! - `learn --once` 跑一轮后台学习后退出。
//!
//! 通用参数：`--data-dir <路径>`（缺省按 GUI 同口径解析数据目录）。
//! 安全口径：只跑已授权或无密钥（C 档）任务，未授权跳过并记录；
//! 不解锁连接库、不持有主密码。

mod actions;
mod learn;
mod runner;
mod store;

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use store::{heartbeat_age_ms, now_ms, read_json_file, read_jsonl, Paths};

fn print_help() {
    println!("lm-worker {} — LmDesk 无人值守 Worker", env!("CARGO_PKG_VERSION"));
    println!("用法：");
    println!("  lm-worker daemon [--data-dir <路径>]        常驻运行（5 秒 tick + 5 分钟学习）");
    println!("  lm-worker run --once [--force] [--data-dir <路径>]  跑一轮到期任务后退出（--force 忽略到期重跑，once 与禁用任务除外）");
    println!("  lm-worker status [--data-dir <路径>]        打印状态 JSON");
    println!("  lm-worker learn --once [--data-dir <路径>]  跑一轮后台学习后退出");
}

struct Args {
    command: String,
    data_dir: Option<PathBuf>,
    force: bool,
}

fn parse_args() -> Result<Args, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut command = String::new();
    let mut data_dir = None;
    let mut force = false;
    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--data-dir" => {
                i += 1;
                data_dir = Some(PathBuf::from(
                    raw.get(i).ok_or("--data-dir 缺路径参数")?));
            }
            "--force" => force = true,
            "--once" => {}
            "--help" | "-h" | "help" => command = "help".into(),
            "--version" | "-V" => command = "version".into(),
            other if !other.starts_with('-') && command.is_empty() => {
                command = other.to_string();
            }
            other => return Err(format!("未知参数：{other}")),
        }
        i += 1;
    }
    if command.is_empty() { command = "help".into(); }
    Ok(Args { command, data_dir, force })
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            print_help();
            std::process::exit(2);
        }
    };
    let paths = Paths::new(store::resolve_data_dir(args.data_dir.as_deref()));
    let code = match args.command.as_str() {
        "help" => { print_help(); 0 }
        "version" => { println!("lm-worker {}", env!("CARGO_PKG_VERSION")); 0 }
        "daemon" => cmd_daemon(&paths),
        "run" => cmd_run_once(&paths, args.force),
        "status" => cmd_status(&paths),
        "learn" => cmd_learn_once(&paths),
        other => {
            eprintln!("未知子命令：{other}");
            print_help();
            2
        }
    };
    std::process::exit(code);
}

fn owner() -> String {
    "lm-worker".to_string()
}

/// 心跳独立线程：长任务执行期间主循环阻塞，心跳仍每 5 秒更新，
/// 单实例锁与 GUI 让位判定不会把忙碌的 Worker 误判为挂死。
fn spawn_heartbeat(paths: &Paths, mode: &'static str, started: i64) {
    let paths = paths.clone();
    std::thread::spawn(move || loop {
        let _ = store::write_heartbeat(&paths, mode, started);
        std::thread::sleep(Duration::from_secs(5));
    });
}

fn cmd_daemon(paths: &Paths) -> i32 {
    if let Err(e) = store::acquire_lock(paths, "daemon") {
        eprintln!("{e}");
        return 1;
    }
    let started = now_ms();
    spawn_heartbeat(paths, "daemon", started);
    println!("lm-worker daemon 已启动（pid {}，数据目录 {}）",
        std::process::id(), paths.data_dir.display());
    let mut last_learn_ms = 0i64;
    loop {
        let summary = runner::run_due(paths, false);
        for e in &summary.errors {
            eprintln!("[lm-worker] {e}");
        }
        if summary.ran > 0 || summary.unauthorized > 0 {
            println!("[lm-worker] 本轮执行 {} 个、未授权跳过 {} 个、禁用 {} 个，{}",
                summary.ran, summary.unauthorized, summary.disabled,
                summary.recap.summary_line());
        }
        let now = now_ms();
        if now - last_learn_ms >= learn::LEARN_INTERVAL_MS {
            last_learn_ms = now;
            let outcome = learn::learn_once(paths, &owner());
            println!("[lm-worker] 学习一轮：{}",
                outcome.status.get("lease").and_then(Value::as_str).unwrap_or(""));
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn cmd_run_once(paths: &Paths, force: bool) -> i32 {
    if let Err(e) = store::acquire_lock(paths, "oneshot") {
        eprintln!("{e}");
        return 1;
    }
    let started = now_ms();
    spawn_heartbeat(paths, "oneshot", started);
    let summary = runner::run_due(paths, force);
    let _ = store::write_heartbeat(paths, "oneshot", started);
    store::release_lock(paths);
    for e in &summary.errors {
        eprintln!("[lm-worker] {e}");
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "ran": summary.ran,
        "unauthorized": summary.unauthorized,
        "not_due": summary.not_due,
        "disabled": summary.disabled,
        "recap": serde_json::to_value(summary.recap).unwrap_or(Value::Null),
        "errors": summary.errors,
    })).unwrap_or_default());
    if summary.recap.failed > 0 { 1 } else { 0 }
}

fn cmd_learn_once(paths: &Paths) -> i32 {
    if let Err(e) = paths.ensure_dirs() {
        eprintln!("创建 worker 目录失败：{e}");
        return 1;
    }
    let outcome = learn::learn_once(paths, &owner());
    println!("{}", serde_json::to_string_pretty(&outcome.status).unwrap_or_default());
    0
}

fn cmd_status(paths: &Paths) -> i32 {
    let now = now_ms();
    let (published, pub_errs) = store::load_published(paths);
    let (grants, grant_errs) = store::load_grants(paths);
    let revoked = store::load_revoked(paths);
    let results = read_jsonl(&paths.results_file());
    let outbox = read_jsonl(&paths.outbox_file());
    let heartbeat = read_json_file(&paths.heartbeat_file());
    let age = heartbeat_age_ms(paths, now);
    let tasks: Vec<Value> = published.iter().map(|t| {
        let grant = grants.iter().find(|g| g.task_id == t.task_id);
        let decision = lm_core::worker_unattended::authorize_task(grant, t, &revoked, now);
        let (authorized, via, reason) = match &decision {
            lm_core::worker_unattended::AuthDecision::Granted => (true, "grant", Value::Null),
            lm_core::worker_unattended::AuthDecision::Secretless => (true, "secretless", Value::Null),
            lm_core::worker_unattended::AuthDecision::Unauthorized(r) => {
                (false, "none", json!(r.reason()))
            }
        };
        let last = results.iter().rev()
            .find(|r| r.get("task_id").and_then(Value::as_str) == Some(t.task_id.as_str()));
        json!({
            "task_id": t.task_id, "version": t.version,
            "content_hash": t.content_hash,
            "interval_secs": lm_core::worker_unattended::definition_interval_secs(&t.definition),
            "enabled": lm_core::worker_due::definition_enabled(&t.definition),
            "credential_actions":
                lm_core::worker_due::credential_actions(&t.definition),
            "authorized": authorized, "authorized_via": via, "reason": reason,
            "last_status": last.and_then(|r| r.get("status")).cloned().unwrap_or(Value::Null),
            "last_slot_ms": last.and_then(|r| r.get("slot_ms")).cloned().unwrap_or(Value::Null),
        })
    }).collect();
    let status = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": paths.data_dir.display().to_string(),
        "worker_dir": paths.worker_dir.display().to_string(),
        "heartbeat": heartbeat,
        "heartbeat_age_ms": age,
        "online": age.map(|a| a < 30_000).unwrap_or(false),
        "tasks": tasks,
        "results_count": results.len(),
        "outbox_count": outbox.len(),
        "learn_status": read_json_file(&paths.learn_status_file()),
        "errors": pub_errs.into_iter().chain(grant_errs).collect::<Vec<_>>(),
    });
    println!("{}", serde_json::to_string_pretty(&status).unwrap_or_default());
    0
}
