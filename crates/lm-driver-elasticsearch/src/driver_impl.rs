use super::*;

#[async_trait]
impl DbDriver for ElasticsearchDriver {
    fn kind(&self) -> &'static str {
        "elasticsearch"
    }

    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        let client = client(p)?;
        let v = request_json(p, client.get(url(p, "/")?)).await?;
        // 200 但不是 ES（比如端口上跑的是别的 HTTP 服务）时明确报错
        if v.get("version").is_none() && v.get("cluster_name").is_none() {
            return Err(DbError::Connection(
                "目标 HTTP 服务不像 Elasticsearch（GET / 无 version/cluster_name）".to_string(),
            ));
        }
        Ok(())
    }

    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let client = client(p)?;
        let indices_resp =
            request_json(p, client.get(url(p, &indices_path(p))?)).await?;
        let indices = parse_index_nodes(&indices_resp);
        if indices.is_empty() {
            return Ok(Vec::new());
        }
        let mapping = request_json(p, client.get(url(p, &mapping_path(p))?)).await?;
        Ok(build_tree(indices, &mapping))
    }

    async fn list_databases(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(Vec::new()) // ES 无库层，索引即顶层（list_tables）
    }
    async fn list_tables(&self, p: &ConnectionParams, _database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
        let client = client(p)?;
        let resp = request_json(p, client.get(url(p, &indices_path(p))?)).await?;
        let mut nodes = parse_index_nodes(&resp);
        // 字段数走 _mapping（best-effort：mapping 拉不到不拖垮索引列表，
        // 字段数如实留空）
        if let Ok(mapping) = request_json(p, client.get(url(p, &mapping_path(p))?)).await {
            for node in &mut nodes {
                node.column_count = Some(mapping_fields(&mapping, &node.name).len() as u64);
            }
        }
        Ok(nodes)
    }
    async fn list_columns(&self, p: &ConnectionParams, _database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
        let index = Self::validate_index(table)?;
        let client = client(p)?;
        let mapping = request_json(p, client.get(url(p, &format!("/{}/_mapping", percent_encode(index)))?)).await?;
        Ok(mapping_fields(&mapping, index).into_iter()
            .map(|f| TreeNode::new(f, "column")).collect())
    }

    async fn table_page(
        &self,
        p: &ConnectionParams,
        _schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage> {
        let index = table.trim();
        if index.is_empty() || index.contains('/') {
            return Err(DbError::Query(format!("非法索引名: {table:?}")));
        }
        let (page, page_size) = normalize_page(page, page_size);
        let client = client(p)?;
        let cache_key = cursor_cache_key(p, index, page_size);

        // 顺序翻页：命中游标缓存且不回退页码时同一 PIT 续走；
        // PIT 过期等失败则丢弃缓存从头重走一次
        if page > 1 {
            if let Some((next_page, pit_id, after)) = cursor_cache_take(&cache_key) {
                if next_page <= page {
                    match pit_table_page(
                        p,
                        &client,
                        pit_id,
                        page,
                        page_size,
                        next_page,
                        Some(after),
                    )
                    .await
                    {
                        Ok((columns, rows, total, next_cursor)) => {
                            if let Some((pit_id, after)) = next_cursor {
                                cursor_cache_put(&cache_key, page + 1, pit_id, after);
                            }
                            return Ok(TablePage::new(columns, rows, total));
                        }
                        Err(_) => {
                            // PIT 过期/失效：落到下方新建 PIT 重走
                        }
                    }
                }
            }
        } else {
            // 回到第 1 页视为新一轮浏览，旧游标作废
            let _ = cursor_cache_take(&cache_key);
        }

        // 新建 PIT：浅页 from/size、深页 search_after（同一快照排序）
        match create_pit(p, &client, index).await {
            Ok(pit_id) => {
                let (columns, rows, total, next_cursor) =
                    pit_table_page(p, &client, pit_id, page, page_size, 1, None).await?;
                if let Some((pit_id, after)) = next_cursor {
                    cursor_cache_put(&cache_key, page + 1, pit_id, after);
                }
                Ok(TablePage::new(columns, rows, total))
            }
            Err(pit_err) => {
                if is_deep_page(page, page_size) {
                    // 深页无 PIT 回退 search_after；再失败时错误里带 PIT 原因
                    match search_after_table_page(p, &client, index, page, page_size).await {
                        Ok((columns, rows, total)) => {
                            Ok(TablePage::new(columns, rows, total))
                        }
                        Err(e) => Err(DbError::Query(format!(
                            "{e}（创建 PIT 失败: {pit_err}）"
                        ))),
                    }
                } else {
                    // 浅页回退旧路径 from/size（无排序）
                    let v = request_json(
                        p,
                        client
                            .post(url(p, &search_path(index))?)
                            .json(&search_body(page, page_size)),
                    )
                    .await?;
                    let (columns, rows, total) = parse_search_response(&v);
                    Ok(TablePage::new(columns, rows, total))
                }
            }
        }
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.execute_input(p, sql, None).await
    }

    async fn execute_limited(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        self.execute_input(p, sql, Some(limit)).await
    }

    async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
        crate::session::open(p).await
    }

    async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
        crate::session::cancel(p, server_id).await
    }

    /// 全局搜索：索引名子串匹配，走 `_cat/indices/*kw*` 服务端通配，
    /// 只回索引名（h=index）；关键词里的 `*`/`?` 先转义不作通配。
    /// 连接填了索引过滤（database）时以过滤为准再本地子串筛。
    async fn search_objects(
        &self,
        p: &ConnectionParams,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<SearchObject>> {
        let kw = keyword.trim();
        if kw.is_empty() {
            return Err(DbError::Query("搜索关键词为空".to_string()));
        }
        let client = client(p)?;
        let path = match index_filter(p) {
            Some(_) => indices_path(p),
            None => {
                let escaped = kw.replace('\\', "\\\\").replace('*', "\\*").replace('?', "\\?");
                format!(
                    "/_cat/indices/*{}*?format=json&h=index",
                    percent_encode(&escaped)
                )
            }
        };
        let resp = request_json(p, client.get(url(p, &path)?)).await?;
        let kw_lower = kw.to_lowercase();
        let hits = parse_indices(&resp)
            .into_iter()
            .filter(|name| name.to_lowercase().contains(&kw_lower))
            .map(|name| SearchObject {
                database: None,
                schema: None,
                name,
                kind: "index".to_string(),
            })
            .collect();
        Ok(sort_search_objects(hits, keyword, limit))
    }
}


