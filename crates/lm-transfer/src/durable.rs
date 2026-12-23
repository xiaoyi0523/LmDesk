//! 传输可靠性基础件：路径别名归一、同目标互斥（进程内 + 跨进程文件锁）、
//! 断电安全的原子持久写（临时文件 fsync → 改名 → 目录 fsync，附 .bak 回退）、
//! 极低限速的预约式令牌桶与分块缩放。
//!
//! 背景：同一目标可经 `./a/../a`、相对/绝对路径、符号链接目录、指向同一
//! 文件的符号链接等多种写法到达。只按字面路径互斥时，这些别名会并发写
//! 同一份 `.lm-part`/清单互相踩踏；两个应用实例（跨进程）更无互斥。
//! 这里先把目标归一为规范路径，再以规范路径为键做两层锁：
//! 进程内 Mutex 注册表（另按 unix dev+inode 登记，硬链接别名也同锁）
//! 与规范路径旁的锁文件（`File::try_lock`，unix flock / Windows LockFileEx）。
//! 已知边界：硬链接的跨进程互斥未覆盖（规范路径不同、锁文件不同），
//! 进程内已覆盖；符号链接在归一后被换目标属 TOCTOU，靠最终哈希校验兜底。

use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

// ---------- 路径别名归一 ----------

/// 目标的规范路径：绝对化后逐段展开符号链接（含悬空链接）、折叠 `.`/`..`。
/// 目标尚不存在时，已存在的前缀段按真实路径展开、剩余段词法折叠，
/// 因此 `./x/../a`、符号链接目录下的 `a`、指向 `a` 的链接都归一到同一路径。
pub fn canonical_target_key(target: &Path) -> PathBuf {
    let abs = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(target)
    };
    resolve_components(&abs, 0)
}

fn resolve_components(path: &Path, depth: u32) -> PathBuf {
    // 符号链接环：展开次数封顶后退回词法折叠，至少保证同写法同键。
    if depth > 40 {
        return lexical_normalize(path);
    }
    let components: Vec<Component<'_>> = path.components().collect();
    let mut resolved = PathBuf::new();
    for (i, comp) in components.iter().enumerate() {
        match comp {
            Component::Prefix(_) | Component::RootDir => resolved.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                let candidate = resolved.join(name);
                let is_link = std::fs::symlink_metadata(&candidate)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                if is_link {
                    if let Ok(link) = std::fs::read_link(&candidate) {
                        let mut expanded = if link.is_absolute() {
                            link
                        } else {
                            resolved.join(link)
                        };
                        for rest in &components[i + 1..] {
                            expanded.push(rest.as_os_str());
                        }
                        return resolve_components(&expanded, depth + 1);
                    }
                }
                resolved = candidate;
            }
        }
    }
    // 已存在时再 canonicalize 一次：拿到文件系统上的真实大小写
    // （Windows/macOS 大小写不敏感卷）与最终真实路径。
    if let Ok(real) = std::fs::canonicalize(&resolved) {
        return real;
    }
    resolved
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
        }
    }
    out
}

/// 注册表键：大小写不敏感平台（Windows/macOS 默认卷）折叠大小写，
/// 避免 `A.bin`/`a.bin` 两个别名拿到两把进程内锁。
fn registry_key(canonical: &Path) -> String {
    let s = canonical.to_string_lossy().into_owned();
    #[cfg(any(windows, target_os = "macos"))]
    let s = s.to_lowercase();
    s
}

/// unix 文件身份（dev+inode）：硬链接/符号链接指向同一文件时相同。
#[cfg(unix)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}
#[cfg(not(unix))]
fn file_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

// ---------- 进程内互斥注册表 ----------

#[derive(Default)]
struct LockRegistry {
    by_key: HashMap<String, Weak<Mutex<()>>>,
    by_identity: HashMap<(u64, u64), Weak<Mutex<()>>>,
}

