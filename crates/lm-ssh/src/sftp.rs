//! SshConnection 的 SFTP 方法。

use super::*;
use tokio::io::{AsyncSeekExt, SeekFrom};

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
        // 真断点续传：写远端 `<remote>.part`，完成校验大小后改名。
        // 续传元数据 `<remote>.part.lmmeta` 记录源大小+mtime，源变化时拒绝拼接。
        let part = format!("{remote}.part");
        let meta_path = format!("{part}.lmmeta");
        let existing = sftp.metadata(part.clone()).await.ok()
            .and_then(|md| md.size).unwrap_or(0);
        if existing > 0 {
            if let Ok(text) = sftp.read(meta_path.clone()).await {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&text) {
                    let (sz, mt) = (v["size"].as_u64().unwrap_or(0), v["mtime"].as_u64().unwrap_or(0));
                    if sz != total || (mt != 0 && mtime != 0 && mt != mtime) {
                        return Err(SshError::InvalidParams(format!(
                            "源文件已变化（续传记录大小 {sz}/mtime {mt}，当前 {total}/{mtime}），拒绝拼接；请删除远端 {part} 后重新上传或另存")));
                    }
                }
            }
            if existing > total {
                return Err(SshError::InvalidParams(format!(
                    "远端半成品 {part} 大小 {existing} 超过源文件 {total}，拒绝续传；请删除半成品后重试")));
            }
        } else {
            let meta = serde_json::json!({"size": total, "mtime": mtime, "source": local.to_string_lossy()});
            let _ = sftp.write(meta_path.clone(), meta.to_string().as_bytes()).await;
        }
        let offset = existing;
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
                if sftp.rename(part.clone(), remote.to_string()).await.is_err() {
                    let _ = sftp.remove_file(remote.to_string()).await;
                    sftp.rename(part.clone(), remote.to_string()).await
                        .map_err(|e| SshError::Sftp(format!("上传完成改名失败: {e}")))?;
                }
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
        // 真断点续传：本地 `<local>.part` + sidecar 元数据，校验后改名。
        let part = PathBuf::from(format!("{}.part", local.display()));
        let meta_path = PathBuf::from(format!("{}.lmmeta", part.display()));
        let existing = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if existing > 0 && total > 0 {
            if let Ok(text) = tokio::fs::read_to_string(&meta_path).await {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    let (sz, mt) = (v["size"].as_u64().unwrap_or(0), v["mtime"].as_u64().unwrap_or(0));
                    if (sz != 0 && sz != total) || (mt != 0 && remote_mtime != 0 && mt != remote_mtime) {
                        return Err(SshError::InvalidParams(format!(
                            "远端源文件已变化（续传记录大小 {sz}/mtime {mt}，当前 {total}/{remote_mtime}），拒绝拼接；请删除本地 {} 后重新下载或另存",
                            part.display())));
                    }
                }
            }
            if existing > total {
                return Err(SshError::InvalidParams(format!(
                    "本地半成品 {} 大小 {existing} 超过远端文件 {total}，拒绝续传；请删除半成品后重试",
                    part.display())));
            }
        } else if total > 0 {
            let meta = serde_json::json!({"size": total, "mtime": remote_mtime, "source": remote});
            let _ = tokio::fs::write(&meta_path, meta.to_string()).await;
        }
        let offset = if total > 0 { existing } else { 0 };
        if offset > 0 {
            remote_file.seek(SeekFrom::Start(offset)).await
                .map_err(|e| SshError::Sftp(format!("远端 seek 到 {offset} 失败: {e}")))?;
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
                // 原子改名（同目录 rename 覆盖目标）
                tokio::fs::rename(&part, local).await?;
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
        let part = format!("{to}.part");
        let existing = sftp.metadata(part.clone()).await.ok()
            .and_then(|md| md.size).unwrap_or(0);
        let offset = if total > 0 && existing <= total { existing } else { 0 };
        if offset > 0 { src.seek(SeekFrom::Start(offset)).await?; }
        let mut dst = sftp.open_with_flags(part.clone(),
            russh_sftp::protocol::OpenFlags::CREATE | russh_sftp::protocol::OpenFlags::WRITE)
            .await.map_err(|e| SshError::Sftp(e.to_string()))?;
        dst.seek(SeekFrom::Start(offset)).await?;
        let copied = copy_cancellable_from(&mut src, &mut dst, total, offset,
            cancel.as_ref(), true, &mut cb).await;
        let _ = dst.shutdown().await;
        match copied {
            Ok(n) => {
                if sftp.rename(part.clone(), to.to_string()).await.is_err() {
                    let _ = sftp.remove_file(to.to_string()).await;
                    sftp.rename(part, to.to_string()).await
                        .map_err(|e| SshError::Sftp(e.to_string()))?;
                }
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
