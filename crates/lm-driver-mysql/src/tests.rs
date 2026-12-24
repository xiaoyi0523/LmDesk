use super::*;

#[test]
fn dsn_building_with_encoding() {
let p = ConnectionParams {
host: Some("db.example.com".to_string()),
port: Some(3307),
username: Some("app user".to_string()),
password: Some("p@ss:word/#".to_string()),
database: Some("my db".to_string()),
..Default::default()
};
assert_eq!(
dsn(&p),
"mysql://app%20user:p%40ss%3Aword%2F%23@db.example.com:3307/my%20db"
);
// 明文特殊字符不得出现在 DSN 里
assert!(!dsn(&p).contains("p@ss"));
}

#[test]
fn dsn_defaults() {
assert_eq!(dsn(&ConnectionParams::default()), "mysql://root@127.0.0.1:3306");
let v6 = ConnectionParams {
host: Some("::1".to_string()),
..Default::default()
};
assert_eq!(dsn(&v6), "mysql://root@[::1]:3306");
assert_eq!(MysqlDriver.kind(), "mysql");
}

#[tokio::test]
async fn unreachable_server_is_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
username: Some("root".to_string()),
..Default::default()
};
let err = MysqlDriver.test_connection(&p).await;
assert!(
matches!(err, Err(DbError::Connection(_))),
"不可达地址必须返回连接错误，实际: {err:?}"
);
}

#[tokio::test]
async fn invalid_table_name_rejected_before_connect() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
database: Some("app".to_string()),
..Default::default()
};
let err = MysqlDriver
.table_page(&p, None, "users; DROP TABLE users", 1, 10)
.await;
assert!(matches!(err, Err(DbError::Query(_))));
}

#[test]
fn percent_encode_and_base64_and_f64_edges() {
assert_eq!(percent_encode("AZaz09-._~"), "AZaz09-._~");
assert_eq!(percent_encode("a b@c/d"), "a%20b%40c%2Fd");
assert_eq!(percent_encode("中文"), "%E4%B8%AD%E6%96%87");
assert_eq!(base64_encode(b""), "base64:");
assert_eq!(base64_encode(b"f"), "base64:Zg==");
assert_eq!(base64_encode(b"fo"), "base64:Zm8=");
assert_eq!(base64_encode(b"foo"), "base64:Zm9v");
assert_eq!(base64_encode(&[0x00, 0xff, 0x10]), "base64:AP8Q");
assert_eq!(f64_json(1.5), json!(1.5));
assert_eq!(f64_json(f64::NAN), json!("NaN"));
assert_eq!(f64_json(f64::INFINITY), json!("inf"));
assert_eq!(f64_json(f64::NEG_INFINITY), json!("-inf"));
}

#[test]
fn host_username_trim_and_dsn_edges() {
// 空白 host/username 回退默认值；带方括号的 IPv6 不重复加括号
let p = ConnectionParams {
host: Some("  ".into()),
username: Some(" ".into()),
password: Some(String::new()),
database: Some("  ".into()),
..Default::default()
};
assert_eq!(host(&p), "127.0.0.1");
assert_eq!(username(&p), "root");
assert_eq!(dsn(&p), "mysql://root@127.0.0.1:3306");
let p = ConnectionParams {
host: Some(" [::1] ".into()),
username: Some(" app ".into()),
..Default::default()
};
assert_eq!(dsn(&p), "mysql://app@[::1]:3306");
}

#[test]
fn editor_config_ssl_params_and_guard() {
// 编辑器 SSL 页：VerifyCA + CA 路径不存在 -> 明确报错
let p = ConnectionParams {
    host: Some("db".into()),
    extra: json!({"config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": "/no/ca.pem"}}),
    ..Default::default()
};
assert!(connect_options(&p).unwrap_err().to_string().contains("CA"));
// 参数表：会话变量收集、charset 进选项、未知参数报错
let p = ConnectionParams {
    host: Some("db".into()),
    extra: json!({"config": {"params": [
        {"name": "sql_mode", "value": "STRICT_ALL_TABLES"},
        {"name": "charset", "value": "gbk"}
    ]}}),
    ..Default::default()
};
let (_, vars) = connect_options(&p).unwrap();
assert_eq!(vars, vec![("sql_mode".to_string(), "STRICT_ALL_TABLES".to_string())]);
let p = ConnectionParams {
    host: Some("db".into()),
    extra: json!({"config": {"params": [{"name": "bogus_param", "value": "1"}]}}),
    ..Default::default()
};
assert!(connect_options(&p).unwrap_err().to_string().contains("bogus_param"));
// 隧道未解析拒绝直连
let p = ConnectionParams {
    host: Some("db".into()),
    extra: json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}}),
    ..Default::default()
};
assert!(connect_options(&p).unwrap_err().to_string().contains("拒绝直连"));
// VerifyFull + 已转发组合明确不支持
let p = ConnectionParams {
    host: Some("127.0.0.1".into()),
    extra: json!({"transport_resolved": true, "config": {"sslEnabled": true, "sslMode": "VerifyFull"}}),
    ..Default::default()
};
assert!(connect_options(&p).unwrap_err().to_string().contains("VerifyFull"));
}

