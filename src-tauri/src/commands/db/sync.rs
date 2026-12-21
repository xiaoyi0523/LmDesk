use crate::*;

// ---------------------------------------------------------------------------
// 同步 / ER 图 / 隧道 / 查询历史 / 健康检查
// ---------------------------------------------------------------------------

pub(crate) fn sync_kind_check(source: &Asset, target: &Asset) -> Result<&'static str, String> {
    if source.kind != target.kind {
        return Err(format!(
            "跨类型同步不支持：源是 {}、目标是 {}，请选同类型连接",
            source.kind.as_str(),
            target.kind.as_str()
        ));
    }
    match source.kind {
        AssetKind::Mysql | AssetKind::Postgres | AssetKind::Sqlite => Ok(source.kind.as_str()),
        other => Err(format!(
            "{} 暂不支持结构/数据同步（仅 MySQL/PostgreSQL/SQLite）",
            other.as_str()
        )),
    }
}

/// ER 图/结构编辑用：拉取库结构（表/列/索引/外键）。
#[tauri::command]
pub(crate) async fn db_schema(state: State<'_, AppState>, asset: Asset, schema: Option<String>) -> Result<lm_db::sync::SchemaInfo, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema.as_deref())
        .await
        .map_err(friendly)
}

/// 结构同步对比：返回差异清单（勾选后走 db_sync_execute 执行，绝不自动覆盖）。
#[tauri::command]
pub(crate) async fn db_sync_compare_schema(
    state: State<'_, AppState>,
    source: Asset,
    target: Asset,
    schema: Option<String>,
) -> Result<Vec<lm_db::sync::SyncItem>, String> {
    let kind = sync_kind_check(&source, &target)?;
    let src_driver = driver_for(source.kind)?;
    let tgt_driver = driver_for(target.kind)?;
    // schema 回退只对 MySQL 成立（database 即 schema 名）；PG 默认 public、
    // SQLite 默认 main，由 fetch_schema/compare_data 按 kind 处理，不能拿
    // database 顶替（SQLite 的 database 是文件路径，顶替必报错，实测）。
    let src_schema = schema
        .clone()
        .or_else(|| (source.kind == AssetKind::Mysql).then(|| source.database.clone()).flatten());
    let tgt_schema = schema
        .or_else(|| (target.kind == AssetKind::Mysql).then(|| target.database.clone()).flatten());
    let src_params = resolve_db_params(state.inner(), &source).await?;
    let tgt_params = resolve_db_params(state.inner(), &target).await?;
    let src = lm_db::sync::fetch_schema(
        src_driver.as_ref(),
        &src_params,
        kind,
        src_schema.as_deref(),
    )
    .await
    .map_err(friendly)?;
    let tgt = lm_db::sync::fetch_schema(
        tgt_driver.as_ref(),
        &tgt_params,
        kind,
        tgt_schema.as_deref(),
    )
    .await
    .map_err(friendly)?;
    Ok(lm_db::sync::compare_schema(&src, &tgt, kind))
}

/// 数据同步对比：按主键全量对比增删改；无主键表给 warning，
/// allow_full_replace 时生成整表覆盖项。
#[tauri::command]
pub(crate) async fn db_sync_compare_data(
    state: State<'_, AppState>,
    source: Asset,
    target: Asset,
    schema: Option<String>,
    tables: Vec<String>,
    allow_full_replace: bool,
) -> Result<Vec<lm_db::sync::TableDataDiff>, String> {
    let kind = sync_kind_check(&source, &target)?;
    let src_driver = driver_for(source.kind)?;
    let tgt_driver = driver_for(target.kind)?;
    // schema 显式传入时两边同名；未传时各取连接的 database（MySQL 两库同步）
    // schema 回退只对 MySQL 成立（database 即 schema 名）；PG 默认 public、
    // SQLite 默认 main，由 fetch_schema/compare_data 按 kind 处理，不能拿
    // database 顶替（SQLite 的 database 是文件路径，顶替必报错，实测）。
    let src_schema = schema
        .clone()
        .or_else(|| (source.kind == AssetKind::Mysql).then(|| source.database.clone()).flatten());
    let tgt_schema = schema
        .or_else(|| (target.kind == AssetKind::Mysql).then(|| target.database.clone()).flatten());
    let src_params = resolve_db_params(state.inner(), &source).await?;
    let tgt_params = resolve_db_params(state.inner(), &target).await?;
    lm_db::sync::compare_data(
        src_driver.as_ref(),
        &src_params,
        tgt_driver.as_ref(),
        &tgt_params,
        kind,
        src_schema.as_deref(),
        tgt_schema.as_deref(),
        &tables,
        allow_full_replace,
    )
    .await
    .map_err(friendly)
}

#[derive(Serialize)]
pub struct SyncExecuteReport {
    pub total: usize,
    pub success: usize,
    pub failed: Vec<SyncExecuteFailure>,
}

#[derive(Serialize)]
pub struct SyncExecuteFailure {
    pub id: String,
    pub description: String,
    pub error: String,
}

/// 执行用户勾选的同步项（逐条执行、失败收集继续、进度事件 sync-progress）。
#[tauri::command]
pub(crate) async fn db_sync_execute(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    target: Asset,
    items: Vec<lm_db::sync::SyncItem>,
) -> Result<SyncExecuteReport, String> {
    ensure_asset_writable(&target, "数据同步写入")?;
    let driver = driver_for(target.kind)?;
    let params = resolve_db_params(state.inner(), &target).await?;
    let total = items.len();
    let mut success = 0usize;
    let mut failed = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match driver.execute(&params, &item.sql).await {
            Ok(_) => success += 1,
            Err(e) => failed.push(SyncExecuteFailure {
                id: item.id.clone(),
                description: item.description.clone(),
                error: friendly(e),
            }),
        }
        let _ = app.emit(
            "sync-progress",
            serde_json::json!({ "done": i + 1, "total": total }),
        );
    }
    // C09: 部分成功也清理目标元数据缓存，避免旧列/表残留
    if success > 0 {
        state.metadata_cache.invalidate(&params);
    }
    Ok(SyncExecuteReport { total, success, failed })
}

