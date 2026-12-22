//! 固定会话（审计数据源第 1/15 条）：独立连接钉住（SELECT 选库、
//! MULTI/EXEC/DISCARD 真事务），CLIENT ID 登记供 CLIENT KILL 中止。

use super::*;

pub(crate) struct RedisSession {
    conn: RedisConn,
    params: ConnectionParams,
    server_id: Option<String>,
    db: u8,
    in_multi: bool,
    connected: bool,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
    // 独立连接（不走缓存共享），SELECT/MULTI 不串扰其它标签
    let mut conn = connect_fresh(p).await?;
    let client_id: Option<i64> = redis::cmd("CLIENT")
        .arg("ID")
        .query_async(&mut conn)
        .await
        .ok();
    Ok(Box::new(RedisSession {
        conn,
        params: p.clone(),
        server_id: client_id.map(|id| id.to_string()),
        db: db_index(p),
        in_multi: false,
        connected: true,
    }))
}

/// 服务端中止：CLIENT KILL ID <id>（新连接执行）。
pub(crate) async fn cancel(p: &ConnectionParams, server_id: &str) -> Result<bool> {
    let id: i64 = server_id
        .trim()
        .parse()
        .map_err(|_| DbError::Query(format!("会话标识不合法: {server_id:?}")))?;
    let mut conn = connect(p).await?;
    let reply: RedisValue = redis::cmd("CLIENT")
        .arg("KILL")
        .arg("ID")
        .arg(id)
        .query_async(&mut conn)
        .await
        .map_err(query_err)?;
    // CLIENT KILL 成功回 OK（整数 1 在旧版）
    let _ = reply;
    Ok(true)
}

pub(crate) fn reply_to_result(reply: &RedisValue, command: &str) -> QueryResult {
    let json = redis_value_to_json(reply);
    let rows = match &json {
        Value::Array(items) => items.iter().map(|item| vec![item.clone()]).collect(),
        other => vec![vec![other.clone()]],
    };
    let affected = match (reply, command) {
        (RedisValue::Int(n), cmd)
            if matches!(
                cmd,
                "DEL" | "HSET" | "HDEL" | "SADD" | "SREM" | "ZADD" | "ZREM" | "LPUSH"
                    | "RPUSH" | "EXPIRE" | "PERSIST"
            ) && *n > 0 =>
        {
            *n as u64
        }
        _ => 0,
    };
    QueryResult {
        columns: vec!["result".to_string()],
        rows,
        affected,
        ..Default::default()
    }
}

#[async_trait]
impl lm_db::DbSession for RedisSession {
    fn server_id(&self) -> Option<String> {
        self.server_id.clone()
    }
    fn kind(&self) -> &'static str {
        "redis"
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "redis".to_string(),
            server_id: self.server_id.clone(),
            database: Some(format!("db{}", self.db)),
            schema: None,
            in_transaction: self.in_multi,
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        let parsed: Vec<Vec<String>> = sql
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(parse_command)
            .collect::<Result<Vec<_>>>()?;
        if parsed.is_empty() {
            return Err(DbError::Query("没有可执行的命令".into()));
        }
        for args in &parsed {
            lm_db::ensure_readonly_redis_command(&self.params, &args[0])?;
        }
        let mut results = Vec::with_capacity(parsed.len());
        for args in &parsed {
            let command = args[0].to_ascii_uppercase();
            // BEGIN/COMMIT/ROLLBACK 映射 MULTI/EXEC/DISCARD
            let effective: Vec<String> = match command.as_str() {
                "BEGIN" => vec!["MULTI".to_string()],
                "COMMIT" => vec!["EXEC".to_string()],
                "ROLLBACK" => vec!["DISCARD".to_string()],
                _ => args.clone(),
            };
            let mut cmd = redis::cmd(&effective[0].to_ascii_uppercase());
            for arg in &effective[1..] {
                cmd.arg(arg);
            }
            let reply: RedisValue = cmd
                .query_async(&mut self.conn)
                .await
                .map_err(query_err)?;
            match effective[0].to_ascii_uppercase().as_str() {
                "MULTI" => self.in_multi = true,
                "EXEC" | "DISCARD" => self.in_multi = false,
                "SELECT" => {
                    if let Some(db) = effective.get(1).and_then(|v| v.parse::<u8>().ok()) {
                        self.db = db;
                    }
                }
                _ => {}
            }
            results.push(reply_to_result(&reply, &effective[0].to_ascii_uppercase()));
        }
        Ok(results)
    }
    async fn ping(&mut self) -> Result<()> {
        let pong: String = redis::cmd("PING")
            .query_async(&mut self.conn)
            .await
            .map_err(query_err)?;
        if pong != "PONG" {
            return Err(DbError::Connection(format!("Redis PING 回复异常: {pong}")));
        }
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        if self.in_multi {
            let _: std::result::Result<RedisValue, _> =
                redis::cmd("DISCARD").query_async(&mut self.conn).await;
            self.in_multi = false;
        }
        self.connected = false;
        Ok(())
    }
}