impl ElasticsearchDriver {
    /// SQL/DSL/REST 自动识别执行；limit 为行数上限（DSL size /
    /// SQL LIMIT 服务端探行）。
    pub(crate) async fn execute_input(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: Option<usize>,
    ) -> Result<Vec<QueryResult>> {
        use crate::rest::{classify_input, execute_rest_block, split_rest_blocks, InputKind};
        if sql.trim().is_empty() {
            return Err(DbError::Query("SQL/DSL/REST 为空".to_string()));
        }
        let client = client(p)?;
        match classify_input(sql) {
            InputKind::Rest => {
                let blocks = split_rest_blocks(sql);
                let mut results = Vec::with_capacity(blocks.len());
                for block in &blocks {
                    let mut result = execute_rest_block(p, &client, block, None).await?;
                    if let Some(cap) = limit {
                        if result.rows.len() > cap {
                            result.rows.truncate(cap);
                            result.truncated = true;
                            result.row_limit = Some(cap);
                        }
                    }
                    results.push(result);
                }
                Ok(results)
            }
            InputKind::Dsl => {
                let mut body: Json = serde_json::from_str(sql.trim())
                    .map_err(|e| DbError::Query(format!("DSL JSON 解析失败: {e}")))?;
                if let Some(cap) = limit {
                    let size = body.get("size").and_then(Json::as_u64);
                    body["size"] = json!(match size {
                        Some(existing) => existing.min((cap + 1) as u64),
                        None => (cap + 1) as u64,
                    });
                }
                let index = index_filter(p).unwrap_or("_all");
                let v = request_json(
                    p,
                    client.post(url(p, &search_path(index))?).json(&body),
                )
                .await?;
                let (columns, mut rows, _total) = parse_search_response(&v);
                let mut result = QueryResult::new(columns, std::mem::take(&mut rows));
                if let Some(cap) = limit {
                    if result.rows.len() > cap {
                        result.rows.truncate(cap);
                        result.truncated = true;
                        result.row_limit = Some(cap);
                    }
                }
                Ok(vec![result])
            }
            InputKind::Sql => {
                lm_db::ensure_readonly_sql(p, sql)?;
                let statements = split_sql_statements(sql);
                if statements.is_empty() {
                    return Err(DbError::Query("SQL 为空".to_string()));
                }
                let mut results = Vec::with_capacity(statements.len());
                for stmt in &statements {
                    let effective;
                    let stmt_ref = match limit {
                        Some(cap)
                            if !stmt.to_ascii_uppercase().contains(" LIMIT ") =>
                        {
                            effective = format!("{stmt} LIMIT {}", cap + 1);
                            &effective
                        }
                        _ => stmt,
                    };
                    let v = request_json(
                        p,
                        client
                            .post(url(p, "/_sql?format=json")?)
                            .json(&sql_body(stmt_ref)),
                    )
                    .await?;
                    let mut result = parse_sql_response(&v);
                    if let Some(cap) = limit {
                        if result.rows.len() > cap {
                            result.rows.truncate(cap);
                            result.truncated = true;
                            result.row_limit = Some(cap);
                        }
                    }
                    results.push(result);
                }
                Ok(results)
            }
        }
    }
}
