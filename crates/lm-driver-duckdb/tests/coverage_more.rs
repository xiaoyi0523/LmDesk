//! DuckDB 驱动补充覆盖：连接守卫、参数表、默认 Schema、附加库、
//! list_*、execute_limited、会话状态/取消、复杂类型解码。

use std::path::PathBuf;

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_duckdb::DuckdbDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "lm-duckdb-cov-{tag}-{}-{}.duckdb",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn cleanup(path: &PathBuf) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}.wal", path.display()));
}

fn params(path: &PathBuf) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(format!("lm-duckdb-cov-{}", path.display())),
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

#[tokio::test]
async fn connect_guards_params_and_attach() {
    let d = DuckdbDriver;
    let path = temp_db("guards");
    let base = params(&path);

    assert_eq!(lm_driver_duckdb::dsn(&ConnectionParams::default()), ":memory:");
    assert_eq!(lm_driver_duckdb::dsn(&base), path.to_string_lossy());

    // 隧道 / SSL / 过期守卫（内存库也走 open_connection_with）
    for extra in [
        json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}}),
        json!({"config": {"proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": 1080}}),
        json!({"config": {"sslEnabled": true}}),
    ] {
        let mut p = base.clone();
        p.extra = extra;
        assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    }
    let mut p = base.clone();
    p.extra = json!({"config": {"expireAt": "2000-01-01"}});
    assert!(d.test_connection(&p).await.is_err());
    // 未知参数
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-badparam", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"params": [{"name": "not_a_setting", "value": "1"}]}});
    assert!(d.test_connection(&p).await.is_err());
    // 参数下发失败（threads 非法值）
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-badthreads", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"params": [{"name": "threads", "value": "abc"}]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    // 参数表真下发
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-params", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"params": [
        {"name": "threads", "value": "2"},
        {"name": "preserve_insertion_order", "value": "false"}
    ]}});
    d.test_connection(&p).await.unwrap();
    lm_driver_duckdb::evict_cached_connection(&p);

    // 默认 Schema：建 schema 后以 defaultSchema 连接，未限定表名可查
    d.execute(&base, "CREATE SCHEMA analytics; CREATE TABLE analytics.events (id INTEGER); INSERT INTO analytics.events VALUES (5)")
        .await
        .unwrap();
    lm_driver_duckdb::evict_cached_connection(&base);
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-schema", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"defaultSchema": "analytics"}});
    let rows = d.execute(&p, "SELECT id FROM events").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(5));
    lm_driver_duckdb::evict_cached_connection(&p);
    // defaultSchema=main 不下发 SET（跳过分支）
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-main", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"defaultSchema": "main"}});
    d.test_connection(&p).await.unwrap();
    lm_driver_duckdb::evict_cached_connection(&p);

    // 附加库：普通 + 只读 + 忽略空行
    let aux = temp_db("attach-aux");
    let aux_params = params(&aux);
    d.execute(&aux_params, "CREATE TABLE aux_t (id INTEGER); INSERT INTO aux_t VALUES (7)")
        .await
        .unwrap();
    lm_driver_duckdb::evict_cached_connection(&aux_params);
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-attach", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "aux", "path": aux.to_string_lossy(), "readonly": true},
        {"name": "", "path": "/tmp/ignored.duckdb"},
        {"name": "nopath"}
    ]}});
    let rows = d.execute(&p, "SELECT id FROM aux.aux_t").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(7));
    lm_driver_duckdb::evict_cached_connection(&p);
    // 非法附加库名
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-badname", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "bad;name", "path": aux.to_string_lossy()}
    ]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Query(_))));
    // 附加库路径不可达
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-badpath", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "aux", "path": "/no/such/dir/aux.duckdb"}
    ]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));

    lm_driver_duckdb::evict_cached_connection(&base);
    cleanup(&path);
    cleanup(&aux);
}

