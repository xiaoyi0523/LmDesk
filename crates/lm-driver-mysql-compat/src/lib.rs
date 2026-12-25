//! Doris / StarRocks 共享驱动实现（sqlx，MySQL 协议，FE 默认端口 9030）。
//!
//! 两者 FE 都只实现了 MySQL 协议子集，兼容处理完全相同（文本协议
//! `raw_sql` 禁预处理、`statement_cache_capacity(0)`、关 pipes_as_concat /
//! no_engine_substitution / timezone / set_names、SSL 默认关），差异只有
//! 展示名、kind、元数据树隐藏的系统库与各自独立的连接池缓存——由
//! [`MysqlCompatConfig`] 注入，`lm-driver-doris` / `lm-driver-starrocks`
//! 两个薄 crate 用 [`mysql_compat_driver!`] 宏生成各自的驱动类型。
//! 连接走 `MySqlConnectOptions` builder（不用 DSN 拼接），`dsn()` 仅供
//! 展示/日志，用户名、密码、库名均做 URL 百分号编码。
//! `extra.ssl_mode` 可选：`disabled`（默认）/ `preferred` / `required` /
//! `verify_ca` / `verify_identity`。

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use lm_db::{
    cached_table_meta, cached_table_total, is_read_query, next_scan_cursor, normalize_page,
    page_offset, qualified_name, split_sql_statements, stable_order_sql, store_table_meta,
    store_table_total, ConnCache, ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult,
    Result, ScanBatch, ScanCursor, SslVerify, TableMeta, TablePage, TableStats, TreeNode,
};
use serde_json::{json, Value as Json};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlRow, MySqlSslMode};
use sqlx::pool::PoolConnection;
use sqlx::{Column, Pool, Executor, MySql, Row, TypeInfo};

/// Doris / StarRocks 的差异注入点。
pub trait MysqlCompatConfig: Send + Sync + 'static {
    /// 展示名（错误信息用，如 "Doris" / "StarRocks"）。
    const NAME: &'static str;
    /// 驱动标识（"doris" / "starrocks"）。
    const KIND: &'static str;
    /// 元数据树中隐藏的系统库（SQL IN 列表文本）。
    const SYSTEM_SCHEMAS: &'static str;
    /// 各自独立的连接池缓存（失效 Doris 不得误伤 StarRocks，反之亦然）。
    fn pool_cache() -> &'static ConnCache<Pool<MySql>>;
}

/// 共享驱动（无状态，配置由类型参数注入）。
pub struct MysqlCompatDriver<C: MysqlCompatConfig>(std::marker::PhantomData<C>);

impl<C: MysqlCompatConfig> Default for MysqlCompatDriver<C> {
    fn default() -> Self { Self(std::marker::PhantomData) }
}
impl<C: MysqlCompatConfig> Clone for MysqlCompatDriver<C> {
    fn clone(&self) -> Self { *self }
}
impl<C: MysqlCompatConfig> Copy for MysqlCompatDriver<C> {}
impl<C: MysqlCompatConfig> std::fmt::Debug for MysqlCompatDriver<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MysqlCompatDriver<{}>", C::NAME)
    }
}

const DEFAULT_HOST: &str = "127.0.0.1";
/// FE 的 MySQL 协议端口（Doris / StarRocks 均为 9030）。
const DEFAULT_PORT: u16 = 9030;
const DEFAULT_USER: &str = "root";

