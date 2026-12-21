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