#[test]
fn connect_options_ssl_modes() {
for (extra, want) in [
("disabled", "Disabled"),
("disable", "Disabled"),
("required", "Required"),
("require", "Required"),
("verify_ca", "VerifyCa"),
("verify_identity", "VerifyIdentity"),
("preferred", "Preferred"),
("bogus", "Preferred"),
] {
let p = ConnectionParams {
host: Some("db.internal".into()),
port: Some(3307),
username: Some("app".into()),
database: Some("appdb".into()),
extra: json!({ "ssl_mode": extra }),
..Default::default()
};
let (options, _) = connect_options(&p).unwrap();
assert_eq!(options.get_host(), "db.internal");
assert_eq!(options.get_port(), 3307);
assert_eq!(options.get_username(), "app");
assert_eq!(options.get_database(), Some("appdb"));
assert_eq!(format!("{:?}", options.get_ssl_mode()), want, "ssl_mode={extra}");
}
}

#[test]
fn validate_ident_and_error_mapping() {
assert!(validate_ident("users").is_ok());
assert!(validate_ident("用户表").is_ok());
for bad in ["", "  ", "a;b", "a\nb", "a\rb", "a\0b"] {
assert!(matches!(validate_ident(bad), Err(DbError::Query(_))), "{bad:?}");
}
assert!(matches!(conn_err(sqlx::Error::PoolClosed), DbError::Connection(_)));
assert!(matches!(query_err(sqlx::Error::PoolTimedOut), DbError::Connection(_)));
assert!(matches!(query_err(sqlx::Error::PoolClosed), DbError::Connection(_)));
assert!(matches!(
query_err(sqlx::Error::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "x"))),
DbError::Connection(_)
));
assert!(matches!(query_err(sqlx::Error::RowNotFound), DbError::Query(_)));
// 未缓存参数的失效/清空不报错
let p = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
assert!(!evict_cached_connection(&p));
clear_connection_cache();
}

#[tokio::test]
async fn empty_sql_and_missing_schema_rejected_before_connect() {
let p = ConnectionParams {
host: Some("127.0.0.1".into()),
port: Some(1),
..Default::default()
};
assert!(matches!(MysqlDriver.execute(&p, "  ; ; ").await, Err(DbError::Query(_))));
assert!(matches!(
MysqlDriver.table_page(&p, None, "t", 1, 10).await,
Err(DbError::Query(_))
));
assert!(matches!(
MysqlDriver.table_page(&p, Some("a;b"), "t", 1, 10).await,
Err(DbError::Query(_))
));
}

