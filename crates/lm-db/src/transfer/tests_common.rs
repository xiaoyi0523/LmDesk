//! 测试共用假驱动与小工具。

use super::*;
pub(crate) use serde_json::json;
pub(crate) use std::collections::VecDeque;
pub(crate) use std::future::Future;
pub(crate) use std::sync::{Arc, Mutex};
pub(crate) use std::task::{Context, Poll, Wake, Waker};

pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    struct NoopWaker;
    impl Wake for NoopWaker {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// 可编程假驱动：table_page 切片、execute 记录并按队列/规则应答。
pub(crate) struct FakeDriver {
    pub(crate) kind: &'static str,
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<Value>>,
    pub(crate) tree: Vec<TreeNode>,
    pub(crate) executed: Arc<Mutex<Vec<String>>>,
    /// execute 应答队列（空时默认 affected=1）
    pub(crate) answers: Mutex<VecDeque<Result<Vec<QueryResult>>>>,
    /// 多行 INSERT（含 "),("）整批失败，模拟批内坏行
    pub(crate) fail_batch_insert: bool,
    /// 含此子串的语句失败
    pub(crate) fail_contains: Option<&'static str>,
}

impl FakeDriver {
    pub(crate) fn new(kind: &'static str) -> Self {
        FakeDriver {
            kind,
            columns: Vec::new(),
            rows: Vec::new(),
            tree: Vec::new(),
            executed: Arc::new(Mutex::new(Vec::new())),
            answers: Mutex::new(VecDeque::new()),
            fail_batch_insert: false,
            fail_contains: None,
        }
    }
    pub(crate) fn calls(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl DbDriver for FakeDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(self.tree.clone())
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        _schema: Option<&str>,
        _table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<crate::TablePage> {
        let offset = ((page.max(1) - 1) * page_size) as usize;
        let rows: Vec<Vec<Value>> = self
            .rows
            .iter()
            .skip(offset)
            .take(page_size as usize)
            .cloned()
            .collect();
        Ok(crate::TablePage::new(
            self.columns.clone(),
            rows,
            self.rows.len() as i64,
        ))
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.executed.lock().unwrap().push(sql.to_string());
        if self.fail_batch_insert && sql.contains("), (") {
            return Err(DbError::Query("批内坏行".to_string()));
        }
        if let Some(needle) = self.fail_contains {
            if sql.contains(needle) {
                return Err(DbError::Query(format!("模拟失败: {needle}")));
            }
        }
        if let Some(answer) = self.answers.lock().unwrap().pop_front() {
            return answer;
        }
        Ok(vec![QueryResult::affected(1)])
    }
    async fn open_session(
        &self,
        _p: &ConnectionParams,
    ) -> Result<Box<dyn crate::DbSession>> {
        Ok(Box::new(FakeSession {
            kind: self.kind,
            executed: self.executed.clone(),
            fail_contains: self.fail_contains,
        }))
    }
}

/// 假固定会话：与驱动共享执行记录，begin/commit/rollback 走默认
/// 实现发 BEGIN/COMMIT/ROLLBACK，便于断言事务边界（DB-08）。
pub(crate) struct FakeSession {
    kind: &'static str,
    executed: Arc<Mutex<Vec<String>>>,
    fail_contains: Option<&'static str>,
}

#[async_trait::async_trait]
impl crate::DbSession for FakeSession {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        self.executed.lock().unwrap().push(sql.to_string());
        if let Some(needle) = self.fail_contains {
            if sql.contains(needle) {
                return Err(DbError::Query(format!("模拟失败: {needle}")));
            }
        }
        Ok(vec![QueryResult::affected(1)])
    }
}

pub(crate) fn params() -> ConnectionParams {
    ConnectionParams::default()
}
