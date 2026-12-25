use super::*;

/// 统计列文本单元格（空串/NULL -> None）。
fn stats_text(row: &MySqlRow, idx: usize) -> Option<String> {
    let v = text_cell(row, idx);
    if v.trim().is_empty() {
        None
    } else {
        Some(v)
    }
}

/// 自 base 起连续 8 列组装表统计（TABLE_ROWS/DATA_LENGTH/INDEX_LENGTH/
/// AUTO_INCREMENT/ENGINE/TABLE_COLLATION/UPDATE_TIME/CREATE_TIME）。
/// Doris/StarRocks 查不到的列由查询回退路径留空，不伪造。
fn stats_from_row(row: &MySqlRow, base: usize) -> Option<TableStats> {
    TableStats::from_text_cells(
        stats_text(row, base).as_deref(),
        stats_text(row, base + 1).as_deref(),
        stats_text(row, base + 2).as_deref(),
        stats_text(row, base + 3).as_deref(),
        stats_text(row, base + 4),
        stats_text(row, base + 5),
        stats_text(row, base + 6),
        stats_text(row, base + 7),
    )
}

/// 带统计列的 information_schema.TABLES 列清单（prefix 为表别名前缀）。
fn stats_columns(prefix: &str) -> String {
    [
        "TABLE_ROWS",
        "DATA_LENGTH",
        "INDEX_LENGTH",
        "AUTO_INCREMENT",
        "ENGINE",
        "TABLE_COLLATION",
        "UPDATE_TIME",
        "CREATE_TIME",
    ]
    .iter()
    .map(|c| format!("CAST({prefix}{c} AS CHAR)"))
    .collect::<Vec<_>>()
    .join(", ")
}


/// P01/P02 元信息：列名 + 键列（COLUMN_KEY='PRI'）。Doris/StarRocks
/// 的 key 列在 duplicate 模型下不保证唯一，keyset 续读会漏行，
/// 故 keyset_safe=false：只稳定排序，扫描走 OFFSET 无计数。
async fn fetch_table_meta<C: MysqlCompatConfig>(
    conn: &mut PoolConnection<MySql>,
    schema: &str,
    table: &str,
) -> Result<TableMeta> {
    let rows = fetch_all(
        conn,
        &format!(
            "SELECT COLUMN_NAME, COLUMN_KEY FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
            string_literal(schema),
            string_literal(table)
        ),
    )
    .await?;
    let mut columns = Vec::new();
    let mut key_columns = Vec::new();
    for row in &rows {
        let name = text_cell(row, 0);
        if text_cell(row, 1) == "PRI" {
            key_columns.push(name.clone());
        }
        columns.push(name);
    }
    Ok(TableMeta {
        columns,
        key_columns,
        keyset_safe: false,
    })
}

async fn table_meta<C: MysqlCompatConfig>(
    p: &ConnectionParams,
    conn: &mut PoolConnection<MySql>,
    schema: &str,
    table: &str,
) -> Result<TableMeta> {
    if let Some(meta) = cached_table_meta(C::KIND, p, Some(schema), table) {
        return Ok(meta);
    }
    let meta = fetch_table_meta::<C>(conn, schema, table).await?;
    store_table_meta(C::KIND, p, Some(schema), table, meta.clone());
    Ok(meta)
}

fn resolve_schema<'a>(p: &'a ConnectionParams, schema: Option<&'a str>) -> Result<&'a str> {
    let schema = schema
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .ok_or_else(|| DbError::Query("未指定数据库（schema）".to_string()))?;
    validate_ident(schema)?;
    Ok(schema)
}

