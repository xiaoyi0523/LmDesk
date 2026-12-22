//! CSV / SQL / 文档（JSON/NDJSON/CSV）导入。

use super::*;

// ---------------------------------------------------------------------------
// 导入
// ---------------------------------------------------------------------------

/// CSV 导入单行错误。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CsvImportError {
    /// 文件中的记录行号（1 起，含表头行；内嵌换行字段按一条记录计）。
    pub row: usize,
    pub error: String,
}

/// CSV 导入报告（errors 最多保留 50 条，failed 为真实失败总数）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportCsvReport {
    pub inserted: u64,
    pub failed: u64,
    pub errors: Vec<CsvImportError>,
}

/// SQL 导入单条错误。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlImportError {
    /// 语句序号（1 起）。
    pub index: usize,
    /// 语句摘要（截断到 200 字符）。
    pub sql: String,
    pub error: String,
}

/// SQL 导入报告（errors 最多保留 50 条）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportSqlReport {
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub errors: Vec<SqlImportError>,
}

/// 无 SQL 语义的种类不做 INSERT/SQL 导入，提前明确报错，
/// 而不是逐行收集一堆驱动层错误。
pub(crate) fn ensure_import_supported(kind: &str) -> Result<()> {
    // Mongo/ES/Redis 走原生通道（mongosh/REST/命令脚本与文档导入），
    // 其余已知种类走 SQL；未知种类明确报错。
    match canonical_kind(kind) {
        Some(_) => Ok(()),
        None => Err(DbError::Unsupported(format!(
            "{} 不支持导入",
            display_kind(kind)
        ))),
    }
}

