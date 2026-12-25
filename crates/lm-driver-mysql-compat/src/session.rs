//! 固定会话（审计数据源第 1/15 条）：钉住池中一条连接，当前库与
//! 事务状态跨调用保持；服务端中止走 `KILL QUERY <connection_id>`。
//! Doris/StarRocks 事务语义：显式事务仅覆盖单表/有限场景，状态以
//! `@@autocommit` 回读 + BEGIN/COMMIT/ROLLBACK 拦截跟踪为准。

use super::*;
use futures_util::TryStreamExt;
use lm_db::{DbSession, SessionState};

pub(crate) struct CompatSession<C: MysqlCompatConfig> {
    conn: PoolConnection<MySql>,
    params: ConnectionParams,
    server_id: Option<String>,
    database: Option<String>,
    in_transaction: bool,
    connected: bool,
    _marker: std::marker::PhantomData<C>,
}

pub(crate) async fn open<C: MysqlCompatConfig>(
    p: &ConnectionParams,
) -> Result<Box<dyn DbSession>> {
    let mut conn = connect::<C>(p).await?;
    let server_id = fetch_all(&mut conn, "SELECT CONNECTION_ID()")
        .await
        .ok()
        .and_then(|rows| rows.first().map(|r| text_cell(r, 0)))
        .filter(|s| !s.is_empty());
    let database = fetch_all(&mut conn, "SELECT DATABASE()")
        .await
        .ok()
        .and_then(|rows| rows.first().map(|r| text_cell(r, 0)))
        .filter(|s| !s.is_empty())
        .or_else(|| p.database.clone());
    Ok(Box::new(CompatSession::<C> {
        conn,
        params: p.clone(),
        server_id,
        database,
        in_transaction: false,
        connected: true,
        _marker: std::marker::PhantomData,
    }))
}

pub(crate) async fn cancel<C: MysqlCompatConfig>(
    p: &ConnectionParams,
    server_id: &str,
) -> Result<bool> {
    let id: u64 = server_id
        .trim()
        .parse()
        .map_err(|_| DbError::Query(format!("会话标识不合法: {server_id:?}")))?;
    let mut conn = connect::<C>(p).await?;
    conn.execute(sqlx::raw_sql(&format!("KILL QUERY {id}")))
        .await
        .map_err(query_err)?;
    Ok(true)
}

/// 流式限行执行：fetch 流逐行取，取满 limit+1 即停拉（连接归还池
/// 前 sqlx 会排空/重置，服务端游标随之释放）。
pub(crate) async fn execute_limited_on(
    conn: &mut PoolConnection<MySql>,
    params: &ConnectionParams,
    sql: &str,
    limit: usize,
) -> Result<Vec<QueryResult>> {
    lm_db::ensure_readonly_sql(params, sql)?;
    let statements = split_sql_statements(sql);
    if statements.is_empty() {
        return Err(DbError::Query("SQL 为空".to_string()));
    }
    let mut results = Vec::with_capacity(statements.len());
    // P03：多语句共享字节预算，逐行准入停拉。
    let mut budget = lm_db::ResultBudget::default();
    for stmt in &statements {
        if is_read_query(stmt) {
            let mut stream = conn.fetch(sqlx::raw_sql(stmt));
            let mut columns: Vec<String> = Vec::new();
            let mut rows: Vec<Vec<Json>> = Vec::new();
            let mut truncated = false;
            let mut byte_truncated = false;
            let mut truncated_cells = 0usize;
            while let Some(row) = stream.try_next().await.map_err(query_err)? {
                if columns.is_empty() {
                    columns = row.columns().iter().map(|c| c.name().to_string()).collect();
                    budget.charge_columns(&columns);
                }
                if rows.len() >= limit {
                    truncated = true;
                    break;
                }
                let mut json_row: Vec<Json> =
                    (0..row.len()).map(|i| cell_to_json(&row, i)).collect();
                if !budget.admit_row(&mut json_row, &mut truncated_cells, rows.is_empty()) {
                    byte_truncated = true;
                    truncated = true;
                    break;
                }
                rows.push(json_row);
            }
            drop(stream);
            let mut result = QueryResult::new(columns, rows);
            result.truncated = truncated || truncated_cells > 0;
            result.byte_truncated = byte_truncated;
            result.truncated_cells = truncated_cells;
            if truncated && !byte_truncated {
                result.row_limit = Some(limit);
            }
            if byte_truncated {
                result.byte_limit = Some(lm_db::MAX_RESULT_TOTAL_BYTES);
            }
            results.push(result);
        } else {
            let done = conn
                .execute(sqlx::raw_sql(stmt))
                .await
                .map_err(query_err)?;
            results.push(QueryResult::affected(done.rows_affected()));
        }
    }
    Ok(results)
}

#[async_trait]
impl<C: MysqlCompatConfig> DbSession for CompatSession<C> {
    fn server_id(&self) -> Option<String> {
        self.server_id.clone()
    }

    fn kind(&self) -> &'static str {
        C::KIND
    }

    fn state(&self) -> SessionState {
        SessionState {
            kind: C::KIND.to_string(),
            server_id: self.server_id.clone(),
            database: self.database.clone(),
            schema: None,
            in_transaction: self.in_transaction,
            connected: self.connected,
            last_tx_outcome: None,
        }
    }

    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            let upper = stmt.trim_start().to_ascii_uppercase();
            if is_read_query(stmt) {
                let rows = fetch_all(&mut self.conn, stmt).await?;
                results.push(rows_to_result(&rows));
            } else {
                let done = self
                    .conn
                    .execute(sqlx::raw_sql(stmt))
                    .await
                    .map_err(query_err)?;
                results.push(QueryResult::affected(done.rows_affected()));
            }
            // 跟踪事务/当前库状态（回读优先，拦截兜底）
            if upper.starts_with("BEGIN") || upper.starts_with("START TRANSACTION") {
                self.in_transaction = true;
            } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
                self.in_transaction = false;
            } else if upper.starts_with("USE ") {
                if let Some(db) = stmt[3..].trim().trim_matches('`').split_whitespace().next() {
                    self.database = Some(db.trim_matches('`').to_string());
                }
            }
        }
        // autocommit 回读校正事务状态
        if let Ok(rows) = fetch_all(&mut self.conn, "SELECT @@autocommit").await {
            if let Some(row) = rows.first() {
                let v = text_cell(row, 0);
                if v == "0" && !self.in_transaction {
                    // autocommit 关但未 BEGIN：隐式事务中
                    self.in_transaction = true;
                }
            }
        }
        Ok(results)
    }

    async fn ping(&mut self) -> Result<()> {
        fetch_all(&mut self.conn, "SELECT 1").await?;
        self.connected = true;
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        if self.in_transaction {
            let _ = self
                .conn
                .execute(sqlx::raw_sql("ROLLBACK"))
                .await;
            self.in_transaction = false;
        }
        self.connected = false;
        Ok(())
    }
}
