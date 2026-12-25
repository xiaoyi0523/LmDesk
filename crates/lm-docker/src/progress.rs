//! Docker 长任务统一进度与日志流：pull/push 分层聚合、build 流、
//! import/export/卷备份字节进度、取消；日志 follow/tail/since/until/
//! 时间戳/stdout-stderr 分开/搜索过滤。

use super::*;

/// 统一任务进度（前端任务中心/进度条共用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskProgress {
    pub phase: String,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub status: String,
    pub current: u64,
    pub total: u64,
    /// 0-100；total 未知时为 -1（不确定进度）。
    pub percent: f64,
    #[serde(default)]
    pub layers_done: u32,
    #[serde(default)]
    pub layers_total: u32,
}

pub type ProgressCallback = Arc<dyn Fn(TaskProgress) + Send + Sync>;
pub type CancelFlag = Arc<std::sync::atomic::AtomicBool>;

pub fn cancelled(flag: &Option<CancelFlag>) -> bool {
    flag.as_ref().is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst))
}
pub fn cancel_error(what: &str) -> DockerError {
    DockerError::Api(format!("{what}已取消"))
}

/// 独占创建同目录随机临时文件（R04）：create_new 保证不碰任何既有
/// 文件（含同名 .part 与改后缀共用主名的中间文件），失败仅清理
/// 本次创建的这个文件。返回 (路径, 文件句柄)。
pub(crate) async fn create_exclusive_temp(
    dest: &Path, tag: &str,
) -> Result<(std::path::PathBuf, tokio::fs::File)> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let stem = dest.file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    for _ in 0..32 {
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let candidate = parent.join(format!(
            ".{stem}.lm{tag}-{}-{ms}-{seq}.part", std::process::id()));
        match tokio::fs::OpenOptions::new().write(true).create_new(true)
            .open(&candidate).await {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(DockerError::Io(e)),
        }
    }
    Err(DockerError::Api("创建导出临时文件失败：找不到空闲随机名".into()))
}

/// 提交临时文件为目标：提交前复查取消；直接 rename 优先（Unix 原子
/// 覆盖）；目标已存在/被占用导致失败时先备份旧目标、成功才删备份，
/// 失败恢复旧目标。任何失败只删本次临时文件，不动既有文件。
pub(crate) async fn commit_temp_file(
    temp: &Path, dest: &Path, cancel: &Option<CancelFlag>, what: &str,
) -> Result<()> {
    if cancelled(cancel) {
        let _ = tokio::fs::remove_file(temp).await;
        return Err(cancel_error(what));
    }
    if tokio::fs::rename(temp, dest).await.is_ok() { return Ok(()); }
    if tokio::fs::metadata(dest).await.is_err() {
        let _ = tokio::fs::remove_file(temp).await;
        return Err(DockerError::Api(format!(
            "{what}提交失败：{} -> {}（目标不存在或目录不可写）",
            temp.display(), dest.display())));
    }
    let (backup, backup_file) = create_exclusive_temp(dest, "backup").await?;
    drop(backup_file);
    let _ = tokio::fs::remove_file(&backup).await;
    if let Err(e) = tokio::fs::rename(dest, &backup).await {
        let _ = tokio::fs::remove_file(temp).await;
        return Err(DockerError::Api(format!(
            "{what}提交失败：旧目标 {} 被占用或无法移开: {e}，旧文件未动",
            dest.display())));
    }
    match tokio::fs::rename(temp, dest).await {
        Ok(()) => { let _ = tokio::fs::remove_file(&backup).await; Ok(()) }
        Err(e) => {
            let _ = tokio::fs::rename(&backup, dest).await;
            let _ = tokio::fs::remove_file(temp).await;
            Err(DockerError::Api(format!(
                "{what}提交失败: {e}；旧目标已恢复")))
        }
    }
}

pub(crate) fn emit(cb: &Option<ProgressCallback>, progress: TaskProgress) {
    if let Some(cb) = cb {
        cb(progress);
    }
}

/// 分层进度聚合器（pull/push 的 progressDetail 按层汇总）。
#[derive(Default)]
pub struct LayerAggregator {
    layers: HashMap<String, (u64, u64, bool)>, // current,total,done
}
impl LayerAggregator {
    pub fn update(&mut self, layer: &str, status: &str, current: u64, total: u64) -> (u64, u64, u32, u32) {
        if !layer.is_empty() {
            let done = matches!(status, "Pull complete" | "Already exists" | "Download complete" | "Push complete" | "Mounted from" )
                || status.contains("complete") || status.contains("Already exists");
            let entry = self.layers.entry(layer.to_string()).or_insert((0, 0, false));
            if total > 0 {
                entry.1 = total;
            }
            if current > 0 || done {
                entry.0 = if done && entry.1 > 0 { entry.1 } else { current.max(entry.0) };
            }
            entry.2 = entry.2 || done;
        }
        let cur: u64 = self.layers.values().map(|v| v.0).sum();
        let tot: u64 = self.layers.values().map(|v| v.1).sum();
        let done = self.layers.values().filter(|v| v.2).count() as u32;
        (cur, tot, done, self.layers.len() as u32)
    }
}

