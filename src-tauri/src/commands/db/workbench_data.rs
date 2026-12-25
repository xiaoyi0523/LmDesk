//! 数据库工作台数据命令（路线图 DB07、DB08、DB10–DB12、DB14、DB15）：
//! XLSX 导入导出、数据字典、跨库迁移、测试数据、批量编辑、
//! 业务库备份恢复、连接库恢复向导。

use crate::*;
use lm_db::workbench as wb;


async fn fetch_table(
    state: &AppState,
    asset: &Asset,
    schema: Option<&str>,
    table: &str,
) -> Result<lm_db::sync::TableSchema, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state, asset).await?;
    let info = lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema)
        .await
        .map_err(friendly)?;
    info.tables
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(table))
        .ok_or_else(|| format!("表 {table} 不存在"))
}

// ---------------------------------------------------------------------------
// DB10 XLSX
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(crate) struct WbXlsxPreview {
    pub sheets: Vec<WbXlsxSheetPreview>,
}

#[derive(Serialize)]
pub(crate) struct WbXlsxSheetPreview {
    pub name: String,
    pub row_count: usize,
    pub column_count: usize,
    /// 首行（表头候选）。
    pub header: Vec<String>,
    /// 前 5 行预览值。
    pub preview_rows: Vec<Vec<serde_json::Value>>,
}

