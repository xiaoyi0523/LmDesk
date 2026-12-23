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

