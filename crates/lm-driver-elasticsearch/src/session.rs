//! 固定会话（审计数据源第 1/15 条）：index 上下文 + _bulk 写缓冲
//! 补偿批（BEGIN 收集写请求，COMMIT 以 _bulk 逐项执行并逐项
//! 报告，ROLLBACK 丢弃）；请求带 X-Opaque-Id，中止经 _tasks
//! 扫描匹配后 _tasks/{id}/_cancel。

use super::rest::{
    classify_input, execute_rest_block, is_write_block, split_rest_blocks, InputKind, RestBlock,
};
use super::*;

pub(crate) struct EsSession {
    client: reqwest::Client,
    params: ConnectionParams,
    server_id: String,
    index: Option<String>,
    buffer: Option<Vec<RestBlock>>,
    connected: bool,
}

pub(crate) async fn open(p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
    let client = client(p)?;
    let v = request_json(p, client.get(url(p, "/")?)).await?;
    if v.get("version").is_none() && v.get("cluster_name").is_none() {
        return Err(DbError::Connection(
            "目标 HTTP 服务不像 Elasticsearch（GET / 无 version/cluster_name）".into(),
        ));
    }
    let server_id = format!(
        "lmdesk-es-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    Ok(Box::new(EsSession {
        client,
        params: p.clone(),
        server_id,
        index: index_filter(p).map(str::to_string),
        buffer: None,
        connected: true,
    }))
}

/// 服务端中止：扫描 _tasks 匹配 X-Opaque-Id 后逐个 cancel。
pub(crate) async fn cancel(p: &ConnectionParams, server_id: &str) -> Result<bool> {
    let client = client(p)?;
    let tasks = request_json(
        p,
        client.get(url(p, "/_tasks?detailed=true")?),
    )
    .await?;
    let mut task_ids = Vec::new();
    collect_tasks(&tasks, server_id.trim(), &mut task_ids);
    if task_ids.is_empty() {
        return Err(DbError::Query(format!(
            "未找到会话 {server_id} 的正在执行任务（可能已结束）"
        )));
    }
    for task_id in task_ids {
        request_json(
            p,
            client.post(url(p, &format!("/_tasks/{task_id}/_cancel"))?),
        )
        .await?;
    }
    Ok(true)
}

fn collect_tasks(value: &Json, opaque_id: &str, out: &mut Vec<String>) {
    match value {
        Json::Object(obj) => {
            let headers_match = obj
                .get("headers")
                .and_then(|h| h.get("X-Opaque-Id"))
                .and_then(Json::as_str)
                == Some(opaque_id);
            if headers_match {
                if let Some(id) = obj.get("id").and_then(Json::as_i64) {
                    if let Some(node) = obj.get("node").and_then(Json::as_str) {
                        out.push(format!("{node}:{id}"));
                    }
                }
            }
            for child in obj.values() {
                collect_tasks(child, opaque_id, out);
            }
        }
        Json::Array(items) => {
            for item in items {
                collect_tasks(item, opaque_id, out);
            }
        }
        _ => {}
    }
}

#[async_trait]
impl lm_db::DbSession for EsSession {
    fn server_id(&self) -> Option<String> {
        Some(self.server_id.clone())
    }
    fn kind(&self) -> &'static str {
        "elasticsearch"
    }
    fn state(&self) -> lm_db::SessionState {
        lm_db::SessionState {
            kind: "elasticsearch".to_string(),
            server_id: Some(self.server_id.clone()),
            database: self.index.clone(),
            schema: None,
            in_transaction: self.buffer.is_some(),
            connected: self.connected,
            last_tx_outcome: None,
        }
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        let trimmed = sql.trim();
        let upper = trimmed.to_ascii_uppercase();
        if upper == "BEGIN" || upper == "START TRANSACTION" {
            if self.buffer.is_some() {
                return Err(DbError::Query("已在补偿批中，不能重复 BEGIN".into()));
            }
            self.buffer = Some(Vec::new());
            return Ok(vec![QueryResult::affected(0)]);
        }
        if upper == "ROLLBACK" {
            let discarded = self.buffer.take().map(|b| b.len()).unwrap_or(0);
            let mut result = QueryResult::affected(discarded as u64);
            result.columns = vec![format!("已丢弃补偿批缓冲 {discarded} 条")];
            return Ok(vec![result]);
        }
        if upper == "COMMIT" {
            let buffered = self.buffer.take().unwrap_or_default();
            let mut results = Vec::with_capacity(buffered.len());
            for (i, block) in buffered.iter().enumerate() {
                match execute_rest_block(
                    &self.params,
                    &self.client,
                    block,
                    Some(&self.server_id),
                )
                .await
                {
                    Ok(result) => results.push(result),
                    Err(e) => {
                        return Err(DbError::Query(format!(
                            "补偿批第 {} 条（{} {}）失败（前 {} 条已生效、不可回滚）: {e}",
                            i + 1,
                            block.method,
                            block.path,
                            i
                        )));
                    }
                }
            }
            return Ok(results);
        }
        if let Some(index) = trimmed.strip_prefix("USE ") {
            self.index = Some(index.trim().trim_matches('"').to_string());
            return Ok(vec![QueryResult::affected(0)]);
        }
        match classify_input(sql) {
            InputKind::Rest => {
                let blocks = split_rest_blocks(sql);
                if blocks.is_empty() {
                    return Err(DbError::Query("REST 语句为空".into()));
                }
                let mut results = Vec::with_capacity(blocks.len());
                for block in blocks {
                    if is_write_block(&block) && self.buffer.is_some() {
                        self.buffer.as_mut().unwrap().push(block);
                        results.push(QueryResult::affected(0));
                        continue;
                    }
                    results.push(
                        execute_rest_block(
                            &self.params,
                            &self.client,
                            &block,
                            Some(&self.server_id),
                        )
                        .await?,
                    );
                }
                Ok(results)
            }
            InputKind::Dsl => {
                let body: Json = serde_json::from_str(trimmed)
                    .map_err(|e| DbError::Query(format!("DSL JSON 解析失败: {e}")))?;
                let index = self.index.as_deref().unwrap_or("_all");
                let v = request_json(
                    &self.params,
                    self.client
                        .post(url(&self.params, &search_path(index))?)
                        .header("X-Opaque-Id", &self.server_id)
                        .json(&body),
                )
                .await?;
                let (columns, rows, _) = parse_search_response(&v);
                Ok(vec![QueryResult::new(columns, rows)])
            }
            InputKind::Sql => {
                lm_db::ensure_readonly_sql(&self.params, sql)?;
                let statements = split_sql_statements(sql);
                let mut results = Vec::with_capacity(statements.len());
                for stmt in &statements {
                    let v = request_json(
                        &self.params,
                        self.client
                            .post(url(&self.params, "/_sql?format=json")?)
                            .header("X-Opaque-Id", &self.server_id)
                            .json(&sql_body(stmt)),
                    )
                    .await?;
                    results.push(parse_sql_response(&v));
                }
                Ok(results)
            }
        }
    }
    async fn ping(&mut self) -> Result<()> {
        request_json(&self.params, self.client.get(url(&self.params, "/")?)).await?;
        self.connected = true;
        Ok(())
    }
    async fn close(&mut self) -> Result<()> {
        self.buffer = None;
        self.connected = false;
        Ok(())
    }
}
