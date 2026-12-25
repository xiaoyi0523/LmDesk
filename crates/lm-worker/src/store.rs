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
    // 兼容旧调用：受限状态返回空集合仅供展示，执行判定必须走
    // load_revoked_state + authorize_task_with_revoked_state。
    let _ = parse_revoked_ids;
    load_revoked_state(paths).ids()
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
    // W04 常驻租约：只有 daemon 心跳带租约与 schedule 能力，
    // oneshot 退出后心跳残留也不构成让位依据（lease_until=0）。
    let (lease_until_ms, capabilities): (i64, Value) = if mode == "daemon" {
        (now + 15_000, json!(["schedule", "learn"]))
    } else {
        (0, json!([]))
    };
    write_json_atomic(&paths.heartbeat_file(), &json!({
        "worker_id": format!("lm-worker-{}", std::process::id()),
        "pid": std::process::id(),
        "mode": mode,
        "version": env!("CARGO_PKG_VERSION"),
        "started_at_ms": started_at_ms,
        "heartbeat_at_ms": now,
        "heartbeat_at": iso,
        "lease_until_ms": lease_until_ms,
        "capabilities": capabilities,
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


// ---------------------------------------------------------------------------
// W03/W04/W05/W08：撤销状态、持久化调度状态、增量历史、slot 认领
// ---------------------------------------------------------------------------
use lm_core::worker_unattended::{parse_revoked_ids_strict, RevokedState};
use std::collections::BTreeMap;
use std::io::{Read as _, Seek as _, SeekFrom};

impl Paths {
    pub fn state_file(&self) -> PathBuf {
        self.worker_dir.join("state.json")
    }
    pub fn claims_file(&self) -> PathBuf {
        self.worker_dir.join("claims.json")
    }
    pub fn gui_claims_file(&self) -> PathBuf {
        self.worker_dir.join("gui-claims.json")
    }
    pub fn revoked_snapshot_file(&self) -> PathBuf {
        self.worker_dir.join("revoked.snapshot.json")
    }
}

/// 读撤销名单并区分状态（W05）：文件不存在=未建立，空集合=无
/// 记录，不可读/解析失败=受限（绝不当空集合）。成功读取时写
/// 带版本的最后有效快照，供受限时对账展示。
pub fn load_revoked_state(paths: &Paths) -> RevokedState {
    match std::fs::read_to_string(paths.revoked_file()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            RevokedState::NotEstablished
        }
        Err(e) => RevokedState::Unreadable(e.to_string()),
        Ok(text) => match parse_revoked_ids_strict(&text) {
            Ok(ids) => {
                let _ = write_json_atomic(&paths.revoked_snapshot_file(),
                    &json!({"version": 1, "saved_at_ms": now_ms(),
                        "ids": ids.iter().collect::<Vec<_>>()}));
                if ids.is_empty() {
                    RevokedState::Empty
                } else {
                    RevokedState::Loaded(ids)
                }
            }
            Err(e) => RevokedState::ParseFailed(e),
        },
    }
}

/// 每任务持久化调度状态（W03/W08 高水位）：next_due/last_seen/
/// 最近认领与已消费 slot/被未授权阻断的 slot。results.jsonl
/// 仍是归档真相，state 是增量游标与高水位缓存。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TaskState {
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub content_hash: String,
    #[serde(default)]
    pub last_slot_ms: Option<i64>,
    #[serde(default)]
    pub last_claimed_slot_ms: Option<i64>,
    #[serde(default)]
    pub blocked_slot_ms: Option<i64>,
    #[serde(default)]
    pub next_due_ms: Option<i64>,
    #[serde(default)]
    pub last_seen_ms: i64,
    #[serde(default)]
    pub published_at_ms: i64,
    #[serde(default)]
    pub last_status: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WorkerState {
    #[serde(default)]
    pub version: u32,
    /// results.jsonl 已消费字节偏移（增量读游标）。
    #[serde(default)]
    pub results_offset: u64,
    #[serde(default)]
    pub tasks: BTreeMap<String, TaskState>,
}

/// 读 state.json：不存在=全新；损坏=Err（调用方全量重扫 results
/// 重建并报警，不静默当空状态丢防重高水位）。
pub fn load_state(paths: &Paths) -> Result<WorkerState, String> {
    match std::fs::read_to_string(paths.state_file()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Ok(WorkerState { version: 1, ..Default::default() })
        }
        Err(e) => Err(format!("读 worker/state.json 失败：{e}")),
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("worker/state.json 解析失败：{e}")),
    }
}

