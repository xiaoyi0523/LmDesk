use crate::*;

// ---------------------------------------------------------------------------
// 同步 / ER 图 / 隧道 / 查询历史 / 健康检查
// ---------------------------------------------------------------------------

/// 同步种类校验（审计数据源第 8 条）：13 种数据源任意源→目标，
/// 同类型与跨类型走同一管线（lm-db 类型映射矩阵 + 目标方言生成）；
/// 非数据库连接（SSH/Docker/FTP/Telnet/串口/本地终端）明确拒绝。
/// 返回 (源 kind, 目标 kind) 规范名。
pub(crate) fn sync_kind_check(
    source: &Asset,
    target: &Asset,
) -> Result<(&'static str, &'static str), String> {
    const DB_KINDS: [AssetKind; 13] = [
        AssetKind::Mysql,
        AssetKind::Postgres,
        AssetKind::Sqlite,
        AssetKind::Redis,
        AssetKind::Duckdb,
        AssetKind::SqlServer,
        AssetKind::Mongo,
        AssetKind::Clickhouse,
        AssetKind::Elasticsearch,
        AssetKind::Cassandra,
        AssetKind::Doris,
        AssetKind::Starrocks,
        AssetKind::Tdengine,
    ];
    for asset in [source, target] {
        if !DB_KINDS.contains(&asset.kind) {
            return Err(format!(
                "{} 暂不支持结构/数据同步（仅数据库连接）",
                asset.kind.as_str()
            ));
        }
    }
    Ok((source.kind.as_str(), target.kind.as_str()))
}

/// schema 回退：仅「database 即 schema 名」的库用连接 database 顶替
/// （MySQL/Doris/StarRocks/ClickHouse/TDengine）；PG 默认 public、
/// SQLite 默认 main、其余由 fetch_schema 按 kind 处理，不能拿
/// database 顶替（SQLite 的 database 是文件路径，顶替必报错，实测）。
fn sync_schema_fallback(asset: &Asset, schema: &Option<String>) -> Option<String> {
    schema.clone().or_else(|| {
        matches!(
            asset.kind,
            AssetKind::Mysql
                | AssetKind::Doris
                | AssetKind::Starrocks
                | AssetKind::Clickhouse
                | AssetKind::Tdengine
        )
        .then(|| asset.database.clone())
        .flatten()
    })
}

/// ER 图/结构编辑用：拉取库结构（表/列/索引/外键）。
#[tauri::command]
pub(crate) async fn db_schema(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    // 目标数据库锁定（R07）：与 schema 一起显式传。
    // PG/SQLServer 改连接库；MySQL 兼容/CH 的 schema 即 database，两者须一致；
    // DuckDB 的 database 是 catalog，按 catalog+schema 过滤结构。
    database: Option<String>,
) -> Result<lm_db::sync::SchemaInfo, String> {
    let driver = driver_for(asset.kind)?;
    let mut params = resolve_db_params(state.inner(), &asset).await?;
    let schema = schema.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let database = database.as_deref().map(str::trim).filter(|v| !v.is_empty());
    match asset.kind {
        AssetKind::Postgres | AssetKind::SqlServer => {
            lock_params_database(&mut params, asset.kind, database)?;
            lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema)
                .await
                .map_err(friendly)
        }
        AssetKind::Mysql
        | AssetKind::Clickhouse
        | AssetKind::Doris
        | AssetKind::Starrocks
        | AssetKind::Tdengine
        | AssetKind::Cassandra => {
            if let (Some(db), Some(sc)) = (database, schema) {
                if db != sc {
                    return Err(format!(
                        "目标未锁定：database「{db}」与 schema「{sc}」不一致"
                    ));
                }
            }
            lm_db::sync::fetch_schema(
                driver.as_ref(),
                &params,
                asset.kind.as_str(),
                schema.or(database),
            )
            .await
            .map_err(friendly)
        }
        AssetKind::Duckdb => lm_db::sync::fetch_schema_with_database(
            driver.as_ref(),
            &params,
            asset.kind.as_str(),
            schema,
            database,
        )
        .await
        .map_err(friendly),
        _ => {
            lock_params_database(&mut params, asset.kind, database)?;
            lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema)
                .await
                .map_err(friendly)
        }
    }
}