/// 同一规范目标（或同一文件身份）的进程内互斥锁；不同目标互不阻塞。
/// 锁对象以 Weak 登记，无人持有后自动回收，不随目标数无限增长。
pub(crate) fn in_process_lock(target: &Path, canonical: &Path) -> Arc<Mutex<()>> {
    static REGISTRY: OnceLock<Mutex<LockRegistry>> = OnceLock::new();
    let registry = REGISTRY.get_or_init(|| Mutex::new(LockRegistry::default()));
    let key = registry_key(canonical);
    let identity = file_identity(target).or_else(|| file_identity(canonical));
    let mut guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    let existing = guard
        .by_key
        .get(&key)
        .and_then(|w| w.upgrade())
        .or_else(|| identity.and_then(|id| guard.by_identity.get(&id).and_then(|w| w.upgrade())));
    let lock = existing.unwrap_or_else(|| Arc::new(Mutex::new(())));
    guard.by_key.retain(|_, w| w.strong_count() > 0);
    guard.by_identity.retain(|_, w| w.strong_count() > 0);
    guard.by_key.insert(key, Arc::downgrade(&lock));
    if let Some(id) = identity {
        guard.by_identity.insert(id, Arc::downgrade(&lock));
    }
    lock
}

/// 轮询取得进程内锁，等待期间响应 cancel（同目标排队中的任务
/// 取消时不必等前一个任务跑完）。返回 None 表示等待中被取消。
pub(crate) fn acquire_in_process<'a>(
    lock: &'a Arc<Mutex<()>>,
    cancel: &dyn Fn() -> bool,
) -> Option<std::sync::MutexGuard<'a, ()>> {
    loop {
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancel() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
        }
    }
}

// ---------- 跨进程文件锁 ----------

/// 跨进程锁守卫：持有期间独占锁文件，Drop 时删锁文件再解锁
/// （不给用户目录留垃圾；进程崩溃时操作系统自动释放 flock/LockFileEx，
/// 不会留下死锁，残留锁文件下次取得时清理）。
/// 删文件与等待者竞态靠取得后复核身份化解：等待者轮询的是已打开的
/// fd，若它锁上的是已被删除的旧 inode，复核发现路径已指向别的文件
/// （或不存在），便解锁重开新文件再等，不会与新文件持有者并发。
pub(crate) struct FileLockGuard {
    file: std::fs::File,
    path: PathBuf,
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        // 只删仍指向本 fd 的锁文件，避免误删后来者新建的同名文件。
        if lock_path_matches(&self.path, &self.file) {
            let _ = std::fs::remove_file(&self.path);
        }
        let _ = self.file.unlock();
    }
}

/// 锁文件路径当前是否仍指向 fd 那个文件（unix 按 dev+inode；
/// Windows 删被打开的文件本身会失败，身份复核退化为存在性检查）。
fn lock_path_matches(path: &Path, file: &std::fs::File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(path), file.metadata()) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        path.exists()
    }
}

pub(crate) enum LockWait {
    Acquired(FileLockGuard),
    /// 等待期间 cancel 置位：未取得锁，调用方不得触碰目标的半成品/清单。
    Cancelled,
}