mod conn;
pub use conn::*;
mod convert;
pub(crate) use convert::*;
mod driver_impl;
mod session;
#[cfg(test)]
pub(crate) use driver_impl::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsn_building_with_encoding() {
        let p = ConnectionParams {
            host: Some("fe.example.com".to_string()),
            port: Some(9031),
            username: Some("app user".to_string()),
            password: Some("p@ss:word/#".to_string()),
            database: Some("my db".to_string()),
            ..Default::default()
        };
        assert_eq!(
            dsn(&p),
            "mysql://app%20user:p%40ss%3Aword%2F%23@fe.example.com:9031/my%20db"
        );
        // 明文特殊字符不得出现在 DSN 里
        assert!(!dsn(&p).contains("p@ss"));
    }

    #[test]
    fn dsn_defaults() {
        // 默认端口 9030、默认用户 root
        assert_eq!(dsn(&ConnectionParams::default()), "mysql://root@127.0.0.1:9030");
        let v6 = ConnectionParams {
            host: Some("::1".to_string()),
            ..Default::default()
        };
        assert_eq!(dsn(&v6), "mysql://root@[::1]:9030");
        assert_eq!(MysqlCompatDriver::<TestDoris>::default().kind(), "doris");
    }

    #[test]
    fn connect_options_compat_switches() {
        let p = ConnectionParams {
            host: Some("fe.example.com".to_string()),
            database: Some("app".to_string()),
            ..Default::default()
        };
        let (options, _) = connect_options::<TestDoris>(&p).unwrap();
        assert_eq!(options.get_host(), "fe.example.com");
        assert_eq!(options.get_port(), 9030);
        assert_eq!(options.get_username(), "root");
        assert_eq!(options.get_database(), Some("app"));
        // Doris 兼容开关（无公开 getter，用 Debug 输出核对）
        let debug = format!("{options:?}");
        assert!(debug.contains("statement_cache_capacity: 0"), "{debug}");
        assert!(debug.contains("pipes_as_concat: false"), "{debug}");
        assert!(debug.contains("no_engine_substitution: false"), "{debug}");
        assert!(debug.contains("timezone: None"), "{debug}");
        assert!(debug.contains("set_names: false"), "{debug}");
        assert!(matches!(options.get_ssl_mode(), MySqlSslMode::Disabled));
        // extra.ssl_mode 可显式打开
        let p = ConnectionParams {
            extra: serde_json::json!({ "ssl_mode": "required" }),
            ..Default::default()
        };
        assert!(matches!(
            connect_options::<TestDoris>(&p).unwrap().0.get_ssl_mode(),
            MySqlSslMode::Required
        ));
    }

    #[test]
    fn string_literal_escapes_quotes() {
        assert_eq!(string_literal("app"), "'app'");
        assert_eq!(string_literal("a'b"), "'a''b'");
        assert_eq!(string_literal("x'; DROP TABLE t; --"), "'x''; DROP TABLE t; --'");
    }

    #[tokio::test]
    async fn unreachable_server_is_connection_error() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(1),
            username: Some("root".to_string()),
            ..Default::default()
        };
        let err = MysqlCompatDriver::<TestDoris>::default().test_connection(&p).await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
        );
        let err = MysqlCompatDriver::<TestDoris>::default().execute(&p, "SELECT 1").await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "execute 不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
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
        let err = MysqlCompatDriver::<TestDoris>::default()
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
    assert_eq!(username(&p), "root");
    assert_eq!(dsn(&p), "mysql://root@127.0.0.1:9030");
    let p = ConnectionParams {
        host: Some(" [::1] ".into()),
        username: Some(" app ".into()),
        ..Default::default()
    };
    assert_eq!(dsn(&p), "mysql://app@[::1]:9030");
}

#[test]
fn connect_options_ssl_modes() {
    // FE 默认明文：未指定/未知值都关 SSL；显式值才打开
    for (extra, want) in [
        ("preferred", "Preferred"),
        ("prefer", "Preferred"),
        ("required", "Required"),
        ("require", "Required"),
        ("verify_ca", "VerifyCa"),
        ("verify_identity", "VerifyIdentity"),
        ("disabled", "Disabled"),
        ("bogus", "Disabled"),
    ] {
        let p = ConnectionParams {
            extra: json!({ "ssl_mode": extra }),
            ..Default::default()
        };
        assert_eq!(
            format!("{:?}", connect_options::<TestDoris>(&p).unwrap().0.get_ssl_mode()),
            want,
            "ssl_mode={extra}"
        );
    }
}

#[test]
fn validate_ident_and_error_mapping() {
    assert!(validate_ident("users").is_ok());
    assert!(validate_ident("用户表").is_ok());
    for bad in ["", "  ", "a;b", "a\nb", "a\rb", "a\0b"] {
        assert!(matches!(validate_ident(bad), Err(DbError::Query(_))), "{bad:?}");
    }
    assert!(matches!(conn_err::<TestDoris>(sqlx::Error::PoolClosed), DbError::Connection(_)));
    assert!(matches!(query_err(sqlx::Error::PoolTimedOut), DbError::Connection(_)));
    assert!(matches!(
        query_err(sqlx::Error::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "x"))),
        DbError::Connection(_)
    ));
    assert!(matches!(query_err(sqlx::Error::RowNotFound), DbError::Query(_)));
    let p = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
    assert!(!TestDoris::pool_cache().evict(&p));
    TestDoris::pool_cache().clear();
}

#[tokio::test]
async fn empty_sql_and_missing_schema_rejected_before_connect() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(1),
        ..Default::default()
    };
    assert!(matches!(MysqlCompatDriver::<TestDoris>::default().execute(&p, " ; ").await, Err(DbError::Query(_))));
    assert!(matches!(
        MysqlCompatDriver::<TestDoris>::default().table_page(&p, None, "t", 1, 10).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        MysqlCompatDriver::<TestDoris>::default().table_page(&p, Some("a;b"), "t", 1, 10).await,
        Err(DbError::Query(_))
    ));
}

/// MySQL 协议兼容集成测试：无真 Doris FE 时，用真 MySQL（SSH 隧道
/// 13306，`LM_MYSQL_PW`，库/用户 lmtest）验证本驱动的文本协议路径
/// （连接选项兼容开关、information_schema 元数据、分页、类型解码）。
/// Doris 特有语义（复杂类型文本形式、FE 权限模型）不在此覆盖内。
/// 无 env 时跳过（不失败）。
#[tokio::test]
async fn live_mysql_protocol_full_path() {
    let Ok(password) = std::env::var("LM_MYSQL_PW") else {
        eprintln!("跳过 live_mysql_protocol_full_path：未设置 LM_MYSQL_PW");
        return;
    };
    let p = ConnectionParams {
        asset_id: Some("lm-cov-doris".into()),
        host: Some("127.0.0.1".into()),
        port: Some(13306),
        username: Some("lmtest".into()),
        password: Some(password),
        database: Some("lmtest".into()),
        ..Default::default()
    };
    let d = MysqlCompatDriver::<TestDoris>::default();
    d.test_connection(&p).await.unwrap();

    let mut wrong = p.clone();
    wrong.asset_id = None;
    wrong.password = Some("lm-cov-wrong-password".into());
    assert!(matches!(d.test_connection(&wrong).await, Err(DbError::Connection(_))));

    d.execute(&p, "DROP VIEW IF EXISTS lm_cov_doris_v; DROP TABLE IF EXISTS lm_cov_doris_t; DROP TABLE IF EXISTS lm_cov_doris_empty")
        .await
        .unwrap();
    d.execute(
        &p,
        "CREATE TABLE lm_cov_doris_t (\
         id INT PRIMARY KEY, big BIGINT, ubig BIGINT UNSIGNED, f DOUBLE, \
         decv DECIMAL(10,2), txt VARCHAR(64), js JSON, dt DATETIME, d DATE, \
         t TIME, bl BLOB, yr YEAR, en ENUM('a','b'), nul INT)",
    )
    .await
    .unwrap();
    let inserted = d
        .execute(
            &p,
            "INSERT INTO lm_cov_doris_t VALUES \
             (1, -9000000000, 18000000000000000000, 1.5, 123.45, 'hello', '{\"k\": 1}', \
             '2026-12-20 10:11:12', '2026-12-20', '25:00:00', 'blob-text', 2026, 'b', NULL), \
             (2, 2, 3, -0.25, -1.00, 'world', '[1, 2]', '2026-01-01 00:00:00', '2026-01-01', \
             '01:02:03', X'00FF', 2025, 'a', 7)",
        )
        .await
        .unwrap();
    assert_eq!(inserted[0].affected, 2);

    let results = d
        .execute(&p, "UPDATE lm_cov_doris_t SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM lm_cov_doris_t ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello2")]);

    let rows = d
        .execute(&p, "SELECT big, ubig, f, decv, js, dt, d, t, bl, yr, en, nul FROM lm_cov_doris_t WHERE id = 1")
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
    assert_eq!(row[7], json!("25:00:00"));
    // 本驱动 BLOB 一律 base64（不做文本猜测，与 MySQL 驱动不同）
    assert_eq!(row[8], json!("base64:YmxvYi10ZXh0"));
    assert_eq!(row[9], json!(2026));
    assert_eq!(row[10], json!("b"));
    assert_eq!(row[11], Json::Null);

    d.execute(&p, "CREATE VIEW lm_cov_doris_v AS SELECT id, txt FROM lm_cov_doris_t").await.unwrap();
    let tree = d.metadata_tree(&p).await.unwrap();
    assert!(!tree.iter().any(|n| n.name == "information_schema"));
    let db = tree.iter().find(|n| n.name == "lmtest").expect("元数据树应含 lmtest 库");
    let table = db.children.iter().find(|n| n.name == "lm_cov_doris_t").expect("应含测试表");
    assert_eq!(table.kind, "table");
    assert!(table.children.iter().any(|c| c.name == "txt" && c.kind == "column"));
    let view = db.children.iter().find(|n| n.name == "lm_cov_doris_v").expect("应含视图");
    assert_eq!(view.kind, "view");

    let page = d.table_page(&p, Some("lmtest"), "lm_cov_doris_t", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.rows.len(), 1);
    assert!(page.columns.contains(&"txt".to_string()));
    let page2 = d.table_page(&p, None, "lm_cov_doris_t", 2, 1).await.unwrap();
    assert_eq!(page2.rows.len(), 1);
    d.execute(&p, "CREATE TABLE lm_cov_doris_empty (a INT, b VARCHAR(8))").await.unwrap();
    let empty = d.table_page(&p, None, "lm_cov_doris_empty", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());

    assert!(matches!(d.execute(&p, "SELECT * FROM lm_cov_no_such_table").await, Err(DbError::Query(_))));

    assert!(TestDoris::pool_cache().evict(&p));
    assert!(!TestDoris::pool_cache().evict(&p));
    d.test_connection(&p).await.unwrap();
    TestDoris::pool_cache().clear();
    assert!(!TestDoris::pool_cache().evict(&p));
    d.test_connection(&p).await.unwrap();

    d.execute(&p, "DROP VIEW IF EXISTS lm_cov_doris_v; DROP TABLE IF EXISTS lm_cov_doris_t; DROP TABLE IF EXISTS lm_cov_doris_empty")
        .await
        .unwrap();
}
}

#[test]
fn starrocks_config_differs_from_doris() {
    // 共享实现下两者的差异只剩配置：kind/展示名/系统库/缓存互不相同
    assert_eq!(MysqlCompatDriver::<TestStarrocks>::default().kind(), "starrocks");
    assert_eq!(TestStarrocks::NAME, "StarRocks");
    assert!(TestStarrocks::SYSTEM_SCHEMAS.contains("_statistics_"));
    assert!(!std::ptr::eq(TestDoris::pool_cache(), TestStarrocks::pool_cache()));
    let err = conn_err::<TestStarrocks>(sqlx::Error::PoolClosed);
    assert!(err.to_string().contains("StarRocks 连接失败"), "{err}");
}

