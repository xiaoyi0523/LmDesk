//! Worker 文件契约读写：数据目录解析（与 GUI 同口径）、grants/published/
//! revoked 读取、results/outbox 追加、心跳与单实例锁、学习租约文件。
//!
//! 契约（数据目录下 `worker/`）：grants/<task_id>.json、
//! published/<task_id>.json、revoked.json 由 GUI 写；heartbeat.json、
//! results.jsonl、outbox.jsonl、learn-status.json 由 Worker 写。

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lm_core::worker_unattended::{parse_revoked_ids, Grant, LearnLease, PublishedVersion};
use serde_json::{json, Value};

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// 数据目录解析，与 GUI `lmdesk_home()` 同口径：
/// LMDESK_DATA_DIR > ~/.lmdesk/data-dir.txt 指针 > 平台标准目录
/// （已有连接库或旧目录无连接库时）> 旧目录 ~/.lmdesk。
pub fn resolve_data_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(d) = explicit { return d.to_path_buf(); }
    if let Some(d) = std::env::var_os("LMDESK_DATA_DIR").map(PathBuf::from) {
        if !d.as_os_str().is_empty() { return d; }
    }
    let legacy = home_dir().map(|h| h.join(".lmdesk"));
    if let Some(leg) = &legacy {
        if let Ok(text) = std::fs::read_to_string(leg.join("data-dir.txt")) {
            let p = PathBuf::from(text.trim());
            if !p.as_os_str().is_empty() { return p; }
        }
    }
    let standard = platform_data_dir();
    match (standard, legacy) {
        (Some(std_dir), Some(leg)) => {
            if std_dir.join("assets.db").exists() || !leg.join("assets.db").exists() { std_dir } else { leg }
        }
        (Some(std_dir), None) => std_dir,
        (None, Some(leg)) => leg,
        (None, None) => std::env::temp_dir().join("LmDesk-unresolved-home"),
    }
}

fn platform_data_dir() -> Option<PathBuf> {
    let home = home_dir();
    match std::env::consts::OS {
        "windows" => std::env::var_os("APPDATA").map(PathBuf::from).map(|a| a.join("LmDesk"))
            .or_else(|| home.map(|h| h.join("AppData").join("Roaming").join("LmDesk"))),
        "macos" => home.map(|h| h.join("Library").join("Application Support").join("LmDesk")),
        _ => std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
            .map(|x| x.join("LmDesk"))
            .or_else(|| home.map(|h| h.join(".local").join("share").join("LmDesk"))),
    }
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub worker_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: PathBuf) -> Self {
        let worker_dir = data_dir.join("worker");
        Self { data_dir, worker_dir }
    }
    pub fn grants_dir(&self) -> PathBuf { self.worker_dir.join("grants") }
    pub fn published_dir(&self) -> PathBuf { self.worker_dir.join("published") }
    pub fn revoked_file(&self) -> PathBuf { self.worker_dir.join("revoked.json") }
    pub fn heartbeat_file(&self) -> PathBuf { self.worker_dir.join("heartbeat.json") }
    pub fn results_file(&self) -> PathBuf { self.worker_dir.join("results.jsonl") }
    pub fn outbox_file(&self) -> PathBuf { self.worker_dir.join("outbox.jsonl") }
    pub fn learn_status_file(&self) -> PathBuf { self.worker_dir.join("learn-status.json") }
    pub fn learn_lease_file(&self) -> PathBuf { self.worker_dir.join("learn-lease.json") }
    pub fn lock_file(&self) -> PathBuf { self.worker_dir.join("worker.lock") }
    pub fn feed_db(&self) -> PathBuf { self.data_dir.join("feed.db") }
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.grants_dir())?;
        std::fs::create_dir_all(self.published_dir())
    }
}

/// 读目录下全部 *.json 并反序列化；坏文件跳过并收集错误说明（不静默吞）。
fn read_json_dir<T: serde::de::DeserializeOwned>(dir: &Path) -> (Vec<T>, Vec<String>) {
    let mut out = Vec::new();
    let mut errs = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return (out, errs) };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false)).collect();
    files.sort();
    for f in files {
        match std::fs::read_to_string(&f) {
            Ok(text) => match serde_json::from_str::<T>(&text) {
                Ok(v) => out.push(v),
                Err(e) => errs.push(format!("{} 解析失败：{e}", f.display())),
            },
            Err(e) => errs.push(format!("{} 读取失败：{e}", f.display())),
        }
    }
    (out, errs)
}

