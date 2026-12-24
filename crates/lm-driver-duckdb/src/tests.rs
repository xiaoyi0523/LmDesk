use super::*;
use std::path::PathBuf;

fn temp_db(tag: &str) -> PathBuf {
let nanos = std::time::SystemTime::now()
.duration_since(std::time::UNIX_EPOCH)
.unwrap()
.as_nanos();
std::env::temp_dir().join(format!(
"lm-duckdb-test-{tag}-{}-{nanos}.duckdb",
std::process::id()
))
}

fn cleanup(path: &PathBuf) {
for suffix in ["", ".wal"] {
let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
}
}

fn params(path: &PathBuf) -> ConnectionParams {
ConnectionParams {
database: Some(path.to_string_lossy().into_owned()),
..Default::default()
}
}

fn find_node<'a>(nodes: &'a [TreeNode], name: &str) -> Option<&'a TreeNode> {
for node in nodes {
if node.name == name {
return Some(node);
}
if let Some(found) = find_node(&node.children, name) {
return Some(found);
}
}
None
}

#[test]
fn dsn_building() {
let p = ConnectionParams {
database: Some("/tmp/app.duckdb".to_string()),
..Default::default()
};
assert_eq!(dsn(&p), "/tmp/app.duckdb");
let mem = ConnectionParams {
database: Some(":memory:".to_string()),
..Default::default()
};
assert_eq!(dsn(&mem), ":memory:");
assert_eq!(DuckdbDriver.kind(), "duckdb");
}

#[tokio::test]
async fn real_file_database_roundtrip() {
let path = temp_db("roundtrip");
let p = params(&path);
let driver = DuckdbDriver;

driver.test_connection(&p).await.unwrap();

let results = driver
.execute(
&p,
"CREATE TABLE users (id INTEGER PRIMARY KEY, name VARCHAR, score DOUBLE, \
amount DECIMAL(10,2), data BLOB, active BOOLEAN, created TIMESTAMP); \
INSERT INTO users VALUES \
(1, '小明', 98.5, 12.34, '\\x00\\xff'::BLOB, true, TIMESTAMP '2024-01-02 03:04:05'), \
(2, '小红', 88.0, 0.10, NULL, false, NULL);",
)
.await
.unwrap();
assert_eq!(results.len(), 2);
assert_eq!(results[1].affected, 2);

let results = driver
.execute(
&p,
"SELECT id, name, score, amount, data, active, created \
FROM users ORDER BY id",
)
.await
.unwrap();
assert_eq!(
results[0].columns,
vec!["id", "name", "score", "amount", "data", "active", "created"]
);
assert_eq!(results[0].rows[0][0], json!(1));
assert_eq!(results[0].rows[0][1], json!("小明"));
assert_eq!(results[0].rows[0][2], json!(98.5));
assert_eq!(results[0].rows[0][3], json!("12.34"));
assert_eq!(results[0].rows[0][4], json!("base64:AP8="));
assert_eq!(results[0].rows[0][5], json!(true));
assert_eq!(results[0].rows[0][6], json!("2024-01-02 03:04:05"));
assert_eq!(results[0].rows[1][4], Json::Null);
assert_eq!(results[0].rows[1][5], json!(false));

// 列表、日期与 NULL
let results = driver
.execute(
&p,
"SELECT [1, 2, 3] AS xs, DATE '2024-02-29' AS d, NULL AS nothing",
)
.await
.unwrap();
assert_eq!(results[0].rows[0][0], json!([1, 2, 3]));
assert_eq!(results[0].rows[0][1], json!("2024-02-29"));
assert_eq!(results[0].rows[0][2], Json::Null);

// 分页（schema 缺省 main，也可显式传）
let page1 = driver.table_page(&p, None, "users", 1, 1).await.unwrap();
assert_eq!(page1.total, 2);
assert_eq!(page1.columns.len(), 7);
assert_eq!(page1.rows.len(), 1);
let page2 = driver
.table_page(&p, Some("main"), "users", 2, 1)
.await
.unwrap();
assert_eq!(page2.rows[0][0], json!(2));
let page9 = driver.table_page(&p, None, "users", 9, 10).await.unwrap();
assert_eq!(page9.total, 2);
assert!(page9.rows.is_empty());
assert_eq!(page9.columns.len(), 7);

// 表列表带统计：注释/主键/索引数/临时标记（users 建表语句见上）
let tables = driver.list_tables(&p, None, Some("main")).await.unwrap();
let users_row = tables.iter().find(|t| t.name == "users").expect("users");
assert_eq!(users_row.column_count, Some(7));
let stats = users_row.stats.as_ref().expect("users 应带统计");
assert_eq!(stats.is_temporary, Some(false));
assert!(stats.index_count.is_some());
assert_eq!(stats.primary_key.as_deref(), Some("id"));

// 元数据树：main schema 下含 users 表与列
let tree = driver.metadata_tree(&p).await.unwrap();
let main = find_node(&tree, "main").expect("元数据树应含 main schema");
assert_eq!(main.kind, "schema");
let users = find_node(&tree, "users").expect("元数据树应含 users 表");
assert_eq!(users.kind, "table");
let col_names: Vec<&str> = users.children.iter().map(|c| c.name.as_str()).collect();
assert_eq!(
col_names,
vec!["id", "name", "score", "amount", "data", "active", "created"]
);

// 表名注入被拒绝且表未被删
assert!(driver
.table_page(&p, None, "users; DROP TABLE users", 1, 10)
.await
.is_err());
let tree = driver.metadata_tree(&p).await.unwrap();
assert!(find_node(&tree, "users").is_some());

// 坏 SQL 返回 Query 错误
let err = driver.execute(&p, "SELECT * FROM no_such_table").await;
assert!(matches!(err, Err(DbError::Query(_))));

cleanup(&path);
}

#[tokio::test]
async fn memory_database_single_execute() {
let p = ConnectionParams {
database: Some(":memory:".to_string()),
..Default::default()
};
let driver = DuckdbDriver;
driver.test_connection(&p).await.unwrap();
let results = driver
.execute(
&p,
"CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (7); SELECT id FROM t",
)
.await
.unwrap();
assert_eq!(results.len(), 3);
assert_eq!(results[2].rows[0][0], json!(7));
}

#[tokio::test]
async fn missing_path_is_connection_error() {
let driver = DuckdbDriver;
let err = driver.test_connection(&ConnectionParams::default()).await;
assert!(matches!(err, Err(DbError::Connection(_))));
}

#[tokio::test]
async fn search_objects_finds_tables_and_views() {
let path = temp_db("search");
let p = params(&path);
let driver = DuckdbDriver;
driver
.execute(
&p,
"CREATE TABLE orders (id INTEGER); CREATE VIEW v_orders AS SELECT * FROM orders;",
)
.await
.unwrap();
let hits = driver.search_objects(&p, "ORDER", 20).await.unwrap();
let names: Vec<(&str, &str)> = hits.iter().map(|h| (h.name.as_str(), h.kind.as_str())).collect();
assert_eq!(names, vec![("orders", "table"), ("v_orders", "view")]);
assert_eq!(hits[0].schema.as_deref(), Some("main"));
cleanup(&path);
}
