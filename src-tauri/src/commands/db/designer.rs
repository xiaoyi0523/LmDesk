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

/// 执行设计器预览的语句（整批一次 execute，保证同一连接上顺序执行，
/// SQLite 重建表的 PRAGMA foreign_keys 才能生效）；返回执行条数。
#[tauri::command]
pub(crate) async fn db_design_apply(state: State<'_, AppState>, asset: Asset, statements: Vec<String>) -> Result<usize, String> {
    ensure_asset_writable(&asset, "表结构变更")?;
    let statements: Vec<String> = statements
        .into_iter()
        .map(|s| s.trim().trim_end_matches(';').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if statements.is_empty() {
        return Ok(0);
    }
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let count = statements.len();
    driver
        .execute(&params, &statements.join(";\n"))
        .await
        .map_err(friendly)?;
    // C09: 结构变更后清理元数据缓存（成功才执行到此）
    state.metadata_cache.invalidate(&params);
    Ok(count)
}

/// 方言常用类型列表（设计器类型下拉）。
#[tauri::command]
pub(crate) async fn db_design_types(kind: String) -> Result<Vec<lm_db::designer::TypeInfo>, String> {
    lm_db::designer::dialect_types(&kind).map_err(friendly)
}