impl DockerClient {
    pub async fn pull_image_progress(
        &self,
        image: &str,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        if image.trim().is_empty() || image.contains(char::is_whitespace) {
            return Err(DockerError::InvalidParams("image 无效".into()));
        }
        let opts = CreateImageOptions::<String> {
            from_image: image.into(),
            from_src: String::new(), repo: String::new(), tag: String::new(),
            platform: String::new(), changes: Vec::new(),
        };
        let mut stream = self.docker.create_image(Some(opts), None, None);
        let mut last = serde_json::Value::Null;
        let mut agg = LayerAggregator::default();
        while let Some(item) = stream.next().await {
            if cancelled(&cancel) {
                return Err(cancel_error("拉取镜像"));
            }
            let info = api(item)?;
            last = to_json(&info)?;
            let (cur, tot, done, layers) = agg.update(
                info.id.as_deref().unwrap_or(""),
                info.status.as_deref().unwrap_or(""),
                info.progress_detail.as_ref().and_then(|d| d.current).unwrap_or(0).max(0) as u64,
                info.progress_detail.as_ref().and_then(|d| d.total).unwrap_or(0).max(0) as u64,
            );
            emit(&on_progress, TaskProgress {
                phase: "pull".into(),
                layer: info.id.clone().unwrap_or_default(),
                status: info.status.clone().unwrap_or_default(),
                current: cur, total: tot,
                percent: if tot > 0 { cur as f64 * 100.0 / tot as f64 } else { -1.0 },
                layers_done: done, layers_total: layers,
            });
            if let Some(err) = &info.error {
                return Err(DockerError::Api(format!("拉取镜像失败: {err}")));
            }
        }
        Ok(last)
    }

    pub async fn push_image_progress(
        &self,
        image: &str,
        auth: Option<&RegistryAuth>,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        check_image_ref(image)?;
        let (repo, tag) = split_image_ref(image);
        let opts = PushImageOptions::<String> { tag };
        let cred = auth.and_then(|a| a.to_credentials());
        let mut stream = self.docker.push_image(&repo, Some(opts), cred);
        let mut last = serde_json::Value::Null;
        let mut agg = LayerAggregator::default();
        while let Some(item) = stream.next().await {
            if cancelled(&cancel) {
                return Err(cancel_error("推送镜像"));
            }
            let info = api(item)?;
            last = to_json(&info)?;
            let (cur, tot, done, layers) = agg.update(
                (info.status.as_deref().unwrap_or("").split(':').next().unwrap_or("")),
                info.status.as_deref().unwrap_or(""),
                info.progress_detail.as_ref().and_then(|d| d.current).unwrap_or(0).max(0) as u64,
                info.progress_detail.as_ref().and_then(|d| d.total).unwrap_or(0).max(0) as u64,
            );
            emit(&on_progress, TaskProgress {
                phase: "push".into(),
                layer: info.status.clone().unwrap_or_default().split(':').next().unwrap_or("").to_string(),
                status: info.status.clone().unwrap_or_default(),
                current: cur, total: tot,
                percent: if tot > 0 { cur as f64 * 100.0 / tot as f64 } else { -1.0 },
                layers_done: done, layers_total: layers,
            });
            if let Some(err) = &info.error {
                return Err(DockerError::Api(format!("推送镜像失败: {err}")));
            }
        }
        Ok(last)
    }

