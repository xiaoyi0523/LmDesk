use super::*;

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
        let tables = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(TABLE_TYPE AS CHAR) FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA NOT IN {system_schemas} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME"
            ),
        )
        .await?;
        let columns = fetch_all(
            &mut conn,
            &format!(
                "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA NOT IN {system_schemas} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
            ),
        )
        .await?;

        // schema -> table -> (kind, columns)
        let mut tree: BTreeMap<String, BTreeMap<String, (String, Vec<String>)>> = BTreeMap::new();
        for row in &schemas {
            tree.entry(text_cell(row, 0)).or_default();
        }
        for row in &tables {
            let kind = if text_cell(row, 2).eq_ignore_ascii_case("VIEW") {
                "view"
            } else {
                "table"
            };
            tree.entry(text_cell(row, 0))
                .or_default()
                .entry(text_cell(row, 1))
                .or_insert_with(|| (kind.to_string(), Vec::new()));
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
                        .map(|(table, (kind, cols))| {
                            TreeNode::new(table, kind).with_children(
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

    async fn table_page(
        &self,
        p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage> {
        validate_ident(table)?;
        let schema = schema
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .ok_or_else(|| DbError::Query("未指定数据库（schema）".to_string()))?;
        validate_ident(schema)?;
        let (page, page_size) = normalize_page(page, page_size);
        let qualified = qualified_name(Some(schema), table, IdentQuote::Backtick);
        let mut conn = connect::<C>(p).await?;

        let count_rows = fetch_all(&mut conn, &format!("SELECT COUNT(*) FROM {qualified}")).await?;
        let total: i64 = count_rows
            .first()
            .and_then(|r| r.try_get::<Option<i64>, _>(0).ok().flatten())
            .unwrap_or(0);

        // 列名从 information_schema 取，空页时也能返回完整列名
        let col_rows = fetch_all(
            &mut conn,
            &format!(
                "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
                string_literal(schema),
                string_literal(table)
            ),
        )
        .await?;
        let mut columns: Vec<String> = col_rows.iter().map(|r| text_cell(r, 0)).collect();

        // LIMIT/OFFSET 只内联归一化后的整数，无注入面
        let rows = fetch_all(
            &mut conn,
            &format!(
                "SELECT * FROM {qualified} LIMIT {page_size} OFFSET {}",
                page_offset(page, page_size)
            ),
        )
        .await?;
        let result = rows_to_result(&rows);
        if columns.is_empty() {
            columns = result.columns;
        }
        Ok(TablePage::new(columns, result.rows, total))
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_sql_statements(sql);
        if statements.is_empty() {
            return Err(DbError::Query("SQL 为空".to_string()));
        }
        let mut conn = connect::<C>(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            if is_read_query(stmt) {
                let rows = fetch_all(&mut conn, stmt).await?;
                results.push(rows_to_result(&rows));
            } else {
                let done = conn
                    .execute(sqlx::raw_sql(stmt))
                    .await
                    .map_err(query_err)?;
                results.push(QueryResult::affected(done.rows_affected()));
            }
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

