use crate::*;

#[tauri::command]
pub(crate) async fn db_test_connection(state: State<'_, AppState>, asset: Asset) -> Result<(), String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    driver.test_connection(&params).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn db_metadata(state: State<'_, AppState>, asset: Asset) -> Result<Vec<TreeNode>, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    // 元数据缓存：TTL 内直接返回（config.metadataCacheTtlSecs 可调，
    // 0 = 不缓存）；DDL 执行/连接删改时失效，见 db_execute/evict_asset_caches。
    let ttl = params
        .config()
        .get("metadataCacheTtlSecs")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
        })
        .map(std::time::Duration::from_secs);
    if let Some(tree) = state.metadata_cache.get_with_ttl(&params, ttl) {
        return Ok(tree);
    }
    let tree = driver.metadata_tree(&params).await.map_err(friendly)?;
    if ttl != Some(std::time::Duration::ZERO) {
        state.metadata_cache.insert(&params, tree.clone());
    }
    Ok(tree)
}

/// 元数据懒加载第一层：库/schema 列表。优先驱动轻查询；全量缓存
/// 已有时直接切片（免再扫目录）。force=true 失效缓存后重拉（C09）。
#[tauri::command]
pub(crate) async fn db_list_databases(state: State<'_, AppState>, asset: Asset, force: Option<bool>) -> Result<Vec<TreeNode>, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    if force.unwrap_or(false) {
        state.metadata_cache.invalidate(&params);
    } else if let Some(tree) = state.metadata_cache.get(&params) {
        return Ok(lm_db::slice_databases(&tree));
    }
    driver.list_databases(&params).await.map_err(friendly)
}

/// 元数据懒加载第二层：某库/schema 的表/集合/索引（无列）。
#[tauri::command]
pub(crate) async fn db_list_tables(state: State<'_, AppState>, asset: Asset, database: Option<String>, schema: Option<String>, force: Option<bool>) -> Result<Vec<TreeNode>, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let database = database.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let schema = schema.as_deref().map(str::trim).filter(|v| !v.is_empty());
    if force.unwrap_or(false) {
        state.metadata_cache.invalidate(&params);
    } else if let Some(tree) = state.metadata_cache.get(&params) {
        return Ok(lm_db::slice_tables(&tree, database, schema));
    }
    driver.list_tables(&params, database, schema).await.map_err(friendly)
}

/// 元数据懒加载第三层：单表列。
#[tauri::command]
pub(crate) async fn db_list_columns(state: State<'_, AppState>, asset: Asset, database: Option<String>, schema: Option<String>, table: String) -> Result<Vec<TreeNode>, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let database = database.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let schema = schema.as_deref().map(str::trim).filter(|v| !v.is_empty());
    if let Some(tree) = state.metadata_cache.get(&params) {
        let cols = lm_db::slice_columns(&tree, database, schema, &table);
        if !cols.is_empty() { return Ok(cols); }
    }
    driver.list_columns(&params, database, schema, &table).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn db_table_page(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    page: u32,
    page_size: u32,
    // P01：显式刷新时失效该连接的列元信息/总数缓存后重查；
    // 普通翻页走缓存（总数命中标注 total_cached）
    force: Option<bool>,
) -> Result<TablePage, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    if force.unwrap_or(false) {
        lm_db::invalidate_page_cache(&params);
    }
    driver
        .table_page(&params, schema.as_deref(), &table, page, page_size)
        .await
        .map_err(friendly)
}

