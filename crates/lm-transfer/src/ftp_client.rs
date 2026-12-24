//! FTP/FTPS 客户端。

use super::*;

pub struct FtpClient {
    pub(crate) stream: Option<AsyncRustlsFtpStream>,
    pub(crate) raw: Option<crate::ftp_raw::RawFtp>,
    pub(crate) params: FtpParams,
    pub(crate) features_utf8: bool,
    pub(crate) features_mlsd: bool,
}

impl FtpClient {
    fn use_raw(params: &FtpParams) -> bool {
        // 非 UTF-8 编码必须按字节发路径；隐式 FTPS+代理 suppaftp 无法组合
        let non_utf8 = !params.encoding.eq_ignore_ascii_case("auto")
            && !params.encoding.eq_ignore_ascii_case("utf-8");
        non_utf8 || (params.tls_mode == FtpTlsMode::Implicit && params.proxy.is_some())
            || params.tls_mode == FtpTlsMode::Implicit
    }

    /// 连接并登录。分阶段超时（连接/欢迎语/TLS/登录）；显式 FTPS 先
    /// AUTH TLS 再登录（密码不走明文）；隐式 FTPS 连接即 TLS；
    /// 主动/被动模式、SOCKS5/HTTP 代理、编码协商均真参与连接。
    pub async fn connect(params: &FtpParams) -> Result<Self> {
        params.validate()?;
        if Self::use_raw(params) {
            if params.tls_mode == FtpTlsMode::Explicit
                && !params.encoding.eq_ignore_ascii_case("auto")
                && !params.encoding.eq_ignore_ascii_case("utf-8")
            {
                return Err(TransferError::InvalidParams(
                    "显式 FTPS 与非 UTF-8 编码组合不支持，请改用隐式 FTPS 或 UTF-8 编码".into()));
            }
            let raw = crate::ftp_raw::RawFtp::connect(params).await?;
            return Ok(Self { stream: None, raw: Some(raw), params: params.clone(), features_utf8: false, features_mlsd: false });
        }
        let timeout = std::time::Duration::from_secs(params.connect_timeout_secs);
        let stage = |name: &str| {
            let name = name.to_string();
            move |_: tokio::time::error::Elapsed| {
                TransferError::Ftp(format!("FTP {name} 超时（{} 秒）", params.connect_timeout_secs))
            }
        };
        // 控制连接：代理时先经代理建 TCP 再 connect_with_stream
        let mut stream = if let Some(proxy) = &params.proxy {
            let tcp = crate::ftp_raw::tcp_connect_via(
                Some(proxy), &params.host, params.port, timeout).await?;
            tokio::time::timeout(timeout, AsyncRustlsFtpStream::connect_with_stream(tcp))
                .await.map_err(stage("连接"))?
                .map_err(|e| TransferError::Ftp(format!("FTP 连接失败（阶段：欢迎语）: {e}")))?
        } else {
            tokio::time::timeout(timeout,
                AsyncRustlsFtpStream::connect((params.host.as_str(), params.port)))
                .await.map_err(stage("连接"))?
                .map_err(|e| TransferError::Ftp(format!("FTP 连接失败（阶段：连接/欢迎语）: {e}")))?
        };
        if params.mode == FtpMode::Active {
            stream.set_mode(suppaftp::types::Mode::Active);
        }
        let mut stream = match params.tls_mode {
            FtpTlsMode::None => stream,
            FtpTlsMode::Explicit => {
                let connector = build_ftps_connector(params)?;
                tokio::time::timeout(timeout,
                    stream.into_secure(connector, params.tls_domain()))
                    .await.map_err(stage("AUTH TLS"))?
                    .map_err(|e| TransferError::Ftp(format!("FTPS AUTH TLS 失败（证书校验）: {e}")))?
            }
            FtpTlsMode::Implicit => unreachable!("隐式 FTPS 走 raw 客户端"),
        };
        tokio::time::timeout(timeout, stream.login(&params.username, &params.password))
            .await.map_err(stage("登录"))?
            .map_err(|e| TransferError::Ftp(format!("FTP 登录失败: {e}")))?;
        // FEAT 协商：UTF8（auto 编码）+ MLST/MLSD 能力（未宣告不试 MLSD，
        // 避免对不支持的服务器开数据连接干等超时）
        let mut features_utf8 = false;
        let mut features_mlsd = false;
        if let Ok(features) = stream.feat().await {
            let text = format!("{features:?}").to_ascii_uppercase();
            features_mlsd = text.contains("MLST") || text.contains("MLSD");
            if params.encoding.eq_ignore_ascii_case("auto") && text.contains("UTF8") {
                features_utf8 = true;
                let _ = stream.opts("UTF8", Some("ON")).await;
            }
        }
        Ok(Self { stream: Some(stream), raw: None, params: params.clone(), features_utf8, features_mlsd })
    }