#[tauri::command]
pub(crate) fn wb_xlsx_preview(path: String) -> Result<WbXlsxPreview, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("读 XLSX 文件失败: {e}"))?;
    let sheets = wb::read_xlsx(&bytes).map_err(friendly)?;
    Ok(WbXlsxPreview {
        sheets: sheets
            .iter()
            .map(|sheet| WbXlsxSheetPreview {
                name: sheet.name.clone(),
                row_count: sheet.rows.len(),
                column_count: sheet.rows.iter().map(|r| r.len()).max().unwrap_or(0),
                header: sheet
                    .rows
                    .first()
                    .map(|row| {
                        row.iter()
                            .map(|c| match &c.value {
                                serde_json::Value::String(s) => s.clone(),
                                serde_json::Value::Null => String::new(),
                                other => other.to_string(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                preview_rows: sheet
                    .rows
                    .iter()
                    .take(5)
                    .map(|row| row.iter().map(|c| c.value.clone()).collect())
                    .collect(),
            })
            .collect(),
    })
}

#[derive(Serialize)]
pub(crate) struct WbXlsxImportResult {
    pub mapped: wb::XlsxMappedImport,
    /// 实际插入行数（apply=false 预览时为 0）。
    pub inserted: u64,
}

#[tauri::command]
pub(crate) async fn wb_xlsx_import(
    state: State<'_, AppState>,
    asset: Asset,
    path: String,
    sheet_name: String,
    header_row: usize,
    mappings: Vec<wb::XlsxColumnMapping>,
    schema: Option<String>,
    table: String,
    apply: bool,
) -> Result<WbXlsxImportResult, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("读 XLSX 文件失败: {e}"))?;
    let sheets = wb::read_xlsx(&bytes).map_err(friendly)?;
    let sheet = sheets
        .iter()
        .find(|s| s.name == sheet_name)
        .ok_or_else(|| format!("工作表「{sheet_name}」不存在"))?;
    let mapped = wb::map_xlsx_import(sheet, header_row, &mappings).map_err(friendly)?;
    let mut inserted = 0u64;
    if apply {
        ensure_asset_writable(&asset, "XLSX 导入")?;
        let driver = driver_for(asset.kind)?;
        let params = resolve_db_params(state.inner(), &asset).await?;
        for chunk in mapped.rows.chunks(200) {
            let sql = lm_db::transfer::build_insert(
                asset.kind.as_str(),
                schema.as_deref(),
                &table,
                &mapped.columns,
                chunk,
            );
            if sql.is_empty() {
                continue;
            }
            let results = driver.execute(&params, &sql).await.map_err(friendly)?;
            inserted += results.iter().map(|r| r.affected).sum::<u64>();
        }
    }
    Ok(WbXlsxImportResult { mapped, inserted })
}

/// 导出任意结果集为 XLSX（文本列/日期列按规则保真）。
#[tauri::command]
pub(crate) fn wb_xlsx_export(
    sheet_name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    text_columns: Vec<String>,
    date_columns: Vec<String>,
    path: String,
) -> Result<String, String> {
    let bytes = wb::write_xlsx(&[wb::XlsxSheet {
        name: sheet_name,
        columns,
        rows,
        text_columns,
        date_columns,
    }])
    .map_err(friendly)?;
    std::fs::write(&path, &bytes).map_err(|e| format!("写 XLSX 文件失败: {e}"))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// DB11 数据字典
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) async fn wb_dictionary_export(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    format: String,
    path: String,
) -> Result<String, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let info = lm_db::sync::fetch_schema(
        driver.as_ref(),
        &params,
        asset.kind.as_str(),
        schema.as_deref(),
    )
    .await
    .map_err(friendly)?;
    if info.tables.is_empty() {
        return Err("该模式下没有表，数据字典为空".into());
    }
    let title = format!("{} 数据字典", asset.name);
    let bytes: Vec<u8> = match format.as_str() {
        "markdown" | "md" => wb::dictionary_markdown(&title, schema.as_deref(), &info.tables)
            .into_bytes(),
        "html" => wb::dictionary_html(&title, schema.as_deref(), &info.tables).into_bytes(),
        "xlsx" | "excel" => {
            wb::write_xlsx(&wb::dictionary_sheets(&info.tables)).map_err(friendly)?
        }
        other => return Err(format!("数据字典格式 {other} 不支持（markdown/html/xlsx）")),
    };
    std::fs::write(&path, &bytes).map_err(|e| format!("写数据字典失败: {e}"))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// DB12 跨库迁移
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) async fn wb_migrate_plan(
    state: State<'_, AppState>,
    source: Asset,
    schema: Option<String>,
    table: String,
    target: Asset,
    target_schema: Option<String>,
) -> Result<wb::MigrationPlan, String> {
    let table_schema = fetch_table(state.inner(), &source, schema.as_deref(), &table).await?;
    wb::plan_migration(
        source.kind.as_str(),
        target.kind.as_str(),
        &table_schema,
        target_schema.as_deref(),
    )
    .map_err(friendly)
}

#[derive(Serialize)]
pub(crate) struct WbMigrateResult {
    pub plan: wb::MigrationPlan,
    pub copied_rows: u64,
    pub verify: wb::MigrationVerify,
}

/// 执行迁移：建表 -> 分页拷贝转换 -> 读回核对。
/// replace=true 时先删目标表（重试路径）；计划有待决定项且
/// confirm_decisions=false 时拒绝执行。
#[tauri::command]
pub(crate) async fn wb_migrate_execute(
    state: State<'_, AppState>,
    source: Asset,
    schema: Option<String>,
    table: String,
    target: Asset,
    target_schema: Option<String>,
    replace: bool,
    confirm_decisions: bool,
) -> Result<WbMigrateResult, String> {
    ensure_asset_writable(&target, "跨库迁移写入")?;
    let table_schema = fetch_table(state.inner(), &source, schema.as_deref(), &table).await?;
    let plan = wb::plan_migration(
        source.kind.as_str(),
        target.kind.as_str(),
        &table_schema,
        target_schema.as_deref(),
    )
    .map_err(friendly)?;
    if !plan.executable && !confirm_decisions {
        return Err(
            "迁移计划有不可自动转换项需人工决定，确认后勾选「已确认差异」再执行".into(),
        );
    }
    let source_driver = driver_for(source.kind)?;
    let source_params = resolve_db_params(state.inner(), &source).await?;
    let target_driver = driver_for(target.kind)?;
    let target_params = resolve_db_params(state.inner(), &target).await?;

    if replace {
        let style = match target.kind {
            AssetKind::Mysql => lm_db::IdentQuote::Backtick,
            _ => lm_db::IdentQuote::DoubleQuote,
        };
        let qualified =
            lm_db::qualified_name(target_schema.as_deref(), &table, style);
        target_driver
            .execute(&target_params, &format!("DROP TABLE IF EXISTS {qualified}"))
            .await
            .map_err(friendly)?;
    }
    target_driver
        .execute(&target_params, &plan.create_sql)
        .await
        .map_err(|e| format!("目标建表失败（表可能已存在，可勾选覆盖重试）: {}", friendly(e)))?;

    // 扫描拷贝（P02：table_scan 无 COUNT、keyset 续读）
    let mut converted_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let result = source_driver
            .table_scan(&source_params, schema.as_deref(), &table, cursor.as_deref(), 1000)
            .await
            .map_err(friendly)?;
        if result.rows.is_empty() {
            break;
        }
        // 按计划列序对齐源列
        let indexes: Vec<Option<usize>> = plan
            .columns
            .iter()
            .map(|c| result.columns.iter().position(|name| name == &c.name))
            .collect();
        for row in &result.rows {
            let converted: Vec<serde_json::Value> = plan
                .columns
                .iter()
                .zip(&indexes)
                .map(|(col, idx)| {
                    let value = idx
                        .and_then(|i| row.get(i).cloned())
                        .unwrap_or(serde_json::Value::Null);
                    wb::convert_migrate_value(
                        source.kind.as_str(),
                        target.kind.as_str(),
                        col,
                        &value,
                    )
                })
                .collect();
            converted_rows.push(converted);
        }
        match result.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let columns: Vec<String> = plan.columns.iter().map(|c| c.name.clone()).collect();
    let mut copied = 0u64;
    for chunk in converted_rows.chunks(200) {
        let sql = lm_db::transfer::build_insert(
            target.kind.as_str(),
            target_schema.as_deref(),
            &table,
            &columns,
            chunk,
        );
        if sql.is_empty() {
            continue;
        }
        let results = target_driver
            .execute(&target_params, &sql)
            .await
            .map_err(friendly)?;
        copied += results.iter().map(|r| r.affected).sum::<u64>();
    }
    // 读回核对（行数 + 内容校验和；排序按主键/首列稳定）
    let mut target_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let result = target_driver
            .table_scan(&target_params, target_schema.as_deref(), &table, cursor.as_deref(), 1000)
            .await
            .map_err(friendly)?;
        if result.rows.is_empty() {
            break;
        }
        let indexes: Vec<Option<usize>> = columns
            .iter()
            .map(|c| result.columns.iter().position(|name| name == c))
            .collect();
        for row in &result.rows {
            target_rows.push(
                indexes
                    .iter()
                    .map(|idx| {
                        idx.and_then(|i| row.get(i).cloned())
                            .unwrap_or(serde_json::Value::Null)
                    })
                    .collect(),
            );
        }
        match result.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    // 校验和与行序相关：两边按首列字符串排序后对比
    let sort_rows = |rows: &mut Vec<Vec<serde_json::Value>>| {
        rows.sort_by(|a, b| {
            serde_json::to_string(a)
                .unwrap_or_default()
                .cmp(&serde_json::to_string(b).unwrap_or_default())
        });
    };
    let mut source_sorted = converted_rows.clone();
    sort_rows(&mut source_sorted);
    sort_rows(&mut target_rows);
    let verify = wb::verify_migration(&source_sorted, &target_rows);
    Ok(WbMigrateResult {
        plan,
        copied_rows: copied,
        verify,
    })
}

// ---------------------------------------------------------------------------
// DB14 测试数据
// ---------------------------------------------------------------------------

async fn testdata_batch(
    state: &AppState,
    asset: &Asset,
    schema: Option<&str>,
    table: &str,
    count: usize,
    seed: u64,
    rules: Vec<wb::TestDataColumnRule>,
) -> Result<wb::TestDataBatch, String> {
    let table_schema = fetch_table(state, asset, schema, table).await?;
    // 外键池自动填充：查被引用表已有主键值（最多 100 个）
    let mut rules = rules;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state, asset).await?;
    for fk in &table_schema.foreign_keys {
        for (i, col) in fk.columns.iter().enumerate() {
            let has_pool = rules
                .iter()
                .any(|r| &r.column == col && !r.fk_pool.is_empty());
            if has_pool {
                continue;
            }
            let ref_col = fk.ref_columns.get(i).cloned().unwrap_or_else(|| "id".into());
            let style = match asset.kind {
                AssetKind::Mysql => lm_db::IdentQuote::Backtick,
                _ => lm_db::IdentQuote::DoubleQuote,
            };
            let sql = format!(
                "SELECT DISTINCT {} FROM {} LIMIT 100",
                lm_db::quote_ident(&ref_col, style),
                lm_db::qualified_name(schema, &fk.ref_table, style)
            );
            if let Ok(results) = driver.execute(&params, &sql).await {
                let pool: Vec<serde_json::Value> = results
                    .first()
                    .map(|r| {
                        r.rows
                            .iter()
                            .filter_map(|row| row.first().cloned())
                            .filter(|v| !v.is_null())
                            .collect()
                    })
                    .unwrap_or_default();
                if !pool.is_empty() {
                    rules.push(wb::TestDataColumnRule {
                        column: col.clone(),
                        fk_pool: pool,
                        ..Default::default()
                    });
                }
            }
        }
    }
    wb::generate_test_data(asset.kind.as_str(), schema, &table_schema, count, seed, &rules)
        .map_err(friendly)
}

