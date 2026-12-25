//! SshConnection 的 SFTP 方法。

use super::*;
use tokio::io::{AsyncSeekExt, SeekFrom};


// ---- R01 续传来源验证 ----
// 半成品只有在元数据绑定（连接/源/目标/大小/mtime）不冲突、且已传
// 前缀与当前源逐字节一致时才续传；元数据缺失/损坏或前缀不一致时把
// 旧半成品隔离改名保留、另起新文件，绝不把孤立半成品拼进新文件。
// 元数据明确指向别的源/大小/mtime 时拒绝并保留原文件，请用户处理。
#[derive(Debug, PartialEq, Eq)]
enum ResumeDecision { Isolate(String), VerifyPrefix, Reject(String) }

fn resume_decision(meta: Option<&serde_json::Value>, size: u64, mtime: u64,
                   source: &str, dest: &str, conn: &str) -> ResumeDecision {
    let Some(v) = meta.filter(|v| v.is_object()) else {
        return ResumeDecision::Isolate("续传元数据缺失或损坏".into());
    };
    let Some(sz) = v["size"].as_u64() else {
        return ResumeDecision::Isolate("续传元数据缺少大小记录".into());
    };
    if sz != size {
        return ResumeDecision::Reject(format!(
            "源文件已变化（续传记录大小 {sz}，当前 {size}），拒绝拼接；请删除半成品后重新传输或另存"));
    }
    let mt = v["mtime"].as_u64().unwrap_or(0);
    if mt != 0 && mtime != 0 && mt != mtime {
        return ResumeDecision::Reject(format!(
            "源文件已变化（续传记录 mtime {mt}，当前 {mtime}），拒绝拼接；请删除半成品后重新传输或另存"));
    }
    for (field, expect, label) in [("source", source, "源路径"), ("dest", dest, "目标路径"),
                                   ("conn", conn, "连接")] {
        if let Some(got) = v[field].as_str().filter(|t| !t.is_empty()) {
            if got != expect {
                return ResumeDecision::Reject(format!(
                    "半成品属于其他{label}（记录 {got}，当前 {expect}），拒绝拼接；请删除半成品后重新传输或另存"));
            }
        }
    }
    ResumeDecision::VerifyPrefix
}

/// 同进程同目标并发守卫：第二个传输直接报错，避免两边写同一 .part。
struct TargetGuard(String);
fn target_locks() -> &'static Mutex<std::collections::HashSet<String>> {
    static LOCKS: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}
impl TargetGuard {
    fn acquire(key: String) -> Result<Self> {
        let mut set = target_locks().lock()
            .map_err(|_| SshError::Sftp("传输目标锁损坏".into()))?;
        if !set.insert(key.clone()) {
            return Err(SshError::InvalidParams(format!(
                "已有传输正在写同一目标（{key}），请等其完成或取消后再试")));
        }
        Ok(Self(key))
    }
}
impl Drop for TargetGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = target_locks().lock() { set.remove(&self.0); }
    }
}

fn orphan_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("orphan-{ms}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed))
}

/// 逐字节比对两条流的前 len 字节，返回 (是否一致, 前缀摘要)。
/// 摘要为 FNV-1a 64（仅作记录/排查，续传证明靠逐字节一致本身）。
async fn prefix_matches<A, B>(a: &mut A, b: &mut B, len: u64) -> Result<(bool, String)>
where A: tokio::io::AsyncRead + Unpin, B: tokio::io::AsyncRead + Unpin {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut left = len;
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    while left > 0 {
        let want = left.min(64 * 1024) as usize;
        let na = read_exact_up_to(a, &mut ba[..want]).await?;
        let nb = read_exact_up_to(b, &mut bb[..want]).await?;
        if na != want || nb != want || ba[..want] != bb[..want] {
            return Ok((false, format!("{hash:016x}")));
        }
        for &byte in &ba[..want] {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        left -= want as u64;
    }
    Ok((true, format!("{hash:016x}")))
}
async fn read_exact_up_to<R: tokio::io::AsyncRead + Unpin>(
    r: &mut R, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = r.read(&mut buf[filled..]).await?;
        if n == 0 { break; }
        filled += n;
    }
    Ok(filled)
}

