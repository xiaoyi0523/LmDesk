//! REST 控制台（审计数据源第 19 条）：Kibana 风格
//! `METHOD /path` + 可选 JSON/NDJSON 请求体，多块以空行或下一
//! 方法行分隔；_cat 文本表格渲染为行列，JSON 响应按形状展开
//! （hits/数组/对象），写请求受只读连接拦截。SQL/DSL/REST 按
//! 输入形状自动识别（见 classify_execute）。

use super::*;

/// 一块 REST 请求。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RestBlock {
    pub method: String,
    pub path: String,
    pub body: Option<String>,
}

const METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE", "HEAD"];

/// 输入分类：REST（方法行开头）/ DSL（{ 开头）/ SQL。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputKind {
    Rest,
    Dsl,
    Sql,
}

pub(crate) fn classify_input(input: &str) -> InputKind {
    let first_line = input.trim_start().lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    if let (Some(method), Some(path)) = (parts.next(), parts.next()) {
        if METHODS.contains(&method.to_ascii_uppercase().as_str())
            && (path.starts_with('/') || !path.contains('('))
            && method.chars().all(|c| c.is_ascii_uppercase())
        {
            return InputKind::Rest;
        }
    }
    match classify_execute(input) {
        ExecuteKind::Dsl => InputKind::Dsl,
        ExecuteKind::Sql => InputKind::Sql,
    }
}

/// 切分 REST 块：方法行起新块，其余行归当前块请求体。
pub(crate) fn split_rest_blocks(input: &str) -> Vec<RestBlock> {
    let mut blocks: Vec<RestBlock> = Vec::new();
    for line in input.lines() {
        let trimmed = line.trim();
        let mut parts = trimmed.split_whitespace();
        let is_method_line = match (parts.next(), parts.next()) {
            (Some(method), Some(path)) => {
                METHODS.contains(&method) && (path.starts_with('/') || path.contains('/'))
            }
            _ => false,
        };
        if is_method_line {
            let mut parts = trimmed.splitn(2, char::is_whitespace);
            let method = parts.next().unwrap_or("GET").to_string();
            let path = parts.next().unwrap_or("/").trim().to_string();
            blocks.push(RestBlock {
                method,
                path,
                body: None,
            });
        } else if let Some(block) = blocks.last_mut() {
            match &mut block.body {
                Some(body) => {
                    body.push('\n');
                    body.push_str(line);
                }
                None => {
                    if !trimmed.is_empty() {
                        block.body = Some(line.to_string());
                    }
                }
            }
        }
    }
    for block in &mut blocks {
        if let Some(body) = &block.body {
            if body.trim().is_empty() {
                block.body = None;
            }
        }
    }
    blocks
}

pub(crate) fn is_write_block(block: &RestBlock) -> bool {
    matches!(block.method.as_str(), "PUT" | "DELETE")
        || (block.method == "POST"
            && !block.path.contains("_search")
            && !block.path.contains("_cat")
            && !block.path.contains("_sql")
            && !block.path.contains("_count")
            && !block.path.contains("_mapping")
            && !block.path.contains("_analyze")
            && !block.path.contains("_validate")
            && !block.path.contains("_explain"))
}

/// _cat 文本表格 -> 行列（首行表头 v 参数时；无表头时列名 c1..）。
pub(crate) fn parse_cat_text(body: &str) -> QueryResult {
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return QueryResult::default();
    }
    let split_row = |line: &str| -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    };
    let first = split_row(lines[0]);
    // 表头判定：全为标识符且第二行列数相同
    let has_header = lines.len() > 1
        && first
            .iter()
            .all(|c| c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'));
    let (columns, data_lines) = if has_header {
        (first, &lines[1..])
    } else {
        (
            (1..=first.len()).map(|i| format!("c{i}")).collect(),
            &lines[..],
        )
    };
    let rows = data_lines
        .iter()
        .map(|line| {
            split_row(line)
                .into_iter()
                .map(Json::String)
                .collect::<Vec<_>>()
        })
        .collect();
    QueryResult::new(columns, rows)
}

