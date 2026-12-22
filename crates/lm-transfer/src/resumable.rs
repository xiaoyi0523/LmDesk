//! FILE01 断点续传、FILE02 重试/带宽/并发/暂停取消、FILE04 完整性校验与安全替换。
//!
//! 核心约定：传输先写临时文件（目标名 + `.lm-part`），旁置清单文件
//! （`.lm-part.json`）记录源文件身份（大小 + 修改时间 + SHA-256）与已确认偏移。
//! 续传前核对源身份，变化则拒绝拼接；校验通过后才原子替换目标，
//! 失败/取消不损坏原文件。暂停保留临时文件可继续，取消清理临时文件。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

// ---------- SHA-256（纯实现，避免为校验新增依赖；标准测试向量覆盖） ----------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            self.state[0], self.state[1], self.state[2], self.state[3],
            self.state[4], self.state[5], self.state[6], self.state[7],
        );
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        // 长度段不计入 total（update 已改 total，但 bit_len 先取）
        let len_bytes = bit_len.to_be_bytes();
        // 直接拼最后一块，避免 update 再次改 total 影响（已不重要）
        self.buf[56..64].copy_from_slice(&len_bytes);
        let block = self.buf;
        self.compress(&block);
        self.state.iter().map(|v| format!("{v:08x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize_hex())
}

// ---------- FILE01/04 续传清单与安全替换 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SourceIdentity {
    pub size: u64,
    /// 源修改时间（Unix 秒）；远端协议拿不到时为 0，身份退化为大小+哈希。
    pub mtime_secs: i64,
    pub sha256: String,
}

