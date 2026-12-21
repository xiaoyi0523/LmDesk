//! 固定会话（DB01/DB02/DB04）：持有池中一条连接，事务跨调用保持；
//! 服务端中止走 `KILL QUERY <CONNECTION_ID>`。

use super::*;
use lm_db::DbSession;

pub(crate) struct MysqlSession {
    conn: PoolConnection<MySql>,
    params: ConnectionParams,
    server_id: Option<String>,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn DbSession>> {
    let mut conn = connect(p).await?;
    let server_id: Option<u64> = sqlx::query_scalar("SELECT CONNECTION_ID()")
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
    Ok(Box::new(MysqlSession {
        conn,
        params: p.clone(),
        server_id: server_id.map(|id| id.to_string()),
    }))
}

pub(crate) async fn cancel(p: &ConnectionParams, server_id: &str) -> Result<bool> {
    // server_id 必须纯数字，防拼进 KILL 语句注入
    let id: u64 = server_id
        .trim()
        .parse()
        .map_err(|_| DbError::Query(format!("会话标识不合法: {server_id:?}")))?;
    let mut conn = connect(p).await?;
    sqlx::query(&format!("KILL QUERY {id}"))
        .execute(&mut *conn)
        .await
        .map_err(query_err)?;
    Ok(true)
}

#[async_trait]
impl DbSession for MysqlSession {
    fn server_id(&self) -> Option<String> {
        self.server_id.clone()
    }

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