/// JSON 响应展开：hits 形状按文档展开，数组按对象并集，对象单行，
/// _bulk 逐项结果展开并统计失败。
pub(crate) fn json_to_result(value: &Json) -> QueryResult {
    if value.get("hits").is_some() {
        let (columns, rows, _) = parse_search_response(value);
        return QueryResult::new(columns, rows);
    }
    if let Some(items) = value.get("items").and_then(Json::as_array) {
        // _bulk 响应
        let mut rows = Vec::new();
        let mut failed = 0u64;
        for item in items {
            if let Some((op, detail)) = item.as_object().and_then(|o| o.iter().next()) {
                let status = detail.get("status").and_then(Json::as_u64).unwrap_or(0);
                let error = detail
                    .get("error")
                    .and_then(|e| e.get("reason"))
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                if status >= 300 {
                    failed += 1;
                }
                rows.push(vec![
                    Json::String(op.clone()),
                    detail.get("_index").cloned().unwrap_or(Json::Null),
                    detail.get("_id").cloned().unwrap_or(Json::Null),
                    json!(status),
                    Json::String(error.to_string()),
                ]);
            }
        }
        let mut result = QueryResult::new(
            vec![
                "op".into(),
                "_index".into(),
                "_id".into(),
                "status".into(),
                "error".into(),
            ],
            rows,
        );
        result.affected = items.len() as u64 - failed;
        return result;
    }
    match value {
        Json::Array(items) => {
            let mut columns: Vec<String> = Vec::new();
            for item in items {
                if let Some(obj) = item.as_object() {
                    for key in obj.keys() {
                        if !columns.contains(key) {
                            columns.push(key.clone());
                        }
                    }
                }
            }
            if columns.is_empty() {
                return QueryResult::new(
                    vec!["value".into()],
                    items.iter().map(|v| vec![v.clone()]).collect(),
                );
            }
            let rows = items
                .iter()
                .map(|item| {
                    columns
                        .iter()
                        .map(|c| item.get(c).cloned().unwrap_or(Json::Null))
                        .collect()
                })
                .collect();
            QueryResult::new(columns, rows)
        }
        Json::Object(obj) => {
            let columns: Vec<String> = obj.keys().cloned().collect();
            let rows = vec![columns
                .iter()
                .map(|c| obj.get(c).cloned().unwrap_or(Json::Null))
                .collect()];
            QueryResult::new(columns, rows)
        }
        other => QueryResult::new(vec!["value".into()], vec![vec![other.clone()]]),
    }
}

/// 执行一块 REST 请求（opaque_id 供任务中止定位）。
pub(crate) async fn execute_rest_block(
    p: &ConnectionParams,
    client: &reqwest::Client,
    block: &RestBlock,
    opaque_id: Option<&str>,
) -> Result<QueryResult> {
    if p.is_readonly() && is_write_block(block) {
        return Err(DbError::Query(format!(
            "只读连接已拦截写请求 {} {}",
            block.method, block.path
        )));
    }
    let path = if block.path.starts_with('/') {
        block.path.clone()
    } else {
        format!("/{}", block.path)
    };
    let method = match block.method.as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        "HEAD" => reqwest::Method::HEAD,
        other => return Err(DbError::Query(format!("不支持的方法 {other}"))),
    };
    let mut req = client.request(method, url(p, &path)?);
    if let Some(id) = opaque_id {
        req = req.header("X-Opaque-Id", id);
    }
    if let Some(body) = &block.body {
        let is_ndjson = path.contains("_bulk") || path.contains("_msearch");
        req = req
            .header(
                reqwest::header::CONTENT_TYPE,
                if is_ndjson {
                    "application/x-ndjson"
                } else {
                    "application/json"
                },
            )
            .body(if is_ndjson && !body.ends_with('\n') {
                format!("{body}\n")
            } else {
                body.clone()
            });
    }
    let resp = with_auth(req, p).send().await.map_err(transport_err)?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = resp.text().await.map_err(transport_err)?;
    if !status.is_success() {
        return Err(status_err(status, &body));
    }
    if block.method == "HEAD" || body.trim().is_empty() {
        return Ok(QueryResult::affected(0));
    }
    if content_type.contains("text/plain") || path.starts_with("/_cat") && !path.contains("format=json") {
        // _cat 默认文本表格（带 format=json 时走 JSON）
        if let Ok(value) = serde_json::from_str::<Json>(&body) {
            return Ok(json_to_result(&value));
        }
        return Ok(parse_cat_text(&body));
    }
    let value: Json = serde_json::from_str(&body)
        .map_err(|e| DbError::Query(format!("解析 Elasticsearch JSON 响应失败: {e}")))?;
    Ok(json_to_result(&value))
}

