//! SQLite 驱动全路径补充：行增删改、视图/索引、巡检层（实时/账号/索引）、
//! 分页边界、标识符引用、错误路径。

use std::path::PathBuf;

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_sqlite::SqliteDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("lm-sqlite-extra-{tag}-{}-{n}.db", std::process::id()))
}

fn cleanup(path: &PathBuf) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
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
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, qty INTEGER); \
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
    let r = d.execute(&p, "DELETE FROM items WHERE id = 999").await.unwrap();
    assert_eq!(r[0].affected, 0);

    let r = d
        .execute(&p, "SELECT name, qty FROM items ORDER BY id")
        .await
        .unwrap();
    assert_eq!(r[0].rows, vec![vec![json!("苹果"), json!(15)], vec![json!("香蕉"), json!(25)]]);

    // 同一次 execute 内写后读可见
    let r = d
        .execute(&p, "INSERT INTO items VALUES (4,'梨',1); SELECT COUNT(*) AS c FROM items")
        .await
        .unwrap();
    assert_eq!(r[1].rows[0][0], json!(3));
    cleanup(&path);
}

#[tokio::test]
async fn metadata_includes_views_and_hides_sqlite_internal() {
    let path = temp_db("meta");
    let p = params(&path);
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT); \
         CREATE VIEW v_t AS SELECT id, v FROM t; \
         CREATE INDEX idx_t_v ON t(v)",
    )
    .await
    .unwrap();
    let tree = d.metadata_tree(&p).await.unwrap();
    let names: Vec<(&str, &str)> = tree[0]
        .children
        .iter()
        .map(|n| (n.name.as_str(), n.kind.as_str()))
        .collect();
    assert!(names.contains(&("t", "table")), "{names:?}");
    assert!(names.contains(&("v_t", "view")), "{names:?}");
    assert!(
        !names.iter().any(|(n, _)| n.starts_with("sqlite_")),
        "内部表不应出现: {names:?}"
    );
    let view = tree[0].children.iter().find(|n| n.name == "v_t").unwrap();
    let cols: Vec<&str> = view.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["id", "v"]);
    cleanup(&path);
}

#[tokio::test]
async fn inspect_layer_realtime_users_indexes() {
    let path = temp_db("inspect");
    let p = params(&path);
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE t (id INTEGER, v TEXT); CREATE INDEX idx_t_v ON t(v); \
         CREATE UNIQUE INDEX idx_t_id ON t(id); INSERT INTO t VALUES (1,'a')",
    )
    .await
    .unwrap();

    // 实时信息：5 条 PRAGMA
    let results = lm_db::realtime_info(&d, &p).await.unwrap();
    assert_eq!(results.len(), 5);
    // integrity_check 应为 ok
    assert_eq!(results[1].rows[0][0], json!("ok"));
    // page_count > 0
    assert!(results[2].rows[0][0].as_i64().unwrap() > 0);

    // 账号：SQLite 无服务端账号体系，走应用层账号档案（未配置时
    // 返回默认管理员档案，不再 Unsupported）
    let users = lm_db::list_users(&d, &p).await.unwrap();
    assert!(!users.is_empty());

    // 索引列表：含两个自建索引，可按表过滤
    let results = lm_db::list_indexes(&d, &p, None, None).await.unwrap();
    let names: Vec<String> = results[0]
        .rows
        .iter()
        .map(|r| r[0].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"idx_t_v".to_string()), "{names:?}");
    assert!(names.contains(&"idx_t_id".to_string()), "{names:?}");
    let filtered = lm_db::list_indexes(&d, &p, None, Some("不存在的表"))
        .await
        .unwrap();
    assert!(filtered[0].rows.is_empty());
    cleanup(&path);
}

#[tokio::test]
async fn table_page_boundaries_and_empty_table() {
    let path = temp_db("page");
    let p = params(&path);
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE empty_t (a INTEGER, b TEXT); \
         CREATE TABLE nums (n INTEGER); \
         WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM s WHERE n < 25) \
         INSERT INTO nums SELECT n FROM s",
    )
    .await
    .unwrap();

    // 空表：列名完整、total 0
    let page = d.table_page(&p, None, "empty_t", 1, 50).await.unwrap();
    assert_eq!(page.columns, ["a", "b"]);
    assert_eq!(page.total, 0);
    assert!(page.rows.is_empty());

    // page=0 按第 1 页，page_size=0 用默认 50
    let page = d.table_page(&p, None, "nums", 0, 0).await.unwrap();
    assert_eq!(page.total, 25);
    assert_eq!(page.rows.len(), 25);
    // 超大 page_size 截断到上限但不报错
    let page = d.table_page(&p, None, "nums", 1, 99999).await.unwrap();
    assert_eq!(page.rows.len(), 25);
    // 最后一页不满
    let page = d.table_page(&p, None, "nums", 3, 10).await.unwrap();
    assert_eq!(page.rows.len(), 5);
    // 不存在的表报错
    assert!(matches!(
        d.table_page(&p, None, "no_such", 1, 10).await,
        Err(DbError::Query(_))
    ));
    cleanup(&path);
}