impl SourceIdentity {
    pub fn of_local_file(path: &Path) -> Result<Self> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(TransferError::InvalidParams(format!("不是文件: {}", path.display())));
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Ok(Self {
            size: meta.len(),
            mtime_secs,
            sha256: sha256_file(path)?,
        })
    }

    /// 身份是否一致：大小与哈希必须一致；mtime 双方非零时也须一致。
    pub fn matches(&self, other: &SourceIdentity) -> bool {
        self.size == other.size
            && self.sha256 == other.sha256
            && (self.mtime_secs == 0 || other.mtime_secs == 0 || self.mtime_secs == other.mtime_secs)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ResumeManifest {
    pub source: SourceIdentity,
    pub target_path: String,
    /// 已确认写入临时文件的偏移（字节）。
    pub confirmed_offset: u64,
    pub updated_at: i64,
}

pub fn part_path(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_os_string();
    s.push(".lm-part");
    PathBuf::from(s)
}

pub fn manifest_path(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_os_string();
    s.push(".lm-part.json");
    PathBuf::from(s)
}

impl ResumeManifest {
    pub fn save(&self, target: &Path) -> Result<()> {
        let path = manifest_path(target);
        // 临时名带进程号+计数：并发同目标/多进程时不互相踩踏
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("json.tmp-{}-{seq}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn load(target: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(manifest_path(target)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn remove(target: &Path) {
        let _ = std::fs::remove_file(manifest_path(target));
    }
}

/// 续传决策：从哪个偏移继续，或为何拒绝。
#[derive(Debug, Clone, PartialEq)]
pub enum ResumeDecision {
    /// 无可用临时文件，从 0 开始。
    Fresh,
    /// 从已确认偏移继续。
    ResumeFrom(u64),
    /// 源已变化/临时文件与清单不一致，拒绝拼接（调用方应提示用户重新开始）。
    Rejected(String),
}

pub fn resume_decision(target: &Path, source: &SourceIdentity) -> ResumeDecision {
    let Some(manifest) = ResumeManifest::load(target) else {
        return ResumeDecision::Fresh;
    };
    if !manifest.source.matches(source) {
        return ResumeDecision::Rejected(
            "源文件已变化（大小/修改时间/哈希与中断时不一致），拒绝拼接旧内容，请重新开始传输".into(),
        );
    }
    let part = part_path(target);
    let part_len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if part_len < manifest.confirmed_offset {
        return ResumeDecision::Rejected(format!(
            "临时文件长度 {part_len} 小于已确认偏移 {}，数据不完整，请重新开始传输",
            manifest.confirmed_offset
        ));
    }
    if manifest.confirmed_offset > source.size {
        return ResumeDecision::Rejected("已确认偏移超过源文件大小，清单已损坏".into());
    }
    // 临时文件可能多写了未确认字节（崩溃时未刷清单）：截断到已确认偏移再续
    if part_len > manifest.confirmed_offset {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&part) {
            let _ = f.set_len(manifest.confirmed_offset);
        }
    }
    ResumeDecision::ResumeFrom(manifest.confirmed_offset)
}

/// 本地文件可续传拷贝（下载落盘/本地复制共用）：从已确认偏移继续写临时文件，
/// 每块更新清单；完成后校验 SHA-256，通过才原子替换目标。
/// `pause` 置位时保留临时文件与清单返回 Paused；`cancel` 置位时清理两者。
#[derive(Debug, Clone, PartialEq)]
pub enum CopyOutcome {
    Done { bytes: u64, resumed_from: u64, sha256: String },
    Paused { confirmed_offset: u64 },
    Cancelled,
}

/// 同目标拷贝互斥：并发写同一 .lm-part/清单会互相踩踏（实测 4 并发 3 个
/// ENOENT）。按目标路径串行化，不同目标仍并行。
fn target_lock(target: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Weak<std::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let map = LOCKS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let key = target.to_path_buf();
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(lock) = guard.get(&key).and_then(|w| w.upgrade()) {
        return lock;
    }
    guard.retain(|_, w| w.strong_count() > 0);
    let lock = std::sync::Arc::new(std::sync::Mutex::new(()));
    guard.insert(key, std::sync::Arc::downgrade(&lock));
    lock
}

pub fn copy_resumable(
    source_path: &Path,
    target: &Path,
    limiter: Option<&mut BandwidthLimiter>,
    pause: &dyn Fn() -> bool,
    cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<CopyOutcome> {
    let lock = target_lock(target);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let identity = SourceIdentity::of_local_file(source_path)?;
    let resumed_from = match resume_decision(target, &identity) {
        ResumeDecision::Fresh => 0,
        ResumeDecision::ResumeFrom(n) => n,
        ResumeDecision::Rejected(msg) => return Err(TransferError::Queue(msg)),
    };
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let part = part_path(target);
    let mut src = std::fs::File::open(source_path)?;
    use std::io::Seek;
    src.seek(std::io::SeekFrom::Start(resumed_from))?;
    let mut dst = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(resumed_from == 0)
        .open(&part)?;
    dst.seek(std::io::SeekFrom::Start(resumed_from))?;
    let mut manifest = ResumeManifest {
        source: identity.clone(),
        target_path: target.to_string_lossy().into_owned(),
        confirmed_offset: resumed_from,
        updated_at: chrono_now(),
    };
    manifest.save(target)?;
    let mut limiter = limiter;
    let mut buf = vec![0u8; 256 * 1024];
    let mut offset = resumed_from;
    on_progress(offset, identity.size);
    loop {
        if cancel() {
            drop(dst);
            let _ = std::fs::remove_file(&part);
            ResumeManifest::remove(target);
            return Ok(CopyOutcome::Cancelled);
        }
        if pause() {
            dst.flush()?;
            manifest.confirmed_offset = offset;
            manifest.updated_at = chrono_now();
            manifest.save(target)?;
            return Ok(CopyOutcome::Paused { confirmed_offset: offset });
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        offset += n as u64;
        // 清单每 4MiB 落一次（原每 256KiB 写+rename，GB 级文件上千次）；
        // 崩溃最多重拷未确认的 4MiB，续传截断逻辑保证不拼接坏数据。
        if offset - manifest.confirmed_offset >= 4 * 1024 * 1024 {
            dst.flush()?;
            manifest.confirmed_offset = offset;
            manifest.updated_at = chrono_now();
            manifest.save(target)?;
        }
        on_progress(offset, identity.size);
        if let Some(l) = limiter.as_deref_mut() {
            l.throttle(n as u64);
        }
    }
    drop(dst);
    verify_and_replace(&part, target, &identity)?;
    Ok(CopyOutcome::Done {
        bytes: identity.size,
        resumed_from,
        sha256: identity.sha256,
    })
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// FILE04：临时文件校验通过后原子替换目标；校验失败保留原目标不动并报错，
/// 临时文件保留供排查/续传。协议不支持远端哈希时调用方传 size-only 身份，
/// 返回说明验证范围（见 verify_scope_note）。
pub fn verify_and_replace(part: &Path, target: &Path, identity: &SourceIdentity) -> Result<()> {
    let part_len = std::fs::metadata(part)?.len();
    if part_len != identity.size {
        return Err(TransferError::Queue(format!(
            "完整性校验失败：临时文件大小 {part_len} 与源 {} 不一致，未替换原文件",
            identity.size
        )));
    }
    if !identity.sha256.is_empty() {
        let actual = sha256_file(part)?;
        if actual != identity.sha256 {
            return Err(TransferError::Queue(format!(
                "完整性校验失败：SHA-256 不一致（期望 {}，实际 {actual}），未替换原文件",
                identity.sha256
            )));
        }
    }
    // 同目录 rename 原子替换；Windows 上 rename 不能覆盖，先移走旧文件再换、失败回滚
    #[cfg(windows)]
    {
        let backup = part_path(&target.with_extension("lm-backup"));
        let had_old = target.exists();
        if had_old {
            std::fs::rename(target, &backup)?;
        }
        match std::fs::rename(part, target) {
            Ok(()) => {
                let _ = std::fs::remove_file(&backup);
            }
            Err(e) => {
                if had_old {
                    let _ = std::fs::rename(&backup, target);
                }
                return Err(TransferError::Io(e));
            }
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(part, target)?;
    ResumeManifest::remove(target);
    Ok(())
}

/// 校验范围说明：有哈希为全量校验；只有大小时明说仅大小校验。
pub fn verify_scope_note(identity: &SourceIdentity) -> &'static str {
    if identity.sha256.is_empty() {
        "远端协议未提供哈希，本次仅校验文件大小，内容一致性未经哈希确认"
    } else {
        "已校验文件大小与 SHA-256，校验通过后才替换原文件"
    }
}

// ---------- FILE02 重试 / 带宽 / 并发 / 暂停取消状态 ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetryPolicy {
    /// 自动重试上限（0 = 不自动重试，仅手动）。
    pub max_auto_retries: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_auto_retries: 3, base_delay_ms: 1000, max_delay_ms: 30000 }
    }
}

impl RetryPolicy {
    /// 第 attempt 次（从 1 起）重试前的退避延迟（指数退避封顶）。
    pub fn delay_for(&self, attempt: u32) -> Option<Duration> {
        if attempt == 0 || attempt > self.max_auto_retries {
            return None;
        }
        let ms = self
            .base_delay_ms
            .saturating_mul(1u64 << (attempt - 1).min(16))
            .min(self.max_delay_ms);
        Some(Duration::from_millis(ms))
    }
}

/// 带宽限制（令牌桶简化版）：按目标字节/秒节流，0 = 不限。
pub struct BandwidthLimiter {
    bytes_per_sec: u64,
    /// 记账起点：首次 throttle 时才开始计时，避免创建后等待
    /// （如先算源文件哈希）攒出免费突发额度。
    window_start: Option<Instant>,
    window_bytes: u64,
}

impl BandwidthLimiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { bytes_per_sec, window_start: None, window_bytes: 0 }
    }

    /// 记账 n 字节并按需睡眠；返回实际睡眠时长（测试可断言逻辑而非真睡太久）。
    pub fn throttle(&mut self, n: u64) -> Duration {
        if self.bytes_per_sec == 0 {
            return Duration::ZERO;
        }
        let start = *self.window_start.get_or_insert_with(Instant::now);
        self.window_bytes += n;
        let elapsed = start.elapsed();
        let allowed = self.bytes_per_sec as f64 * elapsed.as_secs_f64();
        if (self.window_bytes as f64) <= allowed {
            return Duration::ZERO;
        }
        let excess = self.window_bytes as f64 - allowed;
        let wait = Duration::from_secs_f64(excess / self.bytes_per_sec as f64);
        // 单次睡眠封顶 1 秒，避免暂停/取消长时间无响应；但不重置记账，
        // 剩余欠账下次继续等（原实现重置窗口，低限速时实际速率可超数倍）。
        let slept = wait.min(Duration::from_secs(1));
        std::thread::sleep(slept);
        slept
    }
}

