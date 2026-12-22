use crate::*;

// ---- Redis stream/导入导出 ----
#[tauri::command]
pub(crate) async fn redis_stream_range(state: State<'_, AppState>, asset: Asset, key: String, count: usize) -> Result<Vec<(String, Vec<(String, String)>)>, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.stream_range(&params, &key, count).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_export(state: State<'_, AppState>, asset: Asset, pattern: String) -> Result<String, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.export_keys(&params, &pattern).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_import(state: State<'_, AppState>, asset: Asset, json: String) -> Result<usize, String> {
    ensure_asset_writable(&asset, "Redis 导入")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.import_keys(&params, &json).await.map_err(friendly)
}


#[tauri::command]
pub(crate) async fn redis_inspect_unknown(state: State<'_, AppState>, asset: Asset, key: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.inspect_unknown(&params, &key).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_set_json(state: State<'_, AppState>, asset: Asset, key: String, value: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "Redis 写入")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.set_json_value(&params, &key, &value).await.map_err(friendly)
}

/// 按格式查看 Redis 值：format 为空/auto 自动探测，支持
/// text/json/xml/php/msgpack/java/binary。field 给定时读 hash 字段。
/// 返回 {key, field, type, format, detected, size, value, text}。
#[tauri::command]
pub(crate) async fn redis_get_formatted(
    state: State<'_, AppState>,
    asset: Asset,
    key: String,
    field: Option<String>,
    format: Option<String>,
) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    let field = field.as_deref().filter(|f| !f.is_empty());
    let format = format.as_deref().filter(|f| !f.trim().is_empty());
    lm_driver_redis::RedisDriver
        .get_value_formatted(&params, &key, field, format)
        .await
        .map_err(friendly)
}

