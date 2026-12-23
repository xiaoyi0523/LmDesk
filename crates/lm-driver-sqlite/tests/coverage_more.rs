//! SQLite 驱动补充覆盖：连接守卫、参数表 PRAGMA、附加库、
//! list_*、execute_limited、会话状态/取消、类型解码分支。

use std::path::PathBuf;

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_sqlite::SqliteDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "lm-sqlite-cov-{tag}-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn cleanup(path: &PathBuf) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn params(path: &PathBuf) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(format!("lm-sqlite-cov-{}", path.display())),
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

#[tokio::test]
async fn connect_guards_and_dsn() {
    let d = SqliteDriver;
    let path = temp_db("guards");
    let base = params(&path);

    // dsn：无路径 / 内存 / 文件 / extra.path / 空白 database 回退 extra.path
    assert_eq!(lm_driver_sqlite::dsn(&ConnectionParams::default()), "sqlite::memory:");
    let mut p = base.clone();
    p.database = Some(":memory:".into());
    assert_eq!(lm_driver_sqlite::dsn(&p), "sqlite::memory:");
    assert_eq!(
        lm_driver_sqlite::dsn(&base),
        format!("sqlite://{}", path.display())
    );
    let mut p = ConnectionParams::default();
    p.database = Some("  ".into());
    p.extra = json!({"path": "/tmp/x.db"});
    assert_eq!(lm_driver_sqlite::dsn(&p), "sqlite:///tmp/x.db");

    // 隧道启用 -> Unsupported
    let mut p = base.clone();
    p.extra = json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 代理启用 -> Unsupported
    let mut p = base.clone();
    p.extra = json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // SSL 启用 -> Unsupported
    let mut p = base.clone();
    p.extra = json!({"config": {"sslEnabled": true}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 密码认证 + 有密码 -> Unsupported；无密码放行
    let mut p = base.clone();
    p.password = Some("secret".into());
    p.extra = json!({"config": {"authMethod": "密码"}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 过期连接
    let mut p = base.clone();
    p.extra = json!({"config": {"expireAt": "2000-01-01"}});
    assert!(d.test_connection(&p).await.is_err());
    // 非法编码
    let mut p = base.clone();
    p.extra = json!({"config": {"encoding": "不存在的编码XYZ"}});
    assert!(d.test_connection(&p).await.is_err());
    // 合法编码放行
    let mut p = base.clone();
    p.extra = json!({"config": {"encoding": "UTF-8"}});
    d.test_connection(&p).await.unwrap();
    // 未知参数报错
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-badparam", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"params": [{"name": "not_a_pragma", "value": "1"}]}});
    assert!(d.test_connection(&p).await.is_err());
    // 参数表 PRAGMA 真下发（显式 journal_mode/synchronous 不走默认 WAL 分支）
    let mut p = base.clone();
    p.asset_id = Some(format!("{}-pragma", base.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"params": [
        {"name": "journal_mode", "value": "DELETE"},
        {"name": "synchronous", "value": "FULL"},
        {"name": "cache_size", "value": "-2000"},
        {"name": "temp_store", "value": "FILE"},
        {"name": "foreign_keys", "value": "ON"}
    ]}});
    d.test_connection(&p).await.unwrap();
    let rows = d.execute(&p, "PRAGMA journal_mode").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!("delete"));
    lm_driver_sqlite::evict_cached_connection(&p);
    lm_driver_sqlite::evict_cached_connection(&base);
    cleanup(&path);
}

#[tokio::test]
async fn attached_databases() {
    let d = SqliteDriver;
    let main = temp_db("attach-main");
    let aux = temp_db("attach-aux");
    // 先在 aux 库建表
    let aux_params = params(&aux);
    d.execute(&aux_params, "CREATE TABLE aux_t (id INTEGER); INSERT INTO aux_t VALUES (7)")
        .await
        .unwrap();
    lm_driver_sqlite::evict_cached_connection(&aux_params);

    let mut p = params(&main);
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "aux", "path": aux.to_string_lossy()},
        {"name": "", "path": "/tmp/ignored.db"},
        {"path": "/tmp/ignored2.db"},
        {"name": "nopath"}
    ]}});
    let rows = d.execute(&p, "SELECT id FROM aux.aux_t").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(7));
    lm_driver_sqlite::evict_cached_connection(&p);

    // 加密附加库 -> Unsupported
    let mut p = params(&main);
    p.asset_id = Some(format!("{}-enc", p.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "aux", "path": aux.to_string_lossy(), "encrypted": true}
    ]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 非法附加库名 -> Query 错误
    let mut p = params(&main);
    p.asset_id = Some(format!("{}-badname", p.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "bad;name", "path": aux.to_string_lossy()}
    ]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Query(_))));
    // 附加库路径不存在目录 -> 连接错误（ATTACH 失败）
    let mut p = params(&main);
    p.asset_id = Some(format!("{}-badpath", p.asset_id.clone().unwrap()));
    p.extra = json!({"config": {"attachedDbs": [
        {"name": "aux", "path": "/no/such/dir/aux.db"}
    ]}});
    assert!(d.test_connection(&p).await.is_err());

    lm_driver_sqlite::evict_cached_connection(&params(&main));
    cleanup(&main);
    cleanup(&aux);
}

