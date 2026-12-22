//! 固定会话（审计数据源第 1/15 条）：独立 scylla Session 钉住
//! keyspace 上下文，BEGIN 后写语句进 BATCH 缓冲、COMMIT 以
//! `BEGIN BATCH ... APPLY BATCH` 原子提交（同分区原子、跨分区
//! logged batch），ROLLBACK 丢弃；prepared 语句缓存供批量导入
//! 复用。Cassandra 无服务端中止单查询接口，中止走本地中断
//! （丢弃执行 future，服务端可能继续——如实报告）。

use super::*;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

static CANCEL_REGISTRY: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) struct CassandraSession {
    session: Arc<Session>,
    params: ConnectionParams,
    server_id: String,
    keyspace: Option<String>,
    buffer: Option<Vec<String>>,
    prepared_cache: HashMap<String, scylla::statement::prepared::PreparedStatement>,
    connected: bool,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
    // 独立 Session（不进缓存），keyspace 上下文不与其它标签串扰
    let session = session_builder(p)?
        .build()
        .await
        .map_err(|e| DbError::Connection(format!("Cassandra 连接失败: {e}")))?;
    let server_id = format!(
        "cassandra-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    CANCEL_REGISTRY
        .lock()
        .unwrap()
        .insert(server_id.clone(), Arc::new(tokio::sync::Notify::new()));
    Ok(Box::new(CassandraSession {
        session: Arc::new(session),
        params: p.clone(),
        server_id,
        keyspace: keyspace(p).map(str::to_string),
        buffer: None,
        prepared_cache: HashMap::new(),
        connected: true,
    }))
}

/// 本地中止：唤醒执行中的 select，丢弃 future（服务端可能继续）。
pub(crate) async fn cancel(server_id: &str) -> Result<bool> {
    let notify = CANCEL_REGISTRY
        .lock()
        .unwrap()
        .get(server_id.trim())
        .cloned();
    match notify {
        Some(notify) => {
            notify.notify_waiters();
            Ok(true)
        }
        None => Err(DbError::Query(format!(
            "会话 {server_id} 不存在或已关闭，无法中止"
        ))),
    }
}

impl CassandraSession {
    async fn run_one(&mut self, stmt: &str) -> Result<QueryResult> {
        let notify = CANCEL_REGISTRY
            .lock()
            .unwrap()
            .get(&self.server_id)
            .cloned();
        let session = self.session.clone();
        let stmt_owned = stmt.to_string();
        let run = async move { run_cql(&session, &stmt_owned).await };
        match notify {
            Some(notify) => {
                tokio::select! {
                    biased;
                    _ = notify.notified() => Err(DbError::Query(
                        "已本地中断等待（Cassandra 无服务端中止接口，语句可能仍在服务端执行）".into(),
                    )),
                    result = run => result,
                }
            }
            None => run.await,
        }
    }

    /// prepared 批量执行：同形状语句只 prepare 一次（导入路径）。
    pub(crate) async fn execute_prepared_batch(
        &mut self,
        cql: &str,
        rows: Vec<Vec<scylla::value::CqlValue>>,
    ) -> Result<u64> {
        if !self.prepared_cache.contains_key(cql) {
            let prepared = self
                .session
                .prepare(cql)
                .await
                .map_err(|e| DbError::Query(e.to_string()))?;
            self.prepared_cache.insert(cql.to_string(), prepared);
        }
        let prepared = self.prepared_cache.get(cql).unwrap().clone();
        let mut done = 0u64;
        for row in rows {
            self.session
                .execute_unpaged(&prepared, row)
                .await
                .map_err(|e| DbError::Query(e.to_string()))?;
            done += 1;
        }
        Ok(done)
    }
}

#[async_trait]
impl lm_db::DbSession for CassandraSession {
    fn server_id(&self) -> Option<String> {
        Some(self.server_id.clone())
    }
    fn kind(&self) -> &'static str {
        "cassandra"
    }
    async fn execute_prepared_batch(
        &mut self,
        sql: &str,
        rows: Vec<Vec<serde_json::Value>>,
    ) -> Result<u64> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        let converted: Vec<Vec<scylla::value::CqlValue>> = rows
            .into_iter()
            .map(|row| row.into_iter().map(json_to_cql).collect())
            .collect();
        // 复用内部 prepared 缓存实现（同名固有方法）
        CassandraSession::execute_prepared_batch(self, sql, converted).await
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "cassandra".to_string(),
            server_id: Some(self.server_id.clone()),
            database: self.keyspace.clone(),
            schema: None,
            in_transaction: self.buffer.is_some(),
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(&self.params, sql)?;
        let statements = split_cql(sql);
        if statements.is_empty() {
            return Err(DbError::Query("CQL 为空".to_string()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            let upper = stmt.trim_start().to_ascii_uppercase();
            if upper.starts_with("BEGIN") && !upper.contains("BATCH") {
                if self.buffer.is_some() {
                    return Err(DbError::Query("已在 BATCH 缓冲中，不能重复 BEGIN".into()));
                }
                self.buffer = Some(Vec::new());
                results.push(QueryResult::affected(0));
                continue;
            }
            if upper.starts_with("ROLLBACK") {
                let discarded = self.buffer.take().map(|b| b.len()).unwrap_or(0);
                let mut result = QueryResult::affected(discarded as u64);
                result.columns = vec![format!("已丢弃 BATCH 缓冲 {discarded} 条")];
                results.push(result);
                continue;
            }
            if upper.starts_with("COMMIT") {
                let buffered = self.buffer.take().unwrap_or_default();
                if buffered.is_empty() {
                    results.push(QueryResult::affected(0));
                    continue;
                }
                let batch = format!(
                    "BEGIN BATCH\n{};\nAPPLY BATCH",
                    buffered.join(";\n")
                );
                let result = self.run_one(&batch).await?;
                results.push(result);
                continue;
            }
            if let Some(ks) = parse_use_keyspace(stmt) {
                validate_ident(&ks)?;
                self.session
                    .use_keyspace(&ks, true)
                    .await
                    .map_err(|e| DbError::Query(e.to_string()))?;
                self.keyspace = Some(ks);
                results.push(QueryResult::affected(0));
                continue;
            }
            let is_write = !lm_db::is_read_query(stmt);
            if is_write && self.buffer.is_some() {
                self.buffer.as_mut().unwrap().push(stmt.clone());
                results.push(QueryResult::affected(0));
                continue;
            }
            results.push(self.run_one(stmt).await?);
        }
        Ok(results)
    }
    async fn ping(&mut self) -> Result<()> {
        run_cql(&self.session, "SELECT release_version FROM system.local").await?;
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        self.buffer = None;
        CANCEL_REGISTRY.lock().unwrap().remove(&self.server_id);
        self.connected = false;
        Ok(())
    }
}

fn json_to_cql(value: serde_json::Value) -> scylla::value::CqlValue {
    use scylla::value::CqlValue;
    match value {
        serde_json::Value::Null => CqlValue::Empty,
        serde_json::Value::Bool(b) => CqlValue::Boolean(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                CqlValue::BigInt(i)
            } else if let Some(f) = n.as_f64() {
                CqlValue::Double(f)
            } else {
                CqlValue::Text(n.to_string())
            }
        }
        serde_json::Value::String(s) => CqlValue::Text(s),
        other => CqlValue::Text(other.to_string()),
    }
}
