//! 固定会话（审计数据源第 1/15 条）：持有池中一条连接，事务跨
//! 调用保持；本地中止走 sqlite3 progress handler 注册表——会话
//! 打开时登记取消标志，cancel_server_query 置位后正在执行的语句
//! 在下一个 progress 回调点被 SQLite 中止（SQLITE_INTERRUPT）。

use super::*;
use lm_db::{DbSession, SessionState};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

static CANCEL_REGISTRY: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct SqliteSession {
    conn: PoolConnection<Sqlite>,
    params: ConnectionParams,
    server_id: String,
    cancel_flag: Arc<AtomicBool>,
    in_transaction: bool,
    connected: bool,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn DbSession>> {
    let mut conn = connect(p).await?;
    let server_id = format!(
        "sqlite-{}",
        SESSION_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let flag = cancel_flag.clone();
    if let Ok(mut handle) = conn.lock_handle().await {
        handle.set_progress_handler(1000, move || !flag.load(Ordering::Relaxed));
    }
    CANCEL_REGISTRY
        .lock()
        .unwrap()
        .insert(server_id.clone(), cancel_flag.clone());
    Ok(Box::new(SqliteSession {
        conn,
        params: p.clone(),
        server_id,
        cancel_flag,
        in_transaction: false,
        connected: true,
    }))
}

/// 本地中止：置位取消标志，progress handler 使当前语句中断。
pub(crate) async fn cancel(server_id: &str) -> Result<bool> {
    let flag = CANCEL_REGISTRY
        .lock()
        .unwrap()
        .get(server_id.trim())
        .cloned();
    match flag {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            Ok(true)
        }
        None => Err(DbError::Query(format!(
            "会话 {server_id} 不存在或已关闭，无法中止"
        ))),
    }
}

#[async_trait]
impl DbSession for SqliteSession {
    fn server_id(&self) -> Option<String> {
        Some(self.server_id.clone())
    }
    fn kind(&self) -> &'static str {
        "sqlite"
    }
    fn state(&self) -> SessionState {
        SessionState {
            kind: "sqlite".to_string(),
            server_id: Some(self.server_id.clone()),
            database: self.params.database.clone(),
            schema: Some("main".to_string()),
            in_transaction: self.in_transaction,
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        lm_db::ensure_account_permission(&self.params, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            self.cancel_flag.store(false, Ordering::Relaxed);
            if is_read_query(stmt) {
                let rows = sqlx::query(stmt)
                    .fetch_all(&mut *self.conn)
                    .await
                    .map_err(query_err)?;
                results.push(rows_to_result(&rows));
            } else {
                let done = sqlx::query(stmt)
                    .execute(&mut *self.conn)
                    .await
                    .map_err(query_err)?;
                results.push(QueryResult::affected(done.rows_affected()));
            }
            let upper = stmt.trim_start().to_ascii_uppercase();
            if upper.starts_with("BEGIN") {
                self.in_transaction = true;
            } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
                if !upper.contains("TO ") && !upper.contains("TO\t") {
                    self.in_transaction = false;
                }
            }
        }
        Ok(results)
    }
    async fn ping(&mut self) -> Result<()> {
        sqlx::query("SELECT 1")
            .fetch_all(&mut *self.conn)
            .await
            .map_err(query_err)?;
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        if self.in_transaction {
            let _ = sqlx::query("ROLLBACK").execute(&mut *self.conn).await;
            self.in_transaction = false;
        }
        if let Ok(mut handle) = self.conn.lock_handle().await {
            handle.remove_progress_handler();
        }
        CANCEL_REGISTRY.lock().unwrap().remove(&self.server_id);
        self.connected = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn session_transaction_spans_calls_and_rolls_back() {
        let path = std::env::temp_dir().join(format!(
            "lm-sqlite-session-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let params = ConnectionParams {
            database: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let driver = SqliteDriver;
        driver
            .execute(&params, "CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT)")
            .await
            .unwrap();
        // 会话 A 开事务写入未提交，会话 B 看不到；A 回滚后仍看不到
        let mut a = driver.open_session(&params).await.unwrap();
        let mut b = driver.open_session(&params).await.unwrap();
        a.execute("BEGIN").await.unwrap();
        a.execute("INSERT INTO t VALUES (1, 'a')").await.unwrap();
        let seen_by_b = b.execute("SELECT COUNT(*) FROM t").await.unwrap();
        assert_eq!(seen_by_b[0].rows[0][0], serde_json::json!(0));
        a.execute("SAVEPOINT s1").await.unwrap();
        a.execute("INSERT INTO t VALUES (2, 'b')").await.unwrap();
        a.execute("ROLLBACK TO SAVEPOINT s1").await.unwrap();
        a.execute("COMMIT").await.unwrap();
        let after = b.execute("SELECT id FROM t ORDER BY id").await.unwrap();
        assert_eq!(after[0].rows, vec![vec![serde_json::json!(1)]]);
        // 回滚整事务
        a.execute("BEGIN; INSERT INTO t VALUES (3, 'c')").await.unwrap();
        a.execute("ROLLBACK").await.unwrap();
        let count = b.execute("SELECT COUNT(*) FROM t").await.unwrap();
        assert_eq!(count[0].rows[0][0], serde_json::json!(1));
        drop(a);
        drop(b);
        evict_cached_connection(&params);
        let _ = std::fs::remove_file(&path);
    }
}
