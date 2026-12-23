//! 传输队列与任务状态机。

use super::*;

// ---------- 传输队列 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Pending,
    Running,
    Paused,
    Verifying,
    Done,
    Failed,
    Cancelled,
    /// 应用异常退出后恢复的运行中任务（可续传）。
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferTask {
    pub id: String,
    pub direction: TransferDirection,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub status: TransferStatus,
    pub total_bytes: Option<u64>,
    pub transferred_bytes: u64,
    pub error: Option<String>,
    /// 协议：sftp/ftp/scp/local（统一任务模型，FTP 页与全局面板同一份）。
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    /// `.part` 半成品路径（本地或远端），续传/清理用。
    #[serde(default)]
    pub part_path: String,
    #[serde(default)]
    pub rate_bps: u64,
    #[serde(default)]
    pub created_unix: u64,
    #[serde(default)]
    pub updated_unix: u64,
    /// R08 目标身份指纹（非敏感端点信息哈希，不含密码）：恢复/续传
    /// 前核对当前连接是否仍指向同一目标；旧记录为空 = 未记录，
    /// 必须经用户核对当前目标后才能恢复。
    #[serde(default)]
    pub target_fingerprint: String,
    /// 指纹对应的可读目标标签（kind host:port @user），供核对展示。
    #[serde(default)]
    pub target_label: String,
    /// R07 同一 durable task 的恢复/重试次数（不生成新任务记录）。
    #[serde(default)]
    pub attempt: u32,
    /// 状态单调版本：upsert 拒绝旧版本覆盖新状态，
    /// 晚到的 running 进度写不能覆盖 done/cancelled 终局。
    #[serde(default)]
    pub state_version: u64,
}

impl TransferTask {
    pub fn progress_percent(&self) -> Option<f64> {
        match self.total_bytes {
            Some(total) if total > 0 => {
                Some((self.transferred_bytes.min(total) as f64) * 100.0 / total as f64)
            }
            _ => None,
        }
    }
}

/// 进度回调：(task_id, transferred, total)。
pub type ProgressCallback = Arc<dyn Fn(&str, u64, Option<u64>) + Send + Sync>;

/// 传输队列状态机。只管理任务与状态流转；实际传输由调用方执行后回报进度/结果。
pub struct TransferQueue {
    pub(crate) tasks: Vec<TransferTask>,
    pub(crate) on_progress: Option<ProgressCallback>,
}