    fn suppa(&mut self) -> &mut AsyncRustlsFtpStream {
        self.stream.as_mut().expect("raw 模式不应调用 suppaftp stream")
    }

    /// 列目录原始行（MLSD 优先，失败回退 LIST；编码按配置解码）。
    pub async fn list(&mut self, path: Option<&str>) -> Result<Vec<String>> {
        Ok(self.list_entries(path).await?.into_iter()
            .map(|e| e.raw.unwrap_or(e.name)).collect())
    }

    /// 列目录结构化条目：MLSD 优先（mtime/权限），回退 LIST 解析，
    /// 解析失败行保留原始文本 parse_failed=true 不静默错位。
    pub async fn list_entries(&mut self, path: Option<&str>) -> Result<Vec<FtpListEntry>> {
        let timeout = std::time::Duration::from_secs(self.params.read_timeout_secs);
        if let Some(raw) = &mut self.raw {
            let (lines, mlsd) = raw.list_lines(path).await?;
            return Ok(parse_dir_lines(&lines, mlsd));
        }
        // suppaftp 路径：FEAT 宣告 MLSD 才先 MLSD，失败回退 LIST（带读超时）
        let mlsd = if self.features_mlsd {
            Some(tokio::time::timeout(timeout.min(std::time::Duration::from_secs(10)),
                self.suppa().mlsd(path)).await)
        } else {
            None
        };
        if let Some(Ok(Ok(lines))) = mlsd {
            let decoded: Vec<String> = lines.iter()
                .map(|l| crate::ftp_raw::decode_bytes(l.as_bytes(), &self.params.encoding))
                .collect();
            return Ok(parse_dir_lines(&decoded, true));
        }
        let lines = tokio::time::timeout(timeout, self.suppa().list(path)).await
            .map_err(|_| TransferError::Ftp(format!(
                "FTP 列目录超时（{} 秒）", self.params.read_timeout_secs)))?
            .map_err(|e| TransferError::Ftp(format!("FTP 列目录失败: {e}")))?;
        let decoded: Vec<String> = lines.iter()
            .map(|l| crate::ftp_raw::decode_bytes(l.as_bytes(), &self.params.encoding))
            .collect();
        Ok(parse_dir_lines(&decoded, false))
    }