impl SshConnection {
    fn conn_identity(&self) -> String {
        let fp = self.fingerprint.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
        if fp.is_empty() { self.params_host.clone() }
        else { format!("{}|{fp}", self.params_host) }
    }
    /// 隔离远端半成品：改名为 .part.orphan-* 保留，元数据随迁。
    /// 改名失败直接报错，绝不覆盖/删除无法验证的旧文件。
    async fn isolate_remote_part(
        &self, sftp: &russh_sftp::client::SftpSession, part: &str, meta_path: &str,
    ) -> Result<String> {
        for _ in 0..8 {
            let orphan = format!("{part}.{}", orphan_suffix());
            if sftp.metadata(orphan.clone()).await.is_ok() { continue; }
            sftp.rename(part.to_string(), orphan.clone()).await
                .map_err(|e| SshError::Sftp(format!(
                    "无法验证半成品 {part} 来源且隔离改名失败: {e}；请手动处理该文件后重试")))?;
            let _ = sftp.rename(meta_path.to_string(),
                format!("{orphan}.lmmeta")).await;
            return Ok(orphan);
        }
        Err(SshError::Sftp(format!("隔离半成品 {part} 失败：找不到空闲隔离名")))
    }
    /// 提交远端 .part 为目标：先试直接改名；目标存在时先把旧目标
    /// 隔离备份、改名成功才删备份，失败恢复旧目标，不丢原文件。
    async fn commit_remote_part(
        &self, sftp: &russh_sftp::client::SftpSession, part: &str, dest: &str,
    ) -> Result<()> {
        if sftp.rename(part.to_string(), dest.to_string()).await.is_ok() {
            return Ok(());
        }
        if sftp.metadata(dest.to_string()).await.is_err() {
            // 目标不存在仍改名失败：如实报错，.part 保留可续传
            return Err(SshError::Sftp(format!(
                "传输完成改名失败：{part} -> {dest}（半成品已保留）")));
        }
        let backup = format!("{dest}.{}", orphan_suffix());
        sftp.rename(dest.to_string(), backup.clone()).await
            .map_err(|e| SshError::Sftp(format!("备份旧目标 {dest} 失败: {e}")))?;
        match sftp.rename(part.to_string(), dest.to_string()).await {
            Ok(()) => { let _ = sftp.remove_file(backup).await; Ok(()) }
            Err(e) => {
                let _ = sftp.rename(backup.clone(), dest.to_string()).await;
                Err(SshError::Sftp(format!(
                    "传输完成改名失败: {e}；旧目标已恢复，半成品保留在 {part}")))
            }
        }
    }
}

