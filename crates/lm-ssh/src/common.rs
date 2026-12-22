//! 统一错误、传输取消、分块拷贝与本地目录扫描。

use super::*;

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("参数校验失败: {0}")]
    InvalidParams(String),
    #[error("SSH 连接失败: {0}")]
    Connect(String),
    #[error("SSH 认证失败: {0}")]
    Auth(String),
    #[error("主机密钥校验失败: 期望 {expected}, 实际 {actual}")]
    HostKeyMismatch { expected: String, actual: String },
    /// 未知主机密钥（认证前阻断，未发送凭据）：命令层转结构化弹窗。
    #[error("HOST_KEY_UNKNOWN:{0}")]
    HostKeyUnknown(String),
    /// 主机密钥已变更（认证前阻断）：JSON 含新旧指纹。
    #[error("HOST_KEY_CHANGED:{0}")]
    HostKeyChanged(String),
    #[error("SSH 通道错误: {0}")]
    Channel(String),
    #[error("SFTP 错误: {0}")]
    Sftp(String),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("连接超时")]
    Timeout,
    #[error("传输已取消")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, SshError>;

/// 分块传输的块大小（字节）。
pub(crate) const TRANSFER_CHUNK_SIZE: usize = 64 * 1024;

/// 传输进度回调签名统一为 `(transferred, total)`：
/// `transferred` 为已成功写入目标端的累计字节数（单调不减），
/// `total` 为文件总字节数；总大小未知时 `total == 0`
/// （注意空文件的 `total` 也是 0，调用方以返回值/完成状态区分）。
/// 回调在开始时先以 `(0, total)` 调用一次，之后每写完一块调用一次，
/// 因此最后一块写完时 `transferred` 即为实际传输字节数。
/// 传输取消信号：克隆共享同一标志。命令层注册表持有克隆，
/// `transfer_cancel` 置位后，传输循环在下一块（64 KiB）边界中止，
/// 调用方清理半成品并返回 [`SshError::Cancelled`]。
/// 传输控制句柄（暂停/继续/取消/限速共用同一共享状态，克隆即同一任务）。
/// 暂停只停分块循环（等待），不关连接、不删 `.part`；取消才中止，
/// `delete_part` 决定半成品去留（取消时由用户明确选择，默认保留可续传）。
#[derive(Debug, Clone, Default)]
pub struct TransferCancel {
    pub(crate) flag: Arc<AtomicBool>,
    pub(crate) paused: Arc<AtomicBool>,
    pub(crate) delete_part: Arc<AtomicBool>,
    /// 单任务限速（字节/秒，0=不限）；运行中可改，下一块即生效。
    pub(crate) rate_bps: Arc<AtomicU64>,
    /// 全局限速共享桶（命令层注入同一 Arc 时所有任务共用）。
    pub(crate) global_rate_bps: Arc<AtomicU64>,
}

impl TransferCancel {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.flag.store(true, Ordering::SeqCst); }
    pub fn cancel_deleting_part(&self) {
        self.delete_part.store(true, Ordering::SeqCst);
        self.cancel();
    }
    pub fn is_cancelled(&self) -> bool { self.flag.load(Ordering::SeqCst) }
    pub fn pause(&self) { self.paused.store(true, Ordering::SeqCst); }
    pub fn resume(&self) { self.paused.store(false, Ordering::SeqCst); }
    pub fn is_paused(&self) -> bool { self.paused.load(Ordering::SeqCst) }
    pub fn should_delete_part(&self) -> bool { self.delete_part.load(Ordering::SeqCst) }
    pub fn set_rate_bps(&self, bps: u64) { self.rate_bps.store(bps, Ordering::SeqCst); }
    pub fn rate_bps(&self) -> u64 { self.rate_bps.load(Ordering::SeqCst) }
    pub fn set_global_rate_bps(&self, bps: u64) { self.global_rate_bps.store(bps, Ordering::SeqCst); }
    pub fn effective_rate_bps(&self) -> u64 {
        match (self.rate_bps(), self.global_rate_bps.load(Ordering::SeqCst)) {
            (0, g) => g, (r, 0) => r, (r, g) => r.min(g),
        }
    }
    /// 暂停等待：暂停期间每 50ms 醒一次查取消；取消返回 Err。
    pub async fn wait_paused(&self) -> std::io::Result<()> {
        while self.is_paused() {
            if self.is_cancelled() { return Err(cancelled_io()); }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if self.is_cancelled() { return Err(cancelled_io()); }
        Ok(())
    }
}