    pub async fn export_image_progress(
        &self,
        image: &str,
        path: &str,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<u64> {
        check_image_ref(image)?;
        if path.trim().is_empty() {
            return Err(DockerError::InvalidParams("导出路径不能为空".into()));
        }
        let dest = Path::new(path);
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() && !parent.is_dir() {
                return Err(DockerError::InvalidParams(format!("导出目录不存在: {}", parent.display())));
            }
        }
        // R04：先查取消再独占创建随机临时文件；只清本次创建的文件，
        // 既有同名 .part/目标永不被取消或失败路径删除。
        if cancelled(&cancel) {
            return Err(cancel_error("导出镜像"));
        }
        let (part, mut file) = create_exclusive_temp(dest, "export").await?;
        let mut stream = self.docker.export_image(image);
        let mut total: u64 = 0;
        let result: Result<()> = async {
            loop {
                if cancelled(&cancel) {
                    return Err(cancel_error("导出镜像"));
                }
                // 500ms 轮询取消，空闲不等于流结束
                let item = tokio::time::timeout(
                    Duration::from_millis(500), stream.next()).await;
                let chunk = match item {
                    Err(_) => continue,
                    Ok(None) => break,
                    Ok(Some(chunk)) => chunk,
                };
                let bytes = api(chunk)?;
                total += bytes.len() as u64;
                file.write_all(&bytes).await?;
                emit(&on_progress, TaskProgress {
                    phase: "export".into(), status: "导出中".into(),
                    current: total, total: 0, percent: -1.0, ..Default::default()
                });
            }
            file.flush().await?;
            Ok(())
        }.await;
        drop(file);
        match result {
            Ok(()) => {
                commit_temp_file(&part, dest, &cancel, "导出镜像").await?;
                emit(&on_progress, TaskProgress {
                    phase: "export".into(), status: "完成".into(),
                    current: total, total, percent: 100.0, ..Default::default()
                });
                Ok(total)
            }
            Err(e) => {
                let removed = tokio::fs::remove_file(&part).await;
                Err(match removed {
                    Ok(()) => e,
                    Err(re) => DockerError::Api(format!("{e}；本次临时文件 {} 删除失败: {re}", part.display())),
                })
            }
        }
    }

