use super::*;

fn params() -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        ..Default::default()
    }
}

#[test]
fn kind_and_url_building() {
    assert_eq!(ClickhouseDriver.kind(), "clickhouse");
    assert_eq!(base_url(&params()).unwrap(), "http://127.0.0.1:8123");
    assert_eq!(
        query_url(&params(), true).unwrap(),
        "http://127.0.0.1:8123/?default_format=JSON"
    );
    assert_eq!(query_url(&params(), false).unwrap(), "http://127.0.0.1:8123/");

    let p = ConnectionParams {
        host: Some("https://ch.example.com/".to_string()),
        port: Some(8443),
        database: Some("my db".to_string()),
        ..Default::default()
    };
    assert_eq!(
        query_url(&p, true).unwrap(),
        "https://ch.example.com:8443/?database=my%20db&default_format=JSON"
    );

    let v6 = ConnectionParams {
        host: Some("::1".to_string()),
        ..Default::default()
    };
    assert_eq!(base_url(&v6).unwrap(), "http://[::1]:8123");

    // extra.scheme 覆盖 host 前缀
    let mut p = params();
    p.extra = serde_json::json!({"scheme": "https"});
    assert_eq!(base_url(&p).unwrap(), "https://127.0.0.1:8123");

    assert!(matches!(
        base_url(&ConnectionParams::default()),
        Err(DbError::Connection(_))
    ));
}

#[test]
fn sql_building() {
    assert!(databases_sql().contains("system.databases"));
    assert!(tables_sql().contains("system.tables"));
    assert!(columns_sql().contains("system.columns"));
    assert_eq!(
        count_sql("app", "events"),
        "SELECT count() AS c FROM `app`.`events`"
    );
    assert_eq!(
        page_sql("app", "events", 3, 50),
        "SELECT * FROM `app`.`events` LIMIT 50 OFFSET 100"
    );
    // page/page_size 归一化
    assert_eq!(
        page_sql("app", "events", 0, 0),
        "SELECT * FROM `app`.`events` LIMIT 50 OFFSET 0"
    );
    // 标识符转义：反斜杠与反引号
    assert_eq!(quote_ident("a`b\\c"), "`a\\`b\\\\c`");
    assert!(is_query("SELECT 1"));
    assert!(is_query("EXISTS TABLE t"));
    assert!(!is_query("INSERT INTO t VALUES (1)"));
    assert!(!is_query("ALTER TABLE t DELETE WHERE x = 1"));
}

#[test]
fn parse_format_json_response() {
    let body = r#"{"meta":[{"name":"id","type":"UInt64"},{"name":"name","type":"String"}],
        "data":[{"id":"42","name":"a"},{"id":"43","name":null}],"rows":2}"#;
    let r = parse_json_response(body).unwrap();
    assert_eq!(r.columns, vec!["id", "name"]);
    assert_eq!(r.rows.len(), 2);
    // UInt64 以字符串原样保留
    assert_eq!(r.rows[0][0], serde_json::json!("42"));
    assert_eq!(r.rows[1][1], Json::Null);

    // 空结果仍有列名
    let r = parse_json_response(r#"{"meta":[{"name":"id","type":"UInt64"}],"data":[],"rows":0}"#)
        .unwrap();
    assert_eq!(r.columns, vec!["id"]);
    assert!(r.rows.is_empty());

    assert!(parse_json_response("not json").is_err());
}

#[test]
fn parse_summary_and_tree() {
    assert_eq!(
        parse_summary_affected(Some(r#"{"read_rows":"0","written_rows":"7"}"#)),
        7
    );
    assert_eq!(parse_summary_affected(None), 0);
    assert_eq!(parse_summary_affected(Some("garbage")), 0);

    let tree = build_tree(
        vec!["app".to_string(), "empty".to_string()],
        vec![
            ("app".into(), TreeNode::new("events", "table")),
            ("app".into(), TreeNode::new("v_events", "view")),
        ],
        vec![
            ("app".into(), "events".into(), "id".into()),
            ("app".into(), "events".into(), "ts".into()),
        ],
    );
    assert_eq!(tree.len(), 2);
    assert_eq!(tree[0].name, "app");
    assert_eq!(tree[0].kind, "database");
    assert_eq!(tree[0].children[0].name, "events");
    assert_eq!(tree[0].children[0].kind, "table");
    assert_eq!(tree[0].children[0].children.len(), 2);
    assert_eq!(tree[0].children[0].children[1].kind, "column");
    assert_eq!(tree[0].children[1].kind, "view");
    assert!(tree[1].children.is_empty());
}

#[test]
fn table_nodes_carry_system_tables_stats() {
    let result = QueryResult::new(
        vec![],
        vec![vec![
            Json::from("report_db"), Json::from("ods_orders"), Json::from("MergeTree"),
            Json::from("(user_id, created_at)"), Json::from("toYYYYMM(created_at)"),
            Json::from("user_id"), Json::from("default"), Json::from(0),
            Json::from("12840220"), Json::from("4509715660"), Json::from("订单明细"),
        ], vec![
            Json::from("report_db"), Json::from("v_daily"), Json::from("View"),
            Json::from(""), Json::from(""), Json::from(""), Json::from(""),
            Json::from(0), Json::Null, Json::Null, Json::from(""),
        ]],
    );
    let nodes = table_nodes(&result);
    let stats = nodes[0].1.stats.as_ref().expect("stats");
    assert_eq!(stats.engine.as_deref(), Some("MergeTree"));
    assert_eq!(stats.table_rows, Some(12840220));
    assert_eq!(stats.data_length, Some(4509715660));
    assert_eq!(stats.primary_key.as_deref(), Some("user_id"));
    assert_eq!(stats.sort_key.as_deref(), Some("(user_id, created_at)"));
    assert_eq!(stats.partition_key.as_deref(), Some("toYYYYMM(created_at)"));
    assert_eq!(stats.storage_policy.as_deref(), Some("default"));
    assert_eq!(stats.is_temporary, Some(false));
    assert_eq!(nodes[0].1.comment.as_deref(), Some("订单明细"));
    assert_eq!(nodes[1].1.kind, "view");
    assert_eq!(nodes[1].1.stats.as_ref().and_then(|s| s.table_rows), None);
}

#[tokio::test]
async fn unreachable_server_is_connection_error() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        port: Some(59991),
        ..Default::default()
    };
    let err = ClickhouseDriver.test_connection(&p).await;
    assert!(
        matches!(err, Err(DbError::Connection(_))),
        "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
    );
    let err = ClickhouseDriver.execute(&p, "SELECT 1").await;
    assert!(
        matches!(err, Err(DbError::Connection(_))),
        "execute 不可达必须返回连接错误，实际: {err:?}"
    );
}

#[tokio::test]
async fn invalid_table_name_rejected_before_connect() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        port: Some(59991),
        ..Default::default()
    };
    let err = ClickhouseDriver
        .table_page(&p, None, "t; DROP TABLE t", 1, 10)
        .await;
    assert!(matches!(err, Err(DbError::Query(_))));
}