impl SshConnection {
    async fn sftp(&self) -> Result<russh_sftp::client::SftpSession> {
        let channel = self
            .handle
            .read()
            .await
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))
    }

    pub async fn sftp_list(&self, remote_dir: &str) -> Result<Vec<SftpEntry>> {
        let sftp = self.sftp().await?;
        let entries = sftp
            .read_dir(if remote_dir.is_empty() { "." } else { remote_dir })
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(entries
            .map(|e| {
                let md = e.metadata();
                SftpEntry {
                    name: e.file_name(),
                    is_dir: md.is_dir(),
                    is_symlink: e.file_type().is_symlink(),
                    size: md.size,
                    mtime_unix: md.mtime.map(u64::from),
                    permissions: md.permissions.map(|p| p & 0o7777),
                    uid: md.uid,
                    gid: md.gid,
                    owner: md.user.clone(),
                    group: md.group.clone(),
                }
            })
            .collect())
    }

    /// 上传本地文件到远端路径，返回字节数。
    pub async fn sftp_upload(&self, local: &Path, remote: &str) -> Result<u64> {
        self.sftp_upload_with_progress(local, remote, |_, _| {}).await
    }

    /// 分块上传本地文件到远端路径（远端文件存在时截断覆盖），返回字节数。
    /// 进度回调口径见文件头 `copy_with_progress` 说明。
    pub async fn sftp_upload_with_progress(
        &self,
        local: &Path,
        remote: &str,
        cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.sftp_upload_cancellable(local, remote, None, cb).await
    }

    /// 同 [`Self::sftp_upload_with_progress`]，另带取消信号：置位后在
    /// 下一块边界中止、删除远端半成品文件、返回 [`SshError::Cancelled`]。
    pub async fn sftp_upload_cancellable(
        &self,
        local: &Path,
        remote: &str,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        self.sftp_upload_on(&sftp, local, remote, cancel.as_ref(), true, &mut cb)
            .await
    }

    async fn sftp_upload_on(
        &self,
        sftp: &russh_sftp::client::SftpSession,
        local: &Path,
        remote: &str,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        let mut file = tokio::fs::File::open(local).await?;
        let metadata = file.metadata().await?;
        if !metadata.is_file() {
            return Err(SshError::InvalidParams(format!(
                "本地路径不是文件: {}", local.display())));
        }
        let total = metadata.len();
        let mtime = metadata.modified().ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs()).unwrap_or(0);
        // 真断点续传（R01）：写远端 `<remote>.part`，完成校验后改名。
        // 元数据绑定连接/源/目标/大小/mtime；续传前已传前缀须与本地源
        // 逐字节一致。无法验证来源的半成品隔离保留、另起新文件。
        let conn_id = self.conn_identity();
        let _target_guard = TargetGuard::acquire(format!("upload:{conn_id}:{remote}"))?;
        let part = format!("{remote}.part");
        let meta_path = format!("{part}.lmmeta");
        let existing = sftp.metadata(part.clone()).await.ok()
            .and_then(|md| md.size).unwrap_or(0);
        let fresh_meta = |prefix_len: u64, digest: &str| serde_json::json!({
            "v": 2, "size": total, "mtime": mtime, "source": local.to_string_lossy(),
            "dest": remote, "conn": conn_id, "prefixLen": prefix_len,
            "prefixDigest": digest,
        }).to_string();
        let mut offset = 0u64;
        if existing > 0 {
            if existing > total {
                return Err(SshError::InvalidParams(format!(
                    "远端半成品 {part} 大小 {existing} 超过源文件 {total}，拒绝续传；请删除半成品后重试")));
            }
            let meta = sftp.read(meta_path.clone()).await.ok()
                .and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok());
            match resume_decision(meta.as_ref(), total, mtime,
                                  &local.to_string_lossy(), remote, &conn_id) {
                ResumeDecision::Reject(msg) =>
                    return Err(SshError::InvalidParams(msg)),
                ResumeDecision::Isolate(_) => {
                    self.isolate_remote_part(sftp, &part, &meta_path).await?;
                    let _ = sftp.write(meta_path.clone(),
                        fresh_meta(0, "").as_bytes()).await;
                }
                ResumeDecision::VerifyPrefix => {
                    let mut part_file = sftp.open(part.clone()).await
                        .map_err(|e| SshError::Sftp(e.to_string()))?;
                    file.seek(SeekFrom::Start(0)).await?;
                    let (same, digest) =
                        prefix_matches(&mut file, &mut part_file, existing).await?;
                    drop(part_file);
                    if same {
                        offset = existing;
                        let _ = sftp.write(meta_path.clone(),
                            fresh_meta(existing, &digest).as_bytes()).await;
                    } else {
                        self.isolate_remote_part(sftp, &part, &meta_path).await?;
                        let _ = sftp.write(meta_path.clone(),
                            fresh_meta(0, "").as_bytes()).await;
                    }
                }
            }
        } else {
            let _ = sftp.write(meta_path.clone(), fresh_meta(0, "").as_bytes()).await;
        }
        file.seek(SeekFrom::Start(offset)).await?;
        let mut remote_file = sftp
            .open_with_flags(part.clone(),
                russh_sftp::protocol::OpenFlags::CREATE | russh_sftp::protocol::OpenFlags::WRITE)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        remote_file.seek(SeekFrom::Start(offset)).await
            .map_err(|e| SshError::Sftp(format!("远端 .part seek 到 {offset} 失败: {e}")))?;
        let copied = copy_cancellable_from(
            &mut file, &mut remote_file, total, offset, cancel, emit_initial, cb).await;
        let shutdown = remote_file.shutdown().await
            .map_err(|e| SshError::Sftp(e.to_string()));
        match copied {
            Ok(n) => {
                shutdown?;
                // 校验 .part 实际大小后改名为目标（先试直接改名，目标存在则删后改名）
                let part_size = sftp.metadata(part.clone()).await.ok()
                    .and_then(|md| md.size).unwrap_or(0);
                if part_size != total {
                    return Err(SshError::Sftp(format!(
                        "上传校验失败：{part} 大小 {part_size} != 源文件 {total}，半成品已保留可续传")));
                }
                self.commit_remote_part(sftp, &part, remote).await?;
                let _ = sftp.remove_file(meta_path).await;
                Ok(n)
            }
            Err(e) => {
                // 暂停/取消/失败：默认保留 .part 可续传；用户明确选删才删，
                // 删除失败如实报错（不吞）。
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    if let Err(del) = sftp.remove_file(part.clone()).await {
                        return Err(SshError::Sftp(format!(
                            "传输已中止，但删除半成品 {part} 失败: {del}（可手动重试删除）")));
                    }
                    let _ = sftp.remove_file(meta_path).await;
                }
                Err(map_copy_err(e))
            }
        }
    }

    /// 下载远端文件到本地路径，返回字节数。
    pub async fn sftp_download(&self, remote: &str, local: &Path) -> Result<u64> {
        self.sftp_download_with_progress(remote, local, |_, _| {})
            .await
    }

    /// 分块下载远端文件到本地路径，返回字节数。本地父目录不存在时自动创建。
    /// `total` 为打开后 fstat 探得的远端大小，探测失败时为 0（未知）。
    pub async fn sftp_download_with_progress(
        &self,
        remote: &str,
        local: &Path,
        cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.sftp_download_cancellable(remote, local, None, cb).await
    }

    /// 同 [`Self::sftp_download_with_progress`]，另带取消信号：置位后
    /// 中止、删除本地半成品文件、返回 [`SshError::Cancelled`]。
    pub async fn sftp_download_cancellable(
        &self,
        remote: &str,
        local: &Path,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        self.sftp_download_on(&sftp, remote, local, cancel.as_ref(), true, &mut cb)
            .await
    }

    async fn sftp_download_on(
        &self,
        sftp: &russh_sftp::client::SftpSession,
        remote: &str,
        local: &Path,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        let mut remote_file = sftp.open(remote).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let md = remote_file.metadata().await.ok();
        let total = md.as_ref().and_then(|m| m.size).unwrap_or(0);
        let remote_mtime = md.as_ref().and_then(|m| m.mtime).map(u64::from).unwrap_or(0);
        if let Some(parent) = local.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        // 真断点续传（R01）：本地 `<local>.part` + sidecar 元数据。
        // 绑定/前缀逐字节验证同上传；无法验证的半成品隔离保留另起。
        let conn_id = self.conn_identity();
        let _target_guard = TargetGuard::acquire(
            format!("download:{conn_id}:{}", local.display()))?;
        let part = PathBuf::from(format!("{}.part", local.display()));
        let meta_path = PathBuf::from(format!("{}.lmmeta", part.display()));
        let existing = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        let fresh_meta = |prefix_len: u64, digest: &str| serde_json::json!({
            "v": 2, "size": total, "mtime": remote_mtime, "source": remote,
            "dest": local.to_string_lossy(), "conn": conn_id,
            "prefixLen": prefix_len, "prefixDigest": digest,
        }).to_string();
        let isolate_local = |part: &PathBuf, meta_path: &PathBuf| {
            let part = part.clone(); let meta_path = meta_path.clone();
            async move {
                for _ in 0..8 {
                    let orphan = PathBuf::from(
                        format!("{}.{}", part.display(), orphan_suffix()));
                    if tokio::fs::metadata(&orphan).await.is_ok() { continue; }
                    tokio::fs::rename(&part, &orphan).await.map_err(|e|
                        SshError::Io(std::io::Error::new(e.kind(), format!(
                            "无法验证半成品 {} 来源且隔离改名失败: {e}；请手动处理该文件后重试",
                            part.display()))))?;
                    let _ = tokio::fs::rename(&meta_path,
                        format!("{}.lmmeta", orphan.display())).await;
                    return Ok::<(), SshError>(());
                }
                Err(SshError::Sftp("隔离本地半成品失败：找不到空闲隔离名".into()))
            }
        };
        let mut offset = 0u64;
        if existing > 0 {
            if total == 0 {
                // 远端大小未知，无法验证半成品来源：隔离另起，不覆盖
                isolate_local(&part, &meta_path).await?;
            } else if existing > total {
                return Err(SshError::InvalidParams(format!(
                    "本地半成品 {} 大小 {existing} 超过远端文件 {total}，拒绝续传；请删除半成品后重试",
                    part.display())));
            } else {
                let meta = tokio::fs::read_to_string(&meta_path).await.ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
                match resume_decision(meta.as_ref(), total, remote_mtime,
                                      remote, &local.to_string_lossy(), &conn_id) {
                    ResumeDecision::Reject(msg) =>
                        return Err(SshError::InvalidParams(msg)),
                    ResumeDecision::Isolate(_) => {
                        isolate_local(&part, &meta_path).await?;
                        let _ = tokio::fs::write(&meta_path, fresh_meta(0, "")).await;
                    }
                    ResumeDecision::VerifyPrefix => {
                        let mut part_file = tokio::fs::File::open(&part).await?;
                        remote_file.seek(SeekFrom::Start(0)).await
                            .map_err(|e| SshError::Sftp(format!("远端 seek 失败: {e}")))?;
                        let (same, digest) = prefix_matches(
                            &mut remote_file, &mut part_file, existing).await?;
                        drop(part_file);
                        if same {
                            offset = existing;
                            let _ = tokio::fs::write(&meta_path,
                                fresh_meta(existing, &digest)).await;
                        } else {
                            isolate_local(&part, &meta_path).await?;
                            let _ = tokio::fs::write(&meta_path,
                                fresh_meta(0, "")).await;
                        }
                    }
                }
            }
        } else if total > 0 {
            let _ = tokio::fs::write(&meta_path, fresh_meta(0, "")).await;
        }
        if offset > 0 {
            remote_file.seek(SeekFrom::Start(offset)).await
                .map_err(|e| SshError::Sftp(format!("远端 seek 到 {offset} 失败: {e}")))?;
        } else {
            remote_file.seek(SeekFrom::Start(0)).await
                .map_err(|e| SshError::Sftp(format!("远端 seek 失败: {e}")))?;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true).write(true).open(&part).await?;
        file.seek(SeekFrom::Start(offset)).await?;
        if offset == 0 { file.set_len(0).await?; }
        let copied = copy_cancellable_from(
            &mut remote_file, &mut file, total, offset, cancel, emit_initial, cb).await;
        match copied {
            Ok(n) => {
                file.flush().await?;
                drop(file);
                if total > 0 && n != total {
                    return Err(SshError::Sftp(format!(
                        "下载校验失败：已传 {n} != 远端大小 {total}，半成品已保留可续传")));
                }
                // 提交改名：直接改名优先；目标占用/已存在导致失败时
                // 先备份旧目标、成功才删备份，失败恢复旧目标。
                if tokio::fs::rename(&part, local).await.is_err() {
                    let backup = PathBuf::from(
                        format!("{}.{}", local.display(), orphan_suffix()));
                    tokio::fs::rename(local, &backup).await?;
                    match tokio::fs::rename(&part, local).await {
                        Ok(()) => { let _ = tokio::fs::remove_file(&backup).await; }
                        Err(e) => {
                            let _ = tokio::fs::rename(&backup, local).await;
                            return Err(SshError::Io(std::io::Error::new(e.kind(),
                                format!("下载完成改名失败: {e}；旧目标已恢复，半成品保留在 {}",
                                    part.display()))));
                        }
                    }
                }
                let _ = tokio::fs::remove_file(&meta_path).await;
                Ok(n)
            }
            Err(e) => {
                drop(file);
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    if let Err(del) = tokio::fs::remove_file(&part).await {
                        return Err(SshError::Io(std::io::Error::new(del.kind(),
                            format!("传输已中止，但删除半成品 {} 失败: {del}（可手动重试删除）", part.display()))));
                    }
                    let _ = tokio::fs::remove_file(&meta_path).await;
                }
                Err(map_copy_err(e))
            }
        }
    }

    /// 远端递归建目录（mkdir -p 语义）：已存在的目录跳过，
    /// 路径段是文件时报错。相对路径按登录目录起算。
    async fn sftp_mkdir_p_on(
        &self,
        sftp: &russh_sftp::client::SftpSession,
        remote: &str,
    ) -> Result<()> {
        validate_remote_path(remote, "remote")?;
        let trimmed = remote.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "." {
            return Ok(());
        }
        let absolute = trimmed.starts_with('/');
        let mut cur = if absolute { String::new() } else { ".".to_string() };
        for part in trimmed.split('/').filter(|p| !p.is_empty() && *p != ".") {
            cur = if cur.is_empty() {
                format!("/{part}")
            } else if cur == "." {
                part.to_string()
            } else {
                format!("{cur}/{part}")
            };
            match sftp.metadata(cur.clone()).await {
                Ok(md) if md.is_dir() => continue,
                Ok(_) => {
                    return Err(SshError::InvalidParams(format!(
                        "远端路径已存在且不是目录: {cur}"
                    )))
                }
                Err(_) => {
                    if let Err(e) = sftp.create_dir(cur.clone()).await {
                        // 并发/竞态下可能已被建好：复查为目录则放行。
                        match sftp.metadata(cur.clone()).await {
                            Ok(md) if md.is_dir() => continue,
                            _ => return Err(SshError::Sftp(e.to_string())),
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// 目录递归上传：本地目录内容传到远端目录（不存在自动递归创建，
    /// 已存在则合并覆盖同名文件）。进度为总口径 `(已传字节, 全部文件总字节)`，
    /// 开始回调 `(0, total)`，每块与每文件完成时回调。
    /// 符号链接到目录跳过（防环），链接到文件传内容。深度上限 32 层。
    pub async fn sftp_upload_dir_with_progress(
        &self,
        local_dir: &Path,
        remote_dir: &str,
        cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        self.sftp_upload_dir_cancellable(local_dir, remote_dir, None, cb)
            .await
    }

    /// 同 [`Self::sftp_upload_dir_with_progress`]，带取消信号：中止时
    /// 删除正在传的远端半成品文件，已完成文件保留，返回 Cancelled。
    pub async fn sftp_upload_dir_cancellable(
        &self,
        local_dir: &Path,
        remote_dir: &str,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        validate_remote_path(remote_dir, "remote_dir")?;
        let (dirs, files, total) = scan_local_dir(local_dir)?;
        let sftp = self.sftp().await?;
        self.sftp_mkdir_p_on(&sftp, remote_dir).await?;
        for rel in &dirs {
            if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
                return Err(SshError::Cancelled);
            }
            let remote = join_remote_path(remote_dir, &rel.to_string_lossy().replace('\\', "/"));
            self.sftp_mkdir_p_on(&sftp, &remote).await?;
        }
        cb(0, total);
        let mut done: u64 = 0;
        for (rel, _size) in &files {
            let remote = join_remote_path(remote_dir, &rel.to_string_lossy().replace('\\', "/"));
            let offset = done;
            let mut file_cb = |t: u64, _file_total: u64| cb(offset + t, total);
            let n = self
                .sftp_upload_on(
                    &sftp,
                    &local_dir.join(rel),
                    &remote,
                    cancel.as_ref(),
                    false,
                    &mut file_cb,
                )
                .await?;
            done += n;
            cb(done, total);
        }
        Ok(DirTransferStats {
            files: files.len() as u64,
            dirs: dirs.len() as u64 + 1,
            bytes: done,
        })
    }

    /// 目录递归下载：先递归扫描远端算总字节，再逐文件下载到本地目录
    /// （不存在自动创建，已存在合并覆盖）。进度为总口径。
    /// 远端符号链接跳过（防环/防越界），深度上限 32 层；
    /// 条目名含 `/` 或为 `..` 时报错（防恶意服务器路径穿越）。
    pub async fn sftp_download_dir_with_progress(
        &self,
        remote_dir: &str,
        local_dir: &Path,
        cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        self.sftp_download_dir_cancellable(remote_dir, local_dir, None, cb)
            .await
    }

    /// 同 [`Self::sftp_download_dir_with_progress`]，带取消信号：中止时
    /// 删除正在下载的本地半成品文件，已完成文件保留，返回 Cancelled。
    pub async fn sftp_download_dir_cancellable(
        &self,
        remote_dir: &str,
        local_dir: &Path,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        validate_remote_path(remote_dir, "remote_dir")?;
        let sftp = self.sftp().await?;
        // 扫描阶段收集 (相对路径, 大小) 与目录列表。
        fn collect<'a>(
            sftp: &'a russh_sftp::client::SftpSession,
            remote: String,
            rel: PathBuf,
            depth: usize,
            dirs: &'a mut Vec<PathBuf>,
            files: &'a mut Vec<(PathBuf, u64)>,
            total: &'a mut u64,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
            Box::pin(async move {
                if depth > 32 {
                    return Err(SshError::InvalidParams("目录递归超过 32 层".into()));
                }
                let entries = sftp
                    .read_dir(remote.clone())
                    .await
                    .map_err(|e| SshError::Sftp(e.to_string()))?;
                let mut items: Vec<_> = entries.collect();
                items.sort_by_key(|e| e.file_name());
                for entry in items {
                    let name = entry.file_name();
                    if name == "." || name == ".." {
                        continue;
                    }
                    if name.contains('/') || name.contains('\\') {
                        return Err(SshError::Sftp(format!("远端条目名非法: {name}")));
                    }
                    let md = entry.metadata();
                    if entry.file_type().is_symlink() {
                        continue;
                    }
                    let child_rel = rel.join(&name);
                    let child_remote = join_remote_path(&remote, &name);
                    if md.is_dir() {
                        dirs.push(child_rel.clone());
                        collect(sftp, child_remote, child_rel, depth + 1, dirs, files, total)
                            .await?;
                    } else {
                        let size = md.size.unwrap_or(0);
                        *total += size;
                        files.push((child_rel, size));
                    }
                }
                Ok(())
            })
        }
        let (mut dirs, mut files, mut total) = (Vec::new(), Vec::new(), 0u64);
        collect(
            &sftp,
            remote_dir.trim_end_matches('/').to_string(),
            PathBuf::new(),
            0,
            &mut dirs,
            &mut files,
            &mut total,
        )
        .await?;
        tokio::fs::create_dir_all(local_dir).await?;
        for rel in &dirs {
            tokio::fs::create_dir_all(local_dir.join(rel)).await?;
        }
        cb(0, total);
        let mut done: u64 = 0;
        for (rel, _size) in &files {
            let remote = join_remote_path(
                remote_dir.trim_end_matches('/'),
                &rel.to_string_lossy().replace('\\', "/"),
            );
            let offset = done;
            let mut file_cb = |t: u64, _file_total: u64| cb(offset + t, total);
            let n = self
                .sftp_download_on(
                    &sftp,
                    &remote,
                    &local_dir.join(rel),
                    cancel.as_ref(),
                    false,
                    &mut file_cb,
                )
                .await?;
            done += n;
            cb(done, total);
        }
        Ok(DirTransferStats {
            files: files.len() as u64,
            dirs: dirs.len() as u64 + 1,
            bytes: done,
        })
    }

    /// 在远端新建一级目录。父目录必须已存在，目标已存在时由服务器报错，
    /// 不做递归创建（递归创建见目录上传内部的 mkdir -p）。
    pub async fn sftp_mkdir(&self, remote: &str) -> Result<()> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        sftp.create_dir(remote)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))
    }

    /// 删除远端文件或目录：目录递归清空子条目后删目录本身
    /// （符号链接只删链接、不跟随；深度上限 32 层）。
    /// 拒绝删除 `/`、`.`、`..`。
    pub async fn sftp_remove(&self, remote: &str) -> Result<()> {
        validate_removable_path(remote)?;
        let sftp = self.sftp().await?;
        self.sftp_remove_on(&sftp, remote.trim_end_matches('/'), 0).await
    }

    fn sftp_remove_on<'a>(
        &'a self,
        sftp: &'a russh_sftp::client::SftpSession,
        remote: &'a str,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            if depth > 32 {
                return Err(SshError::InvalidParams(format!(
                    "递归删除深度超过 32 层: {remote}"
                )));
            }
            let md = sftp
                .symlink_metadata(remote.to_string())
                .await
                .map_err(|e| SshError::Sftp(e.to_string()))?;
            if md.is_dir() && !md.is_symlink() {
                let entries = sftp
                    .read_dir(remote.to_string())
                    .await
                    .map_err(|e| SshError::Sftp(e.to_string()))?;
                for entry in entries {
                    let name = entry.file_name();
                    if name == "." || name == ".." {
                        continue;
                    }
                    if name.contains('/') || name.contains('\\') {
                        return Err(SshError::Sftp(format!("远端条目名非法: {name}")));
                    }
                    let child = join_remote_path(remote, &name);
                    self.sftp_remove_on(sftp, &child, depth + 1).await?;
                }
                sftp.remove_dir(remote.to_string())
                    .await
                    .map_err(|e| SshError::Sftp(e.to_string()))
            } else {
                sftp.remove_file(remote.to_string())
                    .await
                    .map_err(|e| SshError::Sftp(e.to_string()))
            }
        })
    }

    /// 远端重命名/移动（文件或目录）。目标已存在时能否覆盖取决于服务器
    /// （标准 SFTP rename 通常拒绝覆盖，OpenSSH 扩展可能覆盖），
    /// 本方法不预检、不兜底，直接透传服务器结果。
    /// 跨目录移动、覆盖目标等场景请走命令层 `remote_file_op` 的 `move`
    /// （远程 `mv`，语义与 shell 一致）。
    pub async fn sftp_rename(&self, old_path: &str, new_path: &str) -> Result<()> {
        validate_remote_path(old_path, "old_path")?;
        validate_remote_path(new_path, "new_path")?;
        let sftp = self.sftp().await?;
        sftp.rename(old_path, new_path)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))
    }
}