#[tauri::command]
pub(crate) async fn wb_testdata_preview(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    count: usize,
    seed: u64,
    rules: Vec<wb::TestDataColumnRule>,
) -> Result<wb::TestDataBatch, String> {
    testdata_batch(state.inner(), &asset, schema.as_deref(), &table, count, seed, rules).await
}

#[derive(Serialize)]
pub(crate) struct WbTestDataApplyResult {
    pub inserted: u64,
    pub cleanup_sql: Option<String>,
    pub notes: Vec<String>,
}

#[tauri::command]
pub(crate) async fn wb_testdata_apply(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    count: usize,
    seed: u64,
    rules: Vec<wb::TestDataColumnRule>,
) -> Result<WbTestDataApplyResult, String> {
    ensure_asset_writable(&asset, "测试数据生成")?;
    let batch =
        testdata_batch(state.inner(), &asset, schema.as_deref(), &table, count, seed, rules)
            .await?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let mut inserted = 0u64;
    for sql in &batch.insert_sql {
        let results = driver.execute(&params, sql).await.map_err(friendly)?;
        inserted += results.iter().map(|r| r.affected).sum::<u64>();
    }
    Ok(WbTestDataApplyResult {
        inserted,
        cleanup_sql: batch.cleanup_sql,
        notes: batch.notes,
    })
}

