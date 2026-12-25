use super::*;

/// 表/视图目录行：(schema, name, relkind, 列数, 预估行数, 注释, 所有者,
/// 表空间, 数据字节, 索引字节, 主键列, 索引数, 外键数, 触发器数)。
type TableRow = (String, String, String, i64, Option<i64>, Option<String>,
    Option<String>, Option<String>, Option<i64>, Option<i64>, Option<String>,
    i64, i64, i64);

const TABLE_SELECT: &str = "SELECT n.nspname, c.relname, c.relkind::text, \
    (SELECT count(*) FROM pg_attribute a WHERE a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped), \
    CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END, \
    obj_description(c.oid, 'pg_class'), pg_get_userbyid(c.relowner), \
    COALESCE(ts.spcname, 'pg_default'), \
    CASE WHEN c.relkind IN ('r','m','p') THEN pg_table_size(c.oid) END, \
    CASE WHEN c.relkind IN ('r','m','p') THEN pg_indexes_size(c.oid) END, \
    (SELECT string_agg(a.attname, ', ' ORDER BY k.ord) FROM pg_index ix \
       JOIN unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) ON true \
       JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum=k.attnum \
      WHERE ix.indrelid=c.oid AND ix.indisprimary), \
    (SELECT count(*) FROM pg_index ix WHERE ix.indrelid=c.oid), \
    (SELECT count(*) FROM pg_constraint con WHERE con.conrelid=c.oid AND con.contype='f'), \
    (SELECT count(*) FROM pg_trigger tr WHERE tr.tgrelid=c.oid AND NOT tr.tgisinternal) \
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace \
    LEFT JOIN pg_tablespace ts ON ts.oid=c.reltablespace \
    WHERE c.relkind IN ('r','v','m','p','f')";

fn u64_of(v: Option<i64>) -> Option<u64> { v.filter(|n| *n >= 0).map(|n| n as u64) }

fn table_node(row: TableRow) -> (String, TreeNode) {
    let (schema, name, relkind, cols, rows, comment, owner, tablespace,
        data, index, pk, index_count, fk_count, trigger_count) = row;
    let kind = if relkind == "v" || relkind == "m" { "view" } else { "table" };
    let stats = TableStats {
        table_rows: u64_of(rows),
        data_length: u64_of(data),
        index_length: u64_of(index),
        owner: TableStats::clean_text(owner),
        tablespace: TableStats::clean_text(tablespace),
        primary_key: TableStats::clean_text(pk),
        index_count: Some(index_count.max(0) as u64),
        fk_count: Some(fk_count.max(0) as u64),
        trigger_count: Some(trigger_count.max(0) as u64),
        ..Default::default()
    };
    let mut node = TreeNode::new(name, kind)
        .with_column_count(cols.max(0) as u64)
        .with_stats(Some(stats));
    node.comment = TableStats::clean_text(comment);
    (schema, node)
}



// ---------------------------------------------------------------------------
// P01/P02：列元信息/总数缓存 + 稳定排序 + keyset 扫描
// ---------------------------------------------------------------------------

