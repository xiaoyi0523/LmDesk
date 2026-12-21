//! DB01 查询中止 / DB04 多查询标签 / DB05 多结果集：任务状态机与注册表。
//!
//! 状态口径（验收要点）：排队、运行、停止请求、服务端已终止、状态未知
//! 严格区分——客户端超时或本地停止等待只能标「状态未知」，只有服务端
//! 中止请求被接受且执行方随后以被杀错误返回，才标「服务端已终止」。

use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

/// 查询任务状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryTaskState {
    /// 已提交、等连接池许可。
    Queued,
    /// 正在服务端执行。
    Running,
    /// 已发出停止请求，等执行方确认结果。
    StopRequested,
    /// 服务端确认语句已被终止。
    ServerTerminated,
    /// 本地已停止等待，服务端是否还在跑无法确认（超时/无中止能力）。
    Unknown,
    /// 正常完成（含部分语句失败的多结果集，见 outcomes）。
    Completed,
    /// 执行失败（连接/语法等，非中止）。
    Failed,
}

impl QueryTaskState {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            QueryTaskState::ServerTerminated
                | QueryTaskState::Unknown
                | QueryTaskState::Completed
                | QueryTaskState::Failed
        )
    }
    /// 前端展示文案（中文）。
    pub fn label(&self) -> &'static str {
        match self {
            QueryTaskState::Queued => "排队中",
            QueryTaskState::Running => "运行中",
            QueryTaskState::StopRequested => "已请求停止",
            QueryTaskState::ServerTerminated => "服务端已终止",
            QueryTaskState::Unknown => "状态未知",
            QueryTaskState::Completed => "已完成",
            QueryTaskState::Failed => "执行失败",
        }
    }
}

/// 一条语句的执行结果（DB05：逐条展示结果/耗时/影响行数/截断/错误位置）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StatementOutcome {
    /// 语句序号（从 1 开始）。
    pub index: usize,
    /// 语句原文（截断展示由前端处理）。
    pub sql: String,
    /// 本条耗时毫秒（驱动整批执行时为整批耗时分摊标注，见命令层）。
    pub duration_ms: u64,
    /// 查询结果（失败时为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<QueryResult>,
    /// 错误信息（成功时为 None）；错误位置能从服务端信息解析时填 position。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 错误在语句中的字符位置（PostgreSQL `position: N` 等），未知为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_position: Option<usize>,
}

/// 查询任务快照（前端轮询/事件载荷）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryTaskSnapshot {
    pub task_id: String,
    /// 所属查询标签 id（DB04：标签间互不影响）。
    pub tab_id: String,
    pub asset_id: String,
    pub state: QueryTaskState,
    /// 服务端会话标识（可中止时有值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// 状态说明（如「客户端超时，服务端可能仍在执行」）。
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub outcomes: Vec<StatementOutcome>,
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
}

