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
    Done,
    Failed,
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

    /// Failed -> Pending（重试），清零进度与错误。
    pub fn retry(&mut self, id: &str) -> Result<()> {
        let t = self.task_mut(id)?;
        if t.status != TransferStatus::Failed {
            return Err(TransferError::Queue("只有 failed 任务可重试".into()));
        }
        t.status = TransferStatus::Pending;
        t.transferred_bytes = 0;
        t.error = None;
        Ok(())
    }

    pub fn clear_finished(&mut self) {
        self.tasks
            .retain(|t| matches!(t.status, TransferStatus::Pending | TransferStatus::Running));
    }
}
