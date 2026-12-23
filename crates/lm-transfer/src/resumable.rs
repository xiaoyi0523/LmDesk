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

/// Windows 安全替换时旧目标的暂存路径（沿用既有命名，崩溃恢复靠它找回旧文件）。
pub fn backup_path(target: &Path) -> PathBuf {
    part_path(&target.with_extension("lm-backup"))
}

impl ResumeManifest {
    /// 断电安全落盘：临时文件 fsync → 改名 → 目录 fsync，旧清单留 .bak。
    /// 调用方须先把 .lm-part 数据 fsync 到 confirmed_offset 再调本函数，
    /// 否则清单可能指向断电后不存在的数据（续传靠截断+终局哈希兜底）。
    pub fn save(&self, target: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        super::durable::durable_write_atomic(&manifest_path(target), text.as_bytes(), true)?;
        Ok(())
    }

    /// 主清单损坏/缺失（断电半截写、改名窗口）时回退 .bak 的上一份清单；
    /// .bak 偏移只会更旧，续传截断到该偏移仍然安全。
    pub fn load(target: &Path) -> Option<Self> {
        let text = super::durable::read_first_valid(&manifest_path(target), |t| {
            serde_json::from_str::<Self>(t).is_ok()
        })?;
        serde_json::from_str(&text).ok()
    }

    pub fn remove(target: &Path) {
        super::durable::remove_with_backup(&manifest_path(target));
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
    // 断电/崩溃恢复：半成品缺失或短于已确认偏移（取消后清单未清完、
    // 数据未落盘清单先落盘等），清单已不可信——从头重传是安全恢复，
    // 不能让任务永久卡在 Rejected。源身份一致时重传结果必然正确。
    if part_len < manifest.confirmed_offset || manifest.confirmed_offset > source.size {
        return ResumeDecision::Fresh;
    }
    // 临时文件可能多写了未确认字节（崩溃时未刷清单）：截断到已确认偏移再续，
    // 并 fsync 截断结果，避免断电后旧长度复活拼出坏数据。
    if part_len > manifest.confirmed_offset {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&part) {
            let _ = f.set_len(manifest.confirmed_offset);
            let _ = f.sync_all();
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

/// 断电落在安全替换窗口（旧目标已移走、新目标未就位）的恢复：
/// 备份在而目标不在时，若半成品已完整且校验通过则直接就位并返回 true
/// （传输其实已完成）；否则把旧目标移回，半成品保留续传。
/// 目标与备份都在说明替换已完成、备份是残留，清理之。
fn recover_interrupted_replace(target: &Path, identity: &SourceIdentity) -> Result<bool> {
    let backup = backup_path(target);
    if !backup.exists() {
        return Ok(false);
    }
    if target.exists() {
        let _ = std::fs::remove_file(&backup);
        return Ok(false);
    }
    let part = part_path(target);
    let part_complete = part.exists()
        && std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) == identity.size
        && (identity.sha256.is_empty()
            || sha256_file(&part).map(|h| h == identity.sha256).unwrap_or(false));
    if part_complete {
        std::fs::rename(&part, target)?;
        let _ = std::fs::remove_file(&backup);
        ResumeManifest::remove(target);
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = super::durable::sync_dir(parent);
        }
        return Ok(true);
    }
    std::fs::rename(&backup, target)?;
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = super::durable::sync_dir(parent);
    }
    Ok(false)
}

/// 断电落在“目标已替换、清单未清”窗口：清单说已确认全部字节、
/// 半成品已不在、目标内容与源一致——传输其实已完成，清清单直接报 Done，
/// 而不是误判半成品缺失从头重传或拒绝。
fn already_completed(target: &Path, identity: &SourceIdentity) -> bool {
    let Some(manifest) = ResumeManifest::load(target) else {
        return false;
    };
    if !manifest.source.matches(identity) || manifest.confirmed_offset != identity.size {
        return false;
    }
    if part_path(target).exists() {
        return false;
    }
    target.exists()
        && std::fs::metadata(target).map(|m| m.len()).unwrap_or(0) == identity.size
        && (identity.sha256.is_empty()
            || sha256_file(target).map(|h| h == identity.sha256).unwrap_or(false))
}

