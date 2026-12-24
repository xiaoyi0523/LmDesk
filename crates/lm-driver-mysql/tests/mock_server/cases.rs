use super::*;

#[tokio::test]
pub(super) async fn mock_full_paths() {
    let (port, recorded) = start_mock().await;
    let p = params(port);
    let d = MysqlDriver;

    d.test_connection(&p).await.unwrap();
    // 连接池缓存命中与状态
    let stats = lm_driver_mysql::pool_stats(&p).expect("应有缓存池");
    assert!(stats.0 >= 1 && stats.2 >= 1, "{stats:?}");
    d.test_connection(&p).await.unwrap();

    // 元数据树：库 -> 表/视图 -> 列
    let tree = d.metadata_tree(&p).await.unwrap();
    let app = tree.iter().find(|n| n.name == "app").expect("应含 app 库");
    let users = app.children.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(
        users.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt"]
    );
    let view = app.children.iter().find(|n| n.name == "v_users").unwrap();
    assert_eq!(view.kind, "view");
    assert!(tree.iter().any(|n| n.name == "empty_db" && n.children.is_empty()));

    // 懒加载列表
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["app", "empty_db"]);
    let tables = d.list_tables(&p, Some("app"), None).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(3));
    assert_eq!(tables[0].comment.as_deref(), Some("用户表"));
    assert_eq!(tables[1].kind, "view");
    assert_eq!(tables[1].comment, None);
    // 表统计元数据：真值带回，视图除创建时间外如实为空
    let st = tables[0].stats.as_ref().expect("users 应有统计");
    assert_eq!(st.table_rows, Some(128450));
    assert_eq!(st.data_length, Some(50528256));
    assert_eq!(st.index_length, Some(132120576));
    assert_eq!(st.auto_increment, Some(128451));
    assert_eq!(st.engine.as_deref(), Some("InnoDB"));
    assert_eq!(st.collation.as_deref(), Some("utf8mb4_general_ci"));
    assert_eq!(st.update_time.as_deref(), Some("2026-12-20 09:12:00"));
    assert_eq!(st.create_time.as_deref(), Some("2025-08-14 10:20:00"));
    assert_eq!(st.primary_key.as_deref(), Some("id"));
    assert_eq!(st.index_count, Some(3));
    assert_eq!(st.fk_count, Some(1));
    assert_eq!(st.trigger_count, Some(2));
    let vst = tables[1].stats.as_ref().expect("视图创建时间应保留");
    assert_eq!(vst.table_rows, None);
    assert_eq!(vst.engine, None);
    assert_eq!(vst.create_time.as_deref(), Some("2025-11-01 08:00:00"));
    assert_eq!(users.stats.as_ref().unwrap().table_rows, Some(128450));
    assert_eq!(tables[2].comment, None);
    // database 回退 p.database；无库报错
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_db = p.clone();
    no_db.database = None;
    no_db.asset_id = Some(format!("lm-mock-mysql-nodb-{port}"));
    assert!(matches!(d.list_tables(&no_db, None, None).await, Err(DbError::Query(_))));
    assert!(matches!(d.list_columns(&no_db, None, None, "users").await, Err(DbError::Query(_))));
    let cols = d.list_columns(&p, Some("app"), None, "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert_eq!(d.list_columns(&p, None, None, "users").await.unwrap().len(), 3);

    // 分页：显式 schema / 回退 / 第二页 / 空表 / 列名回退
    let page = d.table_page(&p, Some("app"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());
    let ghost = d.table_page(&p, Some("app"), "ghost", 1, 10).await.unwrap();
    assert_eq!(ghost.columns, ["x"]);
    assert_eq!(ghost.rows[0][0], json!(9));

    // 多语句：写 + 读
    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    let inserted = d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap();
    assert_eq!(inserted[0].affected, 2);

    // 全类型解码（文本协议）
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(-7));
    assert_eq!(row[2], json!(250));
    assert_eq!(row[5], json!(-70000));
    assert_eq!(row[6], json!(4000000000u64));
    assert_eq!(row[8], json!(-9000000000i64));
    assert_eq!(row[9], json!("18000000000000000000"));
    assert_eq!(row[10], json!("9007199254740993"));
    assert_eq!(row[11], json!("9007199254740993"));
    assert_eq!(row[12], json!(1.5));
    assert_eq!(row[13], json!(-2.25));
    assert_eq!(row[14], json!("NaN"));
    assert_eq!(row[15], json!("123.45"));
    assert_eq!(row[16], json!("-0.50"));
    assert_eq!(row[17], json!("hello"));
    assert_eq!(row[19], json!("base64:AP8Q"));
    assert_eq!(row[21], json!({"k": 1}));
    assert!(row[22].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert_eq!(row[24], json!("2026-12-20"));
    assert_eq!(row[25], json!("25:00:00"));
    assert!(row[26].as_str().unwrap().starts_with("-01:02:03"), "{row:?}");
    assert_eq!(row[27], json!("blob-text"));
    assert_eq!(row[28], json!("base64:AP8="));
    assert_eq!(row[29], json!("long text"));
    assert_eq!(row[30], json!("ab"));
    assert_eq!(row[31], json!(2026));
    assert_eq!(row[32], json!("b"));
    assert_eq!(row[33], json!("x,y"));
    assert_eq!(row[36], serde_json::Value::Null);
    assert_eq!(row[37], serde_json::Value::Null);

    // 错误路径
    assert!(matches!(d.execute(&p, "SELECT * FROM bad_table").await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

    // 限行：截断与不截断、写语句
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    assert_eq!(limited[0].row_limit, None);
    let limited = d
        .execute_limited(&p, "DELETE FROM users WHERE id = 1; SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 1);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));

    // 固定会话：server_id、事务内多语句、空 SQL
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    let r = session.execute("BEGIN; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    assert_eq!(r.len(), 2);
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    session.execute("COMMIT").await.unwrap();
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    drop(session);

    // 服务端中止：合法 id 与非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    // 缓存失效后重连、清空后重连
    assert!(lm_driver_mysql::evict_cached_connection(&p));
    assert!(!lm_driver_mysql::evict_cached_connection(&p));
    assert_eq!(lm_driver_mysql::pool_stats(&p), None);
    d.test_connection(&p).await.unwrap();
    lm_driver_mysql::clear_connection_cache();
    d.test_connection(&p).await.unwrap();

    // 认证失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-mysql-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));

    // 会话变量参数表经 after_connect 真下发（SET SESSION 预处理）
    let mut with_vars = p.clone();
    with_vars.asset_id = Some(format!("lm-mock-mysql-vars-{port}"));
    with_vars.extra = json!({"config": {"params": [
        {"name": "sql_mode", "value": "STRICT_ALL_TABLES"},
        {"name": "charset", "value": "utf8mb4"},
        {"name": "collation", "value": "utf8mb4_bin"},
        {"name": "time_zone", "value": "+08:00"}
    ]}});
    d.test_connection(&with_vars).await.unwrap();
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|r| r.contains("SET SESSION `sql_mode`")),
        "{reqs:?}"
    );
    assert!(reqs.iter().any(|r| r == "AUTH app"), "{reqs:?}");
}
