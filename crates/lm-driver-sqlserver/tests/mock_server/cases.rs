use super::*;

#[tokio::test]
pub(super) async fn mock_full_paths() {
    let (port, recorded) = start_mock(Mode::Normal).await;
    let p = params(port);
    let d = SqlServerDriver;

    d.test_connection(&p).await.unwrap();
    // 缓存连接探活复用
    d.test_connection(&p).await.unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    let app = tree.iter().find(|n| n.name == "app").expect("应含 app 库");
    assert_eq!(app.kind, "database");
    let dbo = app.children.iter().find(|n| n.name == "dbo").unwrap();
    assert_eq!(dbo.children.iter().find(|n| n.name == "users").unwrap().kind, "table");
    assert_eq!(dbo.children.iter().find(|n| n.name == "v_users").unwrap().kind, "view");
    assert!(tree.iter().any(|n| n.name == "otherdb" && n.children.is_empty()));

    let dbs = d.list_databases(&p).await.unwrap();
    let app = dbs.iter().find(|n| n.name == "app").unwrap();
    assert_eq!(
        app.children.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["dbo", "analytics"]
    );
    assert!(dbs.iter().find(|n| n.name == "otherdb").unwrap().has_children);
    let tables = d.list_tables(&p, None, Some("dbo")).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[1].kind, "view");
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    assert!(matches!(
        d.list_tables(&p, None, Some("bad;schema")).await,
        Err(DbError::Query(_))
    ));
    let cols = d.list_columns(&p, None, Some("dbo"), "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert!(matches!(
        d.list_columns(&p, None, None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    let page = d.table_page(&p, Some("dbo"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());

    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    assert_eq!(d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap()[0].affected, 2);
    assert_eq!(d.execute(&p, "DELETE FROM users WHERE id = 3").await.unwrap()[0].affected, 1);

    // 全类型解码
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(200));
    assert_eq!(row[2], json!(-300));
    assert_eq!(row[4], json!(-9000000000i64));
    assert_eq!(row[5], json!(1.5));
    assert_eq!(row[6], json!(-2.25));
    assert_eq!(row[7], json!("hello"));
    assert_eq!(row[8], json!("vc-text"));
    assert_eq!(row[11], json!("123e4567-e89b-12d3-a456-426614174000"));
    assert_eq!(row[12], json!("-123.45"));
    assert_eq!(row[13], json!("1.500"));
    assert_eq!(row[14], json!(12.34));
    assert_eq!(row[15], json!(5.5));
    assert_eq!(row[16], json!("00ff10"));
    assert_eq!(row[17], json!("01020304"));
    assert!(row[18].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[19].as_str().unwrap().starts_with("2026-12-20 10:11"), "{row:?}");
    assert_eq!(row[20], json!("2026-12-20"));
    assert!(row[21].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
    assert!(row[22].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[23].as_str().unwrap().contains("2026-12-20"), "{row:?}");
    assert_eq!(row[24], json!("<a>1</a>"));
    assert_eq!(row[25], json!("text-body"));
    assert_eq!(row[26], json!("ntext-body"));
    assert_eq!(row[27], json!("dead"));
    assert_eq!(row[28], json!(-42));
    assert_eq!(row[29], json!(true));
    assert_eq!(row[30], json!(12.34));
    assert_eq!(row[31], json!(5.5));
    assert!(row[32].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[33].as_str().unwrap().starts_with("2026-12-20 10:11"), "{row:?}");
    assert_eq!(row[34], serde_json::Value::Null);

    assert!(matches!(d.execute(&p, "SELECT * FROM bad_table").await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    let limited = d
        .execute_limited(&p, "DELETE FROM users WHERE id = 1; SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 1);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));

    // 固定会话：事务状态回读 + close 时回滚
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    assert_eq!(session.kind(), "sql_server");
    session.execute("BEGIN TRANSACTION; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    assert!(session.state().in_transaction);
    assert_eq!(session.state().database.as_deref(), Some("app"));
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    session.ping().await.unwrap();
    session.close().await.unwrap();
    assert!(!session.state().connected);
    assert!(recorded.lock().unwrap().iter().any(|s| s == "ROLLBACK"));
    drop(session);

    // KILL：成功 / 服务端拒绝 / 非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "9999").await, Err(DbError::Query(_))));
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    assert!(lm_driver_sqlserver::evict_cached_connection(&p));
    assert!(!lm_driver_sqlserver::evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    lm_driver_sqlserver::clear_connection_cache();
    d.test_connection(&p).await.unwrap();

    // 登录失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-mssql-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));
}

#[tokio::test]
pub(super) async fn mock_empty_databases_fallback() {
    let (port, _recorded) = start_mock(Mode::EmptyDatabases).await;
    let p = params(port);
    let d = SqlServerDriver;
    // sys.databases 为空时回退到当前库节点
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "app");
    assert!(!tree[0].children.is_empty());
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0].name, "app");
    assert_eq!(dbs[0].children.len(), 2);
}