pub fn save_state(paths: &Paths, state: &WorkerState)
    -> std::io::Result<()>
{
    write_json_atomic(&paths.state_file(),
        &serde_json::to_value(state).unwrap_or(Value::Null))
}

/// 增量读 results.jsonl（W08）：只读 state.results_offset 之后
/// 的新行。坏行/坏尾行返回 Err 且不推进偏移（W05 受限：
/// 认领记录不可读时不自动恢复执行权，人工修复后自动恢复）。
/// 文件被截断/轮换（长度 < 偏移）则从头重扫。
pub fn read_results_incremental(paths: &Paths, state: &mut WorkerState)
    -> Result<Vec<Value>, String>
{
    let path = paths.results_file();
    let len = match std::fs::metadata(&path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            state.results_offset = 0;
            return Ok(Vec::new());
        }
        Err(e) => return Err(format!("读 results.jsonl 元数据失败：{e}")),
    };
    if len < state.results_offset {
        state.results_offset = 0;
    }
    if len == state.results_offset {
        return Ok(Vec::new());
    }
    let mut f = std::fs::File::open(&path)
        .map_err(|e| format!("打开 results.jsonl 失败：{e}"))?;
    f.seek(SeekFrom::Start(state.results_offset))
        .map_err(|e| format!("定位 results.jsonl 失败：{e}"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)
        .map_err(|e| format!("读 results.jsonl 失败：{e}"))?;
    let text = String::from_utf8(buf)
        .map_err(|e| format!("results.jsonl 不是有效 UTF-8：{e}"))?;
    let mut rows = Vec::new();
    let mut consumed = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consumed += line.len();
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(v) => {
                rows.push(v);
                consumed += line.len();
            }
            Err(e) => {
                return Err(format!(
                    "results.jsonl 在偏移 {} 处有坏行（{e}），\
                     Worker 受限未执行；请人工修复或归档该文件后重试",
                    state.results_offset + consumed as u64));
            }
        }
    }
    state.results_offset += consumed as u64;
    Ok(rows)
}

/// slot 认领快照（W04）：claims.json {task_id:{slot_ms,run_id,
/// status,updated_at_ms}}，GUI 据具体 slot 认领让位/对账，
/// 不再只凭心跳在线信号记终态。
pub fn update_claim(paths: &Paths, task_id: &str, slot_ms: i64,
    run_id: &str, status: &str)
{
    let mut map = read_json_file(&paths.claims_file())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    map.insert(task_id.to_string(), json!({
        "slot_ms": slot_ms, "run_id": run_id, "status": status,
        "updated_at_ms": now_ms(),
    }));
    let _ = write_json_atomic(&paths.claims_file(), &Value::Object(map));
}

/// GUI 已决定执行的 slot（gui-claims.json {task_id: slot_ms}）：
/// Worker 跳过不大于该 slot 的时隙，防 GUI/Worker 双跑。
pub fn load_gui_claims(paths: &Paths) -> BTreeMap<String, i64> {
    read_json_file(&paths.gui_claims_file())
        .and_then(|v| v.as_object().cloned())
        .map(|o| o.iter()
            .filter_map(|(k, v)| v.as_i64().map(|s| (k.clone(), s)))
            .collect())
        .unwrap_or_default()
}

/// 带去重键追加 outbox（W06）：同 dedup_key 已存在则不重复写，
/// 返回是否新写入。写失败如实 Err，调用方不得报「已落 outbox」。
pub fn append_jsonl_dedup(path: &Path, value: &Value, dedup_key: &str)
    -> std::io::Result<bool>
{
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing.contains(dedup_key) {
            return Ok(false);
        }
    }
    append_jsonl(path, value)?;
    Ok(true)
}

/// JSONL 行数（分块计数，不全量解析）。
pub fn count_jsonl_lines(path: &Path) -> usize {
    let Ok(mut f) = std::fs::File::open(path) else { return 0 };
    let mut buf = [0u8; 64 * 1024];
    let mut count = 0usize;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                count += buf[..n].iter().filter(|&&b| b == b'\n').count();
            }
            Err(_) => break,
        }
    }
    count
}

