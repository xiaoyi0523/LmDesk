use super::*;

fn params() -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        ..Default::default()
    }
}

#[test]
fn kind_and_url_building() {
    assert_eq!(TdengineDriver.kind(), "tdengine");
    assert_eq!(base_url(&params()).unwrap(), "http://127.0.0.1:6041");
    assert_eq!(
        rest_sql_url(&params(), None).unwrap(),
        "http://127.0.0.1:6041/rest/sql"
    );
    assert_eq!(
        rest_sql_url(&params(), Some("power")).unwrap(),
        "http://127.0.0.1:6041/rest/sql/power"
    );
    assert_eq!(
        rest_sql_url(&params(), Some("my db")).unwrap(),
        "http://127.0.0.1:6041/rest/sql/my%20db"
    );

    let p = ConnectionParams {
        host: Some("https://td.example.com/".to_string()),
        port: Some(6042),
        ..Default::default()
    };
    assert_eq!(
        rest_sql_url(&p, None).unwrap(),
        "https://td.example.com:6042/rest/sql"
    );

    let v6 = ConnectionParams {
        host: Some("::1".to_string()),
        ..Default::default()
    };
    assert_eq!(base_url(&v6).unwrap(), "http://[::1]:6041");
    assert!(matches!(
        base_url(&ConnectionParams::default()),
        Err(DbError::Connection(_))
    ));
}

#[test]
fn credentials_defaults() {
    assert_eq!(credentials(&params()), ("root", "taosdata"));
    let p = ConnectionParams {
        username: Some("app".to_string()),
        ..Default::default()
    };
    assert_eq!(credentials(&p), ("app", ""));
    let p = ConnectionParams {
        username: Some("app".to_string()),
        password: Some("secret".to_string()),
        ..Default::default()
    };
    assert_eq!(credentials(&p), ("app", "secret"));
}

#[test]
fn sql_building() {
    assert_eq!(TEST_SQL, "SELECT server_version()");
    assert_eq!(describe_sql("power", "meters"), "DESCRIBE `power`.`meters`");
    assert_eq!(
        count_sql("power", "meters"),
        "SELECT COUNT(*) FROM `power`.`meters`"
    );
    assert_eq!(
        page_sql("power", "meters", 2, 20),
        "SELECT * FROM `power`.`meters` LIMIT 20 OFFSET 20"
    );
    assert_eq!(
        page_sql("power", "meters", 0, 0),
        "SELECT * FROM `power`.`meters` LIMIT 50 OFFSET 0"
    );
    assert_eq!(quote_ident("a`b"), "`a``b`");
}

#[test]
fn parse_v3_and_v2_responses() {
    // 3.x 查询
    let r = parse_response(
        r#"{"code":0,"column_meta":[["ts","TIMESTAMP",8],["current","FLOAT",4]],
            "data":[["2026-12-20 10:00:00.000",10.3]],"rows":1}"#,
    )
    .unwrap();
    assert_eq!(r.columns, vec!["ts", "current"]);
    assert_eq!(r.rows[0][1], serde_json::json!(10.3));

    // 3.x INSERT affected_rows
    let r = parse_response(
        r#"{"code":0,"column_meta":[["affected_rows","INT",4]],"data":[[5]],"rows":1}"#,
    )
    .unwrap();
    assert_eq!(r.affected, 5);
    assert!(r.columns.is_empty());

    // 3.x 错误
    match parse_response(r#"{"code":9728,"desc":"Table does not exist"}"#) {
        Err(DbError::Query(msg)) => assert!(msg.contains("9728"), "{msg}"),
        other => panic!("应为 Query，实际 {other:?}"),
    }
    // 认证类错误归连接错误
    assert!(matches!(
        parse_response(r#"{"code":8963,"desc":"Authentication failure"}"#),
        Err(DbError::Connection(_))
    ));

    // 2.x 查询与错误
    let r = parse_response(
        r#"{"status":"succ","head":["name"],"data":[["power"]],"rows":1}"#,
    )
    .unwrap();
    assert_eq!(r.columns, vec!["name"]);
    assert_eq!(r.rows[0][0], serde_json::json!("power"));
    assert!(matches!(
        parse_response(r#"{"status":"error","code":123,"desc":"syntax error"}"#),
        Err(DbError::Query(_))
    ));
    assert!(parse_response("not json").is_err());
}

#[test]
fn build_tree_shape() {
    let tree = build_tree(vec![(
        "power".to_string(),
        vec![(
            "meters".to_string(),
            "stable".to_string(),
            vec!["ts".to_string(), "current".to_string()],
        )],
    )]);
    assert_eq!(tree[0].name, "power");
    assert_eq!(tree[0].kind, "database");
    assert_eq!(tree[0].children[0].name, "meters");
    assert_eq!(tree[0].children[0].kind, "stable");
    assert_eq!(tree[0].children[0].column_count, Some(2));
    assert_eq!(tree[0].children[0].children[1].name, "current");
    assert_eq!(tree[0].children[0].children[1].kind, "column");
}

#[tokio::test]
async fn unreachable_server_is_connection_error() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        port: Some(59993),
        ..Default::default()
    };
    let err = TdengineDriver.test_connection(&p).await;
    assert!(
        matches!(err, Err(DbError::Connection(_))),
        "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
    );
    let err = TdengineDriver.execute(&p, "SELECT 1").await;
    assert!(
        matches!(err, Err(DbError::Connection(_))),
        "execute 不可达必须返回连接错误，实际: {err:?}"
    );
}

#[tokio::test]
async fn table_page_without_database_rejected_before_connect() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".to_string()),
        port: Some(59993),
        ..Default::default()
    };
    let err = TdengineDriver.table_page(&p, None, "meters", 1, 10).await;
    assert!(matches!(err, Err(DbError::Query(_))));
}