impl Default for TransferQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferQueue {
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            on_progress: None,
        }
    }

    pub fn set_progress_callback(&mut self, cb: ProgressCallback) {
        self.on_progress = Some(cb);
    }

    pub fn add(
        &mut self,
        direction: TransferDirection,
        local_path: PathBuf,
        remote_path: String,
        total_bytes: Option<u64>,
    ) -> Result<String> {
        if remote_path.trim().is_empty() {
            return Err(TransferError::InvalidParams("remote_path 不能为空".into()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.tasks.push(TransferTask {
            id: id.clone(),
            direction,
            local_path,
            remote_path,
            status: TransferStatus::Pending,
            total_bytes,
            transferred_bytes: 0,
            error: None,
            protocol: String::new(),
            asset_id: String::new(),
            asset_name: String::new(),
            part_path: String::new(),
            rate_bps: 0,
            created_unix: lm_ssh::now_unix(),
            updated_unix: lm_ssh::now_unix(),
            target_fingerprint: String::new(),
            target_label: String::new(),
            attempt: 0,
            state_version: 0,
        });
        Ok(id)
    }

    /// 删除任务；Running 中的任务不允许删除（先失败/完成）。
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let pos = self
            .tasks
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| TransferError::Queue(format!("任务不存在: {id}")))?;
        if self.tasks[pos].status == TransferStatus::Running {
            return Err(TransferError::Queue("运行中的任务不能删除".into()));
        }
        self.tasks.remove(pos);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&TransferTask> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn tasks_mut(&mut self) -> &mut Vec<TransferTask> { &mut self.tasks }
    pub fn list(&self) -> &[TransferTask] {
        &self.tasks
    }

    pub fn next_pending(&self) -> Option<&TransferTask> {
        self.tasks
            .iter()
            .find(|t| t.status == TransferStatus::Pending)
    }

    pub(crate) fn task_mut(&mut self, id: &str) -> Result<&mut TransferTask> {
        self.tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| TransferError::Queue(format!("任务不存在: {id}")))
    }

    /// Pending -> Running。
    pub fn start(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if t.status != TransferStatus::Pending {
            return Err(TransferError::Queue(format!(
                "只有 pending 任务可启动，当前 {:?}",
                t.status
            )));
        }
        t.status = TransferStatus::Running;
        t.error = None;
        Ok(())
    }

    /// Running 中回报进度（单调不减），触发进度回调。
    pub fn report_progress(&mut self, id: &str, transferred: u64) -> Result<()> {
        let (total, cb) = {
            let t = self.task_mut(id)?;
            if t.status != TransferStatus::Running {
                return Err(TransferError::Queue("只有 running 任务可回报进度".into()));
            }
            t.transferred_bytes = t.transferred_bytes.max(transferred);
            (t.total_bytes, self.on_progress.clone())
        };
        if let Some(cb) = cb {
            let transferred = self.get(id).map(|t| t.transferred_bytes).unwrap_or(0);
            cb(id, transferred, total);
        }
        Ok(())
    }

    /// Running -> Done。
    pub fn complete(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if t.status != TransferStatus::Running {
            return Err(TransferError::Queue("只有 running 任务可完成".into()));
        }
        if let Some(total) = t.total_bytes {
            t.transferred_bytes = total;
        }
        t.status = TransferStatus::Done;
        Ok(())
    }

    /// Pending/Running -> Failed，记录原因。
    pub fn fail(&mut self, id: &str, error: impl Into<String>) -> Result<()> {
        let t = self.task_mut(id)?;
        if matches!(t.status, TransferStatus::Done | TransferStatus::Failed) {
            return Err(TransferError::Queue("已结束的任务不能再失败".into()));
        }
        t.status = TransferStatus::Failed;
        t.error = Some(error.into());
        Ok(())
    }

    /// Failed -> Pending（重试续传，保留已确认偏移不清零）。
    pub fn retry(&mut self, id: &str) -> Result<()> {
        self.resume(id)
    }

    pub fn clear_finished(&mut self) {
        self.tasks.retain(|t| matches!(t.status,
            TransferStatus::Pending | TransferStatus::Running | TransferStatus::Paused
            | TransferStatus::Interrupted | TransferStatus::Verifying));
    }

    /// Running -> Paused（保留已确认偏移与 .part，可续传）。
    pub fn pause(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if t.status != TransferStatus::Running {
            return Err(TransferError::Queue("只有 running 任务可暂停".into()));
        }
        t.status = TransferStatus::Paused;
        t.updated_unix = lm_ssh::now_unix();
        Ok(())
    }
    /// Paused/Interrupted/Failed -> Pending（续传不清零偏移）。
    pub fn resume(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if !matches!(t.status, TransferStatus::Paused | TransferStatus::Interrupted | TransferStatus::Failed) {
            return Err(TransferError::Queue("只有 paused/interrupted/failed 任务可继续".into()));
        }
        t.status = TransferStatus::Pending;
        t.error = None;
        t.updated_unix = lm_ssh::now_unix();
        Ok(())
    }
    pub fn cancel(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if matches!(t.status, TransferStatus::Done | TransferStatus::Cancelled) {
            return Err(TransferError::Queue("已结束的任务不能取消".into()));
        }
        t.status = TransferStatus::Cancelled;
        t.updated_unix = lm_ssh::now_unix();
        Ok(())
    }
    pub fn upsert(&mut self, task: TransferTask) {
        if let Some(old) = self.tasks.iter_mut().find(|t| t.id == task.id) {
            // R08：状态版本单调，旧版本（乱序/晚到的进度写）不覆盖
            // 新状态；版本相同以 updated_unix 新者为准。
            if task.state_version < old.state_version
                || (task.state_version == old.state_version
                    && task.updated_unix < old.updated_unix)
            {
                return;
            }
            *old = task;
        } else {
            self.tasks.push(task);
        }
    }
    /// 持久化到 JSON 文件：同目标双层锁串行（进程内别名同锁 +
    /// 跨进程文件锁，两个应用实例同写队列不互相踩踏），
    /// 原子持久写（临时文件 fsync → 改名 → 目录 fsync，旧版留 .bak）。
    /// 运行中任务落盘为 running，加载时转为 interrupted（可续传），
    /// 不冒充仍在运行。
    pub fn save(&self, path: &Path) -> Result<()> {
        let canonical = super::durable::canonical_target_key(path);
        let lock = super::durable::in_process_lock(path, &canonical);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let _file_lock = match super::durable::cross_process_lock(&canonical, ".lock", None)? {
            super::durable::LockWait::Acquired(g) => g,
            super::durable::LockWait::Cancelled => unreachable!("无取消回调不会取消"),
        };
        super::durable::cleanup_stale_tmp(path, std::time::Duration::ZERO);
        let text = serde_json::to_string_pretty(&self.tasks).unwrap_or_default();
        super::durable::durable_write_atomic(path, text.as_bytes(), true)?;
        Ok(())
    }
    pub fn load(path: &Path) -> Self {
        let mut queue = Self::new();
        // 主文件损坏/缺失（断电半截写、改名窗口）时回退 .bak，
        // 而不是把整个队列当空丢掉。
        let text = super::durable::read_first_valid(path, |t| {
            serde_json::from_str::<Vec<TransferTask>>(t).is_ok()
        });
        if let Some(text) = text {
            if let Ok(mut tasks) = serde_json::from_str::<Vec<TransferTask>>(&text) {
                for t in &mut tasks {
                    if matches!(t.status, TransferStatus::Running | TransferStatus::Verifying) {
                        t.status = TransferStatus::Interrupted;
                        t.error = Some("应用退出时传输中断，可从已确认偏移续传".into());
                    }
                }
                queue.tasks = tasks;
            }
        }
        queue
    }
}