/// JSONL 尾部最近 limit 行（W08：状态展示不全量解析历史）。
pub fn read_jsonl_tail(path: &Path, limit: usize) -> Vec<Value> {
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    // 每行按 8KB 估算窗口，至少 64KB
    let window = (limit as u64).saturating_mul(8192).max(65_536);
    let start = len.saturating_sub(window);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines()
        .filter(|l| !l.trim().is_empty()).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // 窗口首行可能被截断
    }
    let skip = lines.len().saturating_sub(limit);
    lines.into_iter().skip(skip)
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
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

    #[test]
    fn revoked_state_distinguishes_missing_empty_corrupt() {
        let paths = temp_paths("revoked");
        assert_eq!(load_revoked_state(&paths),
            RevokedState::NotEstablished);
        std::fs::write(paths.revoked_file(), "[]").unwrap();
        assert_eq!(load_revoked_state(&paths), RevokedState::Empty);
        std::fs::write(paths.revoked_file(), r#"["t1"]"#).unwrap();
        assert!(matches!(load_revoked_state(&paths),
            RevokedState::Loaded(ref s) if s.contains("t1")));
        // 最后有效快照已写
        let snap = read_json_file(&paths.revoked_snapshot_file()).unwrap();
        assert_eq!(snap["ids"][0], "t1");
        std::fs::write(paths.revoked_file(), "{corrupt").unwrap();
        let state = load_revoked_state(&paths);
        assert!(matches!(state, RevokedState::ParseFailed(_)),
            "{state:?}");
        assert!(state.restricted_reason().is_some());
        // 快照不被损坏文件覆盖
        let snap = read_json_file(&paths.revoked_snapshot_file()).unwrap();
        assert_eq!(snap["ids"][0], "t1");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn incremental_results_and_bad_line_restricts() {
        let paths = temp_paths("incr");
        append_jsonl(&paths.results_file(),
            &json!({"task_id": "t1", "slot_ms": 1000,
                "status": "ok"})).unwrap();
        let mut state = WorkerState::default();
        let rows = read_results_incremental(&paths, &mut state).unwrap();
        assert_eq!(rows.len(), 1);
        // 第二轮无新行：不重读
        assert!(read_results_incremental(&paths, &mut state)
            .unwrap().is_empty());
        append_jsonl(&paths.results_file(),
            &json!({"task_id": "t1", "slot_ms": 2000,
                "status": "claimed"})).unwrap();
        let rows = read_results_incremental(&paths, &mut state).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["slot_ms"], 2000);
        // 坏尾行：报错且不推进偏移
        let offset_before = state.results_offset;
        std::fs::write(paths.results_file(), format!("{}{{bad\n",
            std::fs::read_to_string(paths.results_file()).unwrap()))
            .unwrap();
        assert!(read_results_incremental(&paths, &mut state).is_err());
        assert_eq!(state.results_offset, offset_before);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn heartbeat_lease_only_for_daemon() {
        let paths = temp_paths("hb");
        write_heartbeat(&paths, "oneshot", now_ms()).unwrap();
        let hb = read_json_file(&paths.heartbeat_file()).unwrap();
        assert_eq!(hb["lease_until_ms"], 0);
        assert!(!lm_core::worker_unattended::worker_lease_online(
            &hb, now_ms(), 999_999, None));
        write_heartbeat(&paths, "daemon", now_ms()).unwrap();
        let hb = read_json_file(&paths.heartbeat_file()).unwrap();
        assert!(hb["lease_until_ms"].as_i64().unwrap() > now_ms());
        assert!(lm_core::worker_unattended::worker_lease_online(
            &hb, now_ms(), 999_999, None));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn outbox_dedup_and_tail() {
        let paths = temp_paths("dedup");
        let v = json!({"id": "x", "dedup_key": "k-1", "title": "t"});
        assert!(append_jsonl_dedup(&paths.outbox_file(), &v, "k-1")
            .unwrap());
        assert!(!append_jsonl_dedup(&paths.outbox_file(), &v, "k-1")
            .unwrap());
        assert_eq!(count_jsonl_lines(&paths.outbox_file()), 1);
        for i in 0..5 {
            append_jsonl(&paths.results_file(),
                &json!({"n": i})).unwrap();
        }
        let tail = read_jsonl_tail(&paths.results_file(), 2);
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[1]["n"], 4);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