#[tauri::command]
pub(crate) async fn wb_testdata_cleanup(
    state: State<'_, AppState>,
    asset: Asset,
    cleanup_sql: String,
) -> Result<u64, String> {
    ensure_asset_writable(&asset, "清理测试数据")?;
    if !cleanup_sql.trim_start().to_ascii_uppercase().starts_with("DELETE") {
        return Err("清理语句必须是 DELETE".into());
    }
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let results = driver
        .execute(&params, &cleanup_sql)
        .await
        .map_err(friendly)?;
    Ok(results.iter().map(|r| r.affected).sum())
}

// ---------------------------------------------------------------------------
// DB15 批量编辑
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) fn wb_batch_edit_preview(
    asset: Asset,
    schema: Option<String>,
    table: String,
    changeset: wb::ChangeSet,
) -> Result<Vec<String>, String> {
    changeset
        .rows
        .iter()
        .map(|row| {
            wb::preview_change_sql(asset.kind.as_str(), schema.as_deref(), &table, row)
                .map_err(friendly)
        })
        .collect()
}

/// 逐行应用：影响 0 行 = 冲突（已被他人修改），失败/冲突行保留。
#[tauri::command]
pub(crate) async fn wb_batch_edit_apply(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    changeset: wb::ChangeSet,
) -> Result<wb::ChangeSet, String> {
    ensure_asset_writable(&asset, "批量编辑")?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let mut outcomes: Vec<(String, bool, Option<String>)> = Vec::new();
    for row in &changeset.rows {
        let key = row.key();
        let sql = match wb::preview_change_sql(asset.kind.as_str(), schema.as_deref(), &table, row)
        {
            Ok(sql) => sql,
            Err(e) => {
                outcomes.push((key, false, Some(friendly(e))));
                continue;
            }
        };
        match driver.execute(&params, &sql).await {
            Ok(results) => {
                let affected: u64 = results.iter().map(|r| r.affected).sum();
                if affected == 0 {
                    outcomes.push((
                        key,
                        false,
                        Some("冲突：该行已被他人修改或删除，旧值不匹配".into()),
                    ));
                } else {
                    outcomes.push((key, true, None));
                }
            }
            Err(e) => outcomes.push((key, false, Some(friendly(e)))),
        }
    }
    let mut changeset = changeset;
    changeset.apply_outcomes(&outcomes);
    Ok(changeset)
}