#[tauri::command]
pub(crate) async fn db_execute(
    state: State<'_, AppState>,
    asset: Asset,
    sql: String,
    // 目标数据库锁定（R07）：显式传时连接改到该库执行，
    // 不再靠资产原配置的默认库；不传保持旧行为。
    database: Option<String>,
) -> Result<Vec<QueryResult>, String> {
    let driver = driver_for(asset.kind)?;
    let mut params = resolve_db_params(state.inner(), &asset).await?;
    lock_params_database(&mut params, asset.kind, database.as_deref())?;
    let started = std::time::Instant::now();
    // 只读拦截在各驱动 execute 内执行；行数上限下传 execute_limited，
    // 驱动按 limit+1 探行停拉（truncated 标记供前端提示）。
    let limit = query_row_limit(&state);
    // 设置消费：查询超时 / 连接池大小 / 默认事务隔离级别（解析失败用默认）。
    // 超时 0 = 不限制；池大小夹在 1..=128 防误填把并发打爆或卡死。
    let timeout_secs = parse_setting_u64(
        read_global_setting(state.inner(), QUERY_TIMEOUT_KEY).as_deref(),
    )
    .unwrap_or(QUERY_TIMEOUT_DEFAULT_SECS);
    let pool_size = parse_setting_u64(read_global_setting(state.inner(), POOL_SIZE_KEY).as_deref())
        .map(|n| (n as usize).clamp(1, 128))
        .unwrap_or(POOL_SIZE_DEFAULT);
    // 隔离级别前置 SET 与用户 SQL 同一次 execute、同连接顺序执行，首条结果
    // （SET 的 affected）剔除不回前端。只读连接跳过：驱动把 SET 按写语句
    // 拦截，前置会误杀全部只读查询；空 SQL 跳过，让驱动报「SQL 为空」。
    let isolation_sql = if params.is_readonly() || sql.trim().is_empty() {
        None
    } else {
        isolation_level_sql(
            asset.kind,
            read_global_setting(state.inner(), ISOLATION_KEY).as_deref(),
        )
    };
    let effective_sql = match &isolation_sql {
        Some(set) => format!("{set};\n{sql}"),
        None => sql.clone(),
    };
    let semaphore = db_semaphore(&state, &asset, pool_size);
    let run = async {
        // 连接池：同连接并发 execute 上限，超限排队等待许可
        let _permit = semaphore
            .acquire_owned()
            .await
            .map_err(|_| "连接池已关闭，查询未执行".to_string())?;
        // 行数上限下传驱动层 execute_limited（limit+1 探行、流式停拉），
        // 不再全量拉回后端内存再截断（审计数据源第 7 条）
        driver
            .execute_limited(&params, &effective_sql, limit)
            .await
            .map_err(|e| e.to_string())
    };
    let executed = if timeout_secs == 0 {
        run.await
    } else {
        match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), run).await {
            Ok(r) => r,
            Err(_) => Err(format!(
                "查询超时：超过 {timeout_secs} 秒未完成（连接池大小 {pool_size}，可能在排队或语句执行过慢），已停止等待，服务端语句可能仍在执行"
            )),
        }
    };
    let result = executed.map(|mut results| {
        if isolation_sql.is_some() && !results.is_empty() {
            results.remove(0);
        }
        lm_db::truncate_results(&mut results, limit);
        // P03 兜底：非流式驱动也按多语句共享字节预算封顶
        // （流式驱动已在逐行准入时封顶，这里幂等）。
        lm_db::apply_result_budget(&mut results);
        results
    });
    // DDL 成功后失效元数据缓存，下次展开连接重拉结构；
    // P01：DDL/DML 同时失效分页列元信息与总数缓存，翻页总数不滞后
    if result.is_ok() && lm_db::sql_changes_metadata(&sql) {
        state.metadata_cache.invalidate(&params);
        lm_db::invalidate_page_cache(&params);
    } else if result.is_ok() && lm_db::is_write_statement(&sql) {
        lm_db::invalidate_page_cache(&params);
    }
    let duration_ms = started.elapsed().as_millis() as i64;
    // 查询历史（P04）：先在锁外生成有界摘要（恒 ≤256KB 合法 JSON），
    // 再短暂持锁落盘；不再持 store mutex 序列化全结果。
    // 连接库未解锁时静默跳过，不影响查询本身。
    let (success, result_json, error) = match &result {
        Ok(rows) => (true, lm_db::bounded_history_json(
            rows, lm_core::QUERY_HISTORY_RESULT_MAX_BYTES), None),
        Err(e) => (false, String::new(), Some(e.to_string())),
    };
    if let Ok(guard) = state.store.lock() {
        if let Some(store) = guard.as_ref() {
            let _ = store.history_add(lm_core::QueryHistory {
                asset_id: asset.id.clone(),
                asset_name: asset.name.clone(),
                kind: asset.kind.as_str().to_string(),
                sql: sql.clone(),
                result_json,
                duration_ms,
                success,
                error,
                ..Default::default()
            });
            // 过期清理低频化（6 小时一次，收藏豁免）
            if let Ok(Some(days)) = store.setting_get("query_history_retention_days") {
                if let Ok(days) = days.trim().parse::<i64>() {
                    let _ = store.history_cleanup_maybe(Some(days));
                }
            }
        }
    }
    result.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn redis_scan(state: State<'_, AppState>, asset: Asset, pattern: String, cursor: u64, count: usize) -> Result<(u64, Vec<String>), String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.scan_keys(&params, &pattern, cursor, count).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn redis_get(state: State<'_, AppState>, asset: Asset, key: String) -> Result<Option<String>, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.get_string(&params, &key).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn redis_set(state: State<'_, AppState>, asset: Asset, key: String, value: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "Redis 写入")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.set_string(&params, &key, &value).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn redis_delete(state: State<'_, AppState>, asset: Asset, key: String) -> Result<usize, String> {
    ensure_asset_writable(&asset, "Redis 删除")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.delete(&params, &[key.as_str()]).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn redis_ttl(state: State<'_, AppState>, asset: Asset, key: String) -> Result<i64, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.ttl(&params, &key).await.map_err(friendly)
}


// ---- 本轮接通：实时信息/账号/索引 ----
#[tauri::command]
pub(crate) async fn db_realtime_info(state: State<'_, AppState>, asset: Asset) -> Result<Vec<QueryResult>, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    if asset.kind == AssetKind::Mongo {
        let v = lm_driver_mongo::MongoDriver.server_status(&params).await.map_err(friendly)?;
        let rows = match &v { serde_json::Value::Object(m) => m.iter().map(|(k, val)| vec![serde_json::json!(k), val.clone()]).collect(), _ => vec![vec![serde_json::json!("serverStatus"), v]] };
        return Ok(vec![QueryResult::new(vec!["指标".into(), "值".into()], rows)]);
    }
    let driver = driver_for(asset.kind)?;
    lm_db::realtime_info(driver.as_ref(), &params).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn db_users(state: State<'_, AppState>, asset: Asset) -> Result<Vec<QueryResult>, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    if asset.kind == AssetKind::Mongo {
        let v = lm_driver_mongo::MongoDriver.list_users(&params).await.map_err(friendly)?;
        let rows = v.as_array().map(|a| a.iter().map(|u| vec![u.clone()]).collect()).unwrap_or_default();
        return Ok(vec![QueryResult::new(vec!["用户".into()], rows)]);
    }
    let driver = driver_for(asset.kind)?;
    lm_db::list_users(driver.as_ref(), &params).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn db_indexes(state: State<'_, AppState>, asset: Asset, schema: Option<String>, table: Option<String>) -> Result<Vec<QueryResult>, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    if asset.kind == AssetKind::Mongo {
        let db = schema.clone().or_else(|| asset.database.clone()).ok_or("Mongo 索引查询需要数据库名")?;
        let coll = table.clone().ok_or("Mongo 索引查询需要集合名")?;
        let v = lm_driver_mongo::MongoDriver.list_indexes(&params, &db, &coll).await.map_err(friendly)?;
        let rows = v.as_array().map(|a| a.iter().map(|u| vec![u.clone()]).collect()).unwrap_or_default();
        return Ok(vec![QueryResult::new(vec!["索引".into()], rows)]);
    }
    let driver = driver_for(asset.kind)?;
    lm_db::list_indexes(driver.as_ref(), &params, schema.as_deref(), table.as_deref()).await.map_err(friendly)
}