/// 在规范路径旁的锁文件上取跨进程独占锁（轮询 try_lock，
/// 等待期间响应 cancel；cancel 为 None 时一直等到对方释放）。
/// 不可重入：同一线程嵌套获取同一目标的锁会互相等待。
pub(crate) fn cross_process_lock(
    canonical: &Path,
    suffix: &str,
    cancel: Option<&dyn Fn() -> bool>,
) -> std::io::Result<LockWait> {
    let lock_path = append_suffix(canonical, suffix);
    if let Some(parent) = lock_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    loop {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .open(&lock_path)?;
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) => {
                    if cancel.is_some_and(|c| c()) {
                        return Ok(LockWait::Cancelled);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
        // 锁上后复核：等待期间锁文件可能已被前任持有者删除并重建，
        // 那样锁住的是孤儿 inode，必须重开当前文件再等。
        if !lock_path_matches(&lock_path, &file) {
            let _ = file.unlock();
            if cancel.is_some_and(|c| c()) {
                return Ok(LockWait::Cancelled);
            }
            continue;
        }
        // 写入持有者 pid 便于排查“谁占着锁”；失败不影响锁本身。
        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = writeln!(file, "{}", std::process::id());
        return Ok(LockWait::Acquired(FileLockGuard {
            file,
            path: lock_path,
        }));
    }
}


// ---------- 断电安全的原子持久写 ----------

pub(crate) fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// fsync 目录，使目录项变更（改名/删除）断电后仍成立。
/// Windows 无等价的目录 fsync（std 打不开目录句柄做 FlushFileBuffers），
/// 那边靠文件本身 fsync + MoveFileEx 改名，目录项持久性由 NTFS 日志保证。
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// 原子且断电安全的写文件：同目录临时文件写满并 fsync 后改名覆盖，
/// 再 fsync 目录。崩溃/断电任一时点，读者看到的要么旧内容要么新内容，
/// 不会看到半截文件。keep_backup 时旧内容先改名为 `<path>.bak`
/// （读取侧可回退，见 read_first_valid），代价是多一次改名。
/// 临时名带 pid+序号：多进程同写一目标时不互相踩踏（仍应配合文件锁串行化）。
pub(crate) fn durable_write_atomic(
    path: &Path,
    bytes: &[u8],
    keep_backup: bool,
) -> std::io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        std::fs::create_dir_all(parent)?;
    }
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = append_suffix(path, &format!(".tmp-{}-{seq}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        if keep_backup && path.exists() {
            let bak = append_suffix(path, ".bak");
            #[cfg(windows)]
            let _ = std::fs::remove_file(&bak);
            std::fs::rename(path, &bak)?;
        }
        std::fs::rename(&tmp, path)?;
        if let Some(parent) = parent {
            sync_dir(parent)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 读取主文件，内容不通过 validate（损坏/半截）时回退 `.bak`。
/// 主文件缺失但 .bak 在（断电恰落在两次改名之间）同样回退。
pub(crate) fn read_first_valid(
    path: &Path,
    validate: impl Fn(&str) -> bool,
) -> Option<String> {
    for candidate in [path.to_path_buf(), append_suffix(path, ".bak")] {
        if let Ok(text) = std::fs::read_to_string(&candidate) {
            if validate(&text) {
                return Some(text);
            }
        }
    }
    None
}

/// 删除主文件与 .bak 并 fsync 目录，防止已清理的清单在断电后“复活”。
pub(crate) fn remove_with_backup(path: &Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(append_suffix(path, ".bak"));
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = sync_dir(parent);
    }
}

/// 清理 durable_write_atomic 崩溃遗留的临时文件（`<文件名>.tmp-*`）。
/// 调用方须已持有该目标的锁，或传足够大的 max_age 避开在写进程。
pub(crate) fn cleanup_stale_tmp(path: &Path, max_age: Duration) {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.tmp-", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let old_enough = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map(|age| age >= max_age).unwrap_or(false))
            .unwrap_or(false);
        if old_enough {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// ---------- 极低限速 ----------

/// 按限速缩放的分块大小：约每秒 10 块，极低限速下块小到 1 字节。
/// 限速的实际速率下限由块大小决定——块不缩放时，1B/s 限速也会
/// 先突发写出一整块（64/256KiB）再长时间还债，进度与速率全失真。
pub(crate) fn rate_chunk_size(bytes_per_sec: u64, max_chunk: usize) -> usize {
    if bytes_per_sec == 0 {
        return max_chunk;
    }
    ((bytes_per_sec / 10).max(1) as usize).min(max_chunk)
}

/// 带宽限制（预约式令牌桶）：按目标字节/秒节流，0 = 不限。
///
/// 语义是“写入前预约”：throttle(n) 等到这一块的时间额度到达才返回，
/// 调用方应在真正写入/发送该块之前调用。首块立即放行（突发上限一块，
/// 配合 suggested_chunk_size 时约 0.1 秒的量），之后按 n/bps 间隔放行；
/// 空闲不会攒额度（下一块至多提前一块放行）。
/// 旧实现是写后记账+单次睡眠封顶 1 秒：极低限速下每块只睡 1 秒就
/// 继续写下一整块，实际速率可达限速的数万倍。
pub struct BandwidthLimiter {
    bytes_per_sec: u64,
    /// 下一块最早可放行的时刻（预约队列尾）。
    next_start: Option<Instant>,
}

impl BandwidthLimiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { bytes_per_sec, next_start: None }
    }

    pub fn bytes_per_sec(&self) -> u64 {
        self.bytes_per_sec
    }

    /// 与本限速匹配的分块大小（见 rate_chunk_size）。
    pub fn suggested_chunk_size(&self, max_chunk: usize) -> usize {
        rate_chunk_size(self.bytes_per_sec, max_chunk)
    }

    /// 预约 n 字节的额度，返回写入前还需等待的时长（不睡眠）。
    pub(crate) fn reserve(&mut self, n: u64) -> Duration {
        if self.bytes_per_sec == 0 || n == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let start = self.next_start.map(|t| t.max(now)).unwrap_or(now);
        // n/bps 可能大到溢出 Duration/Instant（1B/s 预约 TB 级）：
        // 钳制到约 100 年，等待语义不变且不 panic。
        let secs = (n as f64 / self.bytes_per_sec as f64).min(100.0 * 365.25 * 86_400.0);
        let span = Duration::from_secs_f64(secs);
        self.next_start = Some(
            start
                .checked_add(span)
                .unwrap_or_else(|| now + Duration::from_secs(100 * 365 * 86_400)),
        );
        start.saturating_duration_since(now)
    }

    /// 预约并等满 n 字节的额度；返回实际等待时长。
    /// 大块+极低限速时等待可达数小时——调用方应先用
    /// suggested_chunk_size 缩小块，并优先用 throttle_interruptible。
    pub fn throttle(&mut self, n: u64) -> Duration {
        let wait = self.reserve(n);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        wait
    }

    /// 可中断的预约等待：分段睡眠查 stop，置位则提前返回 None，
    /// 调用方不得写入该块（额度已预约，同一 limiter 继续用时
    /// 该块的额度不会重复发放，速率仍守恒）。等满返回 Some(等待时长)。
    pub fn throttle_interruptible(
        &mut self,
        n: u64,
        stop: &dyn Fn() -> bool,
    ) -> Option<Duration> {
        let wait = self.reserve(n);
        let deadline = Instant::now() + wait;
        loop {
            if stop() {
                return None;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Some(wait);
            }
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lm-durable-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let dir = PathBuf::from(dir.to_string_lossy().replace(['(', ')'], ""));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn canonical_key_folds_dot_dotdot_and_aliases() {
        let dir = temp_dir("canon");
        std::fs::create_dir_all(dir.join("x")).unwrap();
        let plain = canonical_target_key(&dir.join("a.bin"));
        assert_eq!(plain, canonical_target_key(&dir.join("./a.bin")));
        assert_eq!(plain, canonical_target_key(&dir.join("x/../a.bin")));
        assert_eq!(plain, canonical_target_key(&dir.join("x/y/../../a.bin")));
        assert_ne!(plain, canonical_target_key(&dir.join("b.bin")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn canonical_key_resolves_symlink_dir_file_and_dangling() {
        let dir = temp_dir("symlink");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::fs::write(dir.join("real/a.bin"), b"data").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("linkdir")).unwrap();
        std::os::unix::fs::symlink(dir.join("real/a.bin"), dir.join("linkfile")).unwrap();
        std::os::unix::fs::symlink(dir.join("real/missing.bin"), dir.join("dangling")).unwrap();

        let plain = canonical_target_key(&dir.join("real/a.bin"));
        assert_eq!(plain, canonical_target_key(&dir.join("linkdir/a.bin")));
        assert_eq!(plain, canonical_target_key(&dir.join("linkfile")));
        // 悬空链接与其指向的目标同键（目标尚不存在时也互斥）
        assert_eq!(
            canonical_target_key(&dir.join("real/missing.bin")),
            canonical_target_key(&dir.join("dangling"))
        );
        // 进程内锁：别名拿到同一把，不同目标不同把
        let l1 = in_process_lock(&dir.join("real/a.bin"), &plain);
        let alias = dir.join("linkfile");
        let l2 = in_process_lock(&alias, &canonical_target_key(&alias));
        assert!(Arc::ptr_eq(&l1, &l2));
        let other = dir.join("real/b.bin");
        let l3 = in_process_lock(&other, &canonical_target_key(&other));
        assert!(!Arc::ptr_eq(&l1, &l3));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn in_process_lock_hardlink_alias_shares_lock() {
        let dir = temp_dir("hardlink");
        std::fs::write(dir.join("a.bin"), b"data").unwrap();
        std::fs::hard_link(dir.join("a.bin"), dir.join("b.bin")).unwrap();
        let la = in_process_lock(&dir.join("a.bin"), &canonical_target_key(&dir.join("a.bin")));
        let lb = in_process_lock(&dir.join("b.bin"), &canonical_target_key(&dir.join("b.bin")));
        assert!(Arc::ptr_eq(&la, &lb), "硬链接别名应同锁");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn durable_write_backup_fallback_and_tmp_cleanup() {
        let dir = temp_dir("durable");
        let path = dir.join("state.json");
        durable_write_atomic(&path, b"{\"v\":1}", true).unwrap();
        durable_write_atomic(&path, b"{\"v\":2}", true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"v\":2}");
        assert_eq!(
            std::fs::read_to_string(append_suffix(&path, ".bak")).unwrap(),
            "{\"v\":1}"
        );
        // 主文件损坏（模拟断电半截写）：回退 .bak
        std::fs::write(&path, "{\"v\":").unwrap();
        let text = read_first_valid(&path, |t| serde_json::from_str::<serde_json::Value>(t).is_ok());
        assert_eq!(text.as_deref(), Some("{\"v\":1}"));
        // 主文件缺失（断电落在两次改名之间）：同样回退
        std::fs::remove_file(&path).unwrap();
        let text = read_first_valid(&path, |t| serde_json::from_str::<serde_json::Value>(t).is_ok());
        assert_eq!(text.as_deref(), Some("{\"v\":1}"));
        // 孤儿临时文件清理，不误伤无关文件
        let orphan = append_suffix(&path, ".tmp-99999-0");
        std::fs::write(&orphan, b"junk").unwrap();
        std::fs::write(dir.join("keep.txt"), b"keep").unwrap();
        cleanup_stale_tmp(&path, Duration::ZERO);
        assert!(!orphan.exists());
        assert!(dir.join("keep.txt").exists());
        // remove_with_backup 两份都清
        durable_write_atomic(&path, b"{\"v\":3}", true).unwrap();
        remove_with_backup(&path);
        assert!(!path.exists());
        assert!(!append_suffix(&path, ".bak").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 子进程辅助：被 cross_process_lock_blocks_other_process 以环境变量唤起，
    /// 持有锁直到被父进程杀掉；正常跑测试时无环境变量直接通过。
    #[test]
    fn cross_process_lock_child_helper() {
        let Ok(target) = std::env::var("LM_TRANSFER_LOCK_CHILD_TARGET") else {
            return;
        };
        let ready = std::env::var("LM_TRANSFER_LOCK_CHILD_READY").unwrap();
        let canonical = canonical_target_key(Path::new(&target));
        let _guard = match cross_process_lock(&canonical, ".lm-part.lock", None).unwrap() {
            LockWait::Acquired(g) => g,
            LockWait::Cancelled => panic!("子进程不应被取消"),
        };
        std::fs::write(&ready, b"ready").unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn cross_process_lock_blocks_other_process_until_release() {
        let dir = temp_dir("xproc");
        let target = dir.join("a.bin");
        let ready = dir.join("ready");
        let exe = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(exe)
            .args([
                "durable::tests::cross_process_lock_child_helper",
                "--exact",
                "--nocapture",
            ])
            .env("LM_TRANSFER_LOCK_CHILD_TARGET", &target)
            .env("LM_TRANSFER_LOCK_CHILD_READY", &ready)
            .spawn()
            .unwrap();
        // 等子进程拿到锁（上限 10 秒）
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !ready.exists() {
            assert!(std::time::Instant::now() < deadline, "子进程未就绪");
            std::thread::sleep(Duration::from_millis(20));
        }
        // 别名路径（x/../a.bin）应被同一把跨进程锁挡住，cancel 可退出等待
        std::fs::create_dir_all(dir.join("x")).unwrap();
        let alias_canonical = canonical_target_key(&dir.join("x/../a.bin"));
        let started = std::time::Instant::now();
        match cross_process_lock(&alias_canonical, ".lm-part.lock", Some(&|| true)).unwrap() {
            LockWait::Cancelled => {}
            LockWait::Acquired(_) => panic!("对方持锁时不应取得锁"),
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        // 子进程被杀（模拟崩溃）后锁自动释放，可正常取得
        child.kill().unwrap();
        child.wait().unwrap();
        match cross_process_lock(&alias_canonical, ".lm-part.lock", Some(&|| false)).unwrap() {
            LockWait::Acquired(guard) => drop(guard),
            LockWait::Cancelled => panic!("锁释放后应能取得"),
        }
        // 守卫释放后锁文件不残留（不给目标目录留垃圾）
        #[cfg(unix)]
        assert!(!append_suffix(&alias_canonical, ".lm-part.lock").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
