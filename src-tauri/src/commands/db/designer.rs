use crate::*;

// ---- 表设计器（lm_db::designer） ----

/// 拉取现有表结构回填设计器。
#[tauri::command]
pub(crate) async fn db_table_design(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
) -> Result<lm_db::designer::TableDesign, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    lm_db::designer::fetch_table_design(
        driver.as_ref(),
        &params,
        asset.kind.as_str(),
        schema.as_deref(),
        &table,
    )
    .await
    .map_err(friendly)
}

/// 生成建表/改表 SQL 预览：original 为空是新建表，否则是改表。
#[tauri::command]
pub(crate) async fn db_design_preview(
    kind: String,
    original: Option<lm_db::designer::TableDesign>,
    design: lm_db::designer::TableDesign,
) -> Result<lm_db::designer::DesignPreview, String> {
    match original {
        Some(original) => lm_db::designer::build_alter_sql(&kind, &original, &design),
        None => lm_db::designer::build_create_sql(&kind, &design),
    }
    .map_err(friendly)
}

/// 执行设计器预览的语句（审计数据源第 9 条）：接 lm-db apply 执行器——
/// 事务 DDL 库整批一个事务（失败自动回滚），非事务库逐条执行、失败
/// 停在出错语句；逐条报告（success/failed/not_run/rolled_back）原样
/// 回前端，不再只回条数。rollback_statements 为前端按原/新设计生成的
/// 逆向 DDL（非事务库一键恢复用），随报告带回。
#[tauri::command]
pub(crate) async fn db_design_apply(
    state: State<'_, AppState>,
    asset: Asset,
    statements: Vec<String>,
    rollback_statements: Option<Vec<String>>,
) -> Result<lm_db::designer::ApplyReport, String> {
    ensure_asset_writable(&asset, "表结构变更")?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let report = lm_db::designer::apply_design_statements(
        driver.as_ref(),
        &params,
        asset.kind.as_str(),
        &statements,
        rollback_statements.as_deref().unwrap_or(&[]),
        |_, _| {},
    )
    .await;
    // C09: 有语句真生效（含部分成功）就清理元数据缓存；
    // 事务库全回滚则结构未变，不清。
    if report.succeeded > 0 {
        state.metadata_cache.invalidate(&params);
    }
    Ok(report)
}

/// 方言常用类型列表（设计器类型下拉）。
#[tauri::command]
pub(crate) async fn db_design_types(kind: String) -> Result<Vec<lm_db::designer::TypeInfo>, String> {
    lm_db::designer::dialect_types(&kind).map_err(friendly)
}
