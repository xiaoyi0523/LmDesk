//! SCP 经典协议（基于 lm-ssh exec 通道）。

use super::*;

// ---------- SCP（经典协议，基于 lm-ssh exec 通道） ----------
//
// 方案说明：不用本地 `scp` 子进程——那需要另行处理密码/私钥口令/
// host key 交互且无法复用已认证连接；这里在已认证的 SSH 连接上开
// exec 通道跑远端 `scp -t/-f`（OpenSSH 服务端仍支持经典 sink/source
// 模式），认证与连接缓存与 SFTP 完全一致。流式分块传输（不整文件
// 进内存），支持进度、取消（关通道 + 清半成品）、目录递归（D/E 记录）。

pub(crate) fn shell_quote(s: &str) -> String {
    shell_quote_remote(s)
}

/// 带缓冲的通道读取器：SCP 协议需要按字节/按行读 ack 与文件头。
pub(crate) struct ScpReader {
    pub(crate) channel: ExecChannel,
    pub(crate) buf: VecDeque<u8>,
}

impl ScpReader {
    pub(crate) async fn fill(&mut self) -> Result<bool> {
        match self.channel.read().await? {
            Some(chunk) => {
                self.buf.extend(chunk);
                Ok(true)
            }
            None => Ok(false),
        }
    }
    pub(crate) async fn read_byte(&mut self) -> Result<u8> {
        while self.buf.is_empty() {
            if !self.fill().await? {
                return Err(TransferError::Scp("通道提前关闭".into()));
            }
        }
        Ok(self.buf.pop_front().unwrap())
    }
    /// 最多读 `max` 字节（流式写文件用），通道关闭且无缓冲时返回空。
    pub(crate) async fn read_up_to(&mut self, max: usize) -> Result<Vec<u8>> {
        while self.buf.is_empty() {
            if !self.fill().await? {
                return Ok(Vec::new());
            }
        }
        let take = max.min(self.buf.len());
        Ok(self.buf.drain(..take).collect())
    }
    pub(crate) async fn read_line(&mut self) -> Result<String> {
        let mut line = Vec::new();
        loop {
            let b = self.read_byte().await?;
            if b == b'\n' {
                break;
            }
            line.push(b);
            if line.len() > 8192 {
                return Err(TransferError::Scp("协议行过长".into()));
            }
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }
    /// 读 SCP ack：0=OK，1/2=错误（后跟一行消息）。
    pub(crate) async fn read_ack(&mut self) -> Result<()> {
        match self.read_byte().await? {
            0 => Ok(()),
            code => {
                let msg = self.read_line().await.unwrap_or_default();
                Err(TransferError::Scp(format!("远端拒绝 (code={code}): {msg}")))
            }
        }
    }
}

/// SCP 传输结果：总字节与文件数（目录递归时为全部文件合计）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScpTransferResult {
    pub bytes: u64,
    pub files: u64,
}

pub struct ScpClient {
    pub(crate) conn: Arc<SshConnection>,
}

impl ScpClient {
    pub async fn connect(params: &SshParams) -> Result<Self> {
        Ok(Self {
            conn: Arc::new(SshConnection::connect(params).await?),
        })
    }

    pub fn from_connection(conn: SshConnection) -> Self {
        Self { conn: Arc::new(conn) }
    }

    /// 复用命令层缓存的已认证连接（不新建 SSH 连接）。
    pub fn from_arc_connection(conn: Arc<SshConnection>) -> Self {
        Self { conn }
    }

    /// 上传本地文件或目录（自动识别；目录递归 D/E 记录）。
    /// `remote` 为已存在目录时落到 `remote/<本地名>`，否则按目标路径落。
    pub async fn upload(&self, local: &Path, remote: &str) -> Result<u64> {
        Ok(self
            .upload_cancellable(local, remote, None, |_, _| {})
            .await?
            .bytes)
    }

