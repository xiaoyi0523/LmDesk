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
        // 写 .part，成功改名；取消删半成品并说明
        let part = dest.with_extension("tar.part");
        let mut file = tokio::fs::File::create(&part).await?;
        let mut stream = self.docker.export_image(image);
        let mut total: u64 = 0;
        let result: Result<()> = async {
            while let Some(chunk) = stream.next().await {
                if cancelled(&cancel) {
                    return Err(cancel_error("导出镜像"));
                }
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
                tokio::fs::rename(&part, dest).await?;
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
                    Err(re) => DockerError::Api(format!("{e}；半成品 {} 删除失败: {re}", part.display())),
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
        loop {
            if cancelled(&cancel) {
                break;
            }
            let item = tokio::time::timeout(Duration::from_millis(500), stream.next()).await;
            let item = match item {
                Err(_) => {
                    if !opts.follow {
                        break;
                    }
                    continue;
                }
                Ok(None) => break,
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
}
impl Default for LogStreamOptions {
    fn default() -> Self {
        Self { follow: false, stdout: true, stderr: true, since: 0, until: 0, tail: "200".into(), keyword: String::new() }
    }
}
