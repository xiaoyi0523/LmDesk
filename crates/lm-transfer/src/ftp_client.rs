//! FTP/FTPS 客户端。

use super::*;

pub struct FtpClient {
    pub(crate) stream: AsyncRustlsFtpStream,
}

impl FtpClient {
    /// 连接并登录。`tls_mode = Explicit` 时先 AUTH TLS 升级
    /// （控制+数据连接加密，证书按 webpki 根 + 可选 CA 严格校验，
    /// 或显式跳过校验）再登录；服务器不支持 AUTH TLS / 证书校验
    /// 失败时真实 Err，绝不降级明文重试。
    pub async fn connect(params: &FtpParams) -> Result<Self> {
        params.validate()?;
        let stream =
            ftp(AsyncRustlsFtpStream::connect((params.host.as_str(), params.port)).await)?;
        let mut stream = match params.tls_mode {
            FtpTlsMode::None => stream,
            FtpTlsMode::Explicit => {
                let connector = build_ftps_connector(params)?;
                ftp(stream.into_secure(connector, params.tls_domain()).await)?
            }
        };
        ftp(stream.login(&params.username, &params.password).await)?;
        Ok(Self { stream })
    }

    /// 列目录，返回服务器原始 LIST 行。
    pub async fn list(&mut self, path: Option<&str>) -> Result<Vec<String>> {
        ftp(self.stream.list(path).await)
    }


