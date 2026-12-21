use super::*;

/// 创建 PIT，返回 pit id。ES < 7.10 / 无权限时真实 Err（调用方回退）。
pub(crate) async fn create_pit(
    p: &ConnectionParams,
    client: &reqwest::Client,
    index: &str,
) -> Result<String> {
    let path = format!(
        "/{}/_pit?keep_alive={PIT_KEEP_ALIVE}",
        percent_encode(index)
    );
    let v = request_json(p, client.post(url(p, &path)?)).await?;
    v.get("id")
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| DbError::Query(format!("创建 PIT 响应缺少 id: {v}")))
}

/// 在 PIT 内走 search_after 到目标页（或浅页 from/size 一步到位）。
/// `start_page`/`cursor` 为续走起点（cursor 为 start_page-1 页末
/// sort 值）；返回 (列, 行, 总数, 下一页游标 Option)。
/// 目标页超出数据末尾时行空、游标 None。
pub(crate) async fn pit_table_page(
    p: &ConnectionParams,
    client: &reqwest::Client,
    mut pit_id: String,
    page: u32,
    page_size: u32,
    start_page: u32,
    mut cursor: Option<Json>,
) -> Result<(Vec<String>, Vec<Vec<Json>>, i64, Option<(String, Json)>)> {
    let offset = page_offset(page, page_size);
    // 浅页且从头走：PIT 内 from/size 一步到位，游标取本页末 sort
    if cursor.is_none() && start_page == 1 && !is_deep_page(page, page_size) {
        let body = pit_search_body(&pit_id, u64::from(page_size), Some(offset), None);
        let v = request_json(p, client.post(url(p, "/_search")?).json(&body)).await?;
        if let Some(new_id) = v.get("pit_id").and_then(Json::as_str) {
            pit_id = new_id.to_string();
        }
        let (total, docs) = search_hits(&v);
        let next_cursor = if docs.len() == page_size as usize {
            docs.last().and_then(hit_sort).map(|after| (pit_id, after))
        } else {
            None
        };
        let (columns, rows) = hits_to_rows(&docs);
        return Ok((columns, rows, total, next_cursor));
    }
    // search_after 逐批走：先跳过 start_page..page 的整页/大批，
    // 最后一批带上目标页一起取再切片
    let mut skip = offset - page_offset(start_page, page_size);
    loop {
        let (size, skip_in_batch) = deep_walk_step(skip, page_size);
        let body = pit_search_body(&pit_id, size, None, cursor.as_ref());
        let v = request_json(p, client.post(url(p, "/_search")?).json(&body)).await?;
        if let Some(new_id) = v.get("pit_id").and_then(Json::as_str) {
            pit_id = new_id.to_string();
        }
        let (total, docs) = search_hits(&v);
        if docs.is_empty() {
            let (columns, rows) = hits_to_rows(&[]);
            return Ok((columns, rows, total, None));
        }
        if (docs.len() as u64) <= skip_in_batch {
            // 本批全是跳过段且数据已走完（或恰好走完跳过段）
            if (docs.len() as u64) < size {
                let (columns, rows) = hits_to_rows(&[]);
                return Ok((columns, rows, total, None));
            }
            skip -= docs.len() as u64;
            cursor = docs.last().and_then(hit_sort);
            if cursor.is_none() {
                return Err(DbError::Query(
                    "深分页响应缺少 sort 游标，无法继续 search_after".to_string(),
                ));
            }
            continue;
        }
        let page_docs = &docs[skip_in_batch as usize..];
        let taken = page_docs.len().min(page_size as usize);
        let next_cursor = if taken == page_size as usize {
            page_docs
                .get(taken - 1)
                .and_then(hit_sort)
                .map(|after| (pit_id, after))
        } else {
            None
        };
        let (columns, rows) = hits_to_rows(&page_docs[..taken]);
        return Ok((columns, rows, total, next_cursor));
    }
}

/// 无 PIT 深分页回退：search_after 逐批走（_shard_doc 排序在
/// 无 PIT 时部分版本会拒绝，错误如实返回并注明需 PIT）。
pub(crate) async fn search_after_table_page(
    p: &ConnectionParams,
    client: &reqwest::Client,
    index: &str,
    page: u32,
    page_size: u32,
) -> Result<(Vec<String>, Vec<Vec<Json>>, i64)> {
    let mut skip = page_offset(page, page_size);
    let mut cursor: Option<Json> = None;
    loop {
        let (size, skip_in_batch) = deep_walk_step(skip, page_size);
        let body = search_after_body(size, cursor.as_ref());
        let v = request_json(
            p,
            client.post(url(p, &search_path(index))?).json(&body),
        )
        .await
        .map_err(|e| {
            DbError::Query(format!(
                "深分页（第 {page} 页）需要 PIT + search_after（Elasticsearch 7.10+），\
                 当前集群不支持且无 PIT 回退也失败: {e}"
            ))
        })?;
        let (total, docs) = search_hits(&v);
        if docs.is_empty() || (docs.len() as u64) <= skip_in_batch {
            if (docs.len() as u64) < size {
                let (columns, rows) = hits_to_rows(&[]);
                return Ok((columns, rows, total));
            }
            skip -= docs.len() as u64;
            cursor = docs.last().and_then(hit_sort);
            if cursor.is_none() {
                return Err(DbError::Query(
                    "深分页响应缺少 sort 游标，无法继续 search_after".to_string(),
                ));
            }
            continue;
        }
        let page_docs = &docs[skip_in_batch as usize..];
        let taken = page_docs.len().min(page_size as usize);
        let (columns, rows) = hits_to_rows(&page_docs[..taken]);
        return Ok((columns, rows, total));
    }
}