impl SshConnection {
    /// SFTP stat 单路径（属性面板：mtime/权限/属主/大小）。
    pub async fn sftp_stat(&self, remote: &str) -> Result<SftpEntry> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        let md = sftp.symlink_metadata(remote.to_string()).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(SftpEntry {
            name: remote.rsplit(['/', '\\']).next().unwrap_or(remote).to_string(),
            is_dir: md.is_dir(), is_symlink: md.is_symlink(), size: md.size,
            mtime_unix: md.mtime.map(u64::from),
            permissions: md.permissions.map(|p| p & 0o7777),
            uid: md.uid, gid: md.gid, owner: md.user.clone(), group: md.group.clone(),
        })
    }
    /// SFTP setstat 改权限并回读校验（不走 shell，受限账号可用）。
    pub async fn sftp_chmod(&self, remote: &str, mode: u32) -> Result<u32> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        let mut attrs = russh_sftp::protocol::FileAttributes::default();
        attrs.permissions = Some(mode & 0o7777);
        sftp.set_metadata(remote.to_string(), attrs).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let md = sftp.metadata(remote.to_string()).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(md.permissions.map(|p| p & 0o7777).unwrap_or(0))
    }
    /// SFTP setstat 改属主/属组（uid/gid，服务端权限允许时），回读校验。
    pub async fn sftp_chown(&self, remote: &str, uid: Option<u32>, gid: Option<u32>) -> Result<(Option<u32>, Option<u32>)> {
        validate_remote_path(remote, "remote")?;
        let sftp = self.sftp().await?;
        let mut attrs = russh_sftp::protocol::FileAttributes::default();
        attrs.uid = uid;
        attrs.gid = gid;
        sftp.set_metadata(remote.to_string(), attrs).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let md = sftp.metadata(remote.to_string()).await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok((md.uid, md.gid))
    }
    /// 远端复制（SFTP 中继流式读写，不走 shell、不落本地文件）：
    /// 受限 shell / Windows OpenSSH 只要 SFTP 可用即可复制。
    pub async fn sftp_copy_remote(&self, from: &str, to: &str,
        cancel: Option<TransferCancel>, mut cb: impl FnMut(u64, u64)) -> Result<u64> {
        validate_remote_path(from, "from")?;
        validate_remote_path(to, "to")?;
        let sftp = self.sftp().await?;
        let mut src = sftp.open(from).await.map_err(|e| SshError::Sftp(e.to_string()))?;
        let total = src.metadata().await.ok().and_then(|m| m.size).unwrap_or(0);
        let conn_id = self.conn_identity();
        let _target_guard = TargetGuard::acquire(format!("copy:{conn_id}:{to}"))?;
        let part = format!("{to}.part");
        let meta_path = format!("{part}.lmmeta");
        let existing = sftp.metadata(part.clone()).await.ok()
            .and_then(|md| md.size).unwrap_or(0);
        // R01：远端复制同样不拼孤立半成品，前缀逐字节一致才续
        let mut offset = 0u64;
        if existing > 0 {
            if total == 0 || existing > total {
                self.isolate_remote_part(&sftp, &part, &meta_path).await?;
            } else {
                let mut part_file = sftp.open(part.clone()).await
                    .map_err(|e| SshError::Sftp(e.to_string()))?;
                src.seek(SeekFrom::Start(0)).await?;
                let (same, _) = prefix_matches(&mut src, &mut part_file, existing).await?;
                drop(part_file);
                if same { offset = existing; }
                else { self.isolate_remote_part(&sftp, &part, &meta_path).await?; }
            }
        }
        src.seek(SeekFrom::Start(offset)).await?;
        let mut dst = sftp.open_with_flags(part.clone(),
            russh_sftp::protocol::OpenFlags::CREATE | russh_sftp::protocol::OpenFlags::WRITE)
            .await.map_err(|e| SshError::Sftp(e.to_string()))?;
        dst.seek(SeekFrom::Start(offset)).await?;
        let copied = copy_cancellable_from(&mut src, &mut dst, total, offset,
            cancel.as_ref(), true, &mut cb).await;
        let _ = dst.shutdown().await;
        match copied {
            Ok(n) => {
                if total > 0 && n != total {
                    return Err(SshError::Sftp(format!(
                        "远端复制校验失败：已传 {n} != 源大小 {total}，半成品已保留")));
                }
                self.commit_remote_part(&sftp, &part, to).await?;
                Ok(n)
            }
            Err(e) => Err(map_copy_err(e)),
        }
    }
}