/// 真 MySQL 集成测试：需 `LM_MYSQL_PW`（SSH 隧道 13306 -> Altare MySQL，
/// 库/用户 lmtest）。无 env 时跳过（不失败），CI 无服务器也能跑全量。
#[tokio::test]
async fn live_mysql_full_path() {
let Ok(password) = std::env::var("LM_MYSQL_PW") else {
eprintln!("跳过 live_mysql_full_path：未设置 LM_MYSQL_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-cov-mysql".into()),
host: Some("127.0.0.1".into()),
port: Some(13306),
username: Some("lmtest".into()),
password: Some(password),
database: Some("lmtest".into()),
..Default::default()
};
let d = MysqlDriver;
d.test_connection(&p).await.unwrap();

// 错误密码必须是连接错误（不走缓存：无 asset_id、指纹不同）
let mut wrong = p.clone();
wrong.asset_id = None;
wrong.password = Some("lm-cov-wrong-password".into());
assert!(matches!(d.test_connection(&wrong).await, Err(DbError::Connection(_))));

d.execute(&p, "DROP VIEW IF EXISTS lm_cov_v; DROP TABLE IF EXISTS lm_cov_t; DROP TABLE IF EXISTS lm_cov_empty")
.await
.unwrap();
d.execute(
&p,
"CREATE TABLE lm_cov_t (\
id INT PRIMARY KEY, big BIGINT, ubig BIGINT UNSIGNED, f DOUBLE, \
decv DECIMAL(10,2), txt VARCHAR(64), js JSON, dt DATETIME, d DATE, \
t TIME, bl BLOB, bin VARBINARY(16), yr YEAR, en ENUM('a','b'), nul INT)",
)
.await
.unwrap();
let inserted = d
.execute(
&p,
"INSERT INTO lm_cov_t VALUES \
(1, -9000000000, 18000000000000000000, 1.5, 123.45, 'hello', '{\"k\": 1}', \
'2026-12-20 10:11:12', '2026-12-20', '25:00:00', 'blob-text', UNHEX('00FF10'), 2026, 'b', NULL), \
(2, 2, 3, -0.25, -1.00, 'world', '[1, 2]', '2026-01-01 00:00:00', '2026-01-01', \
'01:02:03', X'00FF', UNHEX('6162'), 2025, 'a', 7)",
)
.await
.unwrap();
assert_eq!(inserted[0].affected, 2);

// 多语句：写 + 读在同一连接顺序执行
let results = d
.execute(&p, "UPDATE lm_cov_t SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM lm_cov_t ORDER BY id")
.await
.unwrap();
assert_eq!(results.len(), 2);
assert_eq!(results[0].affected, 1);
assert_eq!(results[1].columns, ["id", "txt"]);
assert_eq!(results[1].rows[0], vec![json!(1), json!("hello2")]);

// 全类型解码
let rows = d
.execute(&p, "SELECT big, ubig, f, decv, js, dt, d, bl, bin, yr, en, nul FROM lm_cov_t WHERE id = 1")
.await
.unwrap();
let row = &rows[0].rows[0];
assert_eq!(row[0], json!(-9000000000i64));
assert_eq!(row[1], json!({"$lm_bigint": "18000000000000000000"})); // DB-05
assert_eq!(row[2], json!(1.5));
assert_eq!(row[3], json!("123.45"));
assert_eq!(row[4], json!({"k": 1}));
assert!(row[5].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
assert_eq!(row[6], json!("2026-12-20"));
assert_eq!(row[7], json!("blob-text"));
assert_eq!(row[8], json!("base64:AP8Q"));
assert_eq!(row[9], json!(2026));
assert_eq!(row[10], json!("b"));
assert_eq!(row[11], Json::Null);
// 二进制 BLOB（含 NUL）走 base64；TIME 超 24 小时不丢数据
let rows = d.execute(&p, "SELECT bl, t FROM lm_cov_t WHERE id = 2").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!("base64:AP8="));
let rows = d.execute(&p, "SELECT t FROM lm_cov_t WHERE id = 1").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!("25:00:00"));

// 元数据树：库 -> 表/视图 -> 列，系统库隐藏
d.execute(&p, "CREATE VIEW lm_cov_v AS SELECT id, txt FROM lm_cov_t").await.unwrap();
let tree = d.metadata_tree(&p).await.unwrap();
assert!(!tree.iter().any(|n| n.name == "information_schema"));
let db = tree.iter().find(|n| n.name == "lmtest").expect("元数据树应含 lmtest 库");
let table = db.children.iter().find(|n| n.name == "lm_cov_t").expect("应含 lm_cov_t");
assert_eq!(table.kind, "table");
assert!(table.children.iter().any(|c| c.name == "txt" && c.kind == "column"));
let view = db.children.iter().find(|n| n.name == "lm_cov_v").expect("应含视图 lm_cov_v");
assert_eq!(view.kind, "view");

// 分页：显式 schema / 回退 database / 空表列名
let page = d.table_page(&p, Some("lmtest"), "lm_cov_t", 1, 1).await.unwrap();
assert_eq!(page.total, 2);
assert_eq!(page.rows.len(), 1);
assert!(page.columns.contains(&"txt".to_string()));
let page2 = d.table_page(&p, None, "lm_cov_t", 2, 1).await.unwrap();
assert_eq!(page2.rows.len(), 1);
d.execute(&p, "CREATE TABLE lm_cov_empty (a INT, b VARCHAR(8))").await.unwrap();
let empty = d.table_page(&p, None, "lm_cov_empty", 1, 10).await.unwrap();
assert_eq!(empty.total, 0);
assert_eq!(empty.columns, ["a", "b"]);
assert!(empty.rows.is_empty());

// SQL 错误是 Query 错误，不是连接错误
assert!(matches!(d.execute(&p, "SELECT * FROM lm_cov_no_such_table").await, Err(DbError::Query(_))));
assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

// 连接缓存失效后能重连
assert!(evict_cached_connection(&p));
assert!(!evict_cached_connection(&p));
d.test_connection(&p).await.unwrap();
clear_connection_cache();
assert!(!evict_cached_connection(&p));
d.test_connection(&p).await.unwrap();

d.execute(&p, "DROP VIEW IF EXISTS lm_cov_v; DROP TABLE IF EXISTS lm_cov_t; DROP TABLE IF EXISTS lm_cov_empty")
.await
.unwrap();
}