/// 按格式编辑写回 Redis 值：value 为 redis_get_formatted 返回的 JSON 树
/// （text/xml/binary 也可传字符串）。string 写回保留原 TTL。
#[tauri::command]
pub(crate) async fn redis_set_formatted(
    state: State<'_, AppState>,
    asset: Asset,
    key: String,
    field: Option<String>,
    format: String,
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    ensure_asset_writable(&asset, "Redis 写入")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let field = field.as_deref().filter(|f| !f.is_empty());
    lm_driver_redis::RedisDriver
        .set_value_formatted(&params, &key, field, &format, &value)
        .await
        .map_err(friendly)
}
#[tauri::command]
pub(crate) async fn mongo_query(state: State<'_, AppState>, asset: Asset, database: String, collection: String, filter: serde_json::Value, sort: Option<serde_json::Value>, limit: i64) -> Result<lm_db::TablePage, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.query_documents(&params, &database, &collection, filter, sort, limit).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn mongo_aggregate(state: State<'_, AppState>, asset: Asset, database: String, collection: String, pipeline: serde_json::Value) -> Result<lm_db::TablePage, String> {
    // 只读模式：聚合管道含 $out/$merge 写阶段时拦截
    if ConnectionParams::from(&asset).is_readonly() {
        let text = pipeline.to_string();
        if text.contains("\"$out\"") || text.contains("\"$merge\"") {
            ensure_asset_writable(&asset, "聚合写出（$out/$merge）")?;
        }
    }
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.aggregate_documents(&params, &database, &collection, pipeline).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn mongo_collection_stats(state: State<'_, AppState>, asset: Asset, database: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.collection_stats(&params, &database).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn mongo_get_validator(state: State<'_, AppState>, asset: Asset, database: String, collection: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.get_validator(&params, &database, &collection).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn mongo_set_validator(state: State<'_, AppState>, asset: Asset, database: String, collection: String, validator: serde_json::Value, level: String, action: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "修改集合校验器")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.set_validator(&params, &database, &collection, validator, &level, &action).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn mongo_create_collection(state: State<'_, AppState>, asset: Asset, database: String, collection: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "新建集合")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.create_collection(&params, &database, &collection).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(())
}
#[tauri::command]
pub(crate) async fn mongo_drop_collection(state: State<'_, AppState>, asset: Asset, database: String, collection: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "删除集合")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.drop_collection(&params, &database, &collection).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(())
}
#[tauri::command]
pub(crate) async fn mongo_rename_collection(state: State<'_, AppState>, asset: Asset, database: String, collection: String, target: String) -> Result<(), String> {
    ensure_asset_writable(&asset, "重命名集合")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_mongo::MongoDriver.rename_collection(&params, &database, &collection, &target).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(())
}
#[tauri::command]
pub(crate) async fn es_create_index(state: State<'_, AppState>, asset: Asset, index: String) -> Result<serde_json::Value, String> {
    ensure_asset_writable(&asset, "新建索引")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let out = lm_driver_elasticsearch::ElasticsearchDriver.create_index(&params, &index).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(out)
}
#[tauri::command]
pub(crate) async fn es_delete_index(state: State<'_, AppState>, asset: Asset, index: String) -> Result<serde_json::Value, String> {
    ensure_asset_writable(&asset, "删除索引")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let out = lm_driver_elasticsearch::ElasticsearchDriver.delete_index(&params, &index).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(out)
}
#[tauri::command]
pub(crate) async fn es_rename_index(state: State<'_, AppState>, asset: Asset, index: String, target: String) -> Result<serde_json::Value, String> {
    ensure_asset_writable(&asset, "重命名索引")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let out = lm_driver_elasticsearch::ElasticsearchDriver.rename_index(&params, &index, &target).await.map_err(friendly)?;
    state.metadata_cache.invalidate(&params);
    Ok(out)
}



// ---- Redis 扫描模式/集合分页/二进制/导出进度/探活 ----
#[tauri::command]
pub(crate) async fn redis_scan_mode(state: State<'_, AppState>, asset: Asset, pattern: String, cursor: u64, mode: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    let (next, keys, count) = lm_driver_redis::RedisDriver.scan_keys_mode(&params, &pattern, cursor, &mode).await.map_err(friendly)?;
    Ok(serde_json::json!({"cursor": next, "keys": keys, "count": count, "mode": mode}))
}
#[tauri::command]
pub(crate) async fn redis_ping(state: State<'_, AppState>, asset: Asset) -> Result<String, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.ping(&params).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_key_meta(state: State<'_, AppState>, asset: Asset, key: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.key_meta(&params, &key).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_collection_page(state: State<'_, AppState>, asset: Asset, key: String, cursor: u64, count: usize, pattern: Option<String>) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.collection_page(&params, &key, cursor, count, pattern.as_deref().unwrap_or("*")).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_get_bytes(state: State<'_, AppState>, asset: Asset, key: String) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.get_bytes(&params, &key).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_set_bytes(state: State<'_, AppState>, asset: Asset, key: String, base64: String) -> Result<usize, String> {
    ensure_asset_writable(&asset, "Redis 写入")?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.set_bytes(&params, &key, &base64).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn redis_export_progress(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, pattern: String, task_id: String) -> Result<String, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    state.docker_task_cancels.lock().map_err(friendly)?.insert(task_id.clone(), flag.clone());
    let app2 = app.clone();
    let task2 = task_id.clone();
    let on_progress: Arc<dyn Fn(u64, u64) + Send + Sync> = Arc::new(move |done, total| {
        let _ = app2.emit("redis-export-progress", serde_json::json!({
            "task_id": task2, "done": done, "total": total,
        }));
    });
    let result = lm_driver_redis::RedisDriver
        .export_keys_progress(&params, &pattern, Some(flag), Some(on_progress)).await;
    if let Ok(mut map) = state.docker_task_cancels.lock() { map.remove(&task_id); }
    result.map_err(friendly)
}

/// 大 key 分析分批扫描：一次一批，前端循环调用并可随时取消。
#[tauri::command]
pub(crate) async fn redis_big_keys_chunk(state: State<'_, AppState>, asset: Asset, pattern: String, cursor: u64, count: usize) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_driver_redis::RedisDriver.big_keys_chunk(&params, &pattern, cursor, count).await.map_err(friendly)
}