pub fn load_published(paths: &Paths) -> (Vec<PublishedVersion>, Vec<String>) {
    read_json_dir(&paths.published_dir())
}

pub fn load_grants(paths: &Paths) -> (Vec<Grant>, Vec<String>) {
    read_json_dir(&paths.grants_dir())
}

pub fn load_revoked(paths: &Paths) -> BTreeSet<String> {
    std::fs::read_to_string(paths.revoked_file())
        .map(|t| parse_revoked_ids(&t)).unwrap_or_default()
}

/// 追加一行 JSON（results/outbox）。单行写 + flush，崩溃最多丢最后一行。
pub fn append_jsonl(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(value).unwrap_or_else(|_| "{}".into()))?;
    f.flush()
}

pub fn read_jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    text.lines().filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// occurrence 防重：results 里是否已有同 task + 同 slot 的记录。
pub fn slot_already_recorded(results: &[Value], task_id: &str, slot_ms: i64) -> bool {
    results.iter().any(|r| {
        r.get("task_id").and_then(Value::as_str) == Some(task_id)
            && r.get("slot_ms").and_then(Value::as_i64) == Some(slot_ms)
    })
}

pub fn write_json_atomic(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(value).unwrap_or_default())?;
    std::fs::rename(&tmp, path)
}

pub fn read_json_file(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// 写心跳：pid + 启动/心跳时刻 + 模式。GUI 据新鲜度判 Worker 在线，
/// 也据此让位调度（Worker 在跑时 GUI 只展示不派发）。
pub fn write_heartbeat(paths: &Paths, mode: &str, started_at_ms: i64) -> std::io::Result<()> {
    let now = now_ms();
    let iso = chrono::DateTime::from_timestamp_millis(now)
        .map(|d| d.to_rfc3339()).unwrap_or_default();
    write_json_atomic(&paths.heartbeat_file(), &json!({
        "worker_id": format!("lm-worker-{}", std::process::id()),
        "pid": std::process::id(),
        "mode": mode,
        "version": env!("CARGO_PKG_VERSION"),
        "started_at_ms": started_at_ms,
        "heartbeat_at_ms": now,
        "heartbeat_at": iso,
    }))
}

pub fn heartbeat_age_ms(paths: &Paths, now: i64) -> Option<i64> {
    read_json_file(&paths.heartbeat_file())?
        .get("heartbeat_at_ms").and_then(Value::as_i64).map(|t| now - t)
}

/// 单实例锁：锁文件记 pid + 获取时刻。已有锁且心跳新鲜（<30 秒）
/// 且 pid 不是自己 → 拒绝启动；心跳过期视为崩溃残留，接管。
/// 返回 Err(说明) 表示已有 Worker 在跑。
pub fn acquire_lock(paths: &Paths, mode: &str) -> Result<(), String> {
    paths.ensure_dirs().map_err(|e| e.to_string())?;
    let me = std::process::id();
    if let Some(lock) = read_json_file(&paths.lock_file()) {
        let pid = lock.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
        let fresh = heartbeat_age_ms(paths, now_ms()).map(|a| a < 30_000).unwrap_or(false);
        if pid != 0 && pid != me && fresh && pid_alive(pid) {
            return Err(format!("已有 lm-worker 在运行（pid {pid}），本进程退出"));
        }
    }
    write_json_atomic(&paths.lock_file(), &json!({
        "pid": me, "mode": mode, "acquired_at_ms": now_ms(),
    })).map_err(|e| e.to_string())
}

pub fn release_lock(paths: &Paths) {
    if let Some(lock) = read_json_file(&paths.lock_file()) {
        if lock.get("pid").and_then(Value::as_u64) == Some(std::process::id() as u64) {
            let _ = std::fs::remove_file(paths.lock_file());
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    { Path::new(&format!("/proc/{pid}")).exists() }
    #[cfg(not(target_os = "linux"))]
    { let _ = pid; true } // 非 Linux 靠心跳新鲜度判定，不假装探活
}

pub fn load_learn_lease(paths: &Paths) -> Option<LearnLease> {
    std::fs::read_to_string(paths.learn_lease_file()).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

pub fn save_learn_lease(paths: &Paths, lease: &LearnLease) -> std::io::Result<()> {
    write_json_atomic(&paths.learn_lease_file(),
        &serde_json::to_value(lease).unwrap_or(Value::Null))
}