/// 结构同步对比：返回差异清单（勾选后走 db_sync_execute 执行，绝不自动覆盖）。
#[tauri::command]
pub(crate) async fn db_sync_compare_schema(
    state: State<'_, AppState>,
    source: Asset,
    target: Asset,
    schema: Option<String>,
) -> Result<Vec<lm_db::sync::SyncItem>, String> {
    let (src_kind, tgt_kind) = sync_kind_check(&source, &target)?;
    let src_driver = driver_for(source.kind)?;
    let tgt_driver = driver_for(target.kind)?;
    let src_schema = sync_schema_fallback(&source, &schema);
    let tgt_schema = sync_schema_fallback(&target, &schema);
    let src_params = resolve_db_params(state.inner(), &source).await?;
    let tgt_params = resolve_db_params(state.inner(), &target).await?;
    let src = lm_db::sync::fetch_schema(
        src_driver.as_ref(),
        &src_params,
        src_kind,
        src_schema.as_deref(),
    )
    .await
    .map_err(friendly)?;
    let tgt = lm_db::sync::fetch_schema(
        tgt_driver.as_ref(),
        &tgt_params,
        tgt_kind,
        tgt_schema.as_deref(),
    )
    .await
    .map_err(friendly)?;
    // 跨类型走类型映射矩阵 + 目标方言生成；同类型映射为恒等
    Ok(lm_db::sync::compare_schema_cross(
        &src, &tgt, src_kind, tgt_kind,
    ))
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
    let (src_kind, tgt_kind) = sync_kind_check(&source, &target)?;
    let src_driver = driver_for(source.kind)?;
    let tgt_driver = driver_for(target.kind)?;
    // schema 显式传入时两边同名；未传时按 kind 回退（见 sync_schema_fallback）
    let src_schema = sync_schema_fallback(&source, &schema);
    let tgt_schema = sync_schema_fallback(&target, &schema);
    let src_params = resolve_db_params(state.inner(), &source).await?;
    let tgt_params = resolve_db_params(state.inner(), &target).await?;
    lm_db::sync::compare_data_cross(
        src_driver.as_ref(),
        &src_params,
        src_kind,
        tgt_driver.as_ref(),
        &tgt_params,
        tgt_kind,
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
    /// 跳过项数（人工项/注释占位，永不计成功）
    pub skipped: usize,
    /// 逐条结局（success/failed/skipped）
    pub outcomes: Vec<lm_db::sync::SyncItemOutcome>,
}

#[derive(Serialize)]
pub struct SyncExecuteFailure {
    pub id: String,
    pub description: String,
    pub error: String,
}

/// 执行用户勾选的同步项（逐条执行、失败收集继续、进度事件 sync-progress）。
#[tauri::command]
pub(crate) async fn db_sync_execute<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    target: Asset,
    items: Vec<lm_db::sync::SyncItem>,
) -> Result<SyncExecuteReport, String> {
    ensure_asset_writable(&target, "数据同步写入")?;
    let driver = driver_for(target.kind)?;
    let params = resolve_db_params(state.inner(), &target).await?;
    let total = items.len();
    let app2 = app.clone();
    let report = lm_db::sync::execute_sync_items(
        driver.as_ref(),
        &params,
        &items,
        move |done, total| {
            let _ = app2.emit(
                "sync-progress",
                serde_json::json!({ "done": done, "total": total }),
            );
        },
    )
    .await;
    // C09: 部分成功也清理目标元数据缓存，避免旧列/表残留
    if report.success > 0 {
        state.metadata_cache.invalidate(&params);
    }
    let failed = report
        .outcomes
        .iter()
        .filter(|o| o.status == "failed")
        .map(|o| SyncExecuteFailure {
            id: o.id.clone(),
            description: o.description.clone(),
            error: o.error.clone().unwrap_or_default(),
        })
        .collect();
    Ok(SyncExecuteReport {
        total,
        success: report.success,
        failed,
        skipped: report.skipped,
        outcomes: report.outcomes,
    })
}

