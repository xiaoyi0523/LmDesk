use super::*;

#[tokio::test]
pub(super) async fn mock_driver_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-cass-1");
    let driver = CassandraDriver;
    driver.test_connection(&p).await.unwrap();
    // 缓存命中：第二次 connect 直接走缓存
    driver.test_connection(&p).await.unwrap();

    let tree = driver.metadata_tree(&p).await.unwrap();
    let ks_names: Vec<&str> = tree.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(ks_names, vec!["app_ks", "empty_ks", "zeta_ks"]);
    let app = &tree[0];
    let table_names: Vec<&str> = app.children.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(table_names, vec!["orders", "users", "users_view"]);
    let users = app.children.iter().find(|n| n.name == "users").unwrap();
    let col_names: Vec<&str> = users.children.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(col_names, vec!["id", "created", "note", "name"]);
    let view = app.children.iter().find(|n| n.name == "users_view").unwrap();
    assert_eq!(view.kind, "view");

    let dbs = driver.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        vec!["app_ks", "empty_ks", "zeta_ks"]
    );
    assert!(dbs[0].has_children);

    let tables = driver.list_tables(&p, Some("app_ks"), None).await.unwrap();
    let names: Vec<&str> = tables.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["orders", "users", "users_view"]);
    let orders = tables.iter().find(|n| n.name == "orders").unwrap();
    assert_eq!(orders.comment.as_deref(), Some("订单表"));
    // 有注释时主键也不丢（stats.primary_key，不再借 comment 通道）
    assert_eq!(orders.stats.as_ref().and_then(|s| s.primary_key.as_deref()), Some("id"));
    let users_t = tables.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users_t.comment, None);
    assert_eq!(
        users_t.stats.as_ref().and_then(|s| s.primary_key.as_deref()),
        Some("id, created")
    );
    assert_eq!(users_t.column_count, Some(3));
    // zeta: comment null 且无 pk 列聚合 → comment None；empty_ks 空
    let zeta = driver.list_tables(&p, Some("zeta_ks"), None).await.unwrap();
    assert_eq!(zeta.len(), 1);
    assert_eq!(zeta[0].comment, None);
    let empty = driver.list_tables(&p, Some("empty_ks"), None).await.unwrap();
    assert!(empty.is_empty());
    // database 缺省走 params.database；都缺 → Query 错误
    assert_eq!(driver.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_ks = mock_params(&server, "cov-cass-noks");
    no_ks.database = None;
    assert!(matches!(
        driver.list_tables(&no_ks, None, None).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.list_tables(&p, Some("bad;ks"), None).await,
        Err(DbError::Query(_))
    ));

    let cols = driver
        .list_columns(&p, Some("app_ks"), None, "users")
        .await
        .unwrap();
    assert_eq!(
        cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        vec!["id", "created", "note", "name"]
    );
    assert!(matches!(
        driver.list_columns(&no_ks, None, None, "users").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.list_columns(&p, Some("app_ks"), None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    // table_page 顺序翻页（缓存续走）+ 跳页 + 超出末页 + 空表
    let page1 = driver.table_page(&p, Some("app_ks"), "users", 1, 2).await.unwrap();
    assert_eq!(page1.rows.len(), 2);
    assert!(page1.has_next && !page1.total_known);
    assert_eq!(page1.columns, vec!["id", "name", "created"]);
    let page2 = driver.table_page(&p, Some("app_ks"), "users", 2, 2).await.unwrap();
    assert_eq!(page2.rows.len(), 2);
    assert_eq!(page2.rows[0][0], json!(3));
    let page3 = driver.table_page(&p, Some("app_ks"), "users", 3, 2).await.unwrap();
    assert_eq!(page3.rows.len(), 1);
    assert!(!page3.has_next);
    // 跳页从头逐页丢弃
    let jump = driver.table_page(&p, Some("app_ks"), "users", 3, 2).await.unwrap();
    assert_eq!(jump.rows.len(), 1);
    // 超出末页：确切总数
    let beyond = driver.table_page(&p, Some("app_ks"), "users", 9, 2).await.unwrap();
    assert!(beyond.rows.is_empty());
    assert!(beyond.total_known);
    assert_eq!(beyond.total, 5);
    // 空表：元数据列名兜底（mock 对 emptytbl 列查询回 0 行 → 结果列名）
    let empty_page = driver
        .table_page(&p, Some("app_ks"), "emptytbl", 1, 10)
        .await
        .unwrap();
    assert!(empty_page.rows.is_empty());
    assert_eq!(empty_page.columns, vec!["id", "name"]);
    // 未指定 keyspace / 非法 ks
    assert!(matches!(
        driver.table_page(&no_ks, None, "users", 1, 10).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.table_page(&p, Some("bad;ks"), "users", 1, 10).await,
        Err(DbError::Query(_))
    ));

    // execute 多条 + USE + 写语句 + 错误
    let results = driver
        .execute(&p, "SELECT id, name FROM t; INSERT INTO t (id) VALUES (3); USE zeta_ks")
        .await
        .unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].rows.len(), 2);
    assert_eq!(results[0].rows[1][1], Json::Null);
    assert_eq!(results[1].affected, 0);
    assert_eq!(results[2].affected, 0);
    // BATCH 整块
    let results = driver
        .execute(
            &p,
            "BEGIN BATCH INSERT INTO t (id) VALUES (1); INSERT INTO t (id) VALUES (2); APPLY BATCH;",
        )
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    // 空 CQL
    assert!(matches!(
        driver.execute(&p, "  ; ").await,
        Err(DbError::Query(_))
    ));
    // 服务端错误
    assert!(matches!(
        driver.execute(&p, "SELECT errmarker FROM t").await,
        Err(DbError::Query(_))
    ));
    // USE 非法 keyspace
    assert!(matches!(
        driver.execute(&p, "USE \"bad;ks\"").await,
        Err(DbError::Query(_))
    ));
    // readonly 拦截写
    let mut ro = mock_params(&server, "cov-cass-ro");
    ro.extra = json!({"readonly": true});
    assert!(driver.execute(&ro, "INSERT INTO t (id) VALUES (1)").await.is_err());
    assert!(driver.execute(&ro, "SELECT id FROM t").await.is_ok());

    // execute_limited 截断与不截断、USE、写语句、空
    let limited = driver
        .execute_limited(&p, "SELECT id FROM manyrows", 3)
        .await
        .unwrap();
    assert_eq!(limited[0].rows.len(), 3);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(3));
    let full = driver
        .execute_limited(&p, "SELECT id FROM manyrows", 50)
        .await
        .unwrap();
    assert_eq!(full[0].rows.len(), 10);
    assert!(!full[0].truncated);
    let mixed = driver
        .execute_limited(&p, "USE app_ks; INSERT INTO t (id) VALUES (1)", 5)
        .await
        .unwrap();
    assert_eq!(mixed.len(), 2);
    assert!(matches!(
        driver.execute_limited(&p, "", 5).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.execute_limited(&p, "SELECT errmarker FROM manyrows", 5).await,
        Err(DbError::Query(_))
    ));

    // alltypes 全类型行
    let all = driver.execute(&p, "SELECT * FROM alltypes").await.unwrap();
    let row = &all[0].rows[0];
    let col = |name: &str| {
        let idx = all[0].columns.iter().position(|c| c == name).unwrap();
        row[idx].clone()
    };
    assert_eq!(col("c_ascii"), json!("ascii-val"));
    assert_eq!(col("c_bigint"), json!(9_000_000_000i64));
    assert_eq!(col("c_blob"), json!("base64:AQID"));
    assert_eq!(col("c_bool"), json!(true));
    assert_eq!(col("c_counter"), json!(42));
    assert_eq!(col("c_decimal"), json!("123.45"));
    assert_eq!(col("c_double"), json!(2.5));
    assert_eq!(col("c_float"), json!(0.5));
    assert_eq!(col("c_inet"), json!("192.168.1.1"));
    assert_eq!(col("c_list"), json!([1, 2]));
    assert_eq!(col("c_map"), json!({"k": 1}));
    assert_eq!(col("c_set"), json!(["s1"]));
    assert_eq!(col("c_ts"), json!("1970-01-01 00:00:00.000Z"));
    assert_eq!(col("c_date"), json!("1970-01-01"));
    assert_eq!(col("c_time"), json!("01:02:03.5"));
    assert_eq!(col("c_smallint"), json!(3));
    assert_eq!(col("c_tinyint"), json!(-4));
    assert_eq!(col("c_duration"), json!("1mo2d3ns"));
    assert_eq!(col("c_tuple"), json!([7, "seven"]));
    assert_eq!(col("c_map_dup"), json!([[1, "a"], [1, "b"]]));
    assert_eq!(col("c_varint"), json!("256"));
    assert_eq!(col("c_null"), Json::Null);
    assert_eq!(col("c_udt"), json!({"city": "武汉", "zip": null}));
    // uuid/timeuuid/inet 作 map 键
    assert!(col("c_map_uuid").is_object());
    assert!(col("c_map_timeuuid").is_object());
    assert_eq!(col("c_map_inet"), json!({"10.0.0.1": "ip"}));
    assert!(col("c_uuid").as_str().unwrap().contains('-'));
    assert!(col("c_timeuuid").as_str().unwrap().contains('-'));

    // evict / clear 缓存
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_auth_paths() {
    let server = spawn_mock(true);
    let mut p = mock_params(&server, "cov-cass-auth");
    p.username = Some("cassandra".into());
    p.password = Some("secret".into());
    CassandraDriver.test_connection(&p).await.unwrap();
    clear_connection_cache();
    // 错误密码
    let mut bad = mock_params(&server, "cov-cass-auth-bad");
    bad.username = Some("cassandra".into());
    bad.password = Some("wrongpass".into());
    assert!(matches!(
        CassandraDriver.test_connection(&bad).await,
        Err(DbError::Connection(_))
    ));
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_session_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-cass-session");
    let driver = CassandraDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "cassandra");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("cassandra-"));
    let state = session.state();
    assert!(state.connected);
    assert_eq!(state.database.as_deref(), Some("app_ks"));
    assert!(!state.in_transaction);
    session.ping().await.unwrap();

    // 普通查询与写
    let r = session.execute("SELECT id, name FROM t").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    // BEGIN 缓冲 → COMMIT 拼 BATCH
    let r = session
        .execute("BEGIN; INSERT INTO t (id) VALUES (1); INSERT INTO t (id) VALUES (2)")
        .await
        .unwrap();
    assert_eq!(r.len(), 3);
    assert!(session.state().in_transaction);
    // 重复 BEGIN 报错
    assert!(session.execute("BEGIN").await.is_err());
    // 缓冲中读语句直执行
    let r = session.execute("SELECT id FROM t").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(!session.state().in_transaction);
    let queries = server.cfg.queries.lock().unwrap().clone();
    assert!(queries.iter().any(|q| q.contains("BEGIN BATCH")));
    // 空 COMMIT / ROLLBACK 无缓冲
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    // BEGIN 后 ROLLBACK 丢弃计数
    session.execute("BEGIN").await.unwrap();
    session.execute("INSERT INTO t (id) VALUES (9)").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(r[0].columns[0].contains("已丢弃"));
    // USE 切 keyspace
    session.execute("USE zeta_ks").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("zeta_ks"));
    assert!(session.execute("USE \"bad;ks\"").await.is_err());
    // 空语句与服务端错误
    assert!(session.execute(" ; ").await.is_err());
    assert!(session.execute("SELECT errmarker FROM t").await.is_err());
    // prepared 批量：各 JSON 类型
    let done = session
        .execute_prepared_batch(
            "INSERT INTO t (v) VALUES (?)",
            vec![vec![json!("a")], vec![json!("b")], vec![json!(null)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 3);
    // 同 cql 复用 prepared 缓存
    let done = session
        .execute_prepared_batch("INSERT INTO t (v) VALUES (?)", vec![vec![json!("c")]])
        .await
        .unwrap();
    assert_eq!(done, 1);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_bigint (v) VALUES (?)",
            vec![vec![json!(123)], vec![json!(-5)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_bool (v) VALUES (?)",
            vec![vec![json!(true)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 1);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_double (v) VALUES (?)",
            vec![vec![json!(1.5)], vec![json!(18446744073709551615u64)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    // 对象/数组 → Text
    let done = session
        .execute_prepared_batch(
            "INSERT INTO t (v) VALUES (?)",
            vec![vec![json!({"x": 1})], vec![json!([1, 2])]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    // prepare 失败
    assert!(session
        .execute_prepared_batch("INSERT INTO errmarker (v) VALUES (?)", vec![vec![json!("a")]])
        .await
        .is_err());
    // cancel 已注册会话
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    // cancel 不存在
    assert!(driver
        .cancel_server_query(&p, "cassandra-nonexistent")
        .await
        .is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    // close 后 cancel 报错
    assert!(driver.cancel_server_query(&p, &server_id).await.is_err());
}

#[tokio::test]
pub(super) async fn mock_session_readonly_and_cancel_interrupt() {
    let server = spawn_mock(false);
    let mut p = mock_params(&server, "cov-cass-session-ro");
    p.extra = json!({"readonly": true});
    let mut session = CassandraDriver.open_session(&p).await.unwrap();
    assert!(session.execute("INSERT INTO t (id) VALUES (1)").await.is_err());
    assert!(session
        .execute_prepared_batch("INSERT INTO t (v) VALUES (?)", vec![vec![json!("a")]])
        .await
        .is_err());
    session.close().await.unwrap();
}
