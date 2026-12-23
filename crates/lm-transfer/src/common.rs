//! 分块拷贝（进度/取消）、远端路径校验与统一错误类型。

use super::*;

/// 分块传输的块大小（字节）。
pub(crate) const TRANSFER_CHUNK_SIZE: usize = 64 * 1024;

/// 传输进度回调签名统一为 `(transferred, total)`：
/// `transferred` 为已成功写入目标端的累计字节数（单调不减），
/// `total` 为文件总字节数；总大小未知时 `total == 0`
/// （注意空文件的 `total` 也是 0，调用方以返回值/完成状态区分）。
/// 回调在开始时先以 `(0, total)` 调用一次，之后每写完一块调用一次，
/// 因此最后一块写完时 `transferred` 即为实际传输字节数。
#[allow(dead_code)]
pub(crate) async fn copy_with_progress<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    copy_cancellable(reader, writer, total, None, true, cb).await
}

/// 块边界取消/暂停/限速语义（与 lm-ssh 一致）：暂停等待不关连接，
/// 限速令牌桶，读阻塞时 500ms 轮询使取消在 2 秒内响应；
/// `idle_timeout` 为无数据超时（FTP 读超时），None 不限。
pub(crate) async fn copy_cancellable<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    cancel: Option<&TransferCancel>,
    emit_initial: bool,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    copy_cancellable_from(reader, writer, total, 0, cancel, emit_initial, None, cb).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn copy_cancellable_from<R, W>(
    reader: &mut R,
    writer: &mut W,
    total: u64,
    start_offset: u64,
    cancel: Option<&TransferCancel>,
    emit_initial: bool,
    idle_timeout: Option<std::time::Duration>,
    cb: &mut impl FnMut(u64, u64),
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    if let Some(c) = cancel {
        c.wait_paused().await?;
    }
    if emit_initial {
        cb(start_offset, total);
    }
    let mut buf = vec![0u8; TRANSFER_CHUNK_SIZE];
    let mut transferred: u64 = start_offset;
    let mut limiter = lm_ssh::RateLimiter::new();
    let mut idle = std::time::Duration::ZERO;
    loop {
        if let Some(c) = cancel {
            c.wait_paused().await?;
        }
        // 极低限速时缩小读块（约每秒 10 块）：否则先突发一整块
        // 64KiB 再长时间还债，实际速率与进度严重失真。限速运行中可改，
        // 每轮按当前生效值取块大小。
        let chunk = cancel
            .map(|c| crate::durable::rate_chunk_size(c.effective_rate_bps(), TRANSFER_CHUNK_SIZE))
            .unwrap_or(TRANSFER_CHUNK_SIZE);
        let read_fut = reader.read(&mut buf[..chunk]);
        let n = match tokio::time::timeout(std::time::Duration::from_millis(500), read_fut).await {
            Ok(r) => {
                idle = std::time::Duration::ZERO;
                r?
            }
            Err(_) => {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    return Err(cancelled_io());
                }
                idle += std::time::Duration::from_millis(500);
                if let Some(limit) = idle_timeout {
                    if idle >= limit {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            format!("传输读超时（{} 秒无数据）", limit.as_secs()),
                        ));
                    }
                }
                continue;
            }
        };
        if n == 0 {
            break;
        }
        if let Some(c) = cancel {
            c.wait_paused().await?;
        }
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

pub(crate) fn cancelled_io() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "传输已取消")
}

pub(crate) fn map_copy_err(e: std::io::Error) -> TransferError {
    if e.kind() == std::io::ErrorKind::Interrupted {
        TransferError::Cancelled
    } else {
        TransferError::Io(e)
    }
}

pub(crate) fn validate_remote(remote: &str) -> Result<()> {
    if remote.trim().is_empty() {
        return Err(TransferError::InvalidParams("remote 不能为空".into()));
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("参数校验失败: {0}")]
    InvalidParams(String),
    #[error("FTP 错误: {0}")]
    Ftp(String),
    #[error("SCP 错误: {0}")]
    Scp(String),
    #[error("SSH 错误: {0}")]
    Ssh(#[from] lm_ssh::SshError),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("队列状态错误: {0}")]
    Queue(String),
    #[error("传输已取消")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, TransferError>;

pub(crate) fn ftp<T>(r: suppaftp::FtpResult<T>) -> Result<T> {
    r.map_err(|e| TransferError::Ftp(e.to_string()))
}