/// 按远端 OS 拼接路径：Windows OpenSSH 用反斜杠与盘符规则，POSIX 用 `/`。
pub fn join_remote_path_os(base: &str, name: &str, windows: bool) -> String {
    if windows {
        let base = base.replace('/', "\\");
        if base.is_empty() || base == "." { return name.replace('/', "\\"); }
        format!("{}\\{}", base.trim_end_matches('\\'), name.replace('/', "\\"))
    } else {
        join_remote_path(base, name)
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;
    fn meta(v: serde_json::Value) -> serde_json::Value { v }
    #[test]
    fn orphan_without_meta_is_isolated_not_spliced() {
        assert!(matches!(resume_decision(None, 8, 1, "src", "dst", "c"),
            ResumeDecision::Isolate(_)));
        let corrupt = meta(serde_json::json!("junk"));
        assert!(matches!(resume_decision(Some(&corrupt), 8, 1, "src", "dst", "c"),
            ResumeDecision::Isolate(_)));
        let no_size = meta(serde_json::json!({"mtime": 1}));
        assert!(matches!(resume_decision(Some(&no_size), 8, 1, "src", "dst", "c"),
            ResumeDecision::Isolate(_)));
    }
    #[test]
    fn mismatched_binding_is_rejected() {
        for v in [
            serde_json::json!({"size": 9, "mtime": 1}),
            serde_json::json!({"size": 8, "mtime": 2}),
            serde_json::json!({"size": 8, "mtime": 1, "source": "other"}),
            serde_json::json!({"size": 8, "mtime": 1, "dest": "other"}),
            serde_json::json!({"size": 8, "mtime": 1, "conn": "other-host"}),
        ] {
            assert!(matches!(resume_decision(Some(&v), 8, 1, "src", "dst", "c"),
                ResumeDecision::Reject(_)), "{v}");
        }
    }
    #[test]
    fn matching_or_legacy_meta_requires_prefix_check() {
        let v = meta(serde_json::json!({"v":2,"size":8,"mtime":1,
            "source":"src","dest":"dst","conn":"c"}));
        assert_eq!(resume_decision(Some(&v), 8, 1, "src", "dst", "c"),
            ResumeDecision::VerifyPrefix);
        // 旧格式只有 size/mtime：不直接信任，仍须前缀逐字节一致
        let legacy = meta(serde_json::json!({"size":8,"mtime":1}));
        assert_eq!(resume_decision(Some(&legacy), 8, 1, "src", "dst", "c"),
            ResumeDecision::VerifyPrefix);
    }
    #[tokio::test]
    async fn prefix_compare_is_byte_exact() {
        let mut a = std::io::Cursor::new(b"BBBBBBBB".to_vec());
        let mut b = std::io::Cursor::new(b"AAAA".to_vec());
        assert!(!prefix_matches(&mut a, &mut b, 4).await.unwrap().0);
        let mut a = std::io::Cursor::new(b"BBBBBBBB".to_vec());
        let mut b = std::io::Cursor::new(b"BBBB".to_vec());
        assert!(prefix_matches(&mut a, &mut b, 4).await.unwrap().0);
        // 半成品比声明短（并发截断）也不续
        let mut a = std::io::Cursor::new(b"BBBBBBBB".to_vec());
        let mut b = std::io::Cursor::new(b"BB".to_vec());
        assert!(!prefix_matches(&mut a, &mut b, 4).await.unwrap().0);
    }
    #[test]
    fn concurrent_same_target_rejected() {
        let g = TargetGuard::acquire("test:target".into()).unwrap();
        assert!(TargetGuard::acquire("test:target".into()).is_err());
        drop(g);
        assert!(TargetGuard::acquire("test:target".into()).is_ok());
    }
}