/// 查列名 + 稳定排序键（主键优先；无主键时取全部列非空的唯一索引，
/// 部分索引/表达式索引不构成全表唯一键，排除）。
async fn fetch_table_meta(
    conn: &mut PoolConnection<Postgres>,
    schema: &str,
    table: &str,
) -> Result<TableMeta> {
    let col_rows: Vec<(String,)> = sqlx::query_as(
        "SELECT column_name FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 ORDER BY ordinal_position",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut **conn)
    .await
    .map_err(query_err)?;
    let columns: Vec<String> = col_rows.into_iter().map(|(c,)| c).collect();
    // (索引名, 列名, 是否主键, 是否非空) 按索引内列序
    let idx_rows: Vec<(String, String, bool, bool)> = sqlx::query_as(
        "SELECT ic.relname, a.attname, ix.indisprimary, a.attnotnull \
         FROM pg_index ix \
         JOIN pg_class c ON c.oid = ix.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_class ic ON ic.oid = ix.indexrelid \
         JOIN unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) ON true \
         JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum \
         WHERE n.nspname = $1 AND c.relname = $2 \
           AND (ix.indisprimary OR ix.indisunique) \
           AND ix.indpred IS NULL AND ix.indexprs IS NULL \
         ORDER BY ix.indisprimary DESC, ic.relname, k.ord",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut **conn)
    .await
    .map_err(query_err)?;
    let mut groups: Vec<(String, Vec<String>, bool, bool)> = Vec::new();
    for (index, column, primary, not_null) in idx_rows {
        match groups.iter_mut().find(|(name, _, _, _)| *name == index) {
            Some((_, cols, _, all_not_null)) => {
                cols.push(column);
                *all_not_null &= not_null;
            }
            None => groups.push((index, vec![column], primary, not_null)),
        }
    }
    let key_columns = groups
        .iter()
        .find(|(_, _, primary, _)| *primary)
        .map(|(_, cols, _, _)| cols.clone())
        .or_else(|| {
            let mut unique: Vec<&Vec<String>> = groups
                .iter()
                .filter(|(_, _, _, all_not_null)| *all_not_null)
                .map(|(_, cols, _, _)| cols)
                .collect();
            unique.sort_by_key(|cols| cols.len());
            unique.first().map(|cols| (*cols).clone())
        })
        .unwrap_or_default();
    Ok(TableMeta::new(columns, key_columns))
}

/// 元信息走缓存（TTL/DDL 失效见 lm_db::paging），未命中才查目录。
async fn table_meta(
    p: &ConnectionParams,
    conn: &mut PoolConnection<Postgres>,
    schema: &str,
    table: &str,
) -> Result<TableMeta> {
    if let Some(meta) = cached_table_meta("postgres", p, Some(schema), table) {
        return Ok(meta);
    }
    let meta = fetch_table_meta(conn, schema, table).await?;
    store_table_meta("postgres", p, Some(schema), table, meta.clone());
    Ok(meta)
}

fn resolve_schema<'a>(schema: Option<&'a str>) -> Result<&'a str> {
    let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("public");
    validate_ident(schema)?;
    Ok(schema)
}

