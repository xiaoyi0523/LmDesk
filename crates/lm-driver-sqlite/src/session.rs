//! 固定会话（DB02/DB04）：持有池中一条连接，事务跨调用保持。
//! SQLite 是本地库、无服务端会话标识，中止只能停止本地等待并标
//! 状态未知（cancel 走 trait 默认不支持，不假装服务端已终止）。

use super::*;
use lm_db::DbSession;

pub(crate) struct SqliteSession {
    conn: PoolConnection<Sqlite>,
    params: ConnectionParams,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn DbSession>> {
    let conn = connect(p).await?;
    Ok(Box::new(SqliteSession {
        conn,
        params: p.clone(),
    }))
}

#[async_trait]
impl DbSession for SqliteSession {
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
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
        }
        Ok(results)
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