impl ElasticsearchDriver {
    pub(crate) fn validate_index(name: &str) -> Result<&str> {
        let name = name.trim();
        if name.is_empty() || name.starts_with('.') || name.chars().any(|c| c.is_ascii_uppercase()) || name.contains(['/', '\\', '*', '?', '"', '<', '>', '|', ' ', ',', '#', ':']) {
            return Err(DbError::Query(format!("非法索引名: {name:?}")));
        }
        Ok(name)
    }
    /// 新建索引（PUT /{index}，默认 settings/mapping）。
    pub async fn create_index(&self, p: &ConnectionParams, index: &str) -> Result<Json> {
        let index = Self::validate_index(index)?;
        let client = client(p)?;
        request_json(p, client.put(url(p, &format!("/{}", percent_encode(index)))?).json(&json!({}))).await
    }
    /// 删除索引（DELETE /{index}）。
    pub async fn delete_index(&self, p: &ConnectionParams, index: &str) -> Result<Json> {
        let index = Self::validate_index(index)?;
        let client = client(p)?;
        request_json(p, client.delete(url(p, &format!("/{}", percent_encode(index)))?)).await
    }
    /// 重命名索引：先拒绝已存在目标，再复制映射建空索引、reindex、校验后删旧（B12）。
    pub async fn rename_index(&self, p: &ConnectionParams, index: &str, target: &str) -> Result<Json> {
        let index = Self::validate_index(index)?;
        let target = Self::validate_index(target)?;
        if index == target {
            return Err(DbError::Query("新旧索引名相同".into()));
        }
        let client = client(p)?;
        // 目标已存在则拒绝，避免 op_type=create 合并到不重叠文档
        let head = with_auth(
            client.head(url(p, &format!("/{}", percent_encode(target)))?),
            p,
        )
        .send()
        .await
        .map_err(transport_err)?;
        if head.status().is_success() {
            return Err(DbError::Query(format!(
                "目标索引 {target} 已存在，拒绝重命名以免合并数据；请先删除或换名"
            )));
        }
        if head.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(status_err(head.status(), "检查目标索引失败"));
        }
        // 复制源映射到空目标
        let mapping = request_json(
            p,
            client.get(url(p, &format!("/{}/_mapping", percent_encode(index)))?),
        )
        .await?;
        let mappings = mapping
            .get(index)
            .and_then(|v| v.get("mappings"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let settings = request_json(
            p,
            client.get(url(p, &format!("/{}/_settings", percent_encode(index)))?),
        )
        .await
        .ok();
        let mut create_body = json!({ "mappings": mappings });
        if let Some(s) = settings
            .as_ref()
            .and_then(|v| v.get(index))
            .and_then(|v| v.get("settings"))
            .and_then(|v| v.get("index"))
        {
            // 去掉只读/uuid 等不可复制项，保留分片副本数
            let mut clean = serde_json::Map::new();
            if let Some(n) = s.get("number_of_shards") {
                clean.insert("number_of_shards".into(), n.clone());
            }
            if let Some(n) = s.get("number_of_replicas") {
                clean.insert("number_of_replicas".into(), n.clone());
            }
            if !clean.is_empty() {
                create_body["settings"] = json!({ "index": clean });
            }
        }
        request_json(
            p,
            client
                .put(url(p, &format!("/{}", percent_encode(target)))?)
                .json(&create_body),
        )
        .await?;
        let body = json!({
            "source": { "index": index },
            "dest": { "index": target, "op_type": "create" }
        });
        let resp = match request_json(
            p,
            client
                .post(url(p, "/_reindex?wait_for_completion=true&refresh=true")?)
                .json(&body),
        )
        .await
        {
            Ok(r) => r,
            Err(e) => {
                let _ = self.delete_index(p, target).await;
                return Err(e);
            }
        };
        if resp.get("timed_out").and_then(Json::as_bool) == Some(true) {
            let _ = self.delete_index(p, target).await;
            return Err(DbError::Query(
                "reindex 超时，已删除不完整目标索引，源索引保留".into(),
            ));
        }
        if resp
            .get("failures")
            .and_then(Json::as_array)
            .is_some_and(|f| !f.is_empty())
        {
            let _ = self.delete_index(p, target).await;
            return Err(DbError::Query(format!(
                "reindex 出现 failures，已删除不完整目标，源索引保留: {}",
                resp["failures"]
            )));
        }
        let total = resp
            .pointer("/total")
            .and_then(Json::as_u64)
            .unwrap_or(0);
        let created = resp
            .pointer("/created")
            .and_then(Json::as_u64)
            .unwrap_or(0);
        if total > 0 && created < total {
            let _ = self.delete_index(p, target).await;
            return Err(DbError::Query(format!(
                "reindex 未完整复制（created={created}/total={total}），源索引保留"
            )));
        }
        self.delete_index(p, index).await?;
        Ok(resp)
    }
}