#[tokio::test]
async fn list_and_limited_and_types() {
    let d = SqliteDriver;
    let path = temp_db("list");
    let p = params(&path);
    d.execute(
        &p,
        "CREATE TABLE users (id INTEGER PRIMARY KEY, txt TEXT, big BIGINT); \
         CREATE VIEW v_users AS SELECT id, txt FROM users; \
         CREATE TABLE empty_t (a INTEGER, b TEXT); \
         INSERT INTO users VALUES (1, 'hello', -9000000000), (2, 'world', 3)",
    )
    .await
    .unwrap();

    // list_databases：文件库根名 = 文件名；内存库 = :memory:
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0].kind, "database");
    assert!(dbs[0].name.ends_with(".db"), "{}", dbs[0].name);
    let mem = ConnectionParams {
        database: Some(":memory:".into()),
        ..Default::default()
    };
    assert_eq!(d.list_databases(&mem).await.unwrap()[0].name, ":memory:");
    let tree = d.metadata_tree(&mem).await.unwrap();
    assert_eq!(tree[0].name, ":memory:");
    assert!(tree[0].children.is_empty());

    let tables = d.list_tables(&p, None, None).await.unwrap();
    let users = tables.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(users.column_count, Some(3));
    assert_eq!(tables.iter().find(|n| n.name == "v_users").unwrap().kind, "view");
    let cols = d.list_columns(&p, None, None, "users").await.unwrap();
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
        d.table_page(&p, None, "bad;table", 1, 10).await,
        Err(DbError::Query(_))
    ));
    assert!(d.table_page(&p, None, "no_such", 1, 10).await.is_err());

    // execute_limited：截断 / 不截断 / 写 / 空 / 只读拦截
    let limited = d
        .execute_limited(&p, "SELECT id FROM users ORDER BY id", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].rows.len(), 1);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(1));
    let limited = d
        .execute_limited(&p, "SELECT id FROM users ORDER BY id", 10)
        .await
        .unwrap();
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
    let mut readonly = p.clone();
    readonly.extra = json!({"config": {"readonly": true}});
    assert!(d.execute_limited(&readonly, "DELETE FROM users", 1).await.is_err());

    // 类型解码分支：声明类型与存储类型不一致、表达式列
    d.execute(
        &p,
        "CREATE TABLE types_t (b BOOLEAN, r REAL, dt DATE, tm TIME, tx TEXT, bl BLOB, vc VARCHAR(10), dc DECIMAL(10,2), nn NUMERIC); \
         INSERT INTO types_t VALUES (1, 2, 1700000000, 1.5, x'00ff', 'blob-text', 'vc', 12.34, 'num-text')",
    )
    .await
    .unwrap();
    let rows = d.execute(&p, "SELECT * FROM types_t").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(2.0));
    assert_eq!(row[2], json!(1700000000));
    assert_eq!(row[3], json!(1.5));
    assert_eq!(row[4], json!("base64:AP8="));
    assert_eq!(row[5], json!("base64:YmxvYi10ZXh0"));
    assert_eq!(row[6], json!("vc"));
    // 表达式列（无声明类型）：整数/浮点/文本/字节/NULL
    let rows = d
        .execute(&p, "SELECT 42, 1.5, 'txt', x'00ff', NULL, 9e999")
        .await
        .unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(42), "{row:?}");
    assert_eq!(row[1], json!(1.5));
    assert_eq!(row[2], json!("txt"));
    assert_eq!(row[3], json!("base64:AP8="));
    assert_eq!(row[4], serde_json::Value::Null);
    // Inf 浮点走 f64_json 字符串分支
    assert_eq!(row[5], json!("inf"));

    lm_driver_sqlite::evict_cached_connection(&p);
    assert!(!lm_driver_sqlite::evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    lm_driver_sqlite::clear_connection_cache();
    d.test_connection(&p).await.unwrap();
    lm_driver_sqlite::evict_cached_connection(&p);
    cleanup(&path);
}

#[tokio::test]
async fn session_state_cancel_close() {
    let d = SqliteDriver;
    let path = temp_db("session");
    let p = params(&path);
    d.execute(&p, "CREATE TABLE t (id INTEGER)").await.unwrap();

    let mut session = d.open_session(&p).await.unwrap();
    let server_id = session.server_id().expect("应有 server_id");
    assert!(server_id.starts_with("sqlite-"), "{server_id}");
    assert_eq!(session.kind(), "sqlite");
    let state = session.state();
    assert_eq!(state.schema.as_deref(), Some("main"));
    assert!(state.connected);
    assert!(!state.in_transaction);

    session.execute("BEGIN; INSERT INTO t VALUES (1)").await.unwrap();
    assert!(session.state().in_transaction);
    // 已登记会话可取消（置位标志，下条语句前会复位）
    assert!(d.cancel_server_query(&p, &server_id).await.unwrap());
    let rows = session.execute("SELECT id FROM t").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(1));
    session.ping().await.unwrap();
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    // 事务中 close 自动回滚并注销
    session.close().await.unwrap();
    assert!(!session.state().connected);
    assert!(!session.state().in_transaction);
    assert!(matches!(
        d.cancel_server_query(&p, &server_id).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        d.cancel_server_query(&p, "sqlite-999999").await,
        Err(DbError::Query(_))
    ));
    drop(session);
    // 回滚后数据不在
    let rows = d.execute(&p, "SELECT COUNT(*) FROM t").await.unwrap();
    assert_eq!(rows[0].rows[0][0], json!(0));

    // 只读会话写拦截
    let mut readonly = p.clone();
    readonly.extra = json!({"config": {"readonly": true}});
    let mut session = d.open_session(&readonly).await.unwrap();
    assert!(session.execute("INSERT INTO t VALUES (2)").await.is_err());
    session.close().await.unwrap();
    drop(session);

    lm_driver_sqlite::evict_cached_connection(&p);
    cleanup(&path);
}
