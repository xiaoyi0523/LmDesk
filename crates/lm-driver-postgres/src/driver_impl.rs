use super::*;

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
let tables: Vec<(String, String, String)> = sqlx::query_as(&format!(
"SELECT table_schema, table_name, table_type FROM information_schema.tables \
WHERE table_schema NOT IN {SYSTEM_SCHEMAS} \
ORDER BY table_schema, table_name"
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

// schema -> table -> (kind, columns)
let mut tree: BTreeMap<String, BTreeMap<String, (String, Vec<String>)>> = BTreeMap::new();
for (schema,) in schemas {
tree.entry(schema).or_default();
}
for (schema, table, table_type) in tables {
let kind = if table_type.eq_ignore_ascii_case("VIEW") {
"view"
} else {
"table"
};
tree.entry(schema)
.or_default()
.entry(table)
.or_insert_with(|| (kind.to_string(), Vec::new()));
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
let rows: Vec<(String, String, i64)> = sqlx::query_as(
"SELECT t.table_name, t.table_type, COUNT(c.column_name) FROM information_schema.tables t \
LEFT JOIN information_schema.columns c ON c.table_schema=t.table_schema AND c.table_name=t.table_name \
WHERE t.table_schema=$1 GROUP BY t.table_name, t.table_type ORDER BY t.table_name")
.bind(schema).fetch_all(&mut *conn).await.map_err(query_err)?;
Ok(rows.into_iter().map(|(name, ty, cols)| TreeNode::new(name,
if ty.eq_ignore_ascii_case("VIEW") { "view" } else { "table" }).with_column_count(cols.max(0) as u64)).collect())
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
let schema = schema
.map(str::trim)
.filter(|s|!s.is_empty())
.unwrap_or("public");
validate_ident(schema)?;
let (page, page_size) = normalize_page(page, page_size);
let qualified = qualified_name(Some(schema), table, IdentQuote::DoubleQuote);
let mut conn = connect(p).await?;

let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {qualified}"))
.fetch_one(&mut *conn)
.await
.map_err(query_err)?;

// 列名从 information_schema 取，空页时也能返回完整列名
let col_rows: Vec<(String,)> = sqlx::query_as(
"SELECT column_name FROM information_schema.columns \
WHERE table_schema = $1 AND table_name = $2 ORDER BY ordinal_position",
)
.bind(schema)
.bind(table)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
let mut columns: Vec<String> = col_rows.into_iter().map(|(c,)| c).collect();

let rows = sqlx::query(&format!("SELECT * FROM {qualified} LIMIT $1 OFFSET $2"))
.bind(i64::from(page_size))
.bind(page_offset(page, page_size) as i64)
.fetch_all(&mut *conn)
.await
.map_err(query_err)?;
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
    for stmt in &statements {
        if lm_db::returns_rows(stmt) {
            let mut stream = sqlx::query(stmt).fetch(&mut *conn);
            let mut rows = Vec::new();
            let mut truncated = false;
            while let Some(row) = stream.try_next().await.map_err(query_err)? {
                if rows.len() > limit {
                    truncated = true;
                    break;
                }
                rows.push(row);
            }
            drop(stream);
            if rows.len() > limit {
                rows.truncate(limit);
                truncated = true;
            }
            let mut result = rows_to_result(&rows);
            result.truncated = truncated;
            if truncated {
                result.row_limit = Some(limit);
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

