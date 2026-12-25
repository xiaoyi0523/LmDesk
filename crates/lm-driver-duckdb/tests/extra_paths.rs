//! DuckDB 驱动全路径补充：行增删改、schema/视图、巡检层、分页边界、错误路径。

use std::path::PathBuf;

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_duckdb::DuckdbDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("lm-duckdb-extra-{tag}-{}-{n}.duckdb", std::process::id()))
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

#[tokio::test]
async fn row_crud_update_delete_affected() {
    let path = temp_db("crud");
    let p = params(&path);
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name VARCHAR, qty INTEGER); \
         INSERT INTO items VALUES (1,'苹果',10),(2,'香蕉',20),(3,'橙子',30)",
    )
    .await
    .unwrap();
    let r = d
        .execute(&p, "UPDATE items SET qty = qty + 5 WHERE id IN (1,2)")
        .await
        .unwrap();
    assert_eq!(r[0].affected, 2);
    let r = d.execute(&p, "DELETE FROM items WHERE id = 3").await.unwrap();
    assert_eq!(r[0].affected, 1);
    let r = d
        .execute(&p, "SELECT name, qty FROM items ORDER BY id")
        .await
        .unwrap();
    assert_eq!(
        r[0].rows,
        vec![vec![json!("苹果"), json!(15)], vec![json!("香蕉"), json!(25)]]
    );
    cleanup(&path);
}

#[tokio::test]
async fn schema_and_view_metadata_and_page() {
    let path = temp_db("schema");
    let p = params(&path);
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE SCHEMA analytics; \
         CREATE TABLE analytics.events (id INTEGER, kind VARCHAR); \
         INSERT INTO analytics.events VALUES (1,'click'),(2,'view'); \
         CREATE VIEW analytics.v_events AS SELECT id FROM analytics.events",
    )
    .await
    .unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    let analytics = tree.iter().find(|n| n.name == "analytics").expect("应含 analytics schema");
    assert_eq!(analytics.kind, "schema");
    let kinds: Vec<(&str, &str)> = analytics
        .children
        .iter()
        .map(|n| (n.name.as_str(), n.kind.as_str()))
        .collect();
    assert!(kinds.contains(&("events", "table")), "{kinds:?}");
    assert!(kinds.contains(&("v_events", "view")), "{kinds:?}");

    // 带 schema 分页
    let page = d
        .table_page(&p, Some("analytics"), "events", 1, 10)
        .await
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "kind"]);
    // 错误 schema 报错
    assert!(d.table_page(&p, Some("nope"), "events", 1, 10).await.is_err());
    // 非法 schema 标识符在连接前拒绝
    assert!(matches!(
        d.table_page(&p, Some("a;DROP"), "events", 1, 10).await,
        Err(DbError::Query(_))
    ));
    cleanup(&path);
}

#[tokio::test]
async fn inspect_layer_realtime_users_indexes() {
    let path = temp_db("inspect");
    let p = params(&path);
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE TABLE t (id INTEGER, v VARCHAR); CREATE INDEX idx_t_v ON t(v); \
         INSERT INTO t VALUES (1,'a')",
    )
    .await
    .unwrap();

    // 实时信息：database_size + SHOW TABLES
    let results = lm_db::realtime_info(&d, &p).await.unwrap();
    assert_eq!(results.len(), 2);
    assert!(!results[0].columns.is_empty());
    let tables: Vec<String> = results[1]
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    assert!(tables.contains(&"t".to_string()), "{tables:?}");

    // 账号：DuckDB 无服务端账号体系，走应用层账号档案
    let users = lm_db::list_users(&d, &p).await.unwrap();
    assert!(!users.is_empty());

    // 索引列表含自建索引
    let results = lm_db::list_indexes(&d, &p, None, Some("t")).await.unwrap();
    let names: Vec<String> = results[0]
        .rows
        .iter()
        .filter_map(|r| r.get(3).and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    assert!(names.contains(&"idx_t_v".to_string()), "{names:?}");
    cleanup(&path);
}

