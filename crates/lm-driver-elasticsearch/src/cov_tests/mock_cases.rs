use super::*;

#[tokio::test]
pub(super) async fn mock_driver_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-1");
    let driver = ElasticsearchDriver;
    driver.test_connection(&p).await.unwrap();
    assert!(driver.list_databases(&p).await.unwrap().is_empty());

    let tree = driver.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 2);
    let logs = tree.iter().find(|n| n.name == "logs").unwrap();
    let cols: Vec<&str> = logs.children.iter().map(|n| n.name.as_str()).collect();
    assert!(cols.contains(&"title.keyword") && cols.contains(&"user.name"));
    // 带索引过滤
    let mut filtered = mock_params(&server, "cov-es-filter");
    filtered.database = Some("logs".into());
    let tree = driver.metadata_tree(&filtered).await.unwrap();
    assert!(!tree.is_empty());
    let tables = driver.list_tables(&p, None, None).await.unwrap();
    assert_eq!(tables.len(), 2);
    assert!(tables[0].has_children);
    let cols = driver.list_columns(&p, None, None, "logs").await.unwrap();
    assert_eq!(cols.len(), 2);
    assert!(driver.list_columns(&p, None, None, "Bad Index").await.is_err());

    // table_page PIT 浅页 + 顺序续走 + 回第 1 页
    let page1 = driver.table_page(&p, None, "logs", 1, 3).await.unwrap();
    assert_eq!(page1.rows.len(), 3);
    assert_eq!(page1.total, TOTAL_DOCS as i64);
    assert_eq!(page1.columns[0], "_id");
    let page2 = driver.table_page(&p, None, "logs", 2, 3).await.unwrap();
    assert_eq!(page2.rows[0][1], json!(3));
    let page1_again = driver.table_page(&p, None, "logs", 1, 3).await.unwrap();
    assert_eq!(page1_again.rows[0][1], json!(0));
    // 游标缓存 PIT 过期 → 重走
    let key = cursor_cache_key(&p, "logs", 3);
    cursor_cache_put(&key, 2, "expired-pit".into(), json!([2]));
    let page2 = driver.table_page(&p, None, "logs", 2, 3).await.unwrap();
    assert_eq!(page2.rows[0][1], json!(3));
    // 深页 PIT search_after
    let deep = driver.table_page(&p, None, "logs", 21, 500).await.unwrap();
    assert_eq!(deep.rows.len(), 500);
    assert_eq!(deep.rows[0][1], json!(10000));
    // 深页超出末尾
    let beyond = driver.table_page(&p, None, "logs", 30, 500).await.unwrap();
    assert!(beyond.rows.is_empty());
    // 无 PIT 深页回退成功
    let deep = driver.table_page(&p, None, "nopit", 21, 500).await.unwrap();
    assert_eq!(deep.rows.len(), 500);
    // 无 PIT 深页回退也失败 → 合并错误
    assert!(driver.table_page(&p, None, "nopitfail", 21, 500).await.is_err());
    // 无 PIT 浅页 from/size
    let shallow = driver.table_page(&p, None, "nopitfail", 2, 3).await.unwrap();
    assert_eq!(shallow.rows[0][1], json!(3));
    // PIT 响应缺 id → 浅页回退
    let shallow = driver.table_page(&p, None, "pitnoid", 1, 3).await.unwrap();
    assert_eq!(shallow.rows.len(), 3);
    // 深页缺 sort 游标
    assert!(driver.table_page(&p, None, "nosort", 21, 500).await.is_err());
    assert!(driver
        .table_page(&p, None, "nosortnopit", 21, 500)
        .await
        .is_err());
    // 空索引 / 非法索引
    let empty = driver.table_page(&p, None, "emptyidx", 1, 10).await.unwrap();
    assert!(empty.rows.is_empty());
    assert!(driver.table_page(&p, None, "", 1, 10).await.is_err());
    assert!(driver.table_page(&p, None, "a/b", 1, 10).await.is_err());
    // 搜索错误 / 坏 JSON / 空 body
    assert!(driver.table_page(&p, None, "erridx", 1, 10).await.is_err());
    let bad = driver.execute(&p, "GET /badjson/_search").await;
    assert!(bad.is_err());

    // search_objects
    let hits = driver.search_objects(&p, "log", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "logs"));
    let hits = driver.search_objects(&filtered, "user", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "users"));
    assert!(driver.search_objects(&p, "  ", 10).await.is_err());
    // 通配转义不报错
    let _ = driver.search_objects(&p, "lo*s?x\\y", 10).await.unwrap();

    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_execute_input_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-exec");
    let driver = ElasticsearchDriver;
    assert!(driver.execute(&p, "  ").await.is_err());
    // SQL 多条 + limit 追加/已有 LIMIT 不追加 + 截断
    let r = driver
        .execute(&p, "SELECT n FROM logs; SELECT n FROM logs LIMIT 5")
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].rows.len(), 5);
    let r = driver
        .execute_limited(&p, "SELECT n FROM logs", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    let r = driver
        .execute_limited(&p, "SELECT n FROM logs LIMIT 5", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(driver.execute(&p, "SELECT errmarker FROM logs").await.is_err());
    // DSL 无 size / 有 size 取小 / 坏 JSON / 错误
    let r = driver
        .execute_limited(&p, "{\"query\": {\"match_all\": {}}, \"size\": 100}", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    let r = driver
        .execute_limited(&p, "{\"query\": {\"match_all\": {}}}", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = driver.execute(&p, "{\"query\": {\"match_all\": {}}, \"size\": 2}").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(driver.execute(&p, "{bad json").await.is_err());
    assert!(driver
        .execute(&p, "{\"query\": {\"match\": {\"x\": \"errmarker\"}}}")
        .await
        .is_err());
    // DSL 带索引过滤
    let mut filtered = mock_params(&server, "cov-es-exec-filter");
    filtered.database = Some("logs".into());
    let r = driver.execute(&filtered, "{\"size\": 1}").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // REST 多块 + limit 截断
    let r = driver
        .execute_limited(
            &p,
            "GET /_cat/indices?v\n\nPOST /logs/_search\n{\"size\": 5}",
            1,
        )
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[1].rows.len(), 1);
    assert!(r[1].truncated);
    // REST 各形状
    let r = driver.execute(&p, "GET /logs/_count").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver
        .execute(&p, "POST /logs/_doc\n{\"title\": \"hi\"}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "HEAD /logs").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = driver.execute(&p, "GET _cat/indices?v").await.unwrap();
    assert_eq!(r[0].columns, vec!["health", "status", "index"]);
    let r = driver
        .execute(&p, "POST /_bulk\n{\"index\": {\"_index\": \"logs\", \"_id\": \"1\"}}\n{\"title\": \"a\"}\n{\"index\": {\"_index\": \"logs\", \"_id\": \"2\"}}\n{\"title\": \"b\"}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert_eq!(r[0].affected, 1);
    let r = driver
        .execute(&p, "POST /_msearch\n{\"index\": \"logs\"}\n{\"query\": {\"match_all\": {}}}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "PUT /newidx").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "DELETE /logs/_doc/1").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // REST 错误状态
    assert!(matches!(
        driver.execute(&p, "GET /err401").await,
        Err(DbError::Connection(_))
    ));
    assert!(matches!(
        driver.execute(&p, "GET /err403").await,
        Err(DbError::Connection(_))
    ));
    assert!(matches!(
        driver.execute(&p, "GET /err500").await,
        Err(DbError::Query(_))
    ));
    assert!(driver.execute(&p, "GET /emptybody/_search").await.is_ok());
    // readonly: SQL 写拦截 / REST 写拦截 / 读放行
    let mut ro = mock_params(&server, "cov-es-ro");
    ro.extra = json!({"readonly": true});
    assert!(driver.execute(&ro, "DELETE FROM logs WHERE n = 1").await.is_err());
    assert!(driver.execute(&ro, "PUT /newidx").await.is_err());
    assert!(driver.execute(&ro, "POST /logs/_doc\n{}").await.is_err());
    assert!(driver
        .execute(&ro, "POST /logs/_search\n{\"size\": 1}")
        .await
        .is_ok());
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_index_admin_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-admin");
    let driver = ElasticsearchDriver;
    driver.create_index(&p, "newidx").await.unwrap();
    assert!(driver.create_index(&p, "existing").await.is_err());
    assert!(driver.create_index(&p, "Bad").await.is_err());
    driver.delete_index(&p, "newidx").await.unwrap();
    // rename_index 成功
    let r = driver.rename_index(&p, "logs", "logs2").await.unwrap();
    assert_eq!(r["created"], json!(5));
    // 同名 / 目标已存在 / HEAD 错误
    assert!(driver.rename_index(&p, "logs", "logs").await.is_err());
    assert!(driver.rename_index(&p, "logs", "taken").await.is_err());
    assert!(driver.rename_index(&p, "logs", "headerr").await.is_err());
    // settings 读取失败容忍
    let r = driver.rename_index(&p, "nosettings", "nosettings2").await.unwrap();
    assert_eq!(r["created"], json!(5));
    // reindex 各失败形态（删目标保源）
    assert!(driver.rename_index(&p, "logs", "timeout-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "fail-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "partial-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "err-idx").await.is_err());
    // rename via alias 成功（轮询两次）
    let r = rename_index_via_alias(&p, "logs", "logs-alias-target")
        .await
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    // 源不存在 / 缺 task / failures / 计数不一致
    assert!(rename_index_via_alias(&p, "missing-src", "dst1").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "notask").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "dstfail").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "dstcount").await.is_err());
    assert!(rename_index_via_alias(&p, "", "dst").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "logs").await.is_err());
    let mut ro = mock_params(&server, "cov-es-admin-ro");
    ro.extra = json!({"readonly": true});
    assert!(rename_index_via_alias(&ro, "logs", "dst").await.is_err());
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_session_and_cancel_paths() {
    let server = spawn_mock(false);
    let mut p = mock_params(&server, "cov-es-session");
    p.database = Some("logs".into());
    let driver = ElasticsearchDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "elasticsearch");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("lmdesk-es-"));
    assert_eq!(session.state().database.as_deref(), Some("logs"));
    session.ping().await.unwrap();
    // REST 读 / DSL / SQL
    let r = session.execute("GET /_cat/indices?v").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("{\"size\": 2}").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("SELECT n FROM logs").await.unwrap();
    assert_eq!(r[0].rows.len(), 5);
    assert!(session.execute("{bad").await.is_err());
    // USE 切索引
    session.execute("USE users").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("users"));
    let r = session.execute("{\"size\": 1}").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // BEGIN 缓冲写、读直执行、COMMIT 逐条
    session.execute("BEGIN").await.unwrap();
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    session
        .execute("POST /logs/_doc\n{\"title\": \"a\"}")
        .await
        .unwrap();
    session.execute("PUT /newidx").await.unwrap();
    let r = session.execute("GET /logs/_count").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r.len(), 2);
    assert!(!session.state().in_transaction);
    // ROLLBACK 丢弃
    session.execute("START TRANSACTION").await.unwrap();
    session.execute("DELETE /logs").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    // 无缓冲 COMMIT/ROLLBACK
    let r = session.execute("COMMIT").await.unwrap();
    assert!(r.is_empty());
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    // COMMIT 中途失败定位
    session.execute("BEGIN").await.unwrap();
    session.execute("PUT /newidx2").await.unwrap();
    session.execute("GET /err500").await.unwrap_err();
    session.execute("PUT /existing").await.unwrap();
    assert!(session.execute("COMMIT").await.is_err());
    // cancel 命中两个任务
    *server.cfg.opaque_id.lock().unwrap() = Some(server_id.clone());
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    let requests = server.cfg.requests.lock().unwrap().clone();
    assert!(requests.iter().any(|r| r.contains("/_tasks/node1:42/_cancel")));
    assert!(requests.iter().any(|r| r.contains("/_tasks/node1:44/_cancel")));
    assert!(driver
        .cancel_server_query(&p, "lmdesk-es-nonexistent")
        .await
        .is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    // readonly 会话 SQL 写拦截
    let mut ro = mock_params(&server, "cov-es-session-ro");
    ro.extra = json!({"readonly": true});
    let mut session = driver.open_session(&ro).await.unwrap();
    assert!(session
        .execute("DELETE FROM logs WHERE n = 1")
        .await
        .is_err());
    assert!(session.execute("PUT /newidx").await.is_err());
    session.close().await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_non_es_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-es-nones");
    assert!(matches!(
        ElasticsearchDriver.test_connection(&p).await,
        Err(DbError::Connection(_))
    ));
    assert!(ElasticsearchDriver.open_session(&p).await.is_err());
    clear_connection_cache();
}