    pub async fn import_image_progress(
        &self,
        path: &str,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        if path.trim().is_empty() || !Path::new(path).is_file() {
            return Err(DockerError::InvalidParams(format!("导入文件不存在: {path}")));
        }
        let file_len = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        let file = tokio::fs::File::open(path).await?;
        let sent = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let reader = tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024);
        let sent2 = sent.clone();
        let cancel2 = cancel.clone();
        let on_progress2 = on_progress.clone();
        let body = futures_util::stream::unfold(reader, move |mut reader| {
            let sent = sent2.clone();
            let cancel = cancel2.clone();
            let on_progress = on_progress2.clone();
            async move {
                if cancelled(&cancel) {
                    return None;
                }
                match reader.next().await {
                    Some(Ok(chunk)) => {
                        let n = sent.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::SeqCst)
                            + chunk.len() as u64;
                        emit(&on_progress, TaskProgress {
                            phase: "import".into(), status: "上传中".into(),
                            current: n, total: file_len,
                            percent: if file_len > 0 { n as f64 * 100.0 / file_len as f64 } else { -1.0 },
                            ..Default::default()
                        });
                        Some((chunk, reader))
                    }
                    _ => None,
                }
            }
        });
        let mut stream = self.docker.import_image_stream(ImportImageOptions { quiet: false }, body, None);
        let mut last = serde_json::Value::Null;
        while let Some(item) = stream.next().await {
            if cancelled(&cancel) {
                return Err(cancel_error("导入镜像"));
            }
            let info = api(item)?;
            if let Some(err) = &info.error {
                return Err(DockerError::Api(format!("导入镜像失败: {err}")));
            }
            last = serde_json::json!({"stream": info.stream, "status": info.status, "id": info.id});
        }
        if cancelled(&cancel) {
            return Err(cancel_error("导入镜像"));
        }
        Ok(last)
    }

    /// 日志流：follow/tail/since/until/时间戳/stdout-stderr 分开回调，
    /// keyword 过滤（大小写不敏感），cancel 停止。返回最后一行时间戳
    /// （断线续接用 since=该时间戳+1 秒或前端去重）。
    pub async fn container_logs_stream(
        &self,
        id: &str,
        opts: &LogStreamOptions,
        cancel: Option<CancelFlag>,
        on_line: Arc<dyn Fn(String, String) + Send + Sync>,
    ) -> Result<String> {
        check_id(id)?;
        let logs_opts = LogsOptions::<String> {
            follow: opts.follow,
            stdout: opts.stdout,
            stderr: opts.stderr,
            since: opts.since,
            until: opts.until,
            timestamps: true,
            tail: if opts.tail.trim().is_empty() { "200".into() } else { opts.tail.clone() },
        };
        let mut stream = self.docker.logs(id, Some(logs_opts));
        let keyword = opts.keyword.trim().to_ascii_lowercase();
        let mut last_ts = String::new();
        let mut received: u64 = 0;
        // R05：取消 / 总截止 / 服务端 EOF 三者独立。500ms 只是取消
        // 轮询间隔，空闲绝不冒充 EOF；超时/取消保留已收行数并明示
        // 数据不完整。follow 默认无截止（靠取消停），非 follow 默认
        // 120 秒总截止，opts.timeout_secs > 0 时两者都按它。
        let deadline = log_deadline(opts.follow, opts.timeout_secs)
            .map(|d| tokio::time::Instant::now() + d);
        loop {
            if cancelled(&cancel) {
                if opts.follow { break; }
                return Err(DockerError::Api(format!(
                    "容器日志读取已取消（已收 {received} 行，数据不完整）")));
            }
            if let Some(dl) = deadline {
                if tokio::time::Instant::now() >= dl {
                    return Err(DockerError::Api(format!(
                        "容器日志读取超时（已收 {received} 行，数据不完整；慢主机可调大超时或缩小 tail）")));
                }
            }
            let item = tokio::time::timeout(Duration::from_millis(500), stream.next()).await;
            let item = match item {
                Err(_) => continue, // 空闲：继续等 EOF/取消/截止
                Ok(None) => break,  // 服务端 EOF：正常结束
                Ok(Some(item)) => item,
            };
            let (kind, message) = match api(item)? {
                LogOutput::StdOut { message } => ("stdout", message),
                LogOutput::StdErr { message } => ("stderr", message),
                LogOutput::Console { message } => ("console", message),
                LogOutput::StdIn { message } => ("stdin", message),
            };
            let text = String::from_utf8_lossy(&message).into_owned();
            for line in text.lines() {
                received += 1;
                if let Some((ts, _)) = line.split_once(' ') {
                    if ts.contains('T') {
                        last_ts = ts.to_string();
                    }
                }
                if keyword.is_empty() || line.to_ascii_lowercase().contains(&keyword) {
                    on_line(kind.to_string(), line.to_string());
                }
            }
        }
        Ok(last_ts)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogStreamOptions {
    #[serde(default)]
    pub follow: bool,
    #[serde(default = "default_true")]
    pub stdout: bool,
    #[serde(default = "default_true")]
    pub stderr: bool,
    /// unix 秒，0=不限。
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub until: i64,
    #[serde(default)]
    pub tail: String,
    #[serde(default)]
    pub keyword: String,
    /// 总截止秒数：0 = 非 follow 默认 120 秒、follow 不限；>0 两者都按此截止，
    /// 超时报错并明示已收行数与数据不完整（不冒充空日志）。
    #[serde(default)]
    pub timeout_secs: u64,
}

/// 日志总截止：显式 timeout_secs 优先；非 follow 默认 120 秒；
/// follow 且未显式设置时无截止（靠取消停止）。
pub fn log_deadline(follow: bool, timeout_secs: u64) -> Option<Duration> {
    if timeout_secs > 0 {
        Some(Duration::from_secs(timeout_secs))
    } else if follow {
        None
    } else {
        Some(Duration::from_secs(120))
    }
}
impl Default for LogStreamOptions {
    fn default() -> Self {
        Self { follow: false, stdout: true, stderr: true, since: 0, until: 0, tail: "200".into(), keyword: String::new(), timeout_secs: 0 }
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    #[test]
    fn log_deadline_distinguishes_follow_and_timeout() {
        assert_eq!(log_deadline(false, 0), Some(Duration::from_secs(120)));
        assert_eq!(log_deadline(true, 0), None);
        assert_eq!(log_deadline(false, 5), Some(Duration::from_secs(5)));
        assert_eq!(log_deadline(true, 5), Some(Duration::from_secs(5)));
    }
    #[tokio::test]
    async fn exclusive_temp_never_touches_existing_part() {
        let dir = std::env::temp_dir().join(format!(
            "lmdesk-export-test-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let dest = dir.join("image.tar");
        let legacy = dir.join("image.tar.part");
        tokio::fs::write(&legacy, b"OLD").await.unwrap();
        tokio::fs::write(&dest, b"DEST").await.unwrap();
        // 同路径双导出：两个临时文件互不相同、都不等于既有 .part
        let (t1, f1) = create_exclusive_temp(&dest, "export").await.unwrap();
        let (t2, f2) = create_exclusive_temp(&dest, "export").await.unwrap();
        assert_ne!(t1, t2);
        assert_ne!(t1, legacy);
        drop(f1); drop(f2);
        // 取消提交只删自己的临时文件
        let cancel = Some(Arc::new(std::sync::atomic::AtomicBool::new(true)));
        assert!(commit_temp_file(&t1, &dest, &cancel, "导出镜像").await.is_err());
        assert!(!t1.exists());
        assert_eq!(tokio::fs::read(&legacy).await.unwrap(), b"OLD");
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), b"DEST");
        // 改后缀同主名也不共用临时文件
        let dest2 = dir.join("image.zip");
        let (t3, f3) = create_exclusive_temp(&dest2, "export").await.unwrap();
        assert_ne!(t3, t2);
        drop(f3);
        // 正常提交覆盖目标、清掉自己的临时文件，既有 .part 不动
        tokio::fs::write(&t2, b"NEW").await.unwrap();
        commit_temp_file(&t2, &dest, &None, "导出镜像").await.unwrap();
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), b"NEW");
        assert!(!t2.exists());
        assert_eq!(tokio::fs::read(&legacy).await.unwrap(), b"OLD");
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