/// 令牌桶限速器：按已传字节与起始时刻算应睡时长（支持运行中改速：
/// 改速时以当前已传字节为新基线，避免改速瞬间补睡/突发放行）。
#[derive(Debug)]
pub struct RateLimiter {
    started: tokio::time::Instant,
    base_bytes: u64,
    last_rate: u64,
}
impl RateLimiter {
    pub fn new() -> Self { Self { started: tokio::time::Instant::now(), base_bytes: 0, last_rate: 0 } }
    pub async fn throttle(&mut self, transferred: u64, cancel: &TransferCancel) -> std::io::Result<()> {
        let rate_bps = cancel.effective_rate_bps();
        if rate_bps == 0 { self.last_rate = 0; return Ok(()); }
        if rate_bps != self.last_rate {
            self.last_rate = rate_bps;
            self.started = tokio::time::Instant::now();
            self.base_bytes = transferred;
            return Ok(());
        }
        let sent = transferred.saturating_sub(self.base_bytes) as f64;
        let expected = Duration::from_secs_f64(sent / rate_bps as f64);
        // 分段睡，低限速下取消/暂停也能在 100ms 内响应
        loop {
            cancel.wait_paused().await?;
            let elapsed = self.started.elapsed();
            if expected <= elapsed { break; }
            tokio::time::sleep((expected - elapsed).min(Duration::from_millis(100))).await;
        }
        Ok(())
    }
}

/// 目录递归传输结果统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirTransferStats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

pub(crate) fn cancelled_io() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "传输已取消")
}

pub(crate) fn map_copy_err(e: std::io::Error) -> SshError {
    if e.kind() == std::io::ErrorKind::Interrupted {
        SshError::Cancelled
    } else {
        SshError::Io(e)
    }
}

#[allow(dead_code)]
pub(crate) async fn copy_with_progress<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    copy_cancellable(reader, writer, total, None, true, cb).await
}

/// `emit_initial=false` 时不回调 `(0, total)`（目录传输逐文件复用时，
/// 由外层统一以总进度口径回调，避免每文件进度归零）。
pub(crate) async fn copy_cancellable<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    cancel: Option<&TransferCancel>,
    emit_initial: bool,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    copy_cancellable_from(reader, writer, total, 0, cancel, emit_initial, cb).await
}

/// 同 copy_cancellable，但已确认偏移 `start_offset` 计入进度
/// （断点续传：reader/writer 已 seek 到偏移处，进度从偏移起算）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn copy_cancellable_from<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    start_offset: u64,
    cancel: Option<&TransferCancel>,
    emit_initial: bool,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    if let Some(c) = cancel { c.wait_paused().await?; }
    if emit_initial { cb(start_offset, total); }
    let mut buf = vec![0u8; TRANSFER_CHUNK_SIZE];
    let mut transferred: u64 = start_offset;
    let mut limiter = RateLimiter::new();
    loop {
        if let Some(c) = cancel { c.wait_paused().await?; }
        let n = reader.read(&mut buf).await?;
        if n == 0 { break; }
        if let Some(c) = cancel { c.wait_paused().await?; }
        writer.write_all(&buf[..n]).await?;
        transferred += n as u64;
        cb(transferred, total);
        if let Some(c) = cancel {
            limiter.throttle(transferred, c).await?;
        }
    }
    writer.flush().await?;
    Ok(transferred)
}

/// 拼接远端 POSIX 路径。
pub fn join_remote_path(base: &str, name: &str) -> String {
    if base.is_empty() || base == "." {
        name.to_string()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), name)
    }
}

/// 递归删除的路径守卫：拒绝根目录与 `.`/`..`。
pub(crate) fn validate_removable_path(path: &str) -> Result<()> {
    validate_remote_path(path, "remote")?;
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(SshError::InvalidParams(format!("拒绝删除该路径: {path}")));
    }
    Ok(())
}

/// 本地目录递归扫描：返回 (相对目录列表, (相对路径, 大小) 文件列表, 总字节)。
/// 符号链接到文件按文件内容传；符号链接到目录跳过（防环）；其余特殊文件跳过。
/// 深度上限 32 层，超限报错。结果按相对路径排序，传输顺序确定。
pub fn scan_local_dir(root: &Path) -> Result<(Vec<PathBuf>, Vec<(PathBuf, u64)>, u64)> {
    let meta = std::fs::metadata(root)?;
    if !meta.is_dir() {
        return Err(SshError::InvalidParams(format!(
            "本地路径不是目录: {}",
            root.display()
        )));
    }
    fn walk(
        root: &Path,
        dir: &Path,
        depth: usize,
        dirs: &mut Vec<PathBuf>,
        files: &mut Vec<(PathBuf, u64)>,
        total: &mut u64,
    ) -> Result<()> {
        if depth > 32 {
            return Err(SshError::InvalidParams("目录递归超过 32 层".into()));
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                dirs.push(rel);
                walk(root, &path, depth + 1, dirs, files, total)?;
            } else if ft.is_file() || (ft.is_symlink() && std::fs::metadata(&path).map(|m| m.is_file()).unwrap_or(false)) {
                let size = std::fs::metadata(&path)?.len();
                *total += size;
                files.push((rel, size));
            }
            // 符号链接到目录/断链/特殊文件：跳过，不跟随。
        }
        Ok(())
    }
    let (mut dirs, mut files, mut total) = (Vec::new(), Vec::new(), 0u64);
    walk(root, root, 0, &mut dirs, &mut files, &mut total)?;
    Ok((dirs, files, total))
}

pub(crate) fn validate_remote_path(path: &str, field: &str) -> Result<()> {
    if path.trim().is_empty() {
        return Err(SshError::InvalidParams(format!("{field} 不能为空")));
    }
    Ok(())
}