#[async_trait]
impl DbDriver for PostgresDriver {
fn kind(&self) -> &'static str {
"postgres"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
let mut conn = connect(p).await?;
sqlx::query_scalar::<_, i32>("SELECT 1")
.fetch_one(&mut *conn)
.await
.map_err(conn_err)?;
Ok(())
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
let schemas: Vec<(String,)> = sqlx::query_as(&format!(
"SELECT schema_name FROM information_schema.schemata \
WHERE schema_name NOT IN {SYSTEM_SCHEMAS} \
AND schema_name NOT LIKE 'pg\\_temp%' ESCAPE '\\' \
AND schema_name NOT LIKE 'pg\\_toast\\_temp%' ESCAPE '\\' \
ORDER BY schema_name"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let tables: Vec<TableRow> = sqlx::query_as(&format!(
"{TABLE_SELECT} AND n.nspname NOT IN {SYSTEM_SCHEMAS} \
ORDER BY n.nspname, c.relname"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let columns: Vec<(String, String, String)> = sqlx::query_as(&format!(
"SELECT table_schema, table_name, column_name FROM information_schema.columns \
WHERE table_schema NOT IN {SYSTEM_SCHEMAS} \
ORDER BY table_schema, table_name, ordinal_position"
))
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;

// schema -> table -> (node, columns)
let mut tree: BTreeMap<String, BTreeMap<String, (TreeNode, Vec<String>)>> = BTreeMap::new();
for (schema,) in schemas {
tree.entry(schema).or_default();
}
for row in tables {
let (schema, node) = table_node(row);
tree.entry(schema)
.or_default()
.entry(node.name.clone())
.or_insert_with(|| (node, Vec::new()));
}
for (schema, table, column) in columns {
if let Some(entry) = tree.get_mut(&schema).and_then(|t| t.get_mut(&table)) {
entry.1.push(column);
}
}

Ok(tree
.into_iter()
.map(|(schema, tables)| {
TreeNode::new(schema, "schema").with_children(
tables
.into_iter()
.map(|(_table, (mut node, cols))| {
node.has_children = !cols.is_empty();
node.children = cols.into_iter()
.map(|c| TreeNode::new(c, "column"))
.collect();
node
})
.collect(),
)
})
.collect())
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
let rows: Vec<(String,)> = sqlx::query_as(&format!(
"SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN {SYSTEM_SCHEMAS} \
AND schema_name NOT LIKE 'pg\\_temp%' ESCAPE '\\' AND schema_name NOT LIKE 'pg\\_toast\\_temp%' ESCAPE '\\' ORDER BY schema_name"))
.fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(n,)| TreeNode::new(n, "schema").lazy()).collect())
}
async fn list_tables(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("public");
let mut conn = connect(p).await?;
let rows: Vec<TableRow> = sqlx::query_as(&format!(
"{TABLE_SELECT} AND n.nspname=$1 ORDER BY c.relname"))
.bind(schema).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|row| table_node(row).1).collect())
}
async fn list_columns(&self, p: &ConnectionParams, _database: Option<&str>, schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let schema = schema.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("public");
let mut conn = connect(p).await?;
let rows: Vec<(String,)> = sqlx::query_as(
"SELECT column_name FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 ORDER BY ordinal_position")
.bind(schema).bind(table).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(n,)| TreeNode::new(n, "column")).collect())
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
let schema = resolve_schema(schema)?;
let (page, page_size) = normalize_page(page, page_size);
let qualified = qualified_name(Some(schema), table, IdentQuote::DoubleQuote);
let mut conn = connect(p).await?;
// P01：列元信息与总数都走缓存，翻页只剩数据查询一条 SQL；
// 总数命中缓存时 total_cached=true 标注可能滞后，刷新失效重查
let meta = table_meta(p, &mut conn, schema, table).await?;
let (total, total_cached) = match cached_table_total("postgres", p, Some(schema), table) {
    Some(total) => (total, true),
    None => {
        let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {qualified}"))
            .fetch_one(&mut *conn)
            .await
            .map_err(query_err)?;
        store_table_total("postgres", p, Some(schema), table, total);
        (total, false)
    }
};
// 有主键/唯一键时稳定排序，OFFSET 精确跳页保留
let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
let rows = sqlx::query(&format!("SELECT * FROM {qualified}{order} LIMIT $1 OFFSET $2"))
.bind(i64::from(page_size))
.bind(page_offset(page, page_size) as i64)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let result = rows_to_result(&rows);
let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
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
let schema = resolve_schema(schema)?;
let limit = limit.clamp(1, lm_db::MAX_PAGE_SIZE);
let qualified = qualified_name(Some(schema), table, IdentQuote::DoubleQuote);
let mut conn = connect(p).await?;
// P02：扫描无 COUNT；元信息缓存命中时每批只剩数据查询
let meta = table_meta(p, &mut conn, schema, table).await?;
let cursor = cursor.and_then(ScanCursor::decode);
let offset = cursor.as_ref().map(|c| c.offset).unwrap_or(0);
let order = stable_order_sql(&meta.key_columns, IdentQuote::DoubleQuote);
// keyset 续读优先（深扫不重扫前行）；无键/键值不可用回退 OFFSET
let keyset = cursor
    .as_ref()
    .and_then(|c| c.key_values.as_ref())
    .and_then(|values| {
        keyset_where_sql("postgres", meta.scan_key_columns(), values, IdentQuote::DoubleQuote, false)
    });