#[tokio::test]
async fn quoted_identifiers_and_types() {
    let path = temp_db("quote");
    let p = params(&path);
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE \"my table\" (\"select\" INTEGER, \"a\"\"b\" TEXT); \
         INSERT INTO \"my table\" VALUES (1, 'x')",
    )
    .await
    .unwrap();
    let page = d.table_page(&p, None, "my table", 1, 10).await.unwrap();
    assert_eq!(page.columns, ["select", "a\"b"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("x")]);

    // 各种存储类型
    let r = d
        .execute(
            &p,
            "SELECT NULL AS a, 42 AS b, 3.25 AS c, '文本' AS d, x'deadbeef' AS e",
        )
        .await
        .unwrap();
    assert_eq!(
        r[0].rows[0],
        vec![
            serde_json::Value::Null,
            json!(42),
            json!(3.25),
            json!("文本"),
            json!("base64:3q2+7w==")
        ]
    );
    cleanup(&path);
}

#[tokio::test]
async fn error_paths_and_extra_path_fallback() {
    let d = SqliteDriver;
    // 空 SQL
    let p = ConnectionParams {
        database: Some(":memory:".into()),
        ..Default::default()
    };
    assert!(matches!(d.execute(&p, "  ; ").await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, "").await, Err(DbError::Query(_))));
    // 语法错误
    assert!(matches!(
        d.execute(&p, "SELEC oops").await,
        Err(DbError::Query(_))
    ));
    // 路径是目录
    let dir_params = ConnectionParams {
        database: Some(std::env::temp_dir().to_string_lossy().into_owned()),
        ..Default::default()
    };
    assert!(d.test_connection(&dir_params).await.is_err());

    // extra.path 兜底
    let path = temp_db("extra");
    let p = ConnectionParams {
        extra: json!({"path": path.to_string_lossy()}),
        ..Default::default()
    };
    d.execute(&p, "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (9)")
        .await
        .unwrap();
    let page = d.table_page(&p, None, "t", 1, 10).await.unwrap();
    assert_eq!(page.rows[0][0], json!(9));
    cleanup(&path);
}

#[tokio::test]
async fn paging_cache_stable_order_and_keyset_scan() {
    let path = temp_db("paging");
    let mut p = params(&path);
    p.asset_id = Some(format!("paging-test-{}", path.display()));
    let d = SqliteDriver;
    // 复合主键乱序插入；无主键表；可空主键表（含 NULL 键）
    d.execute(
        &p,
        "CREATE TABLE comp (tenant TEXT NOT NULL, id INTEGER NOT NULL, v TEXT, \
         PRIMARY KEY (tenant, id)); \
         INSERT INTO comp VALUES ('b',2,'x'),('a',3,'x'),('a',1,'x'),('b',1,'x'),('a',2,'x'); \
         CREATE TABLE nopk (n INTEGER); \
         INSERT INTO nopk VALUES (5),(4),(3),(2),(1); \
         CREATE TABLE nullpk (id TEXT PRIMARY KEY, v INTEGER); \
         INSERT INTO nullpk VALUES (NULL,1),('a',2),(NULL,3),('b',4)",
    )
    .await
    .unwrap();
    lm_db::invalidate_page_cache(&p);

    // 稳定排序分页：复合键序 a1,a2 / a3,b1 / b2；总数首查不带缓存标注
    let page1 = d.table_page(&p, None, "comp", 1, 2).await.unwrap();
    assert_eq!(page1.total, 5);
    assert!(!page1.total_cached);
    assert_eq!(page1.rows[0][0], json!("a"));
    assert_eq!(page1.rows[0][1], json!(1));
    // 翻页总数走缓存并标注
    let page2 = d.table_page(&p, None, "comp", 2, 2).await.unwrap();
    assert_eq!(page2.total, 5);
    assert!(page2.total_cached);
    assert_eq!(page2.rows[0][1], json!(3));
    // 外部写入后 TTL 内总数滞后（标注可见）；失效后重查
    d.execute(&p, "INSERT INTO comp VALUES ('c',1,'x')").await.unwrap();
    let stale = d.table_page(&p, None, "comp", 1, 2).await.unwrap();
    assert_eq!(stale.total, 5);
    assert!(stale.total_cached);
    lm_db::invalidate_page_cache(&p);
    let fresh = d.table_page(&p, None, "comp", 1, 2).await.unwrap();
    assert_eq!(fresh.total, 6);
    assert!(!fresh.total_cached);

    // keyset 扫描：复合键续读全量不重不漏且有序
    let mut seen: Vec<(String, i64)> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let batch = d
            .table_scan(&p, None, "comp", cursor.as_deref(), 2)
            .await
            .unwrap();
        assert_eq!(batch.columns, ["tenant", "id", "v"]);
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
            ("c".into(), 1),
        ]
    );

    // 无主键：OFFSET 回退扫描全量
    let mut count = 0;
    let mut cursor: Option<String> = None;
    loop {
        let batch = d
            .table_scan(&p, None, "nopk", cursor.as_deref(), 2)
            .await
            .unwrap();
        count += batch.rows.len();
        match batch.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(count, 5);

    // 可空主键含 NULL：扫描回退 OFFSET，NULL 行不漏
    let mut values: Vec<i64> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let batch = d
            .table_scan(&p, None, "nullpk", cursor.as_deref(), 3)
            .await
            .unwrap();
        values.extend(batch.rows.iter().map(|r| r[1].as_i64().unwrap()));
        match batch.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    values.sort_unstable();
    assert_eq!(values, vec![1, 2, 3, 4]);
    cleanup(&path);
}
