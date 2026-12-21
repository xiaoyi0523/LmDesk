use crate::*;

// ---- 数据导入导出（lm_db::transfer） ----
#[derive(Serialize)]
pub(crate) struct DbExportReport {
    pub(crate) rows: u64,
    pub(crate) bytes: u64,
    pub(crate) path: String,
}
#[derive(Serialize)]
pub(crate) struct DbDdlExportReport {
    pub(crate) tables: u64,
    pub(crate) bytes: u64,
    pub(crate) path: String,
}
#[derive(Clone, Serialize)]
pub(crate) struct DbImportProgress {
    pub(crate) done: usize,
    pub(crate) total: usize,
}

/// B10: 先写同目录临时文件，成功后再替换目标，失败不毁掉已有文件。
pub(crate) struct ExportTemp {
    pub(crate) final_path: String,
    pub(crate) temp_path: String,
}

pub(crate) fn export_temp_path(final_path: &str) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{final_path}.lmdesk-tmp-{stamp}")
}

/// 创建导出临时文件（BufWriter 包裹）；失败给带路径的友好错误。
pub(crate) fn create_export_writer(path: &str) -> Result<(ExportTemp, std::io::BufWriter<std::fs::File>), String> {
    let temp_path = export_temp_path(path);
    let file = std::fs::File::create(&temp_path)
        .map_err(|e| friendly(format!("无法创建导出临时文件 {temp_path}: {e}")))?;
    Ok((
        ExportTemp {
            final_path: path.to_string(),
            temp_path,
        },
        std::io::BufWriter::new(file),
    ))
}

/// 刷盘、原子替换到最终路径，并取字节数。失败时清理临时文件、保留旧文件。
pub(crate) fn finish_export_writer(
    writer: std::io::BufWriter<std::fs::File>,
    tmp: ExportTemp,
) -> Result<u64, String> {
    use std::io::Write;
    let mut writer = writer;
    if let Err(e) = writer.flush() {
        drop(writer);
        let _ = std::fs::remove_file(&tmp.temp_path);
        return Err(friendly(format!("写入导出文件 {} 失败: {e}", tmp.final_path)));
    }
    drop(writer);
    let bytes = match std::fs::metadata(&tmp.temp_path).map(|m| m.len()) {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp.temp_path);
            return Err(friendly(format!("读取导出临时文件 {} 信息失败: {e}", tmp.temp_path)));
        }
    };
    // 先尝试 rename；跨卷失败则 copy+remove
    if let Err(e) = std::fs::rename(&tmp.temp_path, &tmp.final_path) {
        if let Err(e2) = std::fs::copy(&tmp.temp_path, &tmp.final_path) {
            let _ = std::fs::remove_file(&tmp.temp_path);
            return Err(friendly(format!(
                "无法落盘导出文件 {}（rename: {e}; copy: {e2}）",
                tmp.final_path
            )));
        }
        let _ = std::fs::remove_file(&tmp.temp_path);
    }
    Ok(bytes)
}

/// 导出失败时只删临时文件，不动最终路径上的旧文件。
pub(crate) fn abort_export_writer(writer: std::io::BufWriter<std::fs::File>, tmp: ExportTemp) {
    drop(writer);
    let _ = std::fs::remove_file(&tmp.temp_path);
}

/// 读导入文件并按编码解码为文本：`encoding` 为空/auto 时自动
/// 检测（BOM/UTF-8/GBK），也可显式选 GBK/GB18030/Big5/
/// Shift_JIS/UTF-16 等（见 lm_db::transfer::decode_import_bytes）。
pub(crate) fn read_import_file(path: &str, encoding: Option<&str>) -> Result<String, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| friendly(format!("无法读取导入文件 {path}: {e}")))?;
    lm_db::transfer::decode_import_bytes(&bytes, encoding)
        .map_err(|e| format!("导入文件 {path}: {e}"))
}

#[tauri::command]
pub(crate) async fn db_export_table(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    format: String,
    path: String,
) -> Result<DbExportReport, String> {
    let format = lm_db::transfer::ExportFormat::parse(&format).map_err(friendly)?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let (tmp, mut writer) = create_export_writer(&path)?;
    let rows = match lm_db::transfer::export_table(
        driver.as_ref(),
        &params,
        schema.as_deref(),
        &table,
        format,
        &mut writer,
    )
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            abort_export_writer(writer, tmp);
            return Err(friendly(e));
        }
    };
    let bytes = finish_export_writer(writer, tmp)?;
    Ok(DbExportReport { rows, bytes, path })
}

