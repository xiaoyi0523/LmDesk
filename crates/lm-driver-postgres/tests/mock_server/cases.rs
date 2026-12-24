use super::*;

#[tokio::test]
pub(super) async fn mock_full_paths() {
    let (port, recorded) = start_mock().await;
    let p = params(port);
    let d = PostgresDriver;

    d.test_connection(&p).await.unwrap();
    let stats = lm_driver_postgres::pool_stats(&p).expect("应有缓存池");
    assert!(stats.0 >= 1, "{stats:?}");
    d.test_connection(&p).await.unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    let public = tree.iter().find(|n| n.name == "public").expect("应含 public");
    assert_eq!(public.kind, "schema");
    let users = public.children.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(
        users.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt"]
    );
    assert_eq!(
        public.children.iter().find(|n| n.name == "v_users").unwrap().kind,
        "view"
    );
    assert!(tree.iter().any(|n| n.name == "empty_schema" && n.children.is_empty()));

    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["public", "analytics", "empty_schema"]
    );
    assert!(dbs.iter().all(|n| n.kind == "schema"));
    let tables = d.list_tables(&p, None, Some("public")).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(3));
    assert_eq!(tables[1].kind, "view");
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    let cols = d.list_columns(&p, None, Some("public"), "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert_eq!(d.list_columns(&p, None, None, "users").await.unwrap().len(), 3);

    let page = d.table_page(&p, Some("public"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());
    let ghost = d.table_page(&p, Some("public"), "ghost", 1, 10).await.unwrap();
    assert_eq!(ghost.columns, ["x"]);
    assert_eq!(ghost.rows[0][0], json!(9));

    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    assert_eq!(d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap()[0].affected, 2);

    // 全类型解码（简单查询文本格式）
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(7));
    assert_eq!(row[3], json!(-9000000000i64));
    assert_eq!(row[4], json!(123));
    assert_eq!(row[6], json!(1.5));
    assert_eq!(row[7], json!(-2.25));
    assert_eq!(row[8], json!("123.45"));
    assert_eq!(row[10], json!("hello"));
    assert_eq!(row[14], json!("123e4567-e89b-12d3-a456-426614174000"));
    assert_eq!(row[15], json!({"k": 1}));
    assert_eq!(row[16], json!([1, 2]));
    assert_eq!(row[17], json!("2026-12-20"));
    assert!(row[18].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
    assert!(row[20].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[21].as_str().unwrap().contains("2026-12-20"), "{row:?}");
    assert_eq!(row[22], json!("base64:AP8Q"));
    assert_eq!(row[23], json!([1, 2, null]));
    assert_eq!(row[24], json!([3, -4]));
    assert_eq!(row[25], json!([-9000000000i64]));
    assert_eq!(row[26], json!(["a", null, "b"]));
    assert_eq!(row[28], json!([true, false]));
    assert_eq!(row[29], json!([1.5]));
    assert_eq!(row[30], json!([2.5, null]));
    assert_eq!(row[31], json!("127.0.0.1"));
    assert_eq!(row[32], json!("::1"));
    assert_eq!(row[33], json!("10.0.0.0/8"));
    assert_eq!(row[35], serde_json::Value::Null);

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

    // 固定会话
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    session.execute("BEGIN; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    session.execute("COMMIT").await.unwrap();
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    drop(session);

    // 服务端中止：接受 / 未接受 / 非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(!d.cancel_server_query(&p, "9999").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    assert!(lm_driver_postgres::evict_cached_connection(&p));
    assert!(!lm_driver_postgres::evict_cached_connection(&p));
    assert_eq!(lm_driver_postgres::pool_stats(&p), None);
    d.test_connection(&p).await.unwrap();
    lm_driver_postgres::clear_connection_cache();
    d.test_connection(&p).await.unwrap();

    // 认证失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-pg-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));

    // 启动参数：默认 Schema + 参数表 + 编码经 options 下发
    let mut with_opts = p.clone();
    with_opts.asset_id = Some(format!("lm-mock-pg-opts-{port}"));
    with_opts.extra = json!({"config": {
        "defaultSchema": "analytics",
        "encoding": "UTF-8",
        "params": [{"name": "statement_timeout", "value": "5000"}]
    }});
    d.test_connection(&with_opts).await.unwrap();
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|r| r.contains("search_path=analytics") && r.contains("statement_timeout=5000")),
        "{reqs:?}"
    );
}