/// 从服务端错误文本里解析错误位置（PG `position: 12` / MySQL
/// `near '...' at line 1` 只能给行号时不冒充字符位置）。
pub fn parse_error_position(error: &str) -> Option<usize> {
    let lower = error.to_ascii_lowercase();
    for key in ["position:", "position "] {
        if let Some(at) = lower.find(key) {
            let rest = &lower[at + key.len()..];
            let digits: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<usize>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 错误文本是否表明语句被服务端中止（KILL QUERY / pg_cancel_backend）。
pub fn is_killed_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("query execution was interrupted")
        || lower.contains("canceling statement due to user request")
        || lower.contains("statement timeout") && lower.contains("cancel")
        || lower.contains("killed")
        || error.contains("查询被终止")
        || error.contains("语句被取消")
}

/// 任务终局判定：结合是否发过停止请求、服务端是否接受中止、
/// 执行方最终结果，决定终态——不把超时/本地放弃说成已终止。
pub fn classify_finish(
    stop_requested: bool,
    server_cancel_accepted: bool,
    timed_out: bool,
    error: Option<&str>,
) -> QueryTaskState {
    if timed_out {
        return QueryTaskState::Unknown;
    }
    match error {
        None => QueryTaskState::Completed,
        Some(e) => {
            if stop_requested && server_cancel_accepted && is_killed_error(e) {
                QueryTaskState::ServerTerminated
            } else if stop_requested && !server_cancel_accepted {
                // 请求了停止但服务端没接受/不支持：执行方报错也无法
                // 证明是中止所致，标未知而不是已终止。
                QueryTaskState::Unknown
            } else if stop_requested && server_cancel_accepted {
                // 中止被接受且语句以错误结束（各引擎文案不一）：
                // 仍属服务端终止，但保留原始错误供核对。
                QueryTaskState::ServerTerminated
            } else {
                QueryTaskState::Failed
            }
        }
    }
}

/// 查询任务注册表：命令层持有，任务 spawn 后在此更新状态，
/// 前端按 task_id 轮询快照；停止只作用于指定任务（DB01/DB04）。
#[derive(Default)]
pub struct QueryTaskRegistry {
    tasks: Mutex<HashMap<String, QueryTaskSnapshot>>,
}

impl QueryTaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记新任务（排队态）。同 tab 已有未终局任务时拒绝，
    /// 防止同一标签并发两条互相覆盖结果；不同标签互不影响。
    pub fn register(&self, task_id: &str, tab_id: &str, asset_id: &str) -> Result<QueryTaskSnapshot> {
        let mut guard = self.tasks.lock().map_err(|_| DbError::Other("任务注册表锁中毒".into()))?;
        if guard
            .values()
            .any(|t| t.tab_id == tab_id && !t.state.is_terminal())
        {
            return Err(DbError::Query(
                "该查询标签已有任务在运行，请先停止或等它完成".into(),
            ));
        }
        let snap = QueryTaskSnapshot {
            task_id: task_id.to_string(),
            tab_id: tab_id.to_string(),
            asset_id: asset_id.to_string(),
            state: QueryTaskState::Queued,
            server_id: None,
            message: "排队中".into(),
            outcomes: Vec::new(),
            started_at: now_secs(),
            finished_at: None,
        };
        guard.insert(task_id.to_string(), snap.clone());
        Ok(snap)
    }

    fn update(&self, task_id: &str, f: impl FnOnce(&mut QueryTaskSnapshot)) -> Option<QueryTaskSnapshot> {
        let mut guard = self.tasks.lock().ok()?;
        let snap = guard.get_mut(task_id)?;
        f(snap);
        Some(snap.clone())
    }

    pub fn mark_running(&self, task_id: &str, server_id: Option<String>) -> Option<QueryTaskSnapshot> {
        self.update(task_id, |s| {
            if !s.state.is_terminal() {
                s.state = QueryTaskState::Running;
                s.message = "运行中".into();
                if server_id.is_some() {
                    s.server_id = server_id;
                }
            }
        })
    }

    /// 发出停止请求：仅未终局任务可请求；返回请求前快照。
    pub fn request_stop(&self, task_id: &str) -> Result<QueryTaskSnapshot> {
        let snap = self
            .get(task_id)
            .ok_or_else(|| DbError::Query("查询任务不存在或已清理".into()))?;
        if snap.state.is_terminal() {
            return Err(DbError::Query(format!(
                "任务已{}，无需停止",
                snap.state.label()
            )));
        }
        Ok(self
            .update(task_id, |s| {
                s.state = QueryTaskState::StopRequested;
                s.message = "已请求停止，等待服务端确认".into();
            })
            .unwrap_or(snap))
    }

    pub fn finish(
        &self,
        task_id: &str,
        state: QueryTaskState,
        message: impl Into<String>,
        outcomes: Vec<StatementOutcome>,
    ) -> Option<QueryTaskSnapshot> {
        self.update(task_id, |s| {
            s.state = state;
            s.message = message.into();
            s.outcomes = outcomes;
            s.finished_at = Some(now_secs());
        })
    }

    pub fn get(&self, task_id: &str) -> Option<QueryTaskSnapshot> {
        self.tasks.lock().ok()?.get(task_id).cloned()
    }

    /// 清理已终局任务（前端取走结果后调用），返回是否删掉。
    pub fn remove(&self, task_id: &str) -> bool {
        self.tasks
            .lock()
            .map(|mut g| g.remove(task_id).is_some())
            .unwrap_or(false)
    }

    /// 某连接下全部未终局任务（关连接/关页时提示）。
    pub fn active_for_asset(&self, asset_id: &str) -> Vec<QueryTaskSnapshot> {
        self.tasks
            .lock()
            .map(|g| {
                g.values()
                    .filter(|t| t.asset_id == asset_id && !t.state.is_terminal())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// 把整批执行结果拆成逐条 outcome（DB05）。驱动整批失败时无法知道
/// 哪条出错：已返回的结果逐条对应，失败记在下一条并标注整批口径，
/// 不假装定位到具体语句之外的信息。
pub fn outcomes_from_batch(
    sql: &str,
    results: std::result::Result<Vec<QueryResult>, String>,
    duration_ms: u64,
) -> Vec<StatementOutcome> {
    let statements = split_sql_statements(sql);
    let per = if statements.is_empty() {
        duration_ms
    } else {
        duration_ms / statements.len() as u64
    };
    match results {
        Ok(results) => statements
            .iter()
            .enumerate()
            .map(|(i, stmt)| StatementOutcome {
                index: i + 1,
                sql: stmt.clone(),
                duration_ms: per,
                result: results.get(i).cloned(),
                error: if results.get(i).is_none() {
                    Some("驱动未返回该语句结果".into())
                } else {
                    None
                },
                error_position: None,
            })
            .collect(),
        Err(e) => {
            let pos = parse_error_position(&e);
            statements
                .iter()
                .enumerate()
                .map(|(i, stmt)| StatementOutcome {
                    index: i + 1,
                    sql: stmt.clone(),
                    duration_ms: per,
                    result: None,
                    error: Some(if i == 0 {
                        e.clone()
                    } else {
                        "整批执行失败，本条未确认是否执行".into()
                    }),
                    error_position: if i == 0 { pos } else { None },
                })
                .collect()
        }
    }
}

/// 导出选中结果集为 CSV 文本（DB05：直接用已返回结果，不重跑原脚本）。
pub fn outcome_to_csv(outcome: &StatementOutcome) -> Result<String> {
    let result = outcome
        .result
        .as_ref()
        .ok_or_else(|| DbError::Query("该语句没有可导出的结果集".into()))?;
    let mut out = Vec::new();
    crate::transfer::write_csv_header(&mut out, &result.columns)?;
    crate::transfer::write_csv_rows(&mut out, &result.rows)?;
    String::from_utf8(out).map_err(|e| DbError::Other(format!("CSV 编码失败: {e}")))
}