    /// 同 [`Self::upload`]，带总进度回调与取消信号。取消时关通道中止
    /// 远端 scp，并尽力删除远端半成品（单文件删文件；目录删整个目标
    /// 目录——仅当目标是本次新建的 `remote/<本地名>` 时才整删，
    /// 直接传到已有目录路径时只删其中同名子项，避免误删既有内容）。
    pub async fn upload_cancellable(
        &self,
        local: &Path,
        remote: &str,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64) + Send,
    ) -> Result<ScpTransferResult> {
        validate_remote(remote)?;
        let meta = tokio::fs::metadata(local).await?;
        let name = local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| TransferError::InvalidParams("本地路径无文件名".into()))?;
        // 预扫描算总字节（文件为自身大小，目录为递归合计）。
        let total: u64 = if meta.is_dir() {
            lm_ssh::scan_local_dir(local)?.2
        } else if meta.is_file() {
            meta.len()
        } else {
            return Err(TransferError::InvalidParams(format!(
                "本地路径不是文件或目录: {}",
                local.display()
            )));
        };
        // 单文件：优先同一 SSH 连接的 SFTP 通道真续传（.part+偏移）；
        // 远端禁用 SFTP 时走 exec 通道按偏移追加（见 upload_exec_resume）。
        if meta.is_file() {
            let remote_is_dir = self.conn
                .exec_command(&format!("test -d {}", shell_quote(remote)))
                .await.map(|o| o.exit_code == Some(0)).unwrap_or(false);
            let actual = if remote_is_dir {
                join_remote(remote.trim_end_matches('/'), &name)
            } else {
                remote.trim_end_matches('/').to_string()
            };
            if self.conn.sftp_stat(".").await.is_ok() {
                let n = self.conn.sftp_upload_cancellable(
                    local, &actual, cancel.clone(), &mut cb).await?;
                return Ok(ScpTransferResult { bytes: n, files: 1 });
            }
            let n = self.upload_exec_resume(local, &actual, cancel.as_ref(), &mut cb).await?;
            return Ok(ScpTransferResult { bytes: n, files: 1 });
        }
        // 判断 remote 是否已存在目录，决定实际落点（清理半成品用）。
        let remote_is_dir = self
            .conn
            .exec_command(&format!("test -d {}", shell_quote(remote)))
            .await
            .map(|o| o.exit_code == Some(0))
            .unwrap_or(false);
        let actual = if remote_is_dir {
            join_remote(remote.trim_end_matches('/'), &name)
        } else {
            remote.trim_end_matches('/').to_string()
        };
        let channel = self
            .conn
            .open_exec_channel(&format!(
                "scp {}-t {}",
                if meta.is_dir() { "-r " } else { "" },
                shell_quote(remote)
            ))
            .await?;
        let mut reader = ScpReader {
            channel,
            buf: VecDeque::new(),
        };
        cb(0, total);
        let mut state = ScpUpState {
            done: 0,
            total,
            files: 0,
        };
        let result = async {
            reader.read_ack().await?;
            if meta.is_dir() {
                self.scp_send_dir(&mut reader, local, &name, cancel.as_ref(), &mut state, &mut cb)
                    .await?;
            } else {
                self.scp_send_file(&mut reader, local, &name, cancel.as_ref(), &mut state, &mut cb)
                    .await?;
            }
            reader.channel.eof().await?;
            Ok::<(), TransferError>(())
        }
        .await;
        match result {
            Ok(()) => Ok(ScpTransferResult {
                bytes: state.done,
                files: state.files,
            }),
            Err(e) => {
                let _ = reader.channel.close().await;
                // 暂停/取消默认保留半成品可续传；用户明确选删才删，
                // 删除失败如实报错不吞。
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    let out = self.conn
                        .exec_command(&format!("rm -rf -- {}", shell_quote(&actual)))
                        .await;
                    if out.map(|o| o.exit_code != Some(0)).unwrap_or(true) {
                        return Err(TransferError::Scp(format!(
                            "传输已中止，但删除远端半成品 {actual} 失败（可手动重试删除）")));
                    }
                }
                Err(e)
            }
        }
    }

    pub(crate) fn scp_send_dir<'a>(
        &'a self,
        reader: &'a mut ScpReader,
        local_dir: &'a Path,
        name: &'a str,
        cancel: Option<&'a TransferCancel>,
        state: &'a mut ScpUpState,
        cb: &'a mut (dyn FnMut(u64, u64) + Send),
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                return Err(TransferError::Cancelled);
            }
            reader
                .channel
                .write(format!("D0755 0 {name}\n").as_bytes())
                .await?;
            reader.read_ack().await?;
            let mut entries: Vec<_> =
                std::fs::read_dir(local_dir)?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let child_name = entry.file_name().to_string_lossy().into_owned();
                let ft = entry.file_type()?;
                if ft.is_dir() {
                    self.scp_send_dir(reader, &path, &child_name, cancel, state, cb)
                        .await?;
                } else if ft.is_file()
                    || (ft.is_symlink()
                        && std::fs::metadata(&path).map(|m| m.is_file()).unwrap_or(false))
                {
                    self.scp_send_file(reader, &path, &child_name, cancel, state, cb)
                        .await?;
                }
                // 符号链接到目录/特殊文件跳过（防环）。
            }
            reader.channel.write(b"E\n").await?;
            reader.read_ack().await?;
            Ok(())
        })
    }

    pub(crate) async fn scp_send_file(
        &self,
        reader: &mut ScpReader,
        local: &Path,
        name: &str,
        cancel: Option<&TransferCancel>,
        state: &mut ScpUpState,
        cb: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<()> {
        let mut file = tokio::fs::File::open(local).await?;
        let size = file.metadata().await?.len();
        reader
            .channel
            .write(format!("C0644 {size} {name}\n").as_bytes())
            .await?;
        reader.read_ack().await?;
        let mut buf = vec![0u8; TRANSFER_CHUNK_SIZE];
        let mut limiter = lm_ssh::RateLimiter::new();
        loop {
            if let Some(c) = cancel { c.wait_paused().await.map_err(map_copy_err)?; }
            let chunk = cancel
                .map(|c| crate::durable::rate_chunk_size(c.effective_rate_bps(), TRANSFER_CHUNK_SIZE))
                .unwrap_or(TRANSFER_CHUNK_SIZE);
            let n = file.read(&mut buf[..chunk]).await?;
            if n == 0 {
                break;
            }
            reader.channel.write(&buf[..n]).await?;
            state.done += n as u64;
            cb(state.done, state.total);
            if let Some(c) = cancel {
                limiter.throttle(state.done, c).await.map_err(map_copy_err)?;
            }
        }
        reader.channel.write(&[0]).await?;
        reader.read_ack().await?;
        state.files += 1;
        cb(state.done, state.total);
        Ok(())
    }

    /// 下载远端文件到本地路径，返回字节数。
    pub async fn download(&self, remote: &str, local: &Path) -> Result<u64> {
        Ok(self
            .download_cancellable(remote, local, false, None, |_, _| {})
            .await?
            .bytes)
    }

    /// 下载远端文件（`recursive=false`，local 为目标文件路径）或目录
    /// （`recursive=true`，local 为目标目录，内容落到 `local/<远端名>`，
    /// 与 `scp -r host:dir local/` 语义一致）。带进度与取消：取消时
    /// 关通道、删本地半成品（文件删文件；目录删 `local/<远端名>` 整棵）。
    /// 目录总字节事先未知，进度 `total=0` 表示未知，transferred 真实累计。
    pub async fn download_cancellable(
        &self,
        remote: &str,
        local: &Path,
        recursive: bool,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64) + Send,
    ) -> Result<ScpTransferResult> {
        validate_remote(remote)?;
        if !recursive {
            if self.conn.sftp_stat(remote).await.is_ok() {
                let n = self.conn.sftp_download_cancellable(
                    remote, local, cancel.clone(), &mut cb).await?;
                return Ok(ScpTransferResult { bytes: n, files: 1 });
            }
            let n = self.download_exec_resume(remote, local, cancel.as_ref(), &mut cb).await?;
            return Ok(ScpTransferResult { bytes: n, files: 1 });
        }
        let channel = self
            .conn
            .open_exec_channel(&format!(
                "scp {}-f {}",
                if recursive { "-r " } else { "" },
                shell_quote(remote)
            ))
            .await?;
        let mut reader = ScpReader {
            channel,
            buf: VecDeque::new(),
        };
        let mut state = ScpUpState {
            done: 0,
            total: 0,
            files: 0,
        };
        // 目录模式的清理目标：local/<远端名>（收到 D 记录后才知道名字，
        // 先用 remote 末段预估，协议名与之相同）。
        let remote_name = remote
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("download")
            .to_string();
        let cleanup_target: std::path::PathBuf = if recursive {
            local.join(&remote_name)
        } else {
            local.to_path_buf()
        };
        let result = async {
            reader.channel.write(&[0]).await?;
            if recursive {
                tokio::fs::create_dir_all(local).await?;
                self.scp_recv_entry(&mut reader, local, cancel.as_ref(), &mut state, &mut cb)
                    .await?;
            } else {
                // 单文件：协议流里第一条 C 记录直接写到 local。
                self.scp_recv_file_to(&mut reader, local, cancel.as_ref(), &mut state, &mut cb)
                    .await?;
            }
            reader.channel.eof().await?;
            Ok::<(), TransferError>(())
        }
        .await;
        match result {
            Ok(()) => Ok(ScpTransferResult {
                bytes: state.done,
                files: state.files,
            }),
            Err(e) => {
                let _ = reader.channel.close().await;
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    let r = if recursive {
                        tokio::fs::remove_dir_all(&cleanup_target).await
                    } else {
                        tokio::fs::remove_file(&cleanup_target).await
                    };
                    if let Err(del) = r {
                        return Err(TransferError::Io(std::io::Error::new(del.kind(),
                            format!("传输已中止，但删除半成品 {} 失败: {del}", cleanup_target.display()))));
                    }
                }
                Err(e)
            }
        }
    }

    /// 读一条协议记录（C 文件 / D 目录）并落盘；E 由目录循环处理，
    /// 不进这里。返回是否读到记录（通道结束为 false）。
    pub(crate) fn scp_recv_entry<'a>(
        &'a self,
        reader: &'a mut ScpReader,
        local_dir: &'a Path,
        cancel: Option<&'a TransferCancel>,
        state: &'a mut ScpUpState,
        cb: &'a mut (dyn FnMut(u64, u64) + Send),
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(async move {
            loop {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    return Err(TransferError::Cancelled);
                }
                // 首字节可能是 ack 错误（1/2 + 消息行）或记录类型。
                let first = match reader.read_byte().await {
                    Ok(b) => b,
                    Err(_) => return Ok(false),
                };
                match first {
                    b'T' => {
                        // 时间戳行：读完 ack 后继续等记录。
                        let _ = reader.read_line().await?;
                        reader.channel.write(&[0]).await?;
                        continue;
                    }
                    1 | 2 => {
                        let msg = reader.read_line().await.unwrap_or_default();
                        return Err(TransferError::Scp(format!(
                            "远端拒绝 (code={first}): {msg}"
                        )));
                    }
                    b'C' | b'D' => {
                        let rest = reader.read_line().await?;
                        // rest 形如 "0644 <size> <name>"
                        let mut it = rest.splitn(3, ' ');
                        let _mode = it.next();
                        let size: u64 = it
                            .next()
                            .and_then(|v| v.trim().parse().ok())
                            .ok_or_else(|| {
                                TransferError::Scp(format!("无法解析协议头: {rest}"))
                            })?;
                        let name = it.next().unwrap_or("").trim().to_string();
                        if name.is_empty()
                            || name == "."
                            || name == ".."
                            || name.contains('/')
                            || name.contains('\\')
                        {
                            return Err(TransferError::Scp(format!(
                                "远端条目名非法: {name}"
                            )));
                        }
                        reader.channel.write(&[0]).await?;
                        if first == b'D' {
                            let dir = local_dir.join(&name);
                            tokio::fs::create_dir_all(&dir).await?;
                            loop {
                                // 子记录或 E 结束标记：先窥探首字节需与
                                // scp_recv_entry 共享，故用内部循环读。
                                if self
                                    .scp_recv_child_or_end(
                                        reader, &dir, cancel, state, cb,
                                    )
                                    .await?
                                {
                                    break;
                                }
                            }
                        } else {
                            self.scp_recv_body(
                                reader,
                                &local_dir.join(&name),
                                size,
                                cancel,
                                state,
                                cb,
                            )
                            .await?;
                        }
                        return Ok(true);
                    }
                    other => {
                        return Err(TransferError::Scp(format!(
                            "意外的协议字节: {other}"
                        )))
                    }
                }
            }
        })
    }

    /// 目录内读下一条：E 返回 true（目录结束），C/D 处理后返回 false。
    pub(crate) fn scp_recv_child_or_end<'a>(
        &'a self,
        reader: &'a mut ScpReader,
        local_dir: &'a Path,
        cancel: Option<&'a TransferCancel>,
        state: &'a mut ScpUpState,
        cb: &'a mut (dyn FnMut(u64, u64) + Send),
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                return Err(TransferError::Cancelled);
            }
            let first = reader.read_byte().await?;
            if first == b'E' {
                let _ = reader.read_line().await?; // E 后换行
                reader.channel.write(&[0]).await?;
                return Ok(true);
            }
            // 非 E：把首字节塞回缓冲，交给通用记录处理。
            reader.buf.push_front(first);
            let got = self
                .scp_recv_entry(reader, local_dir, cancel, state, cb)
                .await?;
            if !got {
                return Err(TransferError::Scp("目录记录中途通道关闭".into()));
            }
            Ok(false)
        })
    }

    /// 单文件下载：等 C 记录后把内容写到指定本地文件。
    pub(crate) async fn scp_recv_file_to(
        &self,
        reader: &mut ScpReader,
        local: &Path,
        cancel: Option<&TransferCancel>,
        state: &mut ScpUpState,
        cb: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<()> {
        loop {
            let first = reader.read_byte().await?;
            match first {
                b'T' => {
                    let _ = reader.read_line().await?;
                    reader.channel.write(&[0]).await?;
                }
                1 | 2 => {
                    let msg = reader.read_line().await.unwrap_or_default();
                    return Err(TransferError::Scp(format!("远端拒绝 (code={first}): {msg}")));
                }
                b'C' => {
                    let rest = reader.read_line().await?;
                    let mut it = rest.splitn(3, ' ');
                    let _mode = it.next();
                    let size: u64 = it
                        .next()
                        .and_then(|v| v.trim().parse().ok())
                        .ok_or_else(|| TransferError::Scp(format!("无法解析文件头: {rest}")))?;
                    state.total = size;
                    cb(0, size);
                    reader.channel.write(&[0]).await?;
                    return self
                        .scp_recv_body(reader, local, size, cancel, state, cb)
                        .await;
                }
                other => {
                    return Err(TransferError::Scp(format!("意外的协议字节: {other}")));
                }
            }
        }
    }

    /// 读 size 字节文件体流式写盘 + 终止字节 ack。
    pub(crate) async fn scp_recv_body(
        &self,
        reader: &mut ScpReader,
        local: &Path,
        size: u64,
        cancel: Option<&TransferCancel>,
        state: &mut ScpUpState,
        cb: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<()> {
        if let Some(parent) = local.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        let mut file = tokio::fs::File::create(local).await?;
        let mut remaining = size;
        let mut limiter = lm_ssh::RateLimiter::new();
        while remaining > 0 {
            if let Some(c) = cancel {
                if let Err(e) = c.wait_paused().await {
                    drop(file);
                    return Err(map_copy_err(e));
                }
            }
            let cap = cancel
                .map(|c| crate::durable::rate_chunk_size(c.effective_rate_bps(), TRANSFER_CHUNK_SIZE))
                .unwrap_or(TRANSFER_CHUNK_SIZE);
            let chunk = reader
                .read_up_to(remaining.min(cap as u64) as usize)
                .await?;
            if chunk.is_empty() {
                return Err(TransferError::Scp("通道提前关闭（文件体不完整）".into()));
            }
            remaining -= chunk.len() as u64;
            file.write_all(&chunk).await?;
            state.done += chunk.len() as u64;
            cb(state.done, state.total);
            if let Some(c) = cancel {
                limiter.throttle(state.done, c).await.map_err(map_copy_err)?;
            }
        }
        file.flush().await?;
        reader.read_ack().await?; // 内容后的终止字节
        reader.channel.write(&[0]).await?;
        state.files += 1;
        cb(state.done, state.total);
        Ok(())
    }
    /// SFTP 不可用时 exec 通道偏移续传上传：stat .part 长度，
    /// `cat >> .part` 只发剩余字节，校验后 mv 改名。
    pub(crate) async fn upload_exec_resume(
        &self,
        local: &Path,
        remote: &str,
        cancel: Option<&TransferCancel>,
        cb: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<u64> {
        use tokio::io::AsyncSeekExt;
        let mut file = tokio::fs::File::open(local).await?;
        let total = file.metadata().await?.len();
        let part = format!("{remote}.part");
        let out = self.conn.exec_command(&format!(
            "stat -c %s -- {} 2>/dev/null || stat -f %z -- {} 2>/dev/null || echo 0",
            shell_quote(&part), shell_quote(&part))).await?;
        let offset: u64 = out.stdout.trim().parse().unwrap_or(0);
        if offset > total {
            return Err(TransferError::InvalidParams(format!(
                "远端半成品 {part} 大小 {offset} 超过源文件 {total}，拒绝续传")));
        }
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        let channel = self.conn.open_exec_channel(&format!(
            "cat >> {}", shell_quote(&part))).await?;
        let mut writer = channel;
        // ExecChannel write 走 &self；用 copy 循环手写
        let mut buf = vec![0u8; TRANSFER_CHUNK_SIZE];
        let mut done = offset;
        cb(done, total);
        let mut limiter = lm_ssh::RateLimiter::new();
        let result = async {
            loop {
                if let Some(c) = cancel { c.wait_paused().await.map_err(map_copy_err)?; }
                let chunk = cancel
                    .map(|c| crate::durable::rate_chunk_size(c.effective_rate_bps(), TRANSFER_CHUNK_SIZE))
                    .unwrap_or(TRANSFER_CHUNK_SIZE);
                let n = file.read(&mut buf[..chunk]).await?;
                if n == 0 { break; }
                writer.write(&buf[..n]).await?;
                done += n as u64;
                cb(done, total);
                if let Some(c) = cancel {
                    limiter.throttle(done, c).await.map_err(map_copy_err)?;
                }
            }
            writer.eof().await?;
            Ok::<(), TransferError>(())
        }.await;
        let _ = writer.close().await;
        result?;
        let out = self.conn.exec_command(&format!(
            "stat -c %s -- {} 2>/dev/null || stat -f %z -- {}",
            shell_quote(&part), shell_quote(&part))).await?;
        let part_size: u64 = out.stdout.trim().parse().unwrap_or(0);
        if part_size != total {
            return Err(TransferError::Scp(format!(
                "上传校验失败：{part} 大小 {part_size} != 源文件 {total}，半成品已保留可续传")));
        }
        let out = self.conn.exec_command(&format!(
            "mv -f -- {} {}", shell_quote(&part), shell_quote(remote))).await?;
        if out.exit_code != Some(0) {
            return Err(TransferError::Scp(format!("上传完成改名失败: {}", out.stderr.trim())));
        }
        Ok(done)
    }

    /// SFTP 不可用时 exec 通道偏移续传下载：`tail -c +<offset+1>` 只取剩余。
    pub(crate) async fn download_exec_resume(
        &self,
        remote: &str,
        local: &Path,
        cancel: Option<&TransferCancel>,
        cb: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<u64> {
        use tokio::io::AsyncSeekExt;
        let out = self.conn.exec_command(&format!(
            "stat -c %s -- {} 2>/dev/null || stat -f %z -- {}",
            shell_quote(remote), shell_quote(remote))).await?;
        let total: u64 = out.stdout.trim().parse().map_err(|_| {
            TransferError::Scp(format!("无法获取远端文件大小: {}", out.stderr.trim()))
        })?;
        if let Some(parent) = local.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        let part = PathBuf::from(format!("{}.part", local.display()));
        let offset = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if offset > total {
            return Err(TransferError::InvalidParams(format!(
                "本地半成品 {} 大小 {offset} 超过远端文件 {total}，拒绝续传", part.display())));
        }
        let mut file = tokio::fs::OpenOptions::new().create(true).write(true).open(&part).await?;
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        if offset == 0 { file.set_len(0).await?; }
        let mut channel = self.conn.open_exec_channel(&format!(
            "tail -c +{} -- {}", offset + 1, shell_quote(remote))).await?;
        let mut done = offset;
        cb(done, total);
        let mut limiter = lm_ssh::RateLimiter::new();
        let result = async {
            while let Some(chunk) = channel.read().await? {
                // 通道块大小不受控：极低限速时拆成限速块逐块写+节流，
                // 避免一整块先落盘再长时间还债。
                let cap = cancel
                    .map(|c| crate::durable::rate_chunk_size(c.effective_rate_bps(), TRANSFER_CHUNK_SIZE))
                    .unwrap_or(TRANSFER_CHUNK_SIZE);
                for sub in chunk.chunks(cap.max(1)) {
                    if let Some(c) = cancel { c.wait_paused().await.map_err(map_copy_err)?; }
                    file.write_all(sub).await?;
                    done += sub.len() as u64;
                    cb(done, total);
                    if let Some(c) = cancel {
                        limiter.throttle(done, c).await.map_err(map_copy_err)?;
                    }
                }
            }
            Ok::<(), TransferError>(())
        }.await;
        let _ = channel.close().await;
        match result {
            Ok(()) => {
                file.flush().await?;
                drop(file);
                if done != total {
                    return Err(TransferError::Scp(format!(
                        "下载校验失败：已传 {done} != 远端大小 {total}，半成品已保留可续传")));
                }
                tokio::fs::rename(&part, local).await?;
                Ok(done)
            }
            Err(e) => {
                drop(file);
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    tokio::fs::remove_file(&part).await.map_err(|del| {
                        TransferError::Io(std::io::Error::new(del.kind(),
                            format!("传输已中止，但删除半成品 {} 失败: {del}", part.display())))
                    })?;
                }
                Err(e)
            }
        }
    }
}

pub(crate) struct ScpUpState {
    pub(crate) done: u64,
    pub(crate) total: u64,
    pub(crate) files: u64,
}