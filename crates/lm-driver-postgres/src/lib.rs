//! PostgreSQL 驱动（sqlx）。
//!
//! 连接走 `PgConnectOptions` builder（不用 DSN 拼接），
//! `dsn()` 仅供展示/日志，用户名、密码、库名均做 URL 百分号编码。
//! `extra.ssl_mode` 可选：`disable` / `prefer`（默认）/ `require` /
//! `verify_ca` / `verify_full`。编辑器高级/SSL/参数页字段（隧道/代理
//! 经应用层转发、SSL 证书路径、参数表启动参数、连接超时、编码、
//! 默认 Schema）真消费；未知参数/证书缺失/加密私钥口令明确报错。

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use lm_db::{
cached_table_meta, cached_table_total, is_read_query, keyset_where_sql, next_scan_cursor,
normalize_page, page_offset, qualified_name, split_sql_statements, stable_order_sql,
store_table_meta, store_table_total, ConnCache, ConnectionParams, DbDriver, DbError, IdentQuote,
QueryResult, Result, ScanBatch, ScanCursor, SslVerify, TableMeta, TablePage, TableStats,
TreeNode,
};
use serde_json::{json, Value as Json};
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{Column, Pool, Postgres, Row, TypeInfo};

/// PostgreSQL 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct PostgresDriver;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 5432;
const DEFAULT_USER: &str = "postgres";
/// 元数据树中隐藏的系统 schema。
const SYSTEM_SCHEMAS: &str = "('pg_catalog', 'information_schema', 'pg_toast')";

mod conn;
pub use conn::*;
mod convert;
pub(crate) use convert::*;
mod driver_impl;
mod session;
#[cfg(test)]
mod tests {
use super::*;

#[test]
fn dsn_building_with_encoding() {
let p = ConnectionParams {
host: Some("db.example.com".to_string()),
port: Some(5433),
username: Some("app user".to_string()),
password: Some("p@ss:word/#".to_string()),
database: Some("my db".to_string()),
..Default::default()
};
assert_eq!(
dsn(&p),
"postgres://app%20user:p%40ss%3Aword%2F%23@db.example.com:5433/my%20db"
);
assert!(!dsn(&p).contains("p@ss"));
}

#[test]
fn dsn_defaults() {
assert_eq!(
dsn(&ConnectionParams::default()),
"postgres://postgres@127.0.0.1:5432"
);
let v6 = ConnectionParams {
host: Some("::1".to_string()),
..Default::default()
};
assert_eq!(dsn(&v6), "postgres://postgres@[::1]:5432");
assert_eq!(PostgresDriver.kind(), "postgres");
}

#[tokio::test]
async fn unreachable_server_is_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
username: Some("postgres".to_string()),
..Default::default()
};
let err = PostgresDriver.test_connection(&p).await;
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
..Default::default()
};
let err = PostgresDriver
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
}

#[test]
fn host_username_trim_and_dsn_edges() {
let p = ConnectionParams {
host: Some("  ".into()),
username: Some(" ".into()),
password: Some(String::new()),
database: Some("  ".into()),
..Default::default()
};
assert_eq!(host(&p), "127.0.0.1");
assert_eq!(username(&p), "postgres");
assert_eq!(dsn(&p), "postgres://postgres@127.0.0.1:5432");
let p = ConnectionParams {
host: Some(" [::1] ".into()),
username: Some(" app ".into()),
..Default::default()
};
assert_eq!(dsn(&p), "postgres://app@[::1]:5432");
}

#[test]
fn editor_config_ssl_params_and_guard() {
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"sslEnabled": true, "sslMode": "VerifyFull", "sslCa": "/no/ca.pem"}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("CA"));
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"defaultSchema": "app", "params": [{"name": "statement_timeout", "value": "5000"}]}}),
        ..Default::default()
    };
    assert!(connect_options(&p).is_ok());
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"params": [{"name": "bogus", "value": "1"}]}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("bogus"));
    let p = ConnectionParams {
        host: Some("db".into()),
        extra: json!({"config": {"proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": 1080}}),
        ..Default::default()
    };
    assert!(connect_options(&p).unwrap_err().to_string().contains("拒绝直连"));
}

#[test]
fn connect_options_ssl_modes() {
for (extra, want) in [
("disable", "Disable"),
("disabled", "Disable"),
("require", "Require"),
("required", "Require"),
("verify_ca", "VerifyCa"),
("verify_full", "VerifyFull"),
("verify_identity", "VerifyFull"),
("prefer", "Prefer"),
("bogus", "Prefer"),
] {
let p = ConnectionParams {
host: Some("db.internal".into()),
port: Some(5433),
username: Some("app".into()),
database: Some("appdb".into()),
extra: json!({ "ssl_mode": extra }),
..Default::default()
};
let options = connect_options(&p).unwrap();
assert_eq!(options.get_host(), "db.internal");
assert_eq!(options.get_port(), 5433);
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
assert!(matches!(
query_err(sqlx::Error::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "x"))),
DbError::Connection(_)
));
assert!(matches!(query_err(sqlx::Error::RowNotFound), DbError::Query(_)));
let p = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
assert!(!evict_cached_connection(&p));
clear_connection_cache();
}

#[tokio::test]
async fn empty_sql_and_invalid_schema_rejected_before_connect() {
let p = ConnectionParams {
host: Some("127.0.0.1".into()),
port: Some(1),
..Default::default()
};
assert!(matches!(PostgresDriver.execute(&p, " ; ").await, Err(DbError::Query(_))));
assert!(matches!(
PostgresDriver.table_page(&p, Some("a;b"), "t", 1, 10).await,
Err(DbError::Query(_))
));
}

/// 真 PostgreSQL 集成测试：需 `LM_PG_PW`（SSH 隧道 15432 -> Altare PG，
/// 库/用户 lmtest）。无 env 时跳过（不失败）。
#[tokio::test]
async fn live_postgres_full_path() {
let Ok(password) = std::env::var("LM_PG_PW") else {
eprintln!("跳过 live_postgres_full_path：未设置 LM_PG_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-cov-postgres".into()),
host: Some("127.0.0.1".into()),
port: Some(15432),
username: Some("lmtest".into()),
password: Some(password),
database: Some("lmtest".into()),
..Default::default()
};
let d = PostgresDriver;
d.test_connection(&p).await.unwrap();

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
id INT PRIMARY KEY, b BOOLEAN, i2 SMALLINT, i8 BIGINT, f4 REAL, f8 DOUBLE PRECISION, \
num NUMERIC(10,2), txt TEXT, uid UUID, js JSONB, dt DATE, tm TIME, \
ts TIMESTAMP, tstz TIMESTAMPTZ, raw BYTEA, iarr INT[], tarr TEXT[], barr BOOLEAN[], \
farr DOUBLE PRECISION[], ip INET, nul INT)",
)
.await
.unwrap();
let inserted = d
.execute(
&p,
"INSERT INTO lm_cov_t VALUES \
(1, true, 7, -9000000000, 1.5, -2.25, 123.45, 'hello', \
'123e4567-e89b-12d3-a456-426614174000', '{\"k\": 1}', '2026-12-20', '10:11:12', \
'2026-12-20 10:11:12', '2026-12-20 10:11:12+00', '\\x00ff10', \
ARRAY[1, 2, NULL], ARRAY['a', 'b'], ARRAY[true, false], ARRAY[1.5, 2.5], '127.0.0.1', NULL), \
(2, false, -7, 8, 0.5, 3.5, -1.00, 'world', \
'123e4567-e89b-12d3-a456-426614174001', '[1, 2]', '2026-01-01', '01:02:03', \
'2026-01-01 00:00:00', '2026-01-01 00:00:00+00', '\\x6162', \
ARRAY[3], ARRAY['c'], ARRAY[false], ARRAY[0.5], '10.0.0.1', 9)",
)
.await
.unwrap();
assert_eq!(inserted[0].affected, 2);

let results = d
.execute(&p, "UPDATE lm_cov_t SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM lm_cov_t ORDER BY id")
.await
.unwrap();
assert_eq!(results.len(), 2);
assert_eq!(results[0].affected, 1);
assert_eq!(results[1].rows[0], vec![json!(1), json!("hello2")]);