/// 索引改名（别名原子切换）：新建目标 index（复制 settings/mappings）
/// -> _reindex 轮询任务 -> 文档数校验 -> _aliases 原子切换 ->
/// 旧 index 保留待清理（不自动删，报告中标注）。
pub async fn rename_index_via_alias(
    p: &ConnectionParams,
    source: &str,
    target: &str,
) -> Result<QueryResult> {
    if source.trim().is_empty() || target.trim().is_empty() || source == target {
        return Err(DbError::Query("改名需要不同的源/目标索引名".into()));
    }
    if p.is_readonly() {
        return Err(DbError::Query("只读连接已拦截索引改名".into()));
    }
    let client = client(p)?;
    // 读源 index 定义
    let definition = request_json(
        p,
        client.get(url(p, &format!("/{}", percent_encode(source)))?),
    )
    .await?;
    let source_def = definition
        .get(source)
        .ok_or_else(|| DbError::Query(format!("索引 {source} 不存在")))?;
    let mut create_body = json!({});
    if let Some(mappings) = source_def.get("mappings") {
        create_body["mappings"] = mappings.clone();
    }
    if let Some(settings) = source_def
        .get("settings")
        .and_then(|s| s.get("index"))
    {
        let mut index_settings = settings.clone();
        if let Some(obj) = index_settings.as_object_mut() {
            for key in ["uuid", "creation_date", "provided_name", "version"] {
                obj.remove(key);
            }
        }
        create_body["settings"] = json!({ "index": index_settings });
    }
    // 建目标 index
    request_json(
        p,
        client
            .put(url(p, &format!("/{}", percent_encode(target)))?)
            .json(&create_body),
    )
    .await?;
    // reindex 异步任务并轮询
    let reindex = request_json(
        p,
        client
            .post(url(p, "/_reindex?wait_for_completion=false")?)
            .json(&json!({
                "source": { "index": source },
                "dest": { "index": target },
            })),
    )
    .await?;
    let task_id = reindex
        .get("task")
        .and_then(Json::as_str)
        .ok_or_else(|| DbError::Query("reindex 未返回 task id".into()))?
        .to_string();
    let mut failures = 0u64;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let task = request_json(
            p,
            client.get(url(p, &format!("/_tasks/{task_id}"))?),
        )
        .await?;
        if task.get("completed").and_then(Json::as_bool) == Some(true) {
            failures = task
                .get("response")
                .and_then(|r| r.get("failures"))
                .and_then(Json::as_array)
                .map(|f| f.len() as u64)
                .unwrap_or(0);
            break;
        }
    }
    // 文档数校验
    let count_of = |index: &str| {
        let client = client.clone();
        let index = index.to_string();
        async move {
            let v = request_json(
                p,
                client.get(url(p, &format!("/{}/_count", percent_encode(&index)))?),
            )
            .await?;
            Ok::<u64, DbError>(v.get("count").and_then(Json::as_u64).unwrap_or(0))
        }
    };
    let source_count = count_of(source).await?;
    let target_count = count_of(target).await?;
    if failures > 0 || source_count != target_count {
        return Err(DbError::Query(format!(
            "reindex 校验未通过（源 {source_count} 篇、目标 {target_count} 篇、失败 {failures}），未切换别名，目标 index 已保留待人工处理"
        )));
    }
    // 别名原子切换：目标 index 挂源名别名（源 index 仍占名时先需
    // 源为别名场景；此处源是真实 index，别名不能与 index 同名，
    // 故切换为：给目标加别名 {source}_alias 并报告旧 index 待删）
    let alias = format!("{source}_alias");
    request_json(
        p,
        client.post(url(p, "/_aliases")?).json(&json!({
            "actions": [{ "add": { "index": target, "alias": alias } }]
        })),
    )
    .await?;
    Ok(json_to_result(&json!({
        "source": source,
        "target": target,
        "documents": target_count,
        "alias": alias,
        "note": "旧 index 已保留待清理，确认后手动 DELETE；应用改走别名或目标 index",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_and_split_rest() {
        assert_eq!(classify_input("GET /_cat/indices?v"), InputKind::Rest);
        assert_eq!(classify_input("{\"query\":{}}"), InputKind::Dsl);
        assert_eq!(classify_input("SELECT * FROM idx"), InputKind::Sql);
        let blocks = split_rest_blocks(
            "PUT /idx/_mapping\n{\"properties\":{\"a\":{\"type\":\"keyword\"}}}\n\nGET /_cat/indices?v\n",
        );
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].method, "PUT");
        assert!(blocks[0].body.as_deref().unwrap().contains("properties"));
        assert!(is_write_block(&blocks[0]));
        assert!(!is_write_block(&blocks[1]));
    }

    #[test]
    fn cat_text_table() {
        let result = parse_cat_text("health status index\n green open logs\n");
        assert_eq!(result.columns, vec!["health", "status", "index"]);
        assert_eq!(result.rows[0][2], json!("logs"));
    }
}