#[async_trait]
impl<C: MysqlCompatConfig> DbDriver for MysqlCompatDriver<C> {
    fn kind(&self) -> &'static str {
        C::KIND
    }

    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        let mut conn = connect::<C>(p).await?;
        fetch_all(&mut conn, "SELECT 1").await.map_err(|e| match e {
            DbError::Query(msg) => DbError::Connection(msg),
            other => other,
        })?;
        Ok(())
    }

    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let system_schemas = C::SYSTEM_SCHEMAS;
        let mut conn = connect::<C>(p).await?;
        let schemas = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA \
                 WHERE SCHEMA_NAME NOT IN {system_schemas} ORDER BY SCHEMA_NAME"
            ),
        )
        .await?;
        // 统计列优先；个别版本 information_schema 缺列时回退基础列，
        // 表清单不能因统计查不到而整页失败（缺失如实留空）。
        let tables_full = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(TABLE_TYPE AS CHAR), {} \
                 FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA NOT IN {system_schemas} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME",
                stats_columns("")
            ),
        )
        .await;
        let (tables, tables_have_stats) = match tables_full {
            Ok(rows) => (rows, true),
            Err(_) => (
                fetch_all(
                    &mut conn,
                    &format!(
                        "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(TABLE_TYPE AS CHAR) FROM information_schema.TABLES \
                         WHERE TABLE_SCHEMA NOT IN {system_schemas} \
                         ORDER BY TABLE_SCHEMA, TABLE_NAME"
                    ),
                )
                .await?,
                false,
            ),
        };
        let columns = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA NOT IN {system_schemas} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
            ),
        )
        .await?;

        // schema -> table -> (kind, columns, stats)
        let mut tree: BTreeMap<String, BTreeMap<String, (String, Vec<String>, Option<TableStats>)>> =
            BTreeMap::new();
        for row in &schemas {
            tree.entry(text_cell(row, 0)).or_default();
        }
        for row in &tables {
            let kind = if text_cell(row, 2).eq_ignore_ascii_case("VIEW") {
                "view"
            } else {
                "table"
            };
            let stats = if tables_have_stats {
                stats_from_row(row, 3)
            } else {
                None
            };
            tree.entry(text_cell(row, 0))
                .or_default()
                .entry(text_cell(row, 1))
                .or_insert_with(|| (kind.to_string(), Vec::new(), stats));
        }
        for row in &columns {
            if let Some(entry) = tree
                .get_mut(&text_cell(row, 0))
                .and_then(|t| t.get_mut(&text_cell(row, 1)))
            {
                entry.1.push(text_cell(row, 2));
            }
        }

        Ok(tree
            .into_iter()
            .map(|(schema, tables)| {
                TreeNode::new(schema, "database").with_children(
                    tables
                        .into_iter()
                        .map(|(table, (kind, cols, stats))| {
                            TreeNode::new(table, kind).with_stats(stats).with_children(
                                cols.into_iter()
                                    .map(|c| TreeNode::new(c, "column"))
                                    .collect(),
                            )
                        })
                        .collect(),
                )
            })
            .collect())
    }

    async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let mut conn = connect::<C>(p).await?;
        let rows = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA \
                 WHERE SCHEMA_NAME NOT IN {} ORDER BY SCHEMA_NAME",
                C::SYSTEM_SCHEMAS
            ),
        )
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let mut node = TreeNode::new(text_cell(r, 0), "database");
                node.has_children = true;
                node
            })
            .collect())
    }

    async fn list_tables(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        _schema: Option<&str>,
    ) -> Result<Vec<TreeNode>> {
        let database = database
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
        validate_ident(database)?;
        let mut conn = connect::<C>(p).await?;
        // information_schema 分页语义：只查该库表与列数聚合，不拉列名。
        // 统计/注释列优先，缺列版本回退基础列（统计如实留空）。
        let base_sql = format!(
            "SELECT CAST(t.TABLE_NAME AS CHAR), CAST(t.TABLE_TYPE AS CHAR), \
                    (SELECT COUNT(*) FROM information_schema.COLUMNS c \
                     WHERE c.TABLE_SCHEMA = t.TABLE_SCHEMA \
                       AND c.TABLE_NAME = t.TABLE_NAME){{extra}} \
             FROM information_schema.TABLES t \
             WHERE t.TABLE_SCHEMA = {} ORDER BY t.TABLE_NAME",
            string_literal(database)
        );
        let full_sql = base_sql.replace(
            "{extra}",
            &format!(", CAST(t.TABLE_COMMENT AS CHAR), {}", stats_columns("t.")),
        );
        let (rows, have_stats) = match fetch_all(&mut conn, &full_sql).await {
            Ok(rows) => (rows, true),
            Err(_) => (fetch_all(&mut conn, &base_sql.replace("{extra}", "")).await?, false),
        };
        Ok(rows
            .iter()
            .map(|r| {
                let kind = if text_cell(r, 1).eq_ignore_ascii_case("VIEW") {
                    "view"
                } else {
                    "table"
                };
                let mut node = TreeNode::new(text_cell(r, 0), kind);
                node.has_children = true;
                node.column_count = r.try_get::<Option<i64>, _>(2).ok().flatten().map(|v| v as u64);
                if have_stats {
                    node.comment = stats_text(r, 3);
                    node.stats = stats_from_row(r, 4);
                }
                node
            })
            .collect())
    }

    async fn list_columns(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        _schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<TreeNode>> {
        let database = database
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
        validate_ident(database)?;
        validate_ident(table)?;
        let mut conn = connect::<C>(p).await?;
        let rows = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR) \
                 FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} \
                 ORDER BY ORDINAL_POSITION",
                string_literal(database),
                string_literal(table)
            ),
        )
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let mut node = TreeNode::new(text_cell(r, 0), "column");
                let ty = text_cell(r, 1);
                if !ty.is_empty() {
                    node.comment = Some(ty);
                }
                node
            })
            .collect())
    }

    async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
        super::session::open::<C>(p).await
    }

    async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
        super::session::cancel::<C>(p, server_id).await
    }

    async fn execute_limited(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        let mut conn = connect::<C>(p).await?;
        super::session::execute_limited_on(&mut conn, p, sql, limit).await
    }

    async fn table_page(
        &self,
        p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage> {
        validate_ident(table)?;
        let schema = resolve_schema(p, schema)?;
        let (page, page_size) = normalize_page(page, page_size);
        let qualified = qualified_name(Some(schema), table, IdentQuote::Backtick);
        let mut conn = connect::<C>(p).await?;
        // P01：列元信息与总数走缓存，翻页只剩数据查询；
        // 总数命中缓存标注 total_cached，刷新失效重查
        let meta = table_meta::<C>(p, &mut conn, schema, table).await?;
        let (total, total_cached) = match cached_table_total(C::KIND, p, Some(schema), table) {
            Some(total) => (total, true),
            None => {
                let count_rows =
                    fetch_all(&mut conn, &format!("SELECT COUNT(*) FROM {qualified}")).await?;
                let total: i64 = count_rows
                    .first()
                    .and_then(|r| r.try_get::<Option<i64>, _>(0).ok().flatten())
                    .unwrap_or(0);
                store_table_total(C::KIND, p, Some(schema), table, total);
                (total, false)
            }
        };
        let order = stable_order_sql(&meta.key_columns, IdentQuote::Backtick);
        // LIMIT/OFFSET 只内联归一化后的整数，无注入面
        let rows = fetch_all(
            &mut conn,
            &format!(
                "SELECT * FROM {qualified}{order} LIMIT {page_size} OFFSET {}",
                page_offset(page, page_size)
            ),
        )
        .await?;
        let result = rows_to_result(&rows);
        let columns = if meta.columns.is_empty() {
            result.columns
        } else {
            meta.columns
        };
        let mut page_result = TablePage::new(columns, result.rows, total);
        page_result.total_cached = total_cached;
        Ok(page_result)
    }

    async fn table_scan(
        &self,
        p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<ScanBatch> {
        validate_ident(table)?;
        let schema = resolve_schema(p, schema)?;
        let limit = limit.clamp(1, lm_db::MAX_PAGE_SIZE);
        let qualified = qualified_name(Some(schema), table, IdentQuote::Backtick);
        let mut conn = connect::<C>(p).await?;
        // P02：扫描无 COUNT；键列不保证唯一，OFFSET + 稳定排序续读
        let meta = table_meta::<C>(p, &mut conn, schema, table).await?;
        let offset = cursor
            .and_then(ScanCursor::decode)
            .map(|c| c.offset)
            .unwrap_or(0);
        let order = stable_order_sql(&meta.key_columns, IdentQuote::Backtick);
        let rows = fetch_all(
            &mut conn,
            &format!("SELECT * FROM {qualified}{order} LIMIT {limit} OFFSET {offset}"),
        )
        .await?;
        let result = rows_to_result(&rows);
        let columns = if meta.columns.is_empty() {
            result.columns
        } else {
            meta.columns
        };
        let next_cursor = next_scan_cursor(&[], &columns, &result.rows, offset, limit);
        Ok(ScanBatch {
            columns,
            rows: result.rows,
            next_cursor,
        })
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut conn = connect::<C>(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        // R02：批次中途报错且事务未提交时同连接先 ROLLBACK 再归还池连接
        let mut tx_open = false;
        let mut failure = None;
        for stmt in &statements {
            let step = if is_read_query(stmt) {
                fetch_all(&mut conn, stmt).await.map(|rows| rows_to_result(&rows))
            } else {
                conn.execute(sqlx::raw_sql(stmt))
                    .await
                    .map(|done| QueryResult::affected(done.rows_affected()))
                    .map_err(query_err)
            };
            match step {
                Ok(result) => {
                    tx_open = lm_db::tx_open_after(tx_open, stmt);
                    results.push(result);
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failure {
            if tx_open {
                let _ = conn.execute(sqlx::raw_sql("ROLLBACK")).await;
            }
            return Err(e);
        }
        Ok(results)
    }
}

#[cfg(test)]
pub(crate) struct TestDoris;
#[cfg(test)]
impl MysqlCompatConfig for TestDoris {
    const NAME: &'static str = "Doris";
    const KIND: &'static str = "doris";
    const SYSTEM_SCHEMAS: &'static str = "('information_schema', 'mysql', '__internal_schema')";
    fn pool_cache() -> &'static ConnCache<Pool<MySql>> {
        static CACHE: std::sync::LazyLock<ConnCache<Pool<MySql>>> =
            std::sync::LazyLock::new(|| ConnCache::new(16));
        &CACHE
    }
}
#[cfg(test)]
pub(crate) struct TestStarrocks;
#[cfg(test)]
impl MysqlCompatConfig for TestStarrocks {
    const NAME: &'static str = "StarRocks";
    const KIND: &'static str = "starrocks";
    const SYSTEM_SCHEMAS: &'static str = "('information_schema', '_statistics_')";
    fn pool_cache() -> &'static ConnCache<Pool<MySql>> {
        static CACHE: std::sync::LazyLock<ConnCache<Pool<MySql>>> =
            std::sync::LazyLock::new(|| ConnCache::new(16));
        &CACHE
    }
}