let rows = d
.execute(
&p,
"SELECT b, i2, i8, f4, f8, num, uid, js, dt, tm, ts, tstz, raw, iarr, tarr, barr, farr, ip, nul \
FROM lm_cov_t WHERE id = 1",
)
.await
.unwrap();
let row = &rows[0].rows[0];
assert_eq!(row[0], json!(true));
assert_eq!(row[1], json!(7));
assert_eq!(row[2], json!(-9000000000i64));
assert_eq!(row[3], json!(1.5));
assert_eq!(row[4], json!(-2.25));
assert_eq!(row[5], json!("123.45"));
assert_eq!(row[6], json!("123e4567-e89b-12d3-a456-426614174000"));
assert_eq!(row[7], json!({"k": 1}));
assert_eq!(row[8], json!("2026-12-20"));
assert!(row[9].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
assert!(row[10].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
assert!(row[11].as_str().unwrap().contains("2026-12-20"), "{row:?}");
assert_eq!(row[12], json!("base64:AP8Q"));
assert_eq!(row[13], json!([1, 2, null]));
assert_eq!(row[14], json!(["a", "b"]));
assert_eq!(row[15], json!([true, false]));
assert_eq!(row[16], json!([1.5, 2.5]));
assert_eq!(row[17], json!("127.0.0.1"));
assert_eq!(row[18], Json::Null);
// OID / 单字节 char / NULL 全行
let rows = d.execute(&p, "SELECT 123::oid AS o, 'a'::\"char\" AS c, NULL::int AS n").await.unwrap();
assert_eq!(rows[0].rows[0][0], json!(123));
assert_eq!(rows[0].rows[0][2], Json::Null);
let rows = d.execute(&p, "SELECT '10.0.0.0/8'::cidr AS c, '::1'::inet AS i").await.unwrap();
assert_eq!(rows[0].rows[0], vec![json!("10.0.0.0/8"), json!("::1")]);

d.execute(&p, "CREATE VIEW lm_cov_v AS SELECT id, txt FROM lm_cov_t").await.unwrap();
let tree = d.metadata_tree(&p).await.unwrap();
assert!(!tree.iter().any(|n| n.name == "pg_catalog"));
let public = tree.iter().find(|n| n.name == "public").expect("元数据树应含 public schema");
assert_eq!(public.kind, "schema");
let table = public.children.iter().find(|n| n.name == "lm_cov_t").expect("应含 lm_cov_t");
assert_eq!(table.kind, "table");
assert!(table.children.iter().any(|c| c.name == "txt" && c.kind == "column"));
let view = public.children.iter().find(|n| n.name == "lm_cov_v").expect("应含视图");
assert_eq!(view.kind, "view");

let page = d.table_page(&p, Some("public"), "lm_cov_t", 1, 1).await.unwrap();
assert_eq!(page.total, 2);
assert_eq!(page.rows.len(), 1);
assert!(page.columns.contains(&"txt".to_string()));
// schema 缺省走 public
let page2 = d.table_page(&p, None, "lm_cov_t", 2, 1).await.unwrap();
assert_eq!(page2.rows.len(), 1);
d.execute(&p, "CREATE TABLE lm_cov_empty (a INT, b TEXT)").await.unwrap();
let empty = d.table_page(&p, None, "lm_cov_empty", 1, 10).await.unwrap();
assert_eq!(empty.total, 0);
assert_eq!(empty.columns, ["a", "b"]);

assert!(matches!(d.execute(&p, "SELECT * FROM lm_cov_no_such_table").await, Err(DbError::Query(_))));
assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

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
/// 真 PG DDL 导出集成测试：索引/唯一/检查/外键/触发器/序列/
/// identity 齐全时导出，并把导出 DDL 改名回放到新表验证可执行。
/// 需 LM_PG_PW（隧道 15432），无 env 跳过。
#[tokio::test]
async fn live_postgres_ddl_export_with_extras() {
let Ok(password) = std::env::var("LM_PG_PW") else {
eprintln!("跳过 live_postgres_ddl_export_with_extras：未设置 LM_PG_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-ddl-postgres".into()),
host: Some("127.0.0.1".into()),
port: Some(15432),
username: Some("lmtest".into()),
password: Some(password),
database: Some("lmtest".into()),
..Default::default()
};
let d = PostgresDriver;
let cleanup = "DROP TABLE IF EXISTS lm_ddl_child CASCADE; \
DROP TABLE IF EXISTS lm_ddl_parent CASCADE; \
DROP TABLE IF EXISTS lm_ddl_child2 CASCADE; \
DROP TABLE IF EXISTS lm_ddl_parent2 CASCADE; \
DROP FUNCTION IF EXISTS lm_ddl_touch() CASCADE";
d.execute(&p, cleanup).await.unwrap();
d.execute(&p, "CREATE TABLE lm_ddl_parent (\
id SERIAL PRIMARY KEY, name VARCHAR(50) NOT NULL UNIQUE, \
amount NUMERIC(10,2) DEFAULT 0 CHECK (amount >= 0))").await.unwrap();
d.execute(&p, "CREATE TABLE lm_ddl_child (\
id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
parent_id INT NOT NULL REFERENCES lm_ddl_parent(id) ON DELETE CASCADE, \
note TEXT, doubled INT GENERATED ALWAYS AS (parent_id * 2) STORED)").await.unwrap();
d.execute(&p, "CREATE INDEX idx_lm_ddl_child_note ON lm_ddl_child (note)").await.unwrap();
d.execute(&p, "CREATE OR REPLACE FUNCTION lm_ddl_touch() RETURNS trigger AS $body$ \
BEGIN NEW.note := COALESCE(NEW.note, 'touched'); RETURN NEW; END; $body$ LANGUAGE plpgsql").await.unwrap();
d.execute(&p, "CREATE TRIGGER trg_lm_ddl_child BEFORE INSERT ON lm_ddl_child \
FOR EACH ROW EXECUTE FUNCTION lm_ddl_touch()").await.unwrap();

let mut buf: Vec<u8> = Vec::new();
let tables = lm_db::transfer::export_ddl(&d, &p, Some("public"), Some("lm_ddl_child"), &mut buf)
.await.unwrap();
assert_eq!(tables, 1);
let ddl = String::from_utf8(buf).unwrap();
assert!(ddl.contains("GENERATED BY DEFAULT AS IDENTITY"), "{ddl}");
assert!(ddl.contains("GENERATED ALWAYS AS"), "{ddl}");
assert!(ddl.contains("CREATE INDEX idx_lm_ddl_child_note"), "{ddl}");
assert!(ddl.contains("FOREIGN KEY (parent_id) REFERENCES"), "{ddl}");
assert!(ddl.contains("ON DELETE CASCADE"), "{ddl}");
assert!(ddl.contains("CREATE OR REPLACE FUNCTION"), "{ddl}");
assert!(ddl.contains("CREATE TRIGGER trg_lm_ddl_child"), "{ddl}");

let mut buf: Vec<u8> = Vec::new();
lm_db::transfer::export_ddl(&d, &p, Some("public"), Some("lm_ddl_parent"), &mut buf)
.await.unwrap();
let parent_ddl = String::from_utf8(buf).unwrap();
assert!(parent_ddl.contains("CREATE SEQUENCE IF NOT EXISTS"), "{parent_ddl}");
assert!(parent_ddl.contains("OWNED BY"), "{parent_ddl}");
assert!(parent_ddl.contains("UNIQUE (name)"), "{parent_ddl}");
assert!(parent_ddl.contains("CHECK"), "{parent_ddl}");

// 回放验证：导出 DDL 改名后整段执行（split 切分含 dollar-quoting）
let replay = format!("{parent_ddl}\n{ddl}")
.replace("lm_ddl_parent", "lm_ddl_parent2")
.replace("lm_ddl_child", "lm_ddl_child2")
.replace("idx_lm_ddl_child2_note", "idx_lm_ddl_child2_note");
for stmt in lm_db::split_sql_statements(&replay) {
// 去掉注释行（表头/段标题可能与首条语句粘连，不能整条跳过）
let stmt: String = stmt.lines()
.filter(|line| !line.trim_start().starts_with("--"))
.collect::<Vec<_>>().join("\n");
let stmt = stmt.trim();
if stmt.is_empty() {
continue;
}
d.execute(&p, stmt).await.unwrap_or_else(|e| panic!("回放失败: {stmt}\n{e}"));
}
// 回放出的触发器/外键/序列真实可用
d.execute(&p, "INSERT INTO lm_ddl_parent2 (name) VALUES ('a')").await.unwrap();
d.execute(&p, "INSERT INTO lm_ddl_child2 (parent_id) VALUES (1)").await.unwrap();
let rows = d.execute(&p, "SELECT note, doubled FROM lm_ddl_child2").await.unwrap();
assert_eq!(rows[0].rows[0], vec![json!("touched"), json!(2)]);
assert!(d.execute(&p, "INSERT INTO lm_ddl_child2 (parent_id) VALUES (999)").await.is_err());

d.execute(&p, cleanup).await.unwrap();
}

}