let rows = match &keyset {
    Some(predicate) => {
        sqlx::query(&format!(
            "SELECT * FROM {qualified} WHERE {predicate}{order} LIMIT $1"
        ))
        .bind(i64::from(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(query_err)?
    }
    None => {
        sqlx::query(&format!("SELECT * FROM {qualified}{order} LIMIT $1 OFFSET $2"))
            .bind(i64::from(limit))
            .bind(offset as i64)
            .fetch_all(&mut *conn)
            .await
            .map_err(query_err)?
    }
};
let result = rows_to_result(&rows);
let next_cursor = next_scan_cursor(
    meta.scan_key_columns(),
    if meta.columns.is_empty() { &result.columns } else { &meta.columns },
    &result.rows,
    offset,
    limit,
);
let columns = if meta.columns.is_empty() { result.columns } else { meta.columns };
Ok(ScanBatch { columns, rows: result.rows, next_cursor })
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        lm_db::ensure_readonly_sql(p, sql)?;
let statements = split_sql_statements(sql);
if statements.is_empty() {
return Err(DbError::Query("SQL 为空".to_string()));
}
let mut conn = connect(p).await?;
let mut results = Vec::with_capacity(statements.len());
// R02：批次中途报错且事务未提交时，同连接先 ROLLBACK 再归还池连接，
// 禁止未提交事务/锁残留给下一个借用者（恢复守卫靠此整批回滚）
let mut tx_open = false;
let mut failure = None;
for stmt in &statements {
let step = if lm_db::returns_rows(stmt) {
sqlx::query(stmt)
.fetch_all(&mut *conn)
.await
.map(|rows| rows_to_result(&rows))
.map_err(query_err)
} else {
sqlx::query(stmt)
.execute(&mut *conn)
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
let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
}
return Err(e);
}
Ok(results)
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
crate::session::open(p).await
}

async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
crate::session::cancel(p, server_id).await
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
    use futures_util::TryStreamExt;
    lm_db::ensure_readonly_sql(p, sql)?;
    let statements = split_sql_statements(sql);
    if statements.is_empty() {
        return Err(DbError::Query("SQL 为空".to_string()));
    }
    let mut conn = connect(p).await?;
    let mut results = Vec::with_capacity(statements.len());
    // P03：全部语句共享同一字节预算，逐行转换+准入，超预算停拉，
    // 不再先攒驱动行再整批转 JSON。
    let mut budget = lm_db::ResultBudget::default();
    for stmt in &statements {
        if lm_db::returns_rows(stmt) {
            let mut stream = sqlx::query(stmt).fetch(&mut *conn);
            let mut columns: Vec<String> = Vec::new();
            let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
            let mut truncated = false;
            let mut byte_truncated = false;
            let mut truncated_cells = 0usize;
            while let Some(row) = stream.try_next().await.map_err(query_err)? {
                if columns.is_empty() {
                    columns = row.columns().iter().map(|c| c.name().to_string()).collect();
                    budget.charge_columns(&columns);
                }
                if rows.len() >= limit {
                    truncated = true;
                    break;
                }
                let mut json_row = (0..row.len()).map(|i| crate::convert::cell_to_json(&row, i)).collect();
                if !budget.admit_row(&mut json_row, &mut truncated_cells, rows.is_empty()) {
                    byte_truncated = true;
                    truncated = true;
                    break;
                }
                rows.push(json_row);
            }
            drop(stream);
            let mut result = QueryResult::new(columns, rows);
            result.truncated = truncated || truncated_cells > 0;
            result.byte_truncated = byte_truncated;
            result.truncated_cells = truncated_cells;
            if truncated && !byte_truncated {
                result.row_limit = Some(limit);
            }
            if byte_truncated {
                result.byte_limit = Some(lm_db::MAX_RESULT_TOTAL_BYTES);
            }
            results.push(result);
        } else {
            let done = sqlx::query(stmt).execute(&mut *conn).await.map_err(query_err)?;
            results.push(QueryResult::affected(done.rows_affected()));
        }
    }
    Ok(results)
}
}