/// 并发设置校验与信号量容量（命令层用 tokio Semaphore 按此限并发）。
pub fn check_concurrency(value: usize) -> Result<usize> {
    if !(1..=16).contains(&value) {
        return Err(TransferError::InvalidParams(format!(
            "并发数须为 1-16，当前 {value}"
        )));
    }
    Ok(value)
}

/// 传输控制状态：暂停（保留临时文件可继续）与取消（清理）明确区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferControl {
    Running,
    Paused,
    Cancelled,
}

impl TransferControl {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Running => "进行中",
            Self::Paused => "已暂停（临时文件保留，可继续）",
            Self::Cancelled => "已取消（临时文件已清理）",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lm-resume-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let long = vec![b'a'; 100_000];
        let mut h = Sha256::new();
        for chunk in long.chunks(999) {
            h.update(chunk);
        }
        assert_eq!(h.finalize_hex(), sha256_hex(&long));
    }

    #[test]
    fn resumable_pause_resume_and_source_change_rejected() {
        let dir = temp_dir("pause");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![7u8; 600_000]).unwrap();
        std::fs::write(&target, b"old").unwrap();
        // 第一轮：写一块后暂停
        let calls = std::cell::Cell::new(0);
        let outcome = copy_resumable(
            &src,
            &target,
            None,
            &|| {
                calls.set(calls.get() + 1);
                calls.get() > 1
            },
            &|| false,
            &mut |_, _| {},
        )
        .unwrap();
        let paused_at = match outcome {
            CopyOutcome::Paused { confirmed_offset } => confirmed_offset,
            other => panic!("应暂停: {other:?}"),
        };
        assert!(paused_at > 0 && paused_at < 600_000);
        assert_eq!(std::fs::read(&target).unwrap(), b"old"); // 暂停不损坏原文件
        assert!(part_path(&target).exists());
        // 源变化：拒绝拼接
        std::fs::write(&src, vec![9u8; 600_000]).unwrap();
        let err = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {});
        assert!(err.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        // 源恢复：续传完成并校验替换
        std::fs::write(&src, vec![7u8; 600_000]).unwrap();
        // mtime 已变，身份含 mtime 会拒绝——模拟同源恢复需清单 mtime 对齐：
        // 实际场景源未变时 mtime 不变；这里手动把清单 mtime 改为当前源 mtime 验证续传路径
        let identity = SourceIdentity::of_local_file(&src).unwrap();
        let mut manifest = ResumeManifest::load(&target).unwrap();
        manifest.source.mtime_secs = identity.mtime_secs;
        manifest.save(&target).unwrap();
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
        match outcome {
            CopyOutcome::Done { bytes, resumed_from, .. } => {
                assert_eq!(bytes, 600_000);
                assert_eq!(resumed_from, paused_at);
            }
            other => panic!("应完成: {other:?}"),
        }
        assert_eq!(std::fs::metadata(&target).unwrap().len(), 600_000);
        assert!(!part_path(&target).exists());
        assert!(!manifest_path(&target).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cancel_cleans_and_verify_failure_keeps_original() {
        let dir = temp_dir("cancel");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![1u8; 300_000]).unwrap();
        std::fs::write(&target, b"keep-me").unwrap();
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| true, &mut |_, _| {}).unwrap();
        assert_eq!(outcome, CopyOutcome::Cancelled);
        assert!(!part_path(&target).exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep-me");
        // 校验失败不替换
        let part = part_path(&target);
        std::fs::write(&part, b"tampered!").unwrap();
        let identity = SourceIdentity { size: 9, mtime_secs: 0, sha256: sha256_hex(b"original!") };
        assert!(verify_and_replace(&part, &target, &identity).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep-me");
        assert!(verify_scope_note(&SourceIdentity::default()).contains("仅校验文件大小"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retry_bandwidth_concurrency() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.delay_for(1), Some(Duration::from_millis(1000)));
        assert_eq!(policy.delay_for(2), Some(Duration::from_millis(2000)));
        assert_eq!(policy.delay_for(4), None);
        assert!(check_concurrency(4).is_ok());
        assert!(check_concurrency(0).is_err());
        assert!(check_concurrency(99).is_err());
        let mut limiter = BandwidthLimiter::new(0);
        assert_eq!(limiter.throttle(1_000_000), Duration::ZERO);
        assert_ne!(TransferControl::Paused.label(), TransferControl::Cancelled.label());
    }
}