#[tokio::test]
async fn table_page_boundaries_types_and_errors() {
    let path = temp_db("page");
    let p = params(&path);
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE TABLE empty_t (a INTEGER, b VARCHAR); \
         CREATE TABLE nums AS SELECT range AS n FROM range(25)",
    )
    .await
    .unwrap();
    let page = d.table_page(&p, None, "empty_t", 1, 50).await.unwrap();
    assert_eq!(page.columns, ["a", "b"]);
    assert_eq!(page.total, 0);
    let page = d.table_page(&p, None, "nums", 0, 0).await.unwrap();
    assert_eq!(page.total, 25);
    assert_eq!(page.rows.len(), 25);
    let page = d.table_page(&p, None, "nums", 3, 10).await.unwrap();
    assert_eq!(page.rows.len(), 5);
    assert!(matches!(
        d.table_page(&p, None, "no_such", 1, 10).await,
        Err(DbError::Query(_))
    ));

    // 类型：日期/时间/列表/结构体/大整数
    let r = d
        .execute(
            &p,
            "SELECT DATE '2024-02-29' AS d, TIME '13:14:15' AS t, [1,2] AS xs, \
             {'a': 1, 'b': 'x'} AS st, 170141183460469231731687303715884105727::HUGEINT AS big",
        )
        .await
        .unwrap();
    assert_eq!(r[0].rows[0][0], json!("2024-02-29"));
    assert!(r[0].rows[0][1].as_str().unwrap().starts_with("13:14:15"));
    assert_eq!(r[0].rows[0][2], json!([1, 2]));
    assert_eq!(r[0].rows[0][3], json!({"a": 1, "b": "x"}));
    assert_eq!(
        r[0].rows[0][4],
        json!("170141183460469231731687303715884105727")
    );

    // 空 SQL / 语法错误
    assert!(matches!(d.execute(&p, " ; ").await, Err(DbError::Query(_))));
    assert!(matches!(
        d.execute(&p, "SELEC oops").await,
        Err(DbError::Query(_))
    ));
    cleanup(&path);
}

#[tokio::test]
async fn extra_path_fallback() {
    let path = temp_db("extra");
    let p = ConnectionParams {
        extra: json!({"path": path.to_string_lossy()}),
        ..Default::default()
    };
    let d = DuckdbDriver;
    d.execute(&p, "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (9)")
        .await
        .unwrap();
    let page = d.table_page(&p, None, "t", 1, 10).await.unwrap();
    assert_eq!(page.rows[0][0], json!(9));
    cleanup(&path);
}

#[tokio::test]
async fn paging_cache_and_keyset_scan() {
    let path = temp_db("paging");
    let mut p = params(&path);
    p.asset_id = Some(format!("paging-test-{}", path.display()));
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE TABLE comp (tenant VARCHAR NOT NULL, id INTEGER NOT NULL, \
         PRIMARY KEY (tenant, id)); \
         INSERT INTO comp VALUES ('b',2),('a',3),('a',1),('b',1),('a',2)",
    )
    .await
    .unwrap();
    lm_db::invalidate_page_cache(&p);

    let page1 = d.table_page(&p, None, "comp", 1, 2).await.unwrap();
    assert_eq!(page1.total, 5);
    assert!(!page1.total_cached);
    assert_eq!(page1.rows[0], vec![json!("a"), json!(1)]);
    let page2 = d.table_page(&p, None, "comp", 2, 2).await.unwrap();
    assert!(page2.total_cached);
    assert_eq!(page2.rows[0], vec![json!("a"), json!(3)]);

    // keyset 扫描全量有序不重不漏
    let mut seen: Vec<(String, i64)> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let batch = d
            .table_scan(&p, None, "comp", cursor.as_deref(), 2)
            .await
            .unwrap();
        for row in &batch.rows {
            seen.push((
                row[0].as_str().unwrap().to_string(),
                row[1].as_i64().unwrap(),
            ));
        }
        match batch.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        vec![
            ("a".into(), 1),
            ("a".into(), 2),
            ("a".into(), 3),
            ("b".into(), 1),
            ("b".into(), 2),
        ]
    );
    cleanup(&path);
}