#[tokio::test]
async fn list_limited_and_complex_types() {
    let d = DuckdbDriver;
    let path = temp_db("list");
    let p = params(&path);
    d.execute(
        &p,
        "CREATE TABLE users (id INTEGER, txt VARCHAR, big BIGINT); \
         CREATE VIEW v_users AS SELECT id, txt FROM users; \
         CREATE TABLE empty_t (a INTEGER, b VARCHAR); \
         INSERT INTO users VALUES (1, 'hello', -9000000000), (2, 'world', 3)",
    )
    .await
    .unwrap();

    let dbs = d.list_databases(&p).await.unwrap();
    assert!(dbs.iter().any(|n| n.name == "main" && n.kind == "schema" && n.has_children && n.children.is_empty()));
    let tables = d.list_tables(&p, None, Some("main")).await.unwrap();
    let users = tables.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(users.column_count, Some(3));
    assert_eq!(tables.iter().find(|n| n.name == "v_users").unwrap().kind, "view");
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), tables.len());
    assert!(d.list_tables(&p, None, Some("no_such_schema")).await.unwrap().is_empty());
    assert!(matches!(
        d.list_tables(&p, None, Some("bad;schema")).await,
        Err(DbError::Query(_))
    ));
    let cols = d.list_columns(&p, None, Some("main"), "users").await.unwrap();
    assert_eq!(
        cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt", "big"]
    );
    assert!(d.list_columns(&p, None, None, "no_such").await.unwrap().is_empty());
    assert!(matches!(
        d.list_columns(&p, None, None, "bad;table").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        d.table_page(&p, Some("bad;schema"), "users", 1, 10).await,
        Err(DbError::Query(_))
    ));
    assert!(d.table_page(&p, None, "no_such", 1, 10).await.is_err());

    // execute_limited
    let limited = d.execute_limited(&p, "SELECT id FROM users ORDER BY id", 1).await.unwrap();
    assert_eq!(limited[0].rows.len(), 1);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(1));
    let limited = d.execute_limited(&p, "SELECT id FROM users ORDER BY id", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(!limited[0].truncated);
    let limited = d
        .execute_limited(&p, "UPDATE users SET txt = 'x' WHERE id = 1; SELECT id FROM users", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 1);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, " ; ").await, Err(DbError::Query(_))));
    assert!(d.execute(&p, "SELECT * FROM no_such_table").await.is_err());
    let mut readonly = p.clone();
    readonly.extra = json!({"config": {"readonly": true}});
    assert!(d.execute_limited(&readonly, "DELETE FROM users", 1).await.is_err());

    // 复杂类型解码
    let rows = d
        .execute(
            &p,
            "SELECT [1, 2, NULL]::INTEGER[] AS lst, {'a': 1, 'b': 'x'} AS st, \
             MAP {'k': 9} AS mp, INTERVAL 1 MONTH + INTERVAL 2 DAY AS iv, \
             170141183460469231731687303715884105727::HUGEINT AS huge, \
             12.34::DECIMAL(10,2) AS decv, 'red'::ENUM('red','blue') AS en, \
             DATE '2026-12-20' AS dt, TIME '10:11:12.123456' AS tm, \
             TIMESTAMP '2026-12-20 10:11:12' AS ts, '\\x00\\xff'::BLOB AS bl, \
             [1.5, 2.5]::DOUBLE[2] AS arr, NULL AS nul",
        )
        .await
        .unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!([1, 2, null]), "{row:?}");
    assert_eq!(row[1], json!({"a": 1, "b": "x"}));
    assert_eq!(row[2], json!([{"key": "k", "value": 9}]));
    assert!(row[3].as_str().unwrap().contains("1 months 2 days"), "{row:?}");
    assert_eq!(row[4], json!("170141183460469231731687303715884105727"));
    assert_eq!(row[5], json!("12.34"));
    assert_eq!(row[6], json!("red"));
    assert_eq!(row[7], json!("2026-12-20"));
    assert!(row[8].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
    assert!(row[9].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert_eq!(row[10], json!("base64:AP8="));
    assert_eq!(row[11], json!([1.5, 2.5]));
    assert_eq!(row[12], serde_json::Value::Null);

    lm_driver_duckdb::evict_cached_connection(&p);
    assert!(!lm_driver_duckdb::evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    lm_driver_duckdb::clear_connection_cache();
    d.test_connection(&p).await.unwrap();
    lm_driver_duckdb::evict_cached_connection(&p);
    cleanup(&path);
}

#[tokio::test]
async fn session_state_cancel_close() {
    let d = DuckdbDriver;
    let path = temp_db("session");
    let p = params(&path);
    d.execute(&p, "CREATE TABLE t (id INTEGER)").await.unwrap();

    let mut session = d.open_session(&p).await.unwrap();
    let server_id = session.server_id().expect("应有 server_id");
    assert!(server_id.starts_with("duckdb-"), "{server_id}");
    assert_eq!(session.kind(), "duckdb");
    assert_eq!(session.state().schema.as_deref(), Some("main"));
    assert!(session.state().connected);

    session.execute("BEGIN TRANSACTION").await.unwrap();
    assert!(session.state().in_transaction);
    session.execute("INSERT INTO t VALUES (1)").await.unwrap();
    session.ping().await.unwrap();
    assert!(d.cancel_server_query(&p, &server_id).await.unwrap());
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    // 事务中 close 回滚并注销
    session.close().await.unwrap();
    assert!(!session.state().connected);
    assert!(!session.state().in_transaction);
    assert!(matches!(
        d.cancel_server_query(&p, &server_id).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        d.cancel_server_query(&p, "duckdb-999999").await,
        Err(DbError::Query(_))
    ));
    drop(session);
    let rows = d.execute(&p, "SELECT COUNT(*) FROM t").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(0));

    // 内存库会话
    let mem = ConnectionParams {
        database: Some(":memory:".into()),
        ..Default::default()
    };
    let mut session = d.open_session(&mem).await.unwrap();
    session.execute("CREATE TABLE m (id INTEGER); INSERT INTO m VALUES (3)").await.unwrap();
    let rows = session.execute("SELECT id FROM m").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(3));
    session.close().await.unwrap();
    drop(session);
    // 无路径会话报错
    assert!(matches!(
        d.open_session(&ConnectionParams::default()).await,
        Err(DbError::Connection(_))
    ));

    lm_driver_duckdb::evict_cached_connection(&p);
    cleanup(&path);
}