pub fn copy_resumable(
    source_path: &Path,
    target: &Path,
    limiter: Option<&mut BandwidthLimiter>,
    pause: &dyn Fn() -> bool,
    cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<CopyOutcome> {
    // 同目标互斥两层：进程内按规范路径（别名/硬链接同锁）串行，
    // 跨进程按规范路径旁锁文件串行。等锁期间响应取消，且取消时
    // 不触碰对方进程的半成品/清单。
    let canonical = super::durable::canonical_target_key(target);
    let lock = super::durable::in_process_lock(target, &canonical);
    let Some(_guard) = super::durable::acquire_in_process(&lock, cancel) else {
        return Ok(CopyOutcome::Cancelled);
    };
    let _file_lock = match super::durable::cross_process_lock(
        &canonical,
        ".lm-part.lock",
        Some(cancel),
    )? {
        super::durable::LockWait::Acquired(g) => g,
        super::durable::LockWait::Cancelled => return Ok(CopyOutcome::Cancelled),
    };
    let identity = SourceIdentity::of_local_file(source_path)?;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    // 持锁后清理清单原子写的崩溃遗留临时文件（此时无其他写者）。
    super::durable::cleanup_stale_tmp(&manifest_path(target), std::time::Duration::ZERO);
    if recover_interrupted_replace(target, &identity)? || already_completed(target, &identity) {
        ResumeManifest::remove(target);
        on_progress(identity.size, identity.size);
        return Ok(CopyOutcome::Done {
            bytes: identity.size,
            resumed_from: identity.size,
            sha256: identity.sha256,
        });
    }
    let resumed_from = match resume_decision(target, &identity) {
        ResumeDecision::Fresh => 0,
        ResumeDecision::ResumeFrom(n) => n,
        ResumeDecision::Rejected(msg) => return Err(TransferError::Queue(msg)),
    };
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
    // 先把半成品现有长度落盘，再写清单：清单确认的偏移必须有数据支撑。
    dst.sync_data()?;
    let mut manifest = ResumeManifest {
        source: identity.clone(),
        target_path: target.to_string_lossy().into_owned(),
        confirmed_offset: resumed_from,
        updated_at: chrono_now(),
    };
    manifest.save(target)?;
    let mut limiter = limiter;
    // 限速时块大小随限速缩放（约每秒 10 块）：极低限速（如 1B/s）下
    // 一块只有 1 字节，不会先突发写出 256KiB 再慢慢还债，
    // 暂停/取消也在一块的等待内响应。
    let chunk_size = limiter
        .as_deref()
        .map(|l| l.suggested_chunk_size(256 * 1024))
        .unwrap_or(256 * 1024);
    let mut buf = vec![0u8; chunk_size];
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
            dst.sync_data()?;
            manifest.confirmed_offset = offset;
            manifest.updated_at = chrono_now();
            manifest.save(target)?;
            return Ok(CopyOutcome::Paused { confirmed_offset: offset });
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        // 限速预约在写入之前：等够这一块的时间额度才落盘，
        // 等待中暂停/取消则整块不写、偏移不前进，续传重读该块。
        if let Some(l) = limiter.as_deref_mut() {
            let stopped = l
                .throttle_interruptible(n as u64, &|| pause() || cancel())
                .is_none();
            if stopped {
                continue;
            }
        }
        dst.write_all(&buf[..n])?;
        offset += n as u64;
        // 清单每 4MiB 落一次；落清单前先 fsync 半成品数据，
        // 保证断电后清单确认的偏移内数据真实存在。
        // 崩溃最多重拷未确认的 4MiB，续传截断逻辑保证不拼接坏数据。
        if offset - manifest.confirmed_offset >= 4 * 1024 * 1024 {
            dst.sync_data()?;
            manifest.confirmed_offset = offset;
            manifest.updated_at = chrono_now();
            manifest.save(target)?;
        }
        on_progress(offset, identity.size);
    }
    // 终局：数据+元数据全落盘后才校验替换，断电不会留下
    // “目标已改名但内容是半截”的状态（改名后目录 fsync 见 verify）。
    dst.sync_all()?;
    drop(dst);
    verify_and_replace_locked(&part, target, &identity)?;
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
/// 独立调用时自取同目标双层锁，与并发拷贝/另一进程的替换互斥。
pub fn verify_and_replace(part: &Path, target: &Path, identity: &SourceIdentity) -> Result<()> {
    let canonical = super::durable::canonical_target_key(target);
    let lock = super::durable::in_process_lock(target, &canonical);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let _file_lock =
        match super::durable::cross_process_lock(&canonical, ".lm-part.lock", None)? {
            super::durable::LockWait::Acquired(g) => g,
            super::durable::LockWait::Cancelled => unreachable!("无取消回调不会取消"),
        };
    verify_and_replace_locked(part, target, identity)
}

/// 调用方已持有同目标双层锁时用（copy_resumable 内部）。
fn verify_and_replace_locked(part: &Path, target: &Path, identity: &SourceIdentity) -> Result<()> {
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
    // 改名前半成品数据全落盘：断电后目标要么是旧文件、要么是完整新文件。
    std::fs::OpenOptions::new().write(true).open(part)?.sync_all()?;
    // 同目录 rename 原子替换；Windows 上目标被占用时 rename 不能覆盖，
    // 先移走旧文件再换、失败回滚；断电落在窗口内由 recover_interrupted_replace 恢复
    #[cfg(windows)]
    {
        let backup = backup_path(target);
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
    // 目录 fsync 使改名断电后仍成立，再清清单（清单残留有 already_completed 兜底）。
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        super::durable::sync_dir(parent)?;
    }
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
    #[cfg(unix)]
    #[test]
    fn alias_targets_concurrent_copies_do_not_corrupt() {
        // 同一目标经符号链接目录与 x/../ 两种别名并发拷贝：
        // 规范路径同锁串行化，两份都应成功且内容完整（旧字面路径锁会踩踏）。
        let dir = temp_dir("alias");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("linkdir")).unwrap();
        let src = dir.join("src.bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let t1 = dir.join("linkdir/dst.bin");
        let t2 = dir.join("x/../real/dst.bin");
        let s1 = src.clone();
        let h1 = std::thread::spawn(move || {
            copy_resumable(&s1, &t1, None, &|| false, &|| false, &mut |_, _| {})
        });
        let s2 = src.clone();
        let h2 = std::thread::spawn(move || {
            copy_resumable(&s2, &t2, None, &|| false, &|| false, &mut |_, _| {})
        });
        for h in [h1, h2] {
            match h.join().unwrap().unwrap() {
                CopyOutcome::Done { bytes, .. } => assert_eq!(bytes, 300_000),
                other => panic!("别名并发拷贝应完成: {other:?}"),
            }
        }
        assert_eq!(std::fs::read(dir.join("real/dst.bin")).unwrap(), data);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn power_loss_states_recover() {
        // (a) 目标已替换、清单未清、半成品已不在：直接报 Done 不重传
        let dir = temp_dir("pl-done");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![3u8; 50_000]).unwrap();
        std::fs::write(&target, vec![3u8; 50_000]).unwrap();
        let identity = SourceIdentity::of_local_file(&src).unwrap();
        ResumeManifest {
            source: identity.clone(),
            target_path: target.to_string_lossy().into_owned(),
            confirmed_offset: identity.size,
            updated_at: 0,
        }
        .save(&target)
        .unwrap();
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
        match outcome {
            CopyOutcome::Done { resumed_from, .. } => assert_eq!(resumed_from, 50_000),
            other => panic!("应识别已完成: {other:?}"),
        }
        assert!(!manifest_path(&target).exists());
        std::fs::remove_dir_all(&dir).ok();

        // (b) 半成品缺失但清单偏移 >0（取消/断电清理窗口）：从头重传而非永久拒绝
        let dir = temp_dir("pl-fresh");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![4u8; 40_000]).unwrap();
        std::fs::write(&target, b"old").unwrap();
        let identity = SourceIdentity::of_local_file(&src).unwrap();
        ResumeManifest {
            source: identity,
            target_path: target.to_string_lossy().into_owned(),
            confirmed_offset: 20_000,
            updated_at: 0,
        }
        .save(&target)
        .unwrap();
        // 清单原子写的孤儿临时文件也应被顺带清理
        let orphan = crate::durable::append_suffix(&manifest_path(&target), ".tmp-99999-0");
        std::fs::write(&orphan, b"junk").unwrap();
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
        match outcome {
            CopyOutcome::Done { resumed_from, .. } => assert_eq!(resumed_from, 0),
            other => panic!("应从头重传完成: {other:?}"),
        }
        assert_eq!(std::fs::metadata(&target).unwrap().len(), 40_000);
        assert!(!orphan.exists());
        std::fs::remove_dir_all(&dir).ok();

        // (c) 主清单损坏、.bak 完好：按 .bak 偏移续传
        let dir = temp_dir("pl-bak");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![5u8; 60_000]).unwrap();
        std::fs::write(&target, b"old").unwrap();
        let identity = SourceIdentity::of_local_file(&src).unwrap();
        let manifest = ResumeManifest {
            source: identity,
            target_path: target.to_string_lossy().into_owned(),
            confirmed_offset: 30_000,
            updated_at: 0,
        };
        manifest.save(&target).unwrap();
        manifest.save(&target).unwrap(); // 第二次保存使 .bak 也有同一份
        std::fs::write(part_path(&target), vec![5u8; 30_000]).unwrap();
        std::fs::write(manifest_path(&target), b"{\"source\":").unwrap(); // 半截写
        assert_eq!(ResumeManifest::load(&target).unwrap().confirmed_offset, 30_000);
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
        match outcome {
            CopyOutcome::Done { resumed_from, .. } => assert_eq!(resumed_from, 30_000),
            other => panic!("应按 .bak 续传完成: {other:?}"),
        }
        assert_eq!(std::fs::read(&target).unwrap(), vec![5u8; 60_000]);
        std::fs::remove_dir_all(&dir).ok();

        // (d) 安全替换窗口断电：旧目标在备份、目标缺失、半成品未完
        //     → 旧目标移回后正常续传完成
        let dir = temp_dir("pl-backup");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![6u8; 70_000]).unwrap();
        std::fs::write(backup_path(&target), b"old-content").unwrap();
        std::fs::write(part_path(&target), vec![6u8; 10_000]).unwrap();
        let identity = SourceIdentity::of_local_file(&src).unwrap();
        ResumeManifest {
            source: identity,
            target_path: target.to_string_lossy().into_owned(),
            confirmed_offset: 10_000,
            updated_at: 0,
        }
        .save(&target)
        .unwrap();
        let outcome = copy_resumable(&src, &target, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
        match outcome {
            CopyOutcome::Done { resumed_from, .. } => assert_eq!(resumed_from, 10_000),
            other => panic!("应恢复旧目标后完成: {other:?}"),
        }
        assert_eq!(std::fs::read(&target).unwrap(), vec![6u8; 70_000]);
        assert!(!backup_path(&target).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extreme_low_rate_limiter_math_and_interrupt() {
        // 1B/s：块缩到 1 字节，预约等待逐块累积 0/1/2 秒
        let mut limiter = BandwidthLimiter::new(1);
        assert_eq!(limiter.suggested_chunk_size(256 * 1024), 1);
        assert_eq!(limiter.reserve(1), Duration::ZERO);
        let w2 = limiter.reserve(1);
        assert!(w2 > Duration::from_millis(900) && w2 <= Duration::from_secs(1), "{w2:?}");
        let w3 = limiter.reserve(1);
        assert!(w3 > Duration::from_millis(1900) && w3 <= Duration::from_secs(2), "{w3:?}");
        // 常见限速的块大小：约每秒 10 块，封顶 max
        assert_eq!(BandwidthLimiter::new(100).suggested_chunk_size(65_536), 10);
        assert_eq!(BandwidthLimiter::new(10_000_000).suggested_chunk_size(65_536), 65_536);
        assert_eq!(BandwidthLimiter::new(0).suggested_chunk_size(65_536), 65_536);
        // 超大预约不溢出 panic
        let mut limiter = BandwidthLimiter::new(1);
        assert!(limiter.reserve(u64::MAX) <= Duration::from_secs(100 * 366 * 86_400));
        // 可中断等待：stop 置位后迅速返回 None，不等满额度
        let mut limiter = BandwidthLimiter::new(1);
        assert_eq!(limiter.throttle(1), Duration::ZERO);
        let started = Instant::now();
        let stop_at = started + Duration::from_millis(60);
        let result = limiter.throttle_interruptible(1, &|| Instant::now() >= stop_at);
        assert!(result.is_none());
        assert!(started.elapsed() < Duration::from_millis(600), "{:?}", started.elapsed());
    }

    #[test]
    fn extreme_low_rate_copy_does_not_burst() {
        // 1000B/s 拷 3000 字节：中途半成品应只写了约速率×时间的量，
        // 而不是一整块突发写完（旧实现 256KiB 块一次写完）。
        let dir = temp_dir("lowrate");
        let src = dir.join("src.bin");
        let target = dir.join("dst.bin");
        std::fs::write(&src, vec![8u8; 3000]).unwrap();
        let src2 = src.clone();
        let target2 = target.clone();
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let mut limiter = BandwidthLimiter::new(1000);
            copy_resumable(&src2, &target2, Some(&mut limiter), &|| false, &|| false, &mut |_, _| {})
        });
        std::thread::sleep(Duration::from_millis(450));
        let part_len = std::fs::metadata(part_path(&target)).map(|m| m.len()).unwrap_or(0);
        assert!(
            part_len <= 900,
            "450ms 时半成品已 {part_len} 字节，1000B/s 下应 ≤900（突发未受控）"
        );
        let outcome = handle.join().unwrap().unwrap();
        assert!(matches!(outcome, CopyOutcome::Done { .. }));
        // 3000 字节 @1000B/s 约 2.9 秒（首块立即放行），不应瞬间完成
        assert!(started.elapsed() >= Duration::from_millis(2400), "{:?}", started.elapsed());
        assert_eq!(std::fs::read(&target).unwrap(), vec![8u8; 3000]);
        std::fs::remove_dir_all(&dir).ok();
    }

}
