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

/// 追加一行 JSON（results/outbox）。单行写 + flush + sync，
/// claim 记录必须在执行前真落盘，崩溃后靠它防重跑。
pub fn append_jsonl(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(value).unwrap_or_else(|_| "{}".into()))?;
    f.flush()?;
    f.sync_data()
}

pub fn read_jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    text.lines().filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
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

/// 单实例锁（原子）：以 create_new 独占创建锁文件，两个进程同时
/// 启动只有一个能建成功，另一个走接管判定——心跳新鲜（<30 秒，
/// 心跳由独立线程每 5 秒写，长任务不阻塞）且持有者存活则拒绝；
/// 心跳过期且持有者已死、或心跳超过 5 分钟未更新（疑似挂死，
/// claim 防重兜底）才删旧锁重试 create_new，接管竞态下输的一方
/// 收到 AlreadyExists 即拒绝，绝不双跑。
/// 返回 Err(说明) 表示已有 Worker 在跑。
pub fn acquire_lock(paths: &Paths, mode: &str) -> Result<(), String> {
    acquire_lock_as(paths, mode, std::process::id())
}

fn try_create_lock(paths: &Paths, mode: &str, me: u32)
    -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true).create_new(true).open(paths.lock_file())?;
    writeln!(f, "{}", json!({
        "pid": me, "mode": mode, "acquired_at_ms": now_ms(),
    }))?;
    f.sync_data()
}

pub fn acquire_lock_as(paths: &Paths, mode: &str, me: u32)
    -> Result<(), String> {
    paths.ensure_dirs().map_err(|e| e.to_string())?;
    match try_create_lock(paths, mode, me) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("创建 Worker 锁文件失败：{e}")),
    }
    // 锁已存在：判持有者是否还活着。锁文件刚建未写完（空/坏
    // JSON）时看 mtime，30 秒内视为对方正在启动，拒绝抢锁。
    let lock = read_json_file(&paths.lock_file());
    let pid = lock.as_ref()
        .and_then(|l| l.get("pid")).and_then(Value::as_u64).unwrap_or(0) as u32;
    if pid == me { return Ok(()); }
    let age = heartbeat_age_ms(paths, now_ms());
    let fresh = age.map(|a| a < 30_000).unwrap_or(false);
    let lock_age_ms = std::fs::metadata(paths.lock_file())
        .and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_millis() as i64);
    let holder_alive = pid != 0 && pid_alive(pid);
    let takeover = if pid == 0 {
        // 坏锁：mtime 超 30 秒才接管
        lock_age_ms.map(|a| a >= 30_000).unwrap_or(false)
    } else if fresh && holder_alive {
        false
    } else if !holder_alive && !fresh {
        true
    } else {
        // 存活但心跳超 5 分钟未更新：疑似挂死，接管
        age.map(|a| a >= 300_000).unwrap_or(false)
    };
    if !takeover {
        return Err(format!(
            "已有 lm-worker 在运行（pid {}），本进程退出",
            if pid == 0 { "未知".to_string() } else { pid.to_string() }));
    }
    let _ = std::fs::remove_file(paths.lock_file());
    match try_create_lock(paths, mode, me) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists =>
            Err("已有 lm-worker 在运行（接管竞态落败），本进程退出".into()),
        Err(e) => Err(format!("创建 Worker 锁文件失败：{e}")),
    }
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
    #[cfg(target_os = "macos")]
    {
        // kill -0 只探活不发信号；EPERM（他人进程）也算存活，
        // 退出码非 0 时看 stderr 区分 No such process。
        match std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()]).output() {
            Ok(out) => out.status.success()
                || !String::from_utf8_lossy(&out.stderr)
                    .contains("No such process"),
            Err(_) => true, // 探活工具不可用时保守按存活，靠心跳判定
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    { let _ = pid; true } // Windows 靠心跳新鲜度判定，不假装探活
}

pub fn load_learn_lease(paths: &Paths) -> Option<LearnLease> {
    std::fs::read_to_string(paths.learn_lease_file()).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

pub fn save_learn_lease(paths: &Paths, lease: &LearnLease) -> std::io::Result<()> {
    write_json_atomic(&paths.learn_lease_file(),
        &serde_json::to_value(lease).unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "lm-worker-store-{tag}-{}", uuid::Uuid::new_v4()));
        let paths = Paths::new(dir);
        paths.ensure_dirs().unwrap();
        paths
    }

    #[test]
    fn lock_is_atomic_and_rejects_second_holder() {
        let paths = temp_paths("lock");
        // 持有者用本进程 pid（存活）+ 新鲜心跳，第二个 pid 应被拒
        acquire_lock_as(&paths, "daemon", std::process::id()).unwrap();
        write_heartbeat(&paths, "daemon", now_ms()).unwrap();
        let err = acquire_lock_as(&paths, "daemon",
            std::process::id() + 100_000).unwrap_err();
        assert!(err.contains("已有 lm-worker"), "{err}");
        // 同 pid 重入不报错
        acquire_lock_as(&paths, "daemon", std::process::id()).unwrap();
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn stale_lock_from_dead_pid_is_taken_over() {
        let paths = temp_paths("stale");
        // 不存在的 pid + 过期心跳（无心跳文件）→ 接管
        std::fs::write(paths.lock_file(),
            json!({"pid": 999_999_999u32, "mode": "daemon",
                "acquired_at_ms": 0}).to_string()).unwrap();
        acquire_lock_as(&paths, "daemon", std::process::id()).unwrap();
        let lock = read_json_file(&paths.lock_file()).unwrap();
        assert_eq!(lock["pid"], std::process::id());
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn append_and_read_jsonl_roundtrip() {
        let paths = temp_paths("jsonl");
        append_jsonl(&paths.results_file(), &json!({"a": 1})).unwrap();
        append_jsonl(&paths.results_file(), &json!({"a": 2})).unwrap();
        let rows = read_jsonl(&paths.results_file());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["a"], 2);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