/// 生成 Doris / StarRocks 薄驱动 crate 的全部内容：配置、独立连接池缓存、
/// 驱动类型（委托共享实现）、缓存失效函数与 dsn 转发。
/// 用法：`mysql_compat_driver!(DorisDriver, "Doris", "doris", "('information_schema', ...)");`
#[macro_export]
macro_rules! mysql_compat_driver {
    ($driver:ident, $name:literal, $kind:literal, $schemas:literal) => {
        /// 驱动配置（差异注入点，见 lm-driver-mysql-compat）。
        pub struct Config;
        impl $crate::MysqlCompatConfig for Config {
            const NAME: &'static str = $name;
            const KIND: &'static str = $kind;
            const SYSTEM_SCHEMAS: &'static str = $schemas;
            fn pool_cache() -> &'static lm_db::ConnCache<sqlx::Pool<sqlx::MySql>> {
                static CACHE: std::sync::LazyLock<lm_db::ConnCache<sqlx::Pool<sqlx::MySql>>> =
                    std::sync::LazyLock::new(|| lm_db::ConnCache::new(16));
                &CACHE
            }
        }
        /// 驱动（无状态，委托共享实现）。
        #[derive(Debug, Default, Clone, Copy)]
        pub struct $driver;
        #[async_trait::async_trait]
        impl lm_db::DbDriver for $driver {
            fn kind(&self) -> &'static str {
                <Config as $crate::MysqlCompatConfig>::KIND
            }
            async fn test_connection(
                &self,
                p: &lm_db::ConnectionParams,
            ) -> lm_db::Result<()> {
                lm_db::DbDriver::test_connection(&$crate::MysqlCompatDriver::<Config>::default(), p)
                    .await
            }
            async fn metadata_tree(
                &self,
                p: &lm_db::ConnectionParams,
            ) -> lm_db::Result<Vec<lm_db::TreeNode>> {
                lm_db::DbDriver::metadata_tree(&$crate::MysqlCompatDriver::<Config>::default(), p)
                    .await
            }
            async fn table_page(
                &self,
                p: &lm_db::ConnectionParams,
                schema: Option<&str>,
                table: &str,
                page: u32,
                page_size: u32,
            ) -> lm_db::Result<lm_db::TablePage> {
                lm_db::DbDriver::table_page(&$crate::MysqlCompatDriver::<Config>::default(), p, schema, table, page, page_size)
                    .await
            }
            async fn table_scan(
                &self,
                p: &lm_db::ConnectionParams,
                schema: Option<&str>,
                table: &str,
                cursor: Option<&str>,
                limit: u32,
            ) -> lm_db::Result<lm_db::ScanBatch> {
                lm_db::DbDriver::table_scan(&$crate::MysqlCompatDriver::<Config>::default(), p, schema, table, cursor, limit)
                    .await
            }
            async fn execute(
                &self,
                p: &lm_db::ConnectionParams,
                sql: &str,
            ) -> lm_db::Result<Vec<lm_db::QueryResult>> {
                lm_db::DbDriver::execute(&$crate::MysqlCompatDriver::<Config>::default(), p, sql)
                    .await
            }
        }
        /// 失效该连接/参数的缓存连接池（连接被删改、连接出错时由命令层调用）。
        pub fn evict_cached_connection(p: &lm_db::ConnectionParams) -> bool {
            <Config as $crate::MysqlCompatConfig>::pool_cache().evict(p)
        }
        /// 清空全部缓存连接池（切换连接库时调用）。
        pub fn clear_connection_cache() {
            <Config as $crate::MysqlCompatConfig>::pool_cache().clear()
        }
        /// 构造 DSN（仅供展示/日志）。
        pub fn dsn(p: &lm_db::ConnectionParams) -> String {
            $crate::dsn(p)
        }
    };
}
