use super::*;

#[tokio::test]
pub(super) async fn cov_mock_ops_full() {
    let port = spawn_mock(MockCfg { config_databases: Some(4), ..Default::default() });
    let p = mock_params(port, "cov-redis-ops");
    let d = RedisDriver;
    assert_eq!(d.ping(&p).await.unwrap(), "PONG");
    assert_eq!(d.key_type(&p, "name").await.unwrap(), "string");
    assert_eq!(d.key_type(&p, "missing").await.unwrap(), "none");
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    assert_eq!(d.get_string(&p, "missing").await.unwrap(), None);
    d.set_string(&p, "newkey", "v1").await.unwrap();
    assert_eq!(d.get_string(&p, "newkey").await.unwrap().as_deref(), Some("v1"));
    let hash = d.hash_get_all(&p, "user:1").await.unwrap();
    assert_eq!(hash[0].0, "age");
    assert_eq!(d.list_range(&p, "list1", 0, -1).await.unwrap().len(), 4);
    assert_eq!(d.list_range(&p, "list1", 1, 2).await.unwrap(), vec!["b", "c"]);
    assert_eq!(d.set_members(&p, "set1").await.unwrap(), vec!["m1", "m2", "m3"]);
    let z = d.zset_range(&p, "zset1", 0, -1).await.unwrap();
    assert_eq!(z.len(), 3);
    assert_eq!(d.ttl(&p, "ttlkey").await.unwrap(), 500);
    assert_eq!(d.ttl(&p, "missing").await.unwrap(), -2);
    assert_eq!(d.delete(&p, &[]).await.unwrap(), 0);
    assert_eq!(d.delete(&p, &["newkey", "missing"]).await.unwrap(), 1);
    d.rename(&p, "plainkey", "renamed").await.unwrap();
    assert_eq!(d.key_type(&p, "renamed").await.unwrap(), "string");
    assert!(d.rename(&p, "missing", "x").await.is_err());
    let stream = d.stream_range(&p, "stream1", 0).await.unwrap();
    assert_eq!(stream.len(), 2);
    assert_eq!(d.stream_range(&p, "stream1", 1).await.unwrap().len(), 1);
    assert!(d.stream_range(&p, "", 0).await.is_err());
    assert!(d.stream_range(&p, "missing", 0).await.unwrap().is_empty());
    // scan 分页
    let (next, batch) = d.scan_keys(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(batch.len(), 5);
    assert_ne!(next, 0);
    let (next2, batch2) = d.scan_keys(&p, "prefix:*", next, 100).await.unwrap();
    assert_eq!(next2, 0);
    assert_eq!(batch2.len(), 7);
    let (n, b, c) = d.scan_keys_mode(&p, "prefix:*", 0, "fast").await.unwrap();
    assert_eq!((n, c), (0, 1000));
    assert_eq!(b.len(), 12);
    let (_, _, c) = d.scan_keys_mode(&p, "prefix:*", 5, "safe").await.unwrap();
    assert_eq!(c, 100);
    let (_, _, c) = d.scan_keys_mode(&p, "prefix:*", 0, "快速").await.unwrap();
    assert_eq!(c, 1000);
    assert!(d.scan_keys_mode(&p, "*", 0, "weird").await.is_err());
    // formatted get/set
    let v = d.get_value_formatted(&p, "jsonval", None, None).await.unwrap();
    assert_eq!(v["format"], json!("json"));
    let v = d.get_value_formatted(&p, "phpval", None, Some("auto")).await.unwrap();
    assert_eq!(v["format"], json!("php"));
    let v = d.get_value_formatted(&p, "user:1", Some("raw"), Some("text")).await.unwrap();
    assert_eq!(v["value"], json!("hello"));
    assert!(d.get_value_formatted(&p, "", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "missing", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "list1", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "name", Some("f"), None).await.is_err());
    assert!(d.get_value_formatted(&p, "user:1", Some("nope"), None).await.is_err());
    assert!(d.get_value_formatted(&p, "name", None, Some("yaml")).await.is_err());
    let r = d.set_value_formatted(&p, "fmtkey", None, "json", &json!({"b": 2})).await.unwrap();
    assert_eq!(r["format"], json!("json"));
    // KEEPTTL 失败回退 + TTL 恢复
    d.set_value_formatted(&p, "oldkeepttl", None, "text", &json!("new")).await.unwrap();
    assert_eq!(d.get_string(&p, "oldkeepttl").await.unwrap().as_deref(), Some("new"));
    assert_eq!(d.ttl(&p, "oldkeepttl").await.unwrap(), 100);
    d.set_value_formatted(&p, "user:1", Some("raw"), "text", &json!("world")).await.unwrap();
    assert!(d.set_value_formatted(&p, "", None, "text", &json!("x")).await.is_err());
    assert!(d.set_value_formatted(&p, "k", None, "yaml", &json!("x")).await.is_err());
    // inspect_unknown 全模块
    for key in ["jsonkey", "tskey", "bfkey", "cfkey", "cmskey", "tdkey", "topkkey", "veckey", "weirdkey", "bigdump", "nodump", "noenc", "nomem", "nodebug"] {
        let v = d.inspect_unknown(&p, key).await.unwrap();
        assert_eq!(v["key"], json!(key), "{key}");
    }
    let v = d.inspect_unknown(&p, "jsonkey").await.unwrap();
    assert_eq!(v["editable"], json!(true));
    let v = d.inspect_unknown(&p, "bigdump").await.unwrap();
    assert!(v["dump_size"].as_u64().unwrap() > 1_000_000);
    assert!(d.inspect_unknown(&p, "").await.is_err());
    assert!(d.inspect_unknown(&p, "missing").await.is_err());
    // set_json_value
    d.set_json_value(&p, "jsonkey", r#"{"name":"bob"}"#).await.unwrap();
    assert!(d.set_json_value(&p, "", "{}").await.is_err());
    assert!(d.set_json_value(&p, "jsonkey", "{bad").await.is_err());
    // export/import 往返 + progress + cancel
    let exported = d.export_keys(&p, "user:*").await.unwrap();
    let parsed = parse_exported_keys(&exported).unwrap();
    assert_eq!(parsed.len(), 2);
    let all = d.export_keys(&p, "").await.unwrap();
    assert!(parse_exported_keys(&all).unwrap().len() > 10);
    let imported = d.import_keys(&p, &exported).await.unwrap();
    assert_eq!(imported, 2);
    let dump_import = d
        .import_keys(&p, r#"[{"key":"restored1","type":"weirdtype","ttl":60,"value":{"$dump_b64":"RFVNUA=="}}]"#)
        .await
        .unwrap();
    assert_eq!(dump_import, 1);
    let empty_import = d
        .import_keys(&p, r#"[{"key":"emptyhash","type":"hash","value":{}},{"key":"emptylist","type":"list","value":[]}]"#)
        .await
        .unwrap();
    assert_eq!(empty_import, 2);
    assert!(d.import_keys(&p, "not json").await.is_err());
    let progress = Arc::new(Mutex::new(Vec::new()));
    let progress2 = progress.clone();
    let exported2 = d
        .export_keys_progress(
            &p,
            "prefix:*",
            None,
            Some(Arc::new(move |done, total| progress2.lock().unwrap().push((done, total)))),
        )
        .await
        .unwrap();
    assert_eq!(parse_exported_keys(&exported2).unwrap().len(), 12);
    assert!(!progress.lock().unwrap().is_empty());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(d.export_keys_progress(&p, "*", Some(cancel), None).await.is_err());
    // key_meta 全类型
    for (key, kind) in [
        ("name", "string"), ("user:1", "hash"), ("list1", "list"),
        ("set1", "set"), ("zset1", "zset"), ("stream1", "stream"), ("weirdkey", "weirdtype"),
    ] {
        let v = d.key_meta(&p, key).await.unwrap();
        assert_eq!(v["type"], json!(kind), "{key}");
        assert_eq!(v["exists"], json!(true));
    }
    let v = d.key_meta(&p, "missing").await.unwrap();
    assert_eq!(v["exists"], json!(false));
    let v = d.key_meta(&p, "noenc").await.unwrap();
    assert_eq!(v["encoding"], Value::Null);
    // collection_page
    let v = d.collection_page(&p, "user:1", 0, 2, "").await.unwrap();
    assert!(v["items"].as_array().unwrap().len() <= 2);
    let v = d.collection_page(&p, "set1", 0, 100, "*").await.unwrap();
    assert_eq!(v["total"], json!(3));
    let v = d.collection_page(&p, "zset1", 0, 100, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 3);
    let v = d.collection_page(&p, "list1", 0, 2, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    let v = d.collection_page(&p, "list1", 2, 2, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert!(d.collection_page(&p, "missing", 0, 10, "*").await.is_err());
    assert!(d.collection_page(&p, "name", 0, 10, "*").await.is_err());
    // get_bytes/set_bytes
    let v = d.get_bytes(&p, "binval").await.unwrap();
    assert_eq!(v["exists"], json!(true));
    assert_eq!(v["size"], json!(3));
    let v = d.get_bytes(&p, "missing").await.unwrap();
    assert_eq!(v["exists"], json!(false));
    let n = d.set_bytes(&p, "ttlkey", "aGk=").await.unwrap();
    assert_eq!(n, 2);
    assert_eq!(d.ttl(&p, "ttlkey").await.unwrap(), 500);
    assert!(d.set_bytes(&p, "k", "!!!").await.is_err());
    // big_keys_chunk
    let v = d.big_keys_chunk(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(v["scanned"], json!(10));
    assert!(v["total"].as_i64().unwrap() > 0);
    let v = d.big_keys_chunk(&p, "", 0, 500).await.unwrap();
    assert!(v["items"].as_array().unwrap().len() > 10);
    let v = d.big_keys_chunk(&p, "nomatch:*", 0, 100).await.unwrap();
    assert_eq!(v["scanned"], json!(0));
    evict_cached_connection(&p);
}

#[tokio::test]
pub(super) async fn cov_mock_driver_session() {
    let port = spawn_mock(MockCfg { config_databases: Some(4), ..Default::default() });
    let p = mock_params(port, "cov-redis-driver");
    let d = RedisDriver;
    assert_eq!(d.kind(), "redis");
    d.test_connection(&p).await.unwrap();
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 4);
    assert!(tree[0].name.starts_with("db0 · "), "{}", tree[0].name);
    assert!(tree[0].name.ends_with(" keys"), "{}", tree[0].name);
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 4);
    assert!(dbs[0].has_children);
    // table_page
    let page = d.table_page(&p, None, "prefix:*", 1, 5).await.unwrap();
    assert_eq!(page.rows.len(), 5);
    assert_eq!(page.total, 12);
    let page = d.table_page(&p, Some("db0"), "prefix:*", 3, 5).await.unwrap();
    assert_eq!(page.rows.len(), 2);
    let page = d.table_page(&p, Some("0"), "", 1, 3).await.unwrap();
    assert_eq!(page.rows.len(), 3);
    let tables = d.list_tables(&p, Some("db0"), None).await.unwrap();
    assert!(tables.iter().any(|t| t.name.starts_with("prefix")));
    let tables = d.list_tables(&p, Some("db0 · 30 keys"), None).await.unwrap();
    assert!(!tables.is_empty());
    let cols = d.list_columns(&p, Some("db0"), None, "prefix").await.unwrap();
    assert_eq!(cols.len(), 12);
    let cols = d.list_columns(&p, None, None, "prefix:*").await.unwrap();
    assert_eq!(cols.len(), 12);
    let cols = d.list_columns(&p, None, None, "*").await.unwrap();
    assert!(cols.len() > 12);
    let cols = d.list_columns(&p, None, None, "").await.unwrap();
    assert!(cols.len() > 12);
    // search
    let found = d.search_objects(&p, "prefix", 5).await.unwrap();
    assert_eq!(found.len(), 5);
    assert!(d.search_objects(&p, "", 5).await.is_err());
    let found = d.search_objects(&p, "prefix:0?", 50).await.unwrap();
    assert!(found.is_empty());
    // execute
    let r = d.execute(&p, "PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    let r = d.execute(&p, "SET execkey v").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("OK"));
    let r = d.execute(&p, "DEL execkey").await.unwrap();
    assert_eq!(r[0].affected, 1);
    let r = d.execute(&p, "LRANGE list1 0 -1").await.unwrap();
    assert_eq!(r[0].rows.len(), 4);
    let r = d.execute(&p, "HSET user:9 name carol").await.unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(d.execute(&p, "").await.is_err());
    assert!(d.execute(&p, "NOSUCHCMD x").await.is_err());
    let r = d.execute_limited(&p, "LRANGE list1 0 -1", 2).await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    // readonly
    let mut ro = p.clone();
    ro.asset_id = Some("cov-redis-ro".into());
    ro.extra = json!({"timeout_ms": 5000, "readonly": true});
    assert!(d.execute(&ro, "SET k v").await.is_err());
    assert!(d.execute(&ro, "GET name").await.is_ok());
    // session
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "redis");
    assert_eq!(session.server_id().as_deref(), Some("42"));
    let r = session.execute("PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    session.execute("BEGIN").await.unwrap();
    session.execute("SET txkey 1").await.unwrap();
    let r = session.execute("COMMIT").await.unwrap();
    assert!(!r.is_empty());
    session.execute("BEGIN").await.unwrap();
    session.execute("SET txkey 2").await.unwrap();
    session.execute("ROLLBACK").await.unwrap();
    assert_eq!(d.get_string(&p, "txkey").await.unwrap().as_deref(), Some("1"));
    session.execute("SELECT 0").await.unwrap();
    assert!(session.execute("").await.is_err());
    session.ping().await.unwrap();
    let state = session.state();
    assert_eq!(state.kind, "redis");
    // cancel
    assert!(d.cancel_server_query(&p, "42").await.unwrap());
    assert!(d.cancel_server_query(&p, "notanumber").await.is_err());
    // close 时在 MULTI 中发 DISCARD
    session.execute("BEGIN").await.unwrap();
    session.close().await.unwrap();
    // readonly session
    let mut ro_session = d.open_session(&ro).await.unwrap();
    assert!(ro_session.execute("SET k v").await.is_err());
    assert!(ro_session.execute("GET name").await.is_ok());
    ro_session.close().await.unwrap();
    evict_cached_connection(&p);
    evict_cached_connection(&ro);
}

#[tokio::test]
pub(super) async fn cov_mock_variants_and_errors() {
    // PING 异常回复
    let port = spawn_mock(MockCfg { ping_reply: Some("HELLO".into()), ..Default::default() });
    let p = mock_params(port, "cov-redis-ping");
    let d = RedisDriver;
    assert!(d.test_connection(&p).await.is_err());
    let mut session = d.open_session(&p).await.unwrap();
    assert!(session.ping().await.is_err());
    session.close().await.unwrap();
    evict_cached_connection(&p);
    // CONFIG 被禁 → metadata 回退 16
    let port = spawn_mock(MockCfg::default());
    let p = mock_params(port, "cov-redis-noconfig");
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 16);
    evict_cached_connection(&p);
    // 认证
    let port = spawn_mock(MockCfg { password: Some("secret".into()), ..Default::default() });
    let mut p = mock_params(port, "cov-redis-auth");
    p.password = Some("secret".into());
    d.test_connection(&p).await.unwrap();
    evict_cached_connection(&p);
    let mut p = mock_params(port, "cov-redis-auth-bad");
    p.password = Some("wrong".into());
    assert!(d.test_connection(&p).await.is_err());
    let p = mock_params(port, "cov-redis-auth-none");
    assert!(d.test_connection(&p).await.is_err());
    // 连接错误分支
    let mut p = mock_params(1, "cov-redis-refused");
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"config": {"params": [{"name": "unknown_param", "value": "1"}]}});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"config": {"encoding": "bogus-encoding"}});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"mode": "weird"});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"url": "redis://[invalid"});
    assert!(d.test_connection(&p).await.is_err());
    // 缓存命中/evict/clear
    let port = spawn_mock(MockCfg::default());
    let p = mock_params(port, "cov-redis-cache");
    d.test_connection(&p).await.unwrap();
    d.test_connection(&p).await.unwrap();
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    clear_connection_cache();
    d.test_connection(&p).await.unwrap();
    evict_cached_connection(&p);
    // transport 未解析
    let mut p = mock_params(port, "cov-redis-transport");
    p.extra = json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080}});
    assert!(d.test_connection(&p).await.is_err());
    // 哨兵缺主节点名
    let mut p = mock_params(port, "cov-redis-sentinel-noname");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 3000});
    assert!(d.test_connection(&p).await.is_err());
    // 集群 db!=0
    let mut p = mock_params(port, "cov-redis-cluster-db");
    p.extra = json!({"mode": "cluster", "db": 2, "timeout_ms": 3000});
    assert!(d.test_connection(&p).await.is_err());
    // 集群+transport 已解析但无 node_map
    let mut p = mock_params(port, "cov-redis-cluster-transport");
    p.extra = json!({
        "mode": "cluster", "timeout_ms": 3000,
        "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080},
        "transport_resolved": true
    });
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 集群种子不可达
    let mut p = mock_params(1, "cov-redis-cluster-dead");
    p.extra = json!({"mode": "cluster", "timeout_ms": 2000});
    assert!(d.test_connection(&p).await.is_err());
    // 哨兵种子不可达
    let mut p = mock_params(1, "cov-redis-sentinel-dead");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 2000, "config": {"sentinelName": "mymaster"}});
    assert!(d.test_connection(&p).await.is_err());
}