#[tauri::command]
pub(crate) async fn db_export_query(
    state: State<'_, AppState>,
    asset: Asset,
    sql: String,
    format: String,
    path: String,
) -> Result<DbExportReport, String> {
    let format = lm_db::transfer::ExportFormat::parse(&format).map_err(friendly)?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let (tmp, mut writer) = create_export_writer(&path)?;
    let rows = match lm_db::transfer::export_query(
        driver.as_ref(),
        &params,
        &sql,
        format,
        &mut writer,
    )
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            abort_export_writer(writer, tmp);
            return Err(friendly(e));
        }
    };
    let bytes = finish_export_writer(writer, tmp)?;
    Ok(DbExportReport { rows, bytes, path })
}

#[tauri::command]
pub(crate) async fn db_export_ddl(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: Option<String>,
    path: String,
) -> Result<DbDdlExportReport, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let (tmp, mut writer) = create_export_writer(&path)?;
    let tables = match lm_db::transfer::export_ddl(
        driver.as_ref(),
        &params,
        schema.as_deref(),
        table.as_deref(),
        &mut writer,
    )
    .await
    {
        Ok(tables) => tables,
        Err(e) => {
            abort_export_writer(writer, tmp);
            return Err(friendly(e));
        }
    };
    let bytes = finish_export_writer(writer, tmp)?;
    Ok(DbDdlExportReport {
        tables,
        bytes,
        path,
    })
}

#[tauri::command]
pub(crate) async fn db_import_csv(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    path: String,
    has_header: bool,
    encoding: Option<String>,
) -> Result<lm_db::transfer::ImportCsvReport, String> {
    ensure_asset_writable(&asset, "CSV 导入")?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let content = read_import_file(&path, encoding.as_deref())?;
    lm_db::transfer::import_csv(
        driver.as_ref(),
        &params,
        schema.as_deref(),
        &table,
        &content,
        has_header,
    )
    .await
    .map_err(friendly)
}

#[tauri::command]
pub(crate) async fn db_import_sql(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    asset: Asset,
    path: String,
    encoding: Option<String>,
) -> Result<lm_db::transfer::ImportSqlReport, String> {
    ensure_asset_writable(&asset, "SQL 导入")?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let content = read_import_file(&path, encoding.as_deref())?;
    lm_db::transfer::import_sql(driver.as_ref(), &params, &content, &mut |done, total| {
        let _ = app.emit("db-import-progress", DbImportProgress { done, total });
    })
    .await
    .map_err(friendly)
}

/// Mongo 文档导入：JSON（数组/NDJSON/单对象，含 Extended JSON）
/// 或 CSV 到集合。`schema` 为数据库名，空时用连接的 database。
#[tauri::command]
pub(crate) async fn db_import_documents(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    path: String,
    format: String,
    has_header: bool,
    encoding: Option<String>,
) -> Result<lm_db::transfer::DocumentImportReport, String> {
    ensure_asset_writable(&asset, "文档导入")?;
    if asset.kind != AssetKind::Mongo {
        return Err(format!(
            "{} 不是 MongoDB 连接，文档导入仅支持 MongoDB（关系型请用 CSV/SQL 导入）",
            asset.kind.as_str()
        ));
    }
    let params = resolve_db_params(state.inner(), &asset).await?;
    let database = schema
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            params
                .database
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| "未指定数据库：schema 与连接 database 均为空".to_string())?;
    let content = read_import_file(&path, encoding.as_deref())?;
    let (docs, mut report) = match format.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "json" | "ndjson" => {
            let docs = lm_db::transfer::parse_json_documents(&content).map_err(friendly)?;
            (
                docs.into_iter().enumerate().map(|(i, doc)| (i + 1, doc)).collect::<Vec<_>>(),
                lm_db::transfer::DocumentImportReport::default(),
            )
        }
        "csv" => {
            let (docs, errors) =
                lm_db::transfer::csv_to_documents(&content, has_header).map_err(friendly)?;
            let mut report = lm_db::transfer::DocumentImportReport::default();
            for error in errors {
                report.push_error(error.index, error.error);
            }
            (docs, report)
        }
        other => {
            return Err(format!(
                "不支持的文档导入格式: {other}（可选 json / ndjson / csv）"
            ))
        }
    };
    let inserted = lm_driver_mongo::MongoDriver
        .import_documents(&params, &database, &table, docs)
        .await
        .map_err(friendly)?;
    report.inserted += inserted.inserted;
    report.failed += inserted.failed;
    for error in inserted.errors {
        if report.errors.len() < 50 {
            report.errors.push(error);
        }
    }
    report.errors.sort_by_key(|e| e.index);
    Ok(report)
}


