//! 固定会话（审计数据源第 1/15 条）：ClientSession + 当前库上下文；
//! BEGIN 优先开真事务（副本集），单机开不了时退补偿批（写缓冲、
//! COMMIT 逐条执行逐条报告、ROLLBACK 丢弃）。中止走
//! currentOp 按 comment 匹配后 killOp。

use super::mongosh::{
    execute_mongosh, is_write_method, parse_mongosh, split_mongosh, MongoshContext, MongoshStmt,
};
use super::*;

pub(crate) struct MongoSession {
    client: Client,
    params: ConnectionParams,
    server_id: String,
    database: String,
    client_session: Option<mongodb::ClientSession>,
    buffer: Option<Vec<MongoshStmt>>,
    in_transaction: bool,
    connected: bool,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
    let client = connect(p).await?;
    let database = p
        .database
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("admin")
        .to_string();
    client
        .database(&database)
        .run_command(doc! { "ping": 1 })
        .await
        .map_err(|e| DbError::Connection(format!("MongoDB ping 失败: {e}")))?;
    let server_id = format!(
        "lmdesk-mongo-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    Ok(Box::new(MongoSession {
        client,
        params: p.clone(),
        server_id,
        database,
        client_session: None,
        buffer: None,
        in_transaction: false,
        connected: true,
    }))
}

/// 服务端中止：currentOp 按 comment=会话 id 匹配 opid 后 killOp。
pub(crate) async fn cancel(p: &ConnectionParams, server_id: &str) -> Result<bool> {
    let client = connect(p).await?;
    let reply = client
        .database("admin")
        .run_command(doc! {
            "currentOp": 1,
            "active": true,
            "command.comment": server_id.trim(),
        })
        .await
        .map_err(|e| DbError::Query(format!("currentOp 失败: {e}")))?;
    let inprog = reply
        .get_array("inprog")
        .map_err(|e| DbError::Query(format!("currentOp 回复异常: {e}")))?;
    if inprog.is_empty() {
        return Err(DbError::Query(format!(
            "未找到会话 {server_id} 的正在执行操作（可能已结束）"
        )));
    }
    for op in inprog {
        if let Some(op_doc) = op.as_document() {
            if let Ok(opid) = op_doc.get_i32("opid") {
                client
                    .database("admin")
                    .run_command(doc! { "killOp": 1, "op": opid })
                    .await
                    .map_err(|e| DbError::Query(format!("killOp 失败: {e}")))?;
            }
        }
    }
    Ok(true)
}

impl MongoSession {
    async fn run_stmt(&mut self, stmt: &MongoshStmt) -> Result<QueryResult> {
        let ctx = MongoshContext {
            client: &self.client,
            database: &self.database,
            comment: Some(self.server_id.clone()),
        };
        let (result, new_db) = execute_mongosh(&ctx, stmt, None).await?;
        if let Some(db) = new_db {
            self.database = db;
        }
        Ok(result)
    }
}

#[async_trait]
impl lm_db::DbSession for MongoSession {
    fn server_id(&self) -> Option<String> {
        Some(self.server_id.clone())
    }
    fn kind(&self) -> &'static str {
        "mongo"
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "mongo".to_string(),
            server_id: Some(self.server_id.clone()),
            database: Some(self.database.clone()),
            schema: None,
            in_transaction: self.in_transaction || self.buffer.is_some(),
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        let statements = split_mongosh(sql);
        if statements.is_empty() {
            return Err(DbError::Query("mongosh 语句为空".into()));
        }
        let mut results = Vec::with_capacity(statements.len());
        for text in &statements {
            let upper = text.trim().to_ascii_uppercase();
            if upper == "BEGIN" || upper == "START TRANSACTION" {
                if self.in_transaction || self.buffer.is_some() {
                    return Err(DbError::Query("已在事务/补偿批中，不能重复 BEGIN".into()));
                }
                // 优先真事务（副本集）；单机失败退补偿批并如实标注
                match self.client.start_session().await {
                    Ok(mut session) => match session.start_transaction().await {
                        Ok(()) => {
                            self.client_session = Some(session);
                            self.in_transaction = true;
                            results.push(QueryResult::affected(0));
                        }
                        Err(_) => {
                            self.buffer = Some(Vec::new());
                            let mut result = QueryResult::affected(0);
                            result.columns =
                                vec!["单机不支持事务，已进入补偿批（写缓冲）".into()];
                            results.push(result);
                        }
                    },
                    Err(_) => {
                        self.buffer = Some(Vec::new());
                        results.push(QueryResult::affected(0));
                    }
                }
                continue;
            }
            if upper == "COMMIT" {
                if let Some(mut session) = self.client_session.take() {
                    session
                        .commit_transaction()
                        .await
                        .map_err(|e| DbError::Query(format!("提交事务失败: {e}")))?;
                    self.in_transaction = false;
                    results.push(QueryResult::affected(0));
                    continue;
                }
                let buffered = self.buffer.take().unwrap_or_default();
                let mut affected = 0u64;
                for (i, stmt) in buffered.iter().enumerate() {
                    match self.run_stmt(stmt).await {
                        Ok(result) => affected += result.affected,
                        Err(e) => {
                            return Err(DbError::Query(format!(
                                "补偿批第 {} 条执行失败（前 {} 条已生效、不可回滚）: {e}",
                                i + 1,
                                i
                            )));
                        }
                    }
                }
                results.push(QueryResult::affected(affected));
                continue;
            }
            if upper == "ROLLBACK" {
                if let Some(mut session) = self.client_session.take() {
                    let _ = session.abort_transaction().await;
                    self.in_transaction = false;
                    results.push(QueryResult::affected(0));
                    continue;
                }
                let discarded = self.buffer.take().map(|b| b.len()).unwrap_or(0);
                let mut result = QueryResult::affected(discarded as u64);
                result.columns = vec![format!("已丢弃补偿批缓冲 {discarded} 条")];
                results.push(result);
                continue;
            }
            let stmt = parse_mongosh(text)?;
            let is_write = match &stmt {
                MongoshStmt::Collection { method, .. } => is_write_method(method),
                MongoshStmt::CreateCollection { .. } => true,
                _ => false,
            };
            if self.params.is_readonly() && is_write {
                return Err(DbError::Query("只读连接已拦截写语句".into()));
            }
            if is_write && self.buffer.is_some() {
                self.buffer.as_mut().unwrap().push(stmt);
                results.push(QueryResult::affected(0));
                continue;
            }
            // 真事务内写语句经 ClientSession 执行需要驱动方法带 session；
            // 当前 mongosh 执行器不带 session，事务内写明确报错不假装
            if is_write && self.in_transaction {
                return Err(DbError::Unsupported(
                    "真事务内 mongosh 写语句暂未接 ClientSession，请改用补偿批（单机）或在事务外执行".into(),
                ));
            }
            results.push(self.run_stmt(&stmt).await?);
        }
        Ok(results)
    }
    async fn ping(&mut self) -> Result<()> {
        self.client
            .database(&self.database)
            .run_command(doc! { "ping": 1 })
            .await
            .map_err(|e| DbError::Connection(format!("MongoDB ping 失败: {e}")))?;
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        if let Some(mut session) = self.client_session.take() {
            let _ = session.abort_transaction().await;
        }
        self.buffer = None;
        self.in_transaction = false;
        self.connected = false;
        Ok(())
    }
}
