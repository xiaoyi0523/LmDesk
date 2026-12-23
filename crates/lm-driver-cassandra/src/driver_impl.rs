use super::*;

#[async_trait]
impl DbDriver for CassandraDriver {
    fn kind(&self) -> &'static str {
        "cassandra"
    }

    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        let session = connect(p).await?;
        run_cql(&session, "SELECT release_version FROM system.local")
            .await
            .map_err(|e| match e {
                DbError::Query(msg) => DbError::Connection(msg),
                other => other,
            })?;
        Ok(())
    }

    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let session = connect(p).await?;
        let keyspaces = run_cql(
            &session,
            "SELECT keyspace_name FROM system_schema.keyspaces",
        )
        .await?;
        let tables = run_cql(
            &session,
            "SELECT keyspace_name, table_name, comment FROM system_schema.tables",
        )
        .await?;
        let views = run_cql(
            &session,
            "SELECT keyspace_name, view_name FROM system_schema.views",
        )
        .await?;
        let columns = run_cql(
            &session,
            "SELECT keyspace_name, table_name, column_name, kind, position \
             FROM system_schema.columns",
        )
        .await?;

        // keyspace -> table -> (kind, comment, [(sort_key, column, is_pk)])
        type TableEntry = (String, String, Vec<((u8, i64), String, bool)>);
        let mut tree: BTreeMap<String, BTreeMap<String, TableEntry>> = BTreeMap::new();
        for i in 0..keyspaces.rows.len() {
            let ks = text_cell(&keyspaces, i, 0);
            if !SYSTEM_KEYSPACES.contains(&ks.as_str()) {
                tree.entry(ks).or_default();
            }
        }
        for (result, kind) in [(&tables, "table"), (&views, "view")] {
            for i in 0..result.rows.len() {
                let ks = text_cell(result, i, 0);
                if SYSTEM_KEYSPACES.contains(&ks.as_str()) {
                    continue;
                }
                let comment = if kind == "table" { text_cell(result, i, 2) } else { String::new() };
                tree.entry(ks)
                    .or_default()
                    .entry(text_cell(result, i, 1))
                    .or_insert_with(|| (kind.to_string(), comment, Vec::new()));
            }
        }
        for i in 0..columns.rows.len() {
            let ks = text_cell(&columns, i, 0);
            let table = text_cell(&columns, i, 1);
            if let Some(entry) = tree.get_mut(&ks).and_then(|t| t.get_mut(&table)) {
                let col_kind = text_cell(&columns, i, 3);
                let sort_key = column_sort_key(&col_kind, int_cell(&columns, i, 4));
                let is_pk = col_kind == "partition_key" || col_kind == "clustering";
                entry.2.push((sort_key, text_cell(&columns, i, 2), is_pk));
            }
        }

        Ok(tree
            .into_iter()
            .map(|(ks, tables)| {
                TreeNode::new(ks, "database").with_children(
                    tables
                        .into_iter()
                        .map(|(table, (kind, comment, mut cols))| {
                            cols.sort();
                            let pk: Vec<&str> = cols.iter()
                                .filter(|(_, _, is_pk)| *is_pk)
                                .map(|(_, c, _)| c.as_str()).collect();
                            let stats = TableStats {
                                primary_key: if pk.is_empty() { None }
                                    else { Some(pk.join(", ")) },
                                ..Default::default()
                            };
                            let mut node = TreeNode::new(table, kind)
                                .with_column_count(cols.len() as u64)
                                .with_stats(Some(stats))
                                .with_children(
                                    cols.into_iter()
                                        .map(|(_, c, _)| TreeNode::new(c, "column"))
                                        .collect(),
                                );
                            node.comment = TableStats::clean_text(Some(comment));
                            node
                        })
                        .collect(),
                )
            })
            .collect())
    }

    async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        let session = connect(p).await?;
        let ks = run_cql(&session, "SELECT keyspace_name FROM system_schema.keyspaces").await?;
        let mut names: Vec<String> = (0..ks.rows.len()).map(|i| text_cell(&ks, i, 0))
            .filter(|n| !SYSTEM_KEYSPACES.contains(&n.as_str())).collect();
        names.sort();
        Ok(names.into_iter().map(|n| TreeNode::new(n, "database").lazy()).collect())
    }
    async fn list_tables(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
        let ks = database.map(str::trim).filter(|s| !s.is_empty()).or_else(|| keyspace(p))
            .ok_or_else(|| DbError::Query("未指定 keyspace".to_string()))?;
        validate_ident(ks)?;
        let lit = ks.replace('\'', "''");
        let session = connect(p).await?;
        let tables = run_cql(&session, &format!(
            "SELECT table_name, comment FROM system_schema.tables WHERE keyspace_name='{lit}'")).await?;
        let views = run_cql(&session, &format!(
            "SELECT view_name FROM system_schema.views WHERE keyspace_name='{lit}'")).await?;
        let cols = run_cql(&session, &format!(
            "SELECT table_name, column_name, kind, position FROM system_schema.columns WHERE keyspace_name='{lit}'")).await?;
        let mut counts: std::collections::HashMap<String, u64> = Default::default();
        // 主键列按 (分区键在前, position) 排序，与元数据树一致
        let mut pks: std::collections::HashMap<String, Vec<((u8, i64), String)>> = Default::default();
        for i in 0..cols.rows.len() {
            *counts.entry(text_cell(&cols, i, 0)).or_default() += 1;
            let kind = text_cell(&cols, i, 2);
            if kind == "partition_key" || kind == "clustering" {
                let sort_key = column_sort_key(&kind, int_cell(&cols, i, 3));
                pks.entry(text_cell(&cols, i, 0)).or_default()
                    .push((sort_key, text_cell(&cols, i, 1)));
            }
        }
        let pk_of = |name: &str| pks.get(name).map(|v| {
            let mut v = v.clone(); v.sort();
            v.into_iter().map(|(_, c)| c).collect::<Vec<_>>().join(", ")
        });
        let mut out = Vec::new();
        for i in 0..tables.rows.len() {
            let name = text_cell(&tables, i, 0);
            let stats = TableStats { primary_key: pk_of(&name), ..Default::default() };
            let mut n = TreeNode::new(name.clone(), "table")
                .with_column_count(*counts.get(&name).unwrap_or(&0))
                .with_stats(Some(stats));
            n.comment = TableStats::clean_text(Some(text_cell(&tables, i, 1)));
            out.push(n);
        }
        for i in 0..views.rows.len() {
            let name = text_cell(&views, i, 0);
            let stats = TableStats { primary_key: pk_of(&name), ..Default::default() };
            out.push(TreeNode::new(name.clone(), "view")
                .with_column_count(*counts.get(&name).unwrap_or(&0))
                .with_stats(Some(stats)));
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
    async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
        let ks = database.map(str::trim).filter(|s| !s.is_empty()).or_else(|| keyspace(p))
            .ok_or_else(|| DbError::Query("未指定 keyspace".to_string()))?;
        validate_ident(ks)?; validate_ident(table)?;
        let session = connect(p).await?;
        let cols = run_cql(&session, &format!(
            "SELECT column_name, kind, position FROM system_schema.columns \
             WHERE keyspace_name='{}' AND table_name='{}'",
            ks.replace('\'', "''"), table.replace('\'', "''"))).await?;
        let mut items: Vec<((u8, i64), String)> = (0..cols.rows.len()).map(|i| (
            column_sort_key(&text_cell(&cols, i, 1), int_cell(&cols, i, 2)),
            text_cell(&cols, i, 0))).collect();
        items.sort();
        Ok(items.into_iter().map(|(_, n)| TreeNode::new(n, "column")).collect())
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
        let ks = schema
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| keyspace(p))
            .ok_or_else(|| DbError::Query("未指定 keyspace（schema）".to_string()))?;
        validate_ident(ks)?;
        let (page, page_size) = normalize_page(page, page_size);
        let qualified = format!("{}.{}", quote_ident(ks), quote_ident(table));
        let session = connect(p).await?;

        // 列名从 system_schema 取（空页时也能返回完整列名），按主键顺序排
        let col_result = run_cql(
            &session,
            &format!(
                "SELECT column_name, kind, position FROM system_schema.columns \
                 WHERE keyspace_name = {} AND table_name = {}",
                string_literal(ks),
                string_literal(table)
            ),
        )
        .await?;
        let mut cols: Vec<((u8, i64), String)> = (0..col_result.rows.len())
            .map(|i| {
                (
                    column_sort_key(&text_cell(&col_result, i, 1), int_cell(&col_result, i, 2)),
                    text_cell(&col_result, i, 0),
                )
            })
            .collect();
        cols.sort();
        let mut columns: Vec<String> = cols.into_iter().map(|(_, c)| c).collect();

        // 原生 paging state 逐页走，不做全表 COUNT(*)（见 crate 文档）。
        // 顺序翻页命中缓存直接续走；跳页/首屏从头逐页丢弃到目标页。
        let cache_key = paging_cache_key(p, ks, table, page_size);
        let (mut current, mut paging_state) = if page > 1 {
            let cached = PAGING_CACHE
                .lock()
                .ok()
                .and_then(|mut guard| guard.remove(&cache_key));
            match cached {
                Some((next_page, state)) if next_page <= page => (next_page, state),
                _ => (1, scylla::response::PagingState::start()),
            }
        } else {
            (1, scylla::response::PagingState::start())
        };
        let statement = scylla::statement::Statement::new(format!(
            "SELECT * FROM {qualified}"
        ))
        .with_page_size(page_size as i32);
        loop {
            let (result, paging_response) = session
                .query_single_page(statement.clone(), &[], paging_state)
                .await
                .map_err(|e| DbError::Query(e.to_string()))?;
            let result = scylla_result_to_query(result)?;
            let next_state = match paging_response.into_paging_control_flow() {
                std::ops::ControlFlow::Continue(state) => Some(state),
                std::ops::ControlFlow::Break(()) => None,
            };
            if current < page {
                match next_state {
                    Some(state) => {
                        paging_state = state;
                        current += 1;
                        continue;
                    }
                    None => {
                        // 已走完最后一页仍未到目标页：总数此时确切可知
                        let exact_total = i64::from(current - 1) * i64::from(page_size)
                            + result.rows.len() as i64;
                        if columns.is_empty() {
                            columns = result.columns.clone();
                        }
                        return Ok(TablePage::new(columns, Vec::new(), exact_total));
                    }
                }
            }
            // 目标页：缓存下一页状态供顺序翻页续走（无下一页则清缓存）
            let has_next = next_state.is_some();
            if let Ok(mut guard) = PAGING_CACHE.lock() {
                if guard.len() > 64 {
                    guard.clear();
                }
                match next_state {
                    Some(state) => {
                        guard.insert(cache_key.clone(), (page + 1, state));
                    }
                    None => {
                        guard.remove(&cache_key);
                    }
                }
            }
            // 结果列序是服务端给的顺序，行数据按结果列序原样返回；
            // 仅当结果为空时用元数据列名兜底，故非空时以结果列名为准
            if columns.is_empty() || !result.rows.is_empty() {
                columns = result.columns.clone();
            }
            let offset = i64::from(page - 1) * i64::from(page_size);
            let total_lower_bound =
                offset + result.rows.len() as i64 + i64::from(has_next);
            return Ok(TablePage::unknown_total(
                columns,
                result.rows,
                total_lower_bound,
                has_next,
            ));
        }
    }

    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_cql(sql);
        if statements.is_empty() {
            return Err(DbError::Query("CQL 为空".to_string()));
        }
        let session = connect(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            if let Some(ks) = parse_use_keyspace(stmt) {
                validate_ident(&ks)?;
                session
                    .use_keyspace(&ks, true)
                    .await
                    .map_err(|e| DbError::Query(e.to_string()))?;
                results.push(QueryResult::affected(0));
            } else {
                results.push(run_cql(&session, stmt).await?);
            }
        }
        Ok(results)
    }

    async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
        super::session::open(p).await
    }

    async fn cancel_server_query(&self, _p: &ConnectionParams, server_id: &str) -> Result<bool> {
        super::session::cancel(server_id).await
    }

    async fn execute_limited(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
        let statements = split_cql(sql);
        if statements.is_empty() {
            return Err(DbError::Query("CQL 为空".to_string()));
        }
        let session = connect(p).await?;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in &statements {
            if lm_db::is_read_query(stmt) {
                // 原生 paging 逐页取，取满 limit+1 即停
                let statement = scylla::statement::Statement::new(stmt.clone())
                    .with_page_size((limit + 1).min(5000) as i32);
                let mut paging_state = scylla::response::PagingState::start();
                let mut columns: Vec<String> = Vec::new();
                let mut rows: Vec<Vec<Json>> = Vec::new();
                let mut truncated = false;
                loop {
                    let (result, paging_response) = session
                        .query_single_page(statement.clone(), &[], paging_state)
                        .await
                        .map_err(|e| DbError::Query(e.to_string()))?;
                    let result = scylla_result_to_query(result)?;
                    if columns.is_empty() {
                        columns = result.columns.clone();
                    }
                    rows.extend(result.rows);
                    let next = match paging_response.into_paging_control_flow() {
                        std::ops::ControlFlow::Continue(state) => Some(state),
                        std::ops::ControlFlow::Break(()) => None,
                    };
                    if rows.len() > limit {
                        truncated = true;
                        break;
                    }
                    match next {
                        Some(state) => paging_state = state,
                        None => break,
                    }
                }
                if rows.len() > limit {
                    rows.truncate(limit);
                    truncated = true;
                }
                let mut result = QueryResult::new(columns, rows);
                result.truncated = truncated;
                if truncated {
                    result.row_limit = Some(limit);
                }
                results.push(result);
            } else if let Some(ks) = parse_use_keyspace(stmt) {
                validate_ident(&ks)?;
                session
                    .use_keyspace(&ks, true)
                    .await
                    .map_err(|e| DbError::Query(e.to_string()))?;
                results.push(QueryResult::affected(0));
            } else {
                results.push(run_cql(&session, stmt).await?);
            }
        }
        Ok(results)
    }
}