/// CSV 导入一张表。
///
/// - `has_header` 时首行作列名映射；否则先 `table_page(1, 1)` 取表列名，
///   CSV 每行按列序对应。
/// - 值按 [`infer_csv_field`] 推断（带引号为字符串，无引号空/NULL→NULL、
///   数字、布尔，前导零保持字符串）。
/// - 每批 200 行一条多行 INSERT；整批失败降级逐行执行，
///   成功行照常入库，失败行收集 `{row, error}`（上限 50 条）。
/// - 字段数与列数不一致的行直接记失败，不中断其余行。
pub async fn import_csv(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    content: &str,
    has_header: bool,
) -> Result<ImportCsvReport> {
    ensure_import_supported(driver.kind())?;
    if matches!(
        canonical_kind(driver.kind()),
        Some("mongo" | "elasticsearch" | "redis")
    ) {
        return import_csv_documents(driver, params, schema, table, content, has_header).await;
    }
    let records = parse_csv_records(content);
    if records.is_empty() {
        return Err(DbError::Other("CSV 内容为空，没有可导入的数据".to_string()));
    }
    let (columns, data_start) = if has_header {
        let header: Vec<String> = records[0]
            .iter()
            .map(|f| f.value.trim().to_string())
            .collect();
        if header.iter().any(|c| c.is_empty()) {
            return Err(DbError::Other("CSV 表头含空列名，无法映射".to_string()));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = header.iter().find(|c| !seen.insert((*c).clone())) {
            return Err(DbError::Other(format!("CSV 表头列名重复: {dup}")));
        }
        (header, 1)
    } else {
        let page = driver.table_page(params, schema, table, 1, 1).await?;
        if page.columns.is_empty() {
            return Err(DbError::Query(format!(
                "未取到表 {table} 的列名（表可能不存在），无表头导入无法映射"
            )));
        }
        (page.columns, 0)
    };

    let mut report = ImportCsvReport::default();
    // 待插入行：(文件行号, 推断后的值)
    let mut pending: Vec<(usize, Vec<Value>)> = Vec::new();
    for (idx, record) in records.iter().enumerate().skip(data_start) {
        let row_number = idx + 1;
        if record.len() != columns.len() {
            report.failed += 1;
            if report.errors.len() < MAX_REPORT_ERRORS {
                report.errors.push(CsvImportError {
                    row: row_number,
                    error: format!(
                        "字段数 {} 与列数 {} 不一致",
                        record.len(),
                        columns.len()
                    ),
                });
            }
            continue;
        }
        pending.push((
            row_number,
            record.iter().map(infer_csv_field).collect(),
        ));
    }

    // Cassandra：prepared 批量（只 prepare 一次），失败降级逐行普通 INSERT
    if canonical_kind(driver.kind()) == Some("cassandra") {
        if let Ok(mut session) = driver.open_session(params).await {
            let placeholders = vec!["?"; columns.len()].join(", ");
            let qualified = crate::qualified_table_name(
                "cassandra",
                schema.or(params.database.as_deref()),
                None,
                table,
            )?;
            let cql = format!(
                "INSERT INTO {qualified} ({}) VALUES ({placeholders})",
                columns
                    .iter()
                    .map(|c| crate::quote_ident(c, crate::quote_style_for("cassandra")))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            for batch in pending.chunks(CSV_IMPORT_BATCH) {
                let rows: Vec<Vec<Value>> =
                    batch.iter().map(|(_, values)| values.clone()).collect();
                match session.execute_prepared_batch(&cql, rows).await {
                    Ok(done) => report.inserted += done,
                    Err(_) => {
                        for (row_number, values) in batch {
                            let single = build_insert(
                                driver.kind(),
                                schema,
                                table,
                                &columns,
                                std::slice::from_ref(values),
                            );
                            match session.execute(&single).await {
                                Ok(_) => report.inserted += 1,
                                Err(e) => {
                                    report.failed += 1;
                                    if report.errors.len() < MAX_REPORT_ERRORS {
                                        report.errors.push(CsvImportError {
                                            row: *row_number,
                                            error: e.to_string(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let _ = session.close().await;
            return Ok(report);
        }
    }

    for batch in pending.chunks(CSV_IMPORT_BATCH) {
        let rows: Vec<Vec<Value>> = batch.iter().map(|(_, values)| values.clone()).collect();
        let sql = build_insert(driver.kind(), schema, table, &columns, &rows);
        match driver.execute(params, &sql).await {
            Ok(_) => report.inserted += batch.len() as u64,
            Err(_) => {
                // 整批失败降级逐行：能进的行进，坏行单独收集
                for (row_number, values) in batch {
                    let single = build_insert(
                        driver.kind(),
                        schema,
                        table,
                        &columns,
                        std::slice::from_ref(values),
                    );
                    match driver.execute(params, &single).await {
                        Ok(_) => report.inserted += 1,
                        Err(e) => {
                            report.failed += 1;
                            if report.errors.len() < MAX_REPORT_ERRORS {
                                report.errors.push(CsvImportError {
                                    row: *row_number,
                                    error: e.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(report)
}

pub(crate) fn sql_summary(statement: &str) -> String {
    let flat: String = statement
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() > 200 {
        let truncated: String = flat.chars().take(200).collect();
        format!("{truncated}…")
    } else {
        flat
    }
}

/// 文档导入单条错误（Mongo JSON/CSV 导入）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentImportError {
    /// 文档序号（1 起；CSV 时为文件记录行号，含表头）。
    pub index: usize,
    pub error: String,
}

/// 文档导入报告（errors 最多保留 50 条，failed 为真实失败总数）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentImportReport {
    pub inserted: u64,
    pub failed: u64,
    pub errors: Vec<DocumentImportError>,
}

impl DocumentImportReport {
    pub fn push_error(&mut self, index: usize, error: String) {
        self.failed += 1;
        if self.errors.len() < MAX_REPORT_ERRORS {
            self.errors.push(DocumentImportError { index, error });
        }
    }
}

/// 解析 JSON 文档导入内容为文档对象列表，支持三种形状：
/// JSON 数组（`[{...}, {...}]`，本工具 JSON 导出的形状）、
/// NDJSON（每行一个对象，mongoexport 默认形状）、单个对象。
/// Extended JSON（`$oid`/`$date`/`$numberLong` 等）原样保留，
/// 由 mongo 驱动落库时转换。非对象元素整批报错并指出序号。
pub fn parse_json_documents(content: &str) -> Result<Vec<Value>> {
    let trimmed = content.trim().strip_prefix('\u{feff}').unwrap_or(content.trim());
    if trimmed.is_empty() {
        return Err(DbError::Other("JSON 内容为空，没有可导入的文档".to_string()));
    }
    let check_objects = |docs: Vec<Value>| -> Result<Vec<Value>> {
        for (i, doc) in docs.iter().enumerate() {
            if !doc.is_object() {
                return Err(DbError::Other(format!(
                    "第 {} 个元素不是 JSON 对象，无法作为文档导入",
                    i + 1
                )));
            }
        }
        if docs.is_empty() {
            return Err(DbError::Other("JSON 数组为空，没有可导入的文档".to_string()));
        }
        Ok(docs)
    };
    if trimmed.starts_with('[') {
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|e| DbError::Other(format!("JSON 解析失败: {e}")))?;
        return check_objects(value.as_array().cloned().unwrap_or_default());
    }
    // 单个对象（可跨行美化）优先整体解析
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return check_objects(vec![value]);
    }
    // NDJSON：逐行解析，空行跳过，坏行指出行号
    let mut docs = Vec::new();
    for (i, line) in trimmed.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|e| {
            DbError::Other(format!(
                "JSON 解析失败（第 {} 行，既不是单个对象也不是 NDJSON）: {e}",
                i + 1
            ))
        })?;
        docs.push(value);
    }
    check_objects(docs)
}

/// CSV 转文档对象列表（Mongo CSV 导入）：`has_header` 时首行作
/// 字段名，否则字段名为 `field_1`、`field_2`…。值推断与表 CSV
/// 导入一致（带引号字符串、无引号空/NULL→null、数字、布尔）。
/// 字段数不一致的行收集为错误（行号含表头），不中断其余行；
/// 返回 (文档列表, 行错误列表)，文档与原行号的对应由调用方
/// 按顺序 + 错误行号推导时可能错位，故同时返回行号列表。
pub fn csv_to_documents(
    content: &str,
    has_header: bool,
) -> Result<(Vec<(usize, Value)>, Vec<DocumentImportError>)> {
    let records = parse_csv_records(content);
    if records.is_empty() {
        return Err(DbError::Other("CSV 内容为空，没有可导入的数据".to_string()));
    }
    let (columns, data_start) = if has_header {
        let header: Vec<String> = records[0]
            .iter()
            .map(|f| f.value.trim().to_string())
            .collect();
        if header.iter().any(|c| c.is_empty()) {
            return Err(DbError::Other("CSV 表头含空列名，无法映射".to_string()));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = header.iter().find(|c| !seen.insert((*c).clone())) {
            return Err(DbError::Other(format!("CSV 表头列名重复: {dup}")));
        }
        (header, 1)
    } else {
        let width = records[0].len();
        (
            (1..=width).map(|i| format!("field_{i}")).collect(),
            0,
        )
    };
    let mut docs = Vec::new();
    let mut errors = Vec::new();
    for (idx, record) in records.iter().enumerate().skip(data_start) {
        let row_number = idx + 1;
        if record.len() != columns.len() {
            errors.push(DocumentImportError {
                index: row_number,
                error: format!(
                    "字段数 {} 与列数 {} 不一致",
                    record.len(),
                    columns.len()
                ),
            });
            continue;
        }
        let mut map = serde_json::Map::with_capacity(columns.len());
        for (column, field) in columns.iter().zip(record.iter()) {
            map.insert(column.clone(), infer_csv_field(field));
        }
        docs.push((row_number, Value::Object(map)));
    }
    Ok((docs, errors))
}

/// SQL 文件导入：固定会话逐条执行（事务/临时表/会话设置落在同一
/// 连接），单条失败收集错误不中断后续语句，进度逐条回调。
/// 会话打不开时退回逐条 driver.execute。
pub async fn import_sql(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    content: &str,
    progress: &mut (dyn FnMut(usize, usize) + Send),
) -> Result<ImportSqlReport> {
    ensure_import_supported(driver.kind())?;
    if matches!(
        canonical_kind(driver.kind()),
        Some("mongo" | "elasticsearch" | "redis")
    ) {
        // 原生脚本整段交驱动切分执行（mongosh/REST 块/Redis 命令行），
        // 结果集个数即成功语句数，失败整段报告
        progress(0, 1);
        let mut report = ImportSqlReport::default();
        match driver.execute(params, content).await {
            Ok(results) => {
                report.total = results.len() as u64;
                report.succeeded = results.len() as u64;
            }
            Err(e) => {
                report.total = 1;
                report.failed = 1;
                report.errors.push(SqlImportError {
                    index: 1,
                    sql: sql_summary(content),
                    error: e.to_string(),
                });
            }
        }
        progress(1, 1);
        return Ok(report);
    }
    let statements = split_sql_statements(content);
    let total = statements.len();
    let mut report = ImportSqlReport {
        total: total as u64,
        ..Default::default()
    };
    if statements.is_empty() {
        progress(0, 0);
        return Ok(report);
    }
    progress(0, total);
    let mut session = driver.open_session(params).await.ok();
    for (i, stmt) in statements.iter().enumerate() {
        let outcome = match session.as_mut() {
            Some(session) => session.execute(stmt).await,
            None => driver.execute(params, stmt).await,
        };
        match outcome {
            Ok(_) => report.succeeded += 1,
            Err(e) => {
                report.failed += 1;
                if report.errors.len() < MAX_REPORT_ERRORS {
                    report.errors.push(SqlImportError {
                        index: i + 1,
                        sql: sql_summary(stmt),
                        error: e.to_string(),
                    });
                }
            }
        }
        progress(i + 1, total);
    }
    if let Some(session) = session.as_mut() {
        let _ = session.close().await;
    }
    Ok(report)
}