    /// 路径总大小：文件走 SIZE，目录递归 LIST 求和（深度上限 32 防环）。
    pub async fn dir_size(&mut self, path: &str, is_dir: bool) -> Result<u64> {
        validate_remote(path)?;
        if !is_dir {
            self.set_binary_best_effort().await;
            return ftp(self.stream.size(path).await).map(|n| n as u64);
        }
        let mut total: u64 = 0;
        let mut stack: Vec<(String, usize)> = vec![(path.trim_end_matches('/').to_string(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 32 { continue; }
            let lines = self.list(Some(&dir)).await?;
            for line in &lines {
                let Some(entry) = parse_list_line(line) else { continue };
                if entry.name == "." || entry.name == ".." { continue; }
                if entry.is_dir {
                    stack.push((format!("{}/{}", dir, entry.name), depth + 1));
                } else {
                    total += entry.size.unwrap_or(0);
                }
            }
        }
        Ok(total)
    }

    /// 路径属性文本：父目录 LIST 命中行 + 大小（目录递归），供「属性」展示。
    pub async fn stat_text(&mut self, path: &str, is_dir: bool) -> Result<String> {
        validate_remote(path)?;
        let size = self.dir_size(path, is_dir).await?;
        let trimmed = path.trim_end_matches('/');
        let (parent, name) = match trimmed.rsplit_once('/') {
            Some((p, n)) if !n.is_empty() => (if p.is_empty() { "/" } else { p }, n),
            _ => (".", trimmed),
        };
        let lines = self.list(Some(parent)).await.unwrap_or_default();
        let hit = lines.iter().find(|l| {
            parse_list_line(l).is_some_and(|e| e.name == name)
        }).cloned().unwrap_or_default();
        Ok(format!("{path}|{size}|{}|{hit}", if is_dir { "目录" } else { "文件" }))
    }

    pub async fn cwd(&mut self, path: &str) -> Result<()> {
        ftp(self.stream.cwd(path).await)
    }

    /// 尽力切到二进制传输模式（TYPE I）：避免 ASCII 模式的换行转换，
    /// 且部分服务器（如 vsftpd）只在二进制模式下允许 SIZE。
    /// 失败不阻断传输（响应已被读完，控制连接状态不受影响），
    /// 后续命令的真实错误会照常返回。
    pub(crate) async fn set_binary_best_effort(&mut self) {
        let _ = self
            .stream
            .transfer_type(suppaftp::types::FileType::Binary)
            .await;
    }

    /// 上传本地文件到远端路径，返回字节数。
    pub async fn upload(&mut self, local: &Path, remote: &str) -> Result<u64> {
        self.upload_with_progress(local, remote, |_, _| {}).await
    }

    /// 分块上传本地文件到远端路径，返回字节数。进度口径见文件头说明。
    pub async fn upload_with_progress(
        &mut self,
        local: &Path,
        remote: &str,
        cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.upload_cancellable(local, remote, None, cb).await
    }

    /// 同 [`Self::upload_with_progress`]，带取消信号：中止后收尾数据连接、
    /// 删除远端半成品、返回 [`TransferError::Cancelled`]。
    pub async fn upload_cancellable(
        &mut self,
        local: &Path,
        remote: &str,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.upload_on(local, remote, cancel.as_ref(), true, &mut cb).await
    }

    pub(crate) async fn upload_on(
        &mut self,
        local: &Path,
        remote: &str,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        validate_remote(remote)?;
        let mut file = tokio::fs::File::open(local).await?;
        let metadata = file.metadata().await?;
        if !metadata.is_file() {
            return Err(TransferError::InvalidParams(format!(
                "本地路径不是文件: {}",
                local.display()
            )));
        }
        let total = metadata.len();
        self.set_binary_best_effort().await;
        let mut data = ftp(self.stream.put_with_stream(remote).await)?;
        let copied = copy_cancellable(&mut file, &mut data, total, cancel, emit_initial, cb).await;
        // 无论成败都收尾数据连接（读完 STOR 响应），否则控制连接错乱；
        // 取消时远端已落半成品，随后 DELE 清理。
        let finalize = ftp(self.stream.finalize_put_stream(data).await);
        match copied {
            Ok(n) => {
                finalize?;
                Ok(n)
            }
            Err(e) => {
                let _ = self.stream.rm(remote).await;
                Err(map_copy_err(e))
            }
        }
    }

    /// 下载远端文件到本地路径，返回字节数。
    pub async fn download(&mut self, remote: &str, local: &Path) -> Result<u64> {
        self.download_with_progress(remote, local, |_, _| {}).await
    }

    /// 分块下载远端文件到本地路径，返回字节数。本地父目录不存在时自动创建。
    /// `total` 为 FTP `SIZE` 探得大小，探测失败为 0（未知）。
    pub async fn download_with_progress(
        &mut self,
        remote: &str,
        local: &Path,
        cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.download_cancellable(remote, local, None, cb).await
    }

    /// 同 [`Self::download_with_progress`]，带取消信号：中止后删除本地
    /// 半成品、返回 [`TransferError::Cancelled`]。注意取消后数据连接未
    /// 排空、控制连接可能错乱，调用方应丢弃本客户端（命令层每次新建）。
    pub async fn download_cancellable(
        &mut self,
        remote: &str,
        local: &Path,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<u64> {
        self.download_on(remote, local, cancel.as_ref(), true, &mut cb).await
    }

    pub(crate) async fn download_on(
        &mut self,
        remote: &str,
        local: &Path,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        validate_remote(remote)?;
        if let Some(parent) = local.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        self.set_binary_best_effort().await;
        let total = self
            .stream
            .size(remote)
            .await
            .map(|n| n as u64)
            .unwrap_or(0);
        let mut data = ftp(self.stream.retr_as_stream(remote).await)?;
        let mut file = match tokio::fs::File::create(local).await {
            Ok(f) => f,
            Err(e) => {
                let _ = self.stream.finalize_retr_stream(data).await;
                return Err(e.into());
            }
        };
        let copied = copy_cancellable(&mut data, &mut file, total, cancel, emit_initial, cb).await;
        match copied {
            Ok(n) => {
                let finalize = ftp(self.stream.finalize_retr_stream(data).await);
                finalize?;
                file.flush().await?;
                Ok(n)
            }
            Err(e) => {
                // 取消/失败：关数据连接、删本地半成品。控制连接的 RETR
                // 完成响应可能未读，客户端按文档丢弃，不再 finalize 阻塞排空。
                drop(data);
                drop(file);
                let _ = tokio::fs::remove_file(local).await;
                Err(map_copy_err(e))
            }
        }
    }

    pub async fn quit(&mut self) -> Result<()> {
        ftp(self.stream.quit().await)
    }

    /// 远端新建一级目录（MKD）。父目录必须已存在，目标已存在时服务器报错，
    /// 不做递归创建（避免拼写错误时静默建出一串目录）。
    pub async fn mkdir(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        ftp(self.stream.mkdir(remote).await)
    }

    /// 远端重命名/移动（RNFR/RNTO，文件或目录）。目标已存在时能否覆盖
    /// 取决于服务器，本方法不预检、不兜底，直接透传服务器结果。
    pub async fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        validate_remote(from)?;
        validate_remote(to)?;
        if from == to {
            return Err(TransferError::InvalidParams("from 与 to 相同".into()));
        }
        ftp(self.stream.rename(from, to).await)
    }

    /// 删除远端文件（DELE）。对目录调用会由服务器报错。
    pub async fn remove_file(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        ftp(self.stream.rm(remote).await)
    }

    /// 删除远端空目录（RMD）。非空目录由服务器报错，不递归。
    pub async fn remove_dir(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        ftp(self.stream.rmdir(remote).await)
    }

    /// 删除远端条目：`is_dir=false` 删文件；`is_dir=true` 删目录，
    /// `recursive=true` 时先递归清空子条目（LIST 解析，符号链接按文件删、
    /// 不跟随）再删目录本身，`recursive=false` 时只删空目录。
    /// 拒绝删除根目录 `/`、`.`、`..`。递归深度上限 32 层，超限报错不继续。
    pub async fn remove(&mut self, remote: &str, is_dir: bool, recursive: bool) -> Result<()> {
        validate_remote(remote)?;
        let trimmed = remote.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(TransferError::InvalidParams(format!(
                "拒绝删除该路径: {remote}"
            )));
        }
        if !is_dir {
            return self.remove_file(remote).await;
        }
        if recursive {
            self.remove_dir_recursive(remote, 0).await
        } else {
            self.remove_dir(remote).await
        }
    }


    /// SITE CHMOD 改权限（mode 为八进制权限值如 0o755）；服务器不支持 SITE 时真实报错。
    pub async fn chmod(&mut self, remote: &str, mode: u32) -> Result<()> {
        validate_remote(remote)?;
        if mode > 0o7777 {
            return Err(TransferError::InvalidParams(format!("权限值无效: {mode:o}")));
        }
        ftp(self.stream.site(format!("CHMOD {mode:o} {remote}")).await)?;
        Ok(())
    }

    /// 远端新建空文件（上传 0 字节）；已存在时服务器覆盖语义，本方法先 SIZE 探测拒绝覆盖。
    pub async fn create_file(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        self.set_binary_best_effort().await;
        if self.stream.size(remote).await.is_ok() {
            return Err(TransferError::InvalidParams(format!("远端文件已存在: {remote}")));
        }
        let tmp = std::env::temp_dir().join(format!("lmdesk-empty-{}", std::process::id()));
        std::fs::write(&tmp, b"")?;
        let r = self.upload(&tmp, remote).await;
        let _ = std::fs::remove_file(&tmp);
        r.map(|_| ())
    }

    /// 远端复制（FTP 无服务端复制命令：下载到临时再上传；目录递归）。
    pub async fn copy(&mut self, from: &str, to: &str, is_dir: bool) -> Result<()> {
        validate_remote(from)?;
        validate_remote(to)?;
        if from == to {
            return Err(TransferError::InvalidParams("from 与 to 相同".into()));
        }
        let tmp_root = std::env::temp_dir().join(format!("lmdesk-ftp-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::fs::create_dir_all(&tmp_root)?;
        let result = async {
            if is_dir {
                self.download_dir_recursive(from, &tmp_root, 0).await?;
                self.mkdir(to).await?;
                self.upload_dir_recursive(&tmp_root, to, 0).await
            } else {
                let tmp = tmp_root.join("file");
                self.download(from, &tmp).await?;
                self.upload(&tmp, to).await.map(|_| ())
            }
        }
        .await;
        let _ = std::fs::remove_dir_all(&tmp_root);
        result
    }

    /// 远端移动（RNFR/RNTO，与 rename 同义，命令层 `move` 用）。
    pub async fn move_remote(&mut self, from: &str, to: &str) -> Result<()> {
        self.rename(from, to).await
    }

    /// 远端递归建目录（mkdir -p）：已存在目录跳过。
    pub async fn mkdir_p(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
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
            if self.mkdir(&cur).await.is_err() {
                // 已存在（目录或文件）：能 LIST 说明是目录，放行；否则原样报错。
                if self.list(Some(&cur)).await.is_err() {
                    return Err(TransferError::Ftp(format!("无法创建远端目录: {cur}")));
                }
            }
        }
        Ok(())
    }

    /// 目录递归上传：本地目录内容传到远端目录（自动递归创建、合并覆盖）。
    /// 进度总口径 `(已传, 全部文件总字节)`。取消时删正在传的远端半成品，
    /// 已完成文件保留。符号链接到目录跳过，深度上限 32。
    pub async fn upload_dir_with_progress(
        &mut self,
        local_dir: &Path,
        remote_dir: &str,
        cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        self.upload_dir_cancellable(local_dir, remote_dir, None, cb).await
    }

    pub async fn upload_dir_cancellable(
        &mut self,
        local_dir: &Path,
        remote_dir: &str,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        validate_remote(remote_dir)?;
        let (dirs, files, total) = lm_ssh::scan_local_dir(local_dir)?;
        self.mkdir_p(remote_dir).await?;
        for rel in &dirs {
            if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
                return Err(TransferError::Cancelled);
            }
            let remote = join_remote(remote_dir, &rel.to_string_lossy().replace('\\', "/"));
            self.mkdir_p(&remote).await?;
        }
        cb(0, total);
        let mut done: u64 = 0;
        for (rel, _size) in &files {
            let remote = join_remote(remote_dir, &rel.to_string_lossy().replace('\\', "/"));
            let offset = done;
            let mut file_cb = |t: u64, _ft: u64| cb(offset + t, total);
            let n = self
                .upload_on(&local_dir.join(rel), &remote, cancel.as_ref(), false, &mut file_cb)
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

    /// 目录递归下载：先 LIST 递归扫描算总字节（LIST 无大小时 total
    /// 可能偏小/为 0，transferred 仍真实累计），再逐文件下载。
    /// 取消时删正在下载的本地半成品，已完成保留；取消后客户端应丢弃。
    pub async fn download_dir_with_progress(
        &mut self,
        remote_dir: &str,
        local_dir: &Path,
        cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        self.download_dir_cancellable(remote_dir, local_dir, None, cb).await
    }

    pub async fn download_dir_cancellable(
        &mut self,
        remote_dir: &str,
        local_dir: &Path,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<DirTransferStats> {
        validate_remote(remote_dir)?;
        // 扫描：(相对目录, (相对文件, 大小))，符号链接 LIST 按文件处理
        // （FTP 无链接标记区分，跟随下载内容；链接到目录会按文件下载失败真实报错）。
        fn collect<'a>(
            client: &'a mut FtpClient,
            remote: String,
            rel: std::path::PathBuf,
            depth: usize,
            dirs: &'a mut Vec<std::path::PathBuf>,
            files: &'a mut Vec<(std::path::PathBuf, u64)>,
            total: &'a mut u64,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
            Box::pin(async move {
                if depth > 32 {
                    return Err(TransferError::InvalidParams("目录递归超过 32 层".into()));
                }
                let lines = client.list(Some(&remote)).await?;
                for line in &lines {
                    let Some(entry) = parse_list_line(line) else { continue };
                    if entry.name == "." || entry.name == ".." {
                        continue;
                    }
                    if entry.name.contains('/') || entry.name.contains('\\') {
                        return Err(TransferError::Ftp(format!("远端条目名非法: {}", entry.name)));
                    }
                    let child_rel = rel.join(&entry.name);
                    let child_remote = join_remote(&remote, &entry.name);
                    if entry.is_dir {
                        dirs.push(child_rel.clone());
                        collect(client, child_remote, child_rel, depth + 1, dirs, files, total).await?;
                    } else {
                        let size = entry.size.unwrap_or(0);
                        *total += size;
                        files.push((child_rel, size));
                    }
                }
                Ok(())
            })
        }
        let (mut dirs, mut files, mut total) = (Vec::new(), Vec::new(), 0u64);
        collect(
            self,
            remote_dir.trim_end_matches('/').to_string(),
            std::path::PathBuf::new(),
            0,
            &mut dirs,
            &mut files,
            &mut total,
        )
        .await?;
        std::fs::create_dir_all(local_dir)?;
        for rel in &dirs {
            std::fs::create_dir_all(local_dir.join(rel))?;
        }
        cb(0, total);
        let mut done: u64 = 0;
        for (rel, _size) in &files {
            let remote = join_remote(
                remote_dir.trim_end_matches('/'),
                &rel.to_string_lossy().replace('\\', "/"),
            );
            let offset = done;
            let mut file_cb = |t: u64, _ft: u64| cb(offset + t, total);
            let n = self
                .download_on(&remote, &local_dir.join(rel), cancel.as_ref(), false, &mut file_cb)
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

    /// 远端压缩为 .tar.gz（下载到本地压缩再上传回同目录），返回远端 tar 路径。
    pub async fn compress(&mut self, remote: &str, is_dir: bool) -> Result<String> {
        self.compress_with_format(remote, is_dir, ArchiveFormat::TarGz, None)
            .await
    }

    /// 远端压缩（指定格式/级别）：FTP 无服务端压缩，下载到本地用系统
    /// 工具压缩再上传回源同目录 `<name>.<ext>`，返回归档远端路径。
    pub async fn compress_with_format(
        &mut self,
        remote: &str,
        is_dir: bool,
        format: ArchiveFormat,
        level: Option<u32>,
    ) -> Result<String> {
        validate_remote(remote)?;
        format.validate_level(level)?;
        if format.is_single_file() && is_dir {
            return Err(TransferError::InvalidParams(format!(
                "{} 只能压缩单个文件，目录请用 tar.gz/zip 等打包格式",
                format.extension()
            )));
        }
        let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("archive");
        let dest = format!("{}.{}", remote.trim_end_matches('/'), format.extension());
        let tmp_root = std::env::temp_dir().join(format!("lmdesk-ftp-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::fs::create_dir_all(&tmp_root)?;
        let local = tmp_root.join(name);
        let result = async {
            if is_dir {
                std::fs::create_dir_all(&local)?;
                self.download_dir_recursive(remote, &local, 0).await?;
            } else {
                self.download(remote, &local).await?;
            }
            let archive = compress_local_with_format(&local, format, level)?;
            self.upload(&archive, &dest).await?;
            Ok(dest.clone())
        }
        .await;
        let _ = std::fs::remove_dir_all(&tmp_root);
        result
    }

    /// 远端解压：FTP 无服务端解压，下载归档到本地解压再上传结果。
    /// 打包格式解到 `to` 目录（缺省归档所在目录），返回该目录；
    /// 单文件格式返回解出文件远端路径。未知扩展名报错。
    pub async fn decompress(&mut self, remote: &str, to: Option<&str>) -> Result<String> {
        validate_remote(remote)?;
        let format = archive_format_from_path(remote).ok_or_else(|| {
            TransferError::InvalidParams(format!("无法识别归档格式: {remote}"))
        })?;
        let (parent, name) = split_remote_parent(remote.trim_end_matches('/'));
        let tmp_root = std::env::temp_dir().join(format!("lmdesk-ftp-unzip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::fs::create_dir_all(&tmp_root)?;
        let local_archive = tmp_root.join(&name);
        let result = async {
            self.download(remote, &local_archive).await?;
            let out_dir = tmp_root.join("out");
            let extracted = decompress_local(&local_archive, &out_dir)?;
            if format.is_single_file() {
                let file_name = extracted
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dest_dir = to
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| t.trim_end_matches('/').to_string())
                    .unwrap_or_else(|| parent.clone());
                self.mkdir_p(&dest_dir).await?;
                let dest = join_remote(&dest_dir, &file_name);
                self.upload(&extracted, &dest).await?;
                Ok(dest)
            } else {
                let dest_dir = to
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| t.trim_end_matches('/').to_string())
                    .unwrap_or_else(|| parent.clone());
                self.mkdir_p(&dest_dir).await?;
                // 上传解出内容（不含 out 本身）到目标目录，合并覆盖。
                self.upload_dir_cancellable(&out_dir, &dest_dir, None, |_, _| {})
                    .await?;
                Ok(dest_dir)
            }
        }
        .await;
        let _ = std::fs::remove_dir_all(&tmp_root);
        result
    }

    pub(crate) fn download_dir_recursive<'a>(
        &'a mut self,
        remote: &'a str,
        local: &'a Path,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            if depth > 32 {
                return Err(TransferError::InvalidParams("目录递归超过 32 层".into()));
            }
            std::fs::create_dir_all(local)?;
            let lines = self.list(Some(remote)).await?;
            for line in &lines {
                let Some(entry) = parse_list_line(line) else { continue };
                if entry.name == "." || entry.name == ".." {
                    continue;
                }
                let child_remote = join_remote(remote, &entry.name);
                let child_local = local.join(&entry.name);
                if entry.is_dir {
                    self.download_dir_recursive(&child_remote, &child_local, depth + 1).await?;
                } else {
                    self.download(&child_remote, &child_local).await?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn upload_dir_recursive<'a>(
        &'a mut self,
        local: &'a Path,
        remote: &'a str,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            if depth > 32 {
                return Err(TransferError::InvalidParams("目录递归超过 32 层".into()));
            }
            for entry in std::fs::read_dir(local)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let child_remote = join_remote(remote, &name);
                if entry.file_type()?.is_dir() {
                    self.mkdir(&child_remote).await?;
                    self.upload_dir_recursive(&entry.path(), &child_remote, depth + 1).await?;
                } else {
                    self.upload(&entry.path(), &child_remote).await?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn remove_dir_recursive<'a>(
        &'a mut self,
        remote: &'a str,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            if depth > 32 {
                return Err(TransferError::InvalidParams(format!(
                    "递归删除深度超过 32 层: {remote}"
                )));
            }
            let lines = self.list(Some(remote)).await?;
            for line in &lines {
                let Some(entry) = parse_list_line(line) else { continue };
                if entry.name == "." || entry.name == ".." {
                    continue;
                }
                let child = join_remote(remote, &entry.name);
                if entry.is_dir {
                    self.remove_dir_recursive(&child, depth + 1).await?;
                } else {
                    self.remove_file(&child).await?;
                }
            }
            self.remove_dir(remote).await
        })
    }
}