#[tokio::test]
pub(super) async fn cov_mock_sentinel_cluster() {
    // 哨兵正常：mock 同时扮演哨兵与主节点
    let port = spawn_mock(MockCfg {
        sentinel_master: Some(("127.0.0.1".into(), 0)),
        config_databases: Some(2),
        ..Default::default()
    });
    // sentinel_master 端口需为 mock 自身：用第二台指向第一台
    let master_port = port;
    let sentinel_port = spawn_mock(MockCfg {
        sentinel_master: Some(("127.0.0.1".into(), master_port)),
        ..Default::default()
    });
    let d = RedisDriver;
    let mut p = mock_params(sentinel_port, "cov-redis-sentinel");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 5000, "config": {"sentinelName": "mymaster"}});
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    evict_cached_connection(&p);
    // 哨兵查不到主节点
    let port = spawn_mock(MockCfg::default());
    let mut p = mock_params(port, "cov-redis-sentinel-unknown");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 3000, "config": {"sentinelName": "mymaster"}});
    assert!(d.test_connection(&p).await.is_err());
    // 集群正常
    let port = spawn_mock(MockCfg { config_databases: Some(2), ..Default::default() });
    let mut p = mock_params(port, "cov-redis-cluster");
    p.extra = json!({"mode": "cluster", "timeout_ms": 5000});
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    let page = d.table_page(&p, None, "prefix:*", 1, 5).await.unwrap();
    assert_eq!(page.total, 12);
    assert!(d.table_page(&p, Some("db2"), "*", 1, 5).await.is_err());
    let (next, batch) = d.scan_keys(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(batch.len(), 5);
    assert_eq!(next, 5);
    let (next, batch) = d.scan_keys(&p, "prefix:*", 10, 5).await.unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(next, 0);
    let v = d.big_keys_chunk(&p, "prefix:*", 0, 100).await.unwrap();
    assert!(v["items"].as_array().unwrap().len() >= 10);
    let r = d.execute(&p, "PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    let found = d.search_objects(&p, "prefix", 3).await.unwrap();
    assert_eq!(found.len(), 3);
    let tables = d.list_tables(&p, Some("db0"), None).await.unwrap();
    assert!(!tables.is_empty());
    let cols = d.list_columns(&p, None, None, "prefix").await.unwrap();
    assert_eq!(cols.len(), 12);
    let mut session = d.open_session(&p).await.unwrap();
    session.execute("PING").await.unwrap();
    session.close().await.unwrap();
    evict_cached_connection(&p);
    // 哨兵 via node_map 改写
    let master_port = spawn_mock(MockCfg::default());
    let sentinel_port = spawn_mock(MockCfg {
        sentinel_master: Some(("10.0.0.2".into(), 6379)),
        ..Default::default()
    });
    let mut p = mock_params(26379, "cov-redis-via-map");
    p.host = Some("10.0.0.1".into());
    p.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "transport_resolved": true,
        "config": {"sentinelName": "mymaster", "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}"),
            "10.0.0.2:6379": format!("127.0.0.1:{master_port}")
        }
    });
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    evict_cached_connection(&p);
    // via_map 主节点不在改写表
    let mut p2 = p.clone();
    p2.asset_id = Some("cov-redis-via-map-missing".into());
    p2.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "transport_resolved": true,
        "config": {"sentinelName": "mymaster", "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}")
        }
    });
    assert!(matches!(d.test_connection(&p2).await, Err(DbError::Unsupported(_))));
    // via_map 第一哨兵不可达、第二成功；第一哨兵查不到、第二成功
    let mut p3 = p.clone();
    p3.asset_id = Some("cov-redis-via-map-retry".into());
    p3.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "transport_resolved": true,
        "sentinel_nodes": ["10.0.0.1:26379"],
        "config": {"sentinelName": "mymaster", "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}"),
            "10.0.0.2:6379": format!("127.0.0.1:{master_port}")
        }
    });
    p3.host = Some("127.0.0.1".into());
    p3.port = Some(1);
    d.test_connection(&p3).await.unwrap();
    evict_cached_connection(&p3);
}