    /// 路径总大小：文件走 SIZE，目录递归 LIST 求和（深度上限 32 防环）。
    pub async fn dir_size(&mut self, path: &str, is_dir: bool) -> Result<u64> {
        validate_remote(path)?;
        if !is_dir {
            return self.size_of(path).await;
        }
        let mut total: u64 = 0;
        let mut stack: Vec<(String, usize)> = vec![(path.trim_end_matches('/').to_string(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 32 { continue; }
            let entries = self.list_entries(Some(&dir)).await?;
            for entry in &entries {
                if entry.parse_failed { continue; }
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
        let entries = self.list_entries(Some(parent)).await.unwrap_or_default();
        let hit = entries.iter().find(|e| e.name == name)
            .and_then(|e| e.raw.clone()).unwrap_or_default();
        Ok(format!("{path}|{size}|{}|{hit}", if is_dir { "目录" } else { "文件" }))
    }

    pub async fn cwd(&mut self, path: &str) -> Result<()> {
        if let Some(raw) = &mut self.raw {
            return raw.simple("CWD", path, "CWD").await;
        }
        ftp(self.suppa().cwd(path).await)
    }

    pub async fn size_of(&mut self, path: &str) -> Result<u64> {
        self.set_binary_best_effort().await;
        if let Some(raw) = &mut self.raw {
            return raw.size(path).await;
        }
        ftp(self.suppa().size(path).await).map(|n| n as u64)
    }

    /// 尽力切到二进制传输模式（TYPE I）：避免 ASCII 模式的换行转换，
    /// 且部分服务器（如 vsftpd）只在二进制模式下允许 SIZE。
    /// 失败不阻断传输（响应已被读完，控制连接状态不受影响），
    /// 后续命令的真实错误会照常返回。
    pub(crate) async fn set_binary_best_effort(&mut self) {
        if self.raw.is_some() {
            return;
        }
        let _ = self.suppa().transfer_type(suppaftp::types::FileType::Binary).await;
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
                "本地路径不是文件: {}", local.display())));
        }
        let total = metadata.len();
        let mtime = metadata.modified().ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs()).unwrap_or(0);
        self.set_binary_best_effort().await;
        // 真断点续传：远端 `<remote>.part` + APPE 追加，校验后改名；
        // 元数据 sidecar 在本地源旁记录（远端不便写小文件时本地校验源身份）
        let part = format!("{remote}.part");
        let existing = self.size_of(&part).await.unwrap_or(0);
        if existing > total {
            return Err(TransferError::InvalidParams(format!(
                "远端半成品 {part} 大小 {existing} 超过源文件 {total}，拒绝续传；请删除半成品后重试")));
        }
        let offset = existing;
        use tokio::io::AsyncSeekExt;
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        let idle = Some(std::time::Duration::from_secs(self.params.read_timeout_secs));
        let copied: Result<u64> = if let Some(raw) = &mut self.raw {
            raw.upload_from(&mut file, &part, total, offset, cancel, emit_initial, cb).await
        } else {
            let mut data = if offset > 0 {
                ftp(self.suppa().append_with_stream(&part).await).map_err(|e| {
                    TransferError::Ftp(format!(
                        "服务器拒绝 APPE 断点续传（偏移 {offset}）: {e}；半成品已保留"))
                })?
            } else {
                ftp(self.suppa().put_with_stream(&part).await)?
            };
            let r = copy_cancellable_from(
                &mut file, &mut data, total, offset, cancel, emit_initial, idle, cb).await;
            let finalize = ftp(self.suppa().finalize_put_stream(data).await);
            match r {
                Ok(n) => finalize.map(|_| n),
                Err(e) => Err(map_copy_err(e)),
            }
        };
        match copied {
            Ok(n) => {
                let part_size = self.size_of(&part).await.unwrap_or(0);
                if part_size != total {
                    return Err(TransferError::Ftp(format!(
                        "上传校验失败：{part} 大小 {part_size} != 源文件 {total}（mtime {mtime}），半成品已保留可续传")));
                }
                if self.rename(&part, remote).await.is_err() {
                    let _ = self.remove_file(remote).await;
                    self.rename(&part, remote).await?;
                }
                Ok(n)
            }
            Err(e) => {
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    if let Err(del) = self.remove_file(&part).await {
                        return Err(TransferError::Ftp(format!(
                            "传输已中止，但删除半成品 {part} 失败: {del}（可手动重试删除）")));
                    }
                }
                Err(e)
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
        let total = self.size_of(remote).await.unwrap_or(0);
        // 真断点续传：本地 `<local>.part` + REST 偏移，校验后改名
        let part = PathBuf::from(format!("{}.part", local.display()));
        let existing = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if total > 0 && existing > total {
            return Err(TransferError::InvalidParams(format!(
                "本地半成品 {} 大小 {existing} 超过远端文件 {total}，拒绝续传；请删除半成品后重试",
                part.display())));
        }
        let offset = if total > 0 { existing } else { 0 };
        use tokio::io::AsyncSeekExt;
        let mut file = tokio::fs::OpenOptions::new().create(true).write(true).open(&part).await?;
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        if offset == 0 { file.set_len(0).await?; }
        // 预取消在开数据连接前返回（suppaftp 数据连接开后未 finalize
        // 会一直占着，后续命令全报 Data connection is already open）；
        // 本地 .part 已建好，保留/删除按取消语义走
        if cancel.is_some_and(|c| c.is_cancelled()) {
            drop(file);
            if cancel.is_some_and(|c| c.should_delete_part()) {
                let _ = tokio::fs::remove_file(&part).await;
            }
            return Err(TransferError::Cancelled);
        }
        let idle = Some(std::time::Duration::from_secs(self.params.read_timeout_secs));
        let copied: Result<u64> = if let Some(raw) = &mut self.raw {
            raw.download_to(remote, &mut file, total, offset, cancel, emit_initial, cb).await
        } else {
            if offset > 0 {
                ftp(self.suppa().resume_transfer(offset as usize).await).map_err(|e| {
                    TransferError::Ftp(format!(
                        "服务器拒绝 REST 断点续传（偏移 {offset}）: {e}；半成品已保留，可删除后重新下载"))
                })?;
            }
            let mut data = ftp(self.suppa().retr_as_stream(remote).await)?;
            let r = copy_cancellable_from(
                &mut data, &mut file, total, offset, cancel, emit_initial, idle, cb).await;
            match r {
                Ok(n) => {
                    let finalize = ftp(self.suppa().finalize_retr_stream(data).await);
                    finalize.map(|_| n)
                }
                Err(e) => {
                    // 收尾数据连接复位 suppaftp 状态并读掉 226/426，
                    // 否则客户端后续所有数据命令都报 already open
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(2),
                        self.suppa().finalize_retr_stream(data),
                    )
                    .await;
                    Err(map_copy_err(e))
                }
            }
        };
        match copied {
            Ok(n) => {
                file.flush().await?;
                drop(file);
                if total > 0 && n != total {
                    return Err(TransferError::Ftp(format!(
                        "下载校验失败：已传 {n} != 远端大小 {total}，半成品已保留可续传")));
                }
                tokio::fs::rename(&part, local).await?;
                Ok(n)
            }
            Err(e) => {
                drop(file);
                if cancel.is_some_and(|c| c.should_delete_part()) {
                    if let Err(del) = tokio::fs::remove_file(&part).await {
                        return Err(TransferError::Io(std::io::Error::new(del.kind(),
                            format!("传输已中止，但删除半成品 {} 失败: {del}（可手动重试删除）", part.display()))));
                    }
                }
                Err(e)
            }
        }
    }

    pub async fn quit(&mut self) -> Result<()> {
        if let Some(raw) = &mut self.raw {
            return raw.quit().await;
        }
        ftp(self.suppa().quit().await)
    }

    /// 远端新建一级目录（MKD）。父目录必须已存在，目标已存在时服务器报错，
    /// 不做递归创建（避免拼写错误时静默建出一串目录）。
    pub async fn mkdir(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        if let Some(raw) = &mut self.raw {
            return raw.simple("MKD", remote, "MKD").await;
        }
        ftp(self.suppa().mkdir(remote).await)
    }

    /// 远端重命名/移动（RNFR/RNTO，文件或目录）。目标已存在时能否覆盖
    /// 取决于服务器，本方法不预检、不兜底，直接透传服务器结果。
    pub async fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        validate_remote(from)?;
        validate_remote(to)?;
        if from == to {
            return Err(TransferError::InvalidParams("from 与 to 相同".into()));
        }
        if let Some(raw) = &mut self.raw {
            return raw.rename(from, to).await;
        }
        ftp(self.suppa().rename(from, to).await)
    }

    /// 删除远端文件（DELE）。对目录调用会由服务器报错。
    pub async fn remove_file(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        if let Some(raw) = &mut self.raw {
            return raw.simple("DELE", remote, "DELE").await;
        }
        ftp(self.suppa().rm(remote).await)
    }

    /// 删除远端空目录（RMD）。非空目录由服务器报错，不递归。
    pub async fn remove_dir(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        if let Some(raw) = &mut self.raw {
            return raw.simple("RMD", remote, "RMD").await;
        }
        ftp(self.suppa().rmdir(remote).await)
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
        if let Some(raw) = &mut self.raw {
            let cmd = format!("SITE CHMOD {mode:o} ");
            let mut bytes = cmd.into_bytes();
            bytes.extend_from_slice(&crate::ftp_raw::encode_text(remote, &raw.params.encoding));
            raw.cmd_pub(&bytes, &[200, 250], "SITE CHMOD").await?;
            return Ok(());
        }
        ftp(self.suppa().site(format!("CHMOD {mode:o} {remote}")).await)?;
        Ok(())
    }

    /// 远端新建空文件（上传 0 字节）；已存在时服务器覆盖语义，本方法先 SIZE 探测拒绝覆盖。
    pub async fn create_file(&mut self, remote: &str) -> Result<()> {
        validate_remote(remote)?;
        self.set_binary_best_effort().await;
        if self.size_of(remote).await.is_ok() {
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
                let entries = client.list_entries(Some(&remote)).await?;
                for entry in &entries {
                    if entry.parse_failed { continue; }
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

    /// FTP 多选压缩：逐个下载到本地临时目录，多选打包后上传回目标目录。
    pub async fn compress_multi(
        &mut self,
        remotes: &[(String, bool)],
        dest_remote: &str,
        format: ArchiveFormat,
        level: Option<u32>,
        cancel: Option<TransferCancel>,
        mut cb: impl FnMut(u64, u64),
    ) -> Result<String> {
        if remotes.is_empty() {
            return Err(TransferError::InvalidParams("多选压缩至少选择一个文件".into()));
        }
        let tmp_root = std::env::temp_dir()
            .join(format!("lmdesk-ftp-zip-multi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::fs::create_dir_all(&tmp_root)?;
        let result = async {
            let mut locals = Vec::new();
            for (remote, is_dir) in remotes {
                let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("item");
                let local = tmp_root.join(name);
                if *is_dir {
                    std::fs::create_dir_all(&local)?;
                    self.download_dir_recursive(remote, &local, 0).await?;
                } else {
                    self.download_cancellable(remote, &local, cancel.clone(), &mut cb).await?;
                }
                locals.push(local);
            }
            let archive = tmp_root.join(format!("archive.{}", format.extension()));
            compress_local_multi(&locals, &archive, format, level, cancel.as_ref())?;
            self.upload_cancellable(&archive, dest_remote, cancel.clone(), &mut cb).await?;
            Ok(dest_remote.to_string())
        }.await;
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
            let entries = self.list_entries(Some(remote)).await?;
            for entry in &entries {
                if entry.parse_failed { continue; }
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
            let entries = self.list_entries(Some(remote)).await?;
            for entry in &entries {
                if entry.parse_failed { continue; }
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
