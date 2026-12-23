//! Cassandra 驱动（scylla crate，CQL 原生协议，默认端口 9042）
//!
//! 连接走 `SessionBuilder`：接触点为 `host:port`（`extra.contact_points`
//! 可给字符串数组覆盖为多接触点），填了用户名才带认证
//! （`user(username, password)`），`database` 作为默认 keyspace
//! （`use_keyspace(database, true)`，大小写敏感引用，普通小写 keyspace
//! 同样可用）；`extra.datacenter` 可指定优先数据中心。
//! `dsn()` 仅供展示/日志，用户名、密码、keyspace 均做 URL 百分号编码。
//!
//! 语义说明：
//! - 元数据查 `system_schema.keyspaces/tables/views/columns` 组树，
//!   keyspace 节点 kind 用 `database`（与前端图标约定一致），系统
//!   keyspace 隐藏；列按分区键、聚簇键（各自按 position）、其余列排序。
//! - CQL 没有 OFFSET：`table_page` 用原生 paging state 逐页走
//!   （`query_single_page`，服务端分页），不再 `LIMIT page*page_size`
//!   一次拉回；顺序翻页（导出）缓存上一页的 paging state 直接续走，
//!   随机跳页从头逐页丢弃（服务端扫描不可避免，但每页只传一页）。
//!   不再做全表 `COUNT(*)`：`total_known=false`，`total` 为已确认
//!   下界，是否有下一页看 `has_next`（前端显示「至少 N 行」）。
//! - `execute` 按分号切分多条 CQL 逐条透传，按结果是否带行决定填
//!   `columns/rows` 还是 `affected=0`（CQL 写语句不返回影响行数；
//!   `INSERT ... IF NOT EXISTS` 这类带 `[applied]` 行的结果会正常出表）。
//!   `BEGIN [UNLOGGED|COUNTER] BATCH ... APPLY BATCH` 整块作为一条发送，
//!   不按内部 semicolon 切分。`USE <keyspace>` 被拦截改走
//!   `Session::use_keyspace`，保证后续语句在同一会话的全部连接上生效
//!   （直接透传 USE 只作用于连接池里的一条连接）。

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
    normalize_page, split_sql_statements, ConnCache, ConnectionParams, DbDriver, DbError, QueryResult,
    Result, TablePage, TableStats, TreeNode,
};
use scylla::client::session::Session;
use scylla::client::session_builder::SessionBuilder;
use scylla::value::{CqlValue, Row};
use serde_json::{json, Map as JsonMap, Value as Json};

/// Cassandra 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct CassandraDriver;

const DEFAULT_HOST: &str = "127.0.0.1";
/// Cassandra CQL 原生协议端口。
const DEFAULT_PORT: u16 = 9042;
/// 元数据树中隐藏的系统 keyspace。
const SYSTEM_KEYSPACES: &[&str] = &[
    "system",
    "system_auth",
    "system_distributed",
    "system_distributed_everywhere",
    "system_schema",
    "system_traces",
    "system_views",
    "system_virtual_schema",
];

mod conn;
pub use conn::*;
mod convert;
pub(crate) use convert::*;
mod driver_impl;
mod session;
#[cfg(test)]
mod cov_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use scylla::value::{CqlDecimal, CqlVarint};

    #[test]
    fn paging_cache_key_distinguishes_scope() {
        let p = ConnectionParams {
            asset_id: Some("a1".to_string()),
            ..Default::default()
        };
        let key = paging_cache_key(&p, "ks", "users", 50);
        assert_eq!(key, paging_cache_key(&p, "ks", "users", 50));
        // 表/keyspace/页大小任一不同都不能串游标
        assert_ne!(key, paging_cache_key(&p, "ks", "orders", 50));
        assert_ne!(key, paging_cache_key(&p, "ks2", "users", 50));
        assert_ne!(key, paging_cache_key(&p, "ks", "users", 100));
        let other = ConnectionParams {
            asset_id: Some("a2".to_string()),
            ..Default::default()
        };
        assert_ne!(key, paging_cache_key(&other, "ks", "users", 50));
        // 总数未知语义：total 为下界、has_next 指示下一页
        let page = TablePage::unknown_total(vec!["id".into()], vec![vec![json!(1)]], 51, true);
        assert!(!page.total_known);
        assert!(page.has_next);
        assert_eq!(page.total, 51);
        let exact = TablePage::new(vec![], vec![], 3);
        assert!(exact.total_known && !exact.has_next);
    }

    #[test]
    fn dsn_building_with_encoding() {
        let p = ConnectionParams {
            host: Some("node1.example.com".to_string()),
            port: Some(9043),
            username: Some("app user".to_string()),
            password: Some("p@ss:word/#".to_string()),
            database: Some("my ks".to_string()),
            ..Default::default()
        };
        assert_eq!(
            dsn(&p),
            "cassandra://app%20user:p%40ss%3Aword%2F%23@node1.example.com:9043/my%20ks"
        );
        assert!(!dsn(&p).contains("p@ss"));
    }

    #[test]
    fn dsn_and_contact_point_defaults() {
        // 默认端口 9042、无用户时 DSN 不带认证段
        assert_eq!(
            dsn(&ConnectionParams::default()),
            "cassandra://127.0.0.1:9042"
        );
        assert_eq!(
            contact_points(&ConnectionParams::default()),
            vec!["127.0.0.1:9042".to_string()]
        );
        let v6 = ConnectionParams {
            host: Some("::1".to_string()),
            ..Default::default()
        };
        assert_eq!(contact_points(&v6), vec!["[::1]:9042".to_string()]);
        // extra.contact_points 覆盖 host/port
        let multi = ConnectionParams {
            host: Some("ignored".to_string()),
            extra: serde_json::json!({
                "contact_points": ["10.0.0.1:9042", " 10.0.0.2:9042 ", ""]
            }),
            ..Default::default()
        };
        assert_eq!(
            contact_points(&multi),
            vec!["10.0.0.1:9042".to_string(), "10.0.0.2:9042".to_string()]
        );
        assert_eq!(CassandraDriver.kind(), "cassandra");
    }

    #[test]
    fn session_builder_validates_keyspace() {
        let ok = ConnectionParams {
            username: Some("cassandra".to_string()),
            password: Some("cassandra".to_string()),
            database: Some("app_ks".to_string()),
            extra: serde_json::json!({ "datacenter": "dc1" }),
            ..Default::default()
        };
        assert!(session_builder(&ok).is_ok());
        // keyspace 含引号会在 USE 拼接时出问题，构建期就拒绝
        let bad = ConnectionParams {
            database: Some("ks\"; DROP KEYSPACE x".to_string()),
            ..Default::default()
        };
        assert!(matches!(
            session_builder(&bad),
            Err(DbError::Connection(_))
        ));
    }

    #[test]
    fn varint_and_decimal_conversion() {
        assert_eq!(varint_bytes_to_decimal(&[]), "0");
        assert_eq!(varint_bytes_to_decimal(&[0]), "0");
        assert_eq!(varint_bytes_to_decimal(&[127]), "127");
        assert_eq!(varint_bytes_to_decimal(&[0, 128]), "128");
        assert_eq!(varint_bytes_to_decimal(&[255]), "-1");
        assert_eq!(varint_bytes_to_decimal(&[128]), "-128");
        // 2^64 与 -(2^64)，超出 i64/u64 范围仍精确
        assert_eq!(
            varint_bytes_to_decimal(&[1, 0, 0, 0, 0, 0, 0, 0, 0]),
            "18446744073709551616"
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::Varint(CqlVarint::from_signed_bytes_be_slice(&[
                255, 0, 0, 0, 0, 0, 0, 0, 0
            ]))),
            json!("-18446744073709551616")
        );
        // decimal: 12345 × 10^-2 = 123.45；5 × 10^-3 = 0.005；12 × 10^2 = 1200
        assert_eq!(decimal_to_string(&[0x30, 0x39], 2), "123.45");
        assert_eq!(decimal_to_string(&[5], 3), "0.005");
        assert_eq!(decimal_to_string(&[12], -2), "1200");
        assert_eq!(
            cql_value_to_json(&CqlValue::Decimal(
                CqlDecimal::from_signed_be_bytes_slice_and_exponent(&[255, 0x30, 0x39], 2)
            )),
            // 0xff3039 二进制补码 = -53191，×10^-2
            json!("-531.91")
        );
    }

    #[test]
    fn cql_value_conversion() {
        assert_eq!(cql_value_to_json(&CqlValue::Text("hi".into())), json!("hi"));
        assert_eq!(cql_value_to_json(&CqlValue::Int(42)), json!(42));
        assert_eq!(cql_value_to_json(&CqlValue::Boolean(true)), json!(true));
        assert_eq!(
            cql_value_to_json(&CqlValue::Blob(vec![1, 2, 3])),
            json!("base64:AQID")
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::List(vec![CqlValue::Int(1), CqlValue::Int(2)])),
            json!([1, 2])
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::Map(vec![(
                CqlValue::Text("k".into()),
                CqlValue::Int(1)
            )])),
            json!({ "k": 1 })
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::Tuple(vec![Some(CqlValue::Int(1)), None])),
            json!([1, null])
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::Timestamp(scylla::value::CqlTimestamp(0))),
            json!("1970-01-01 00:00:00.000Z")
        );
        assert_eq!(
            cql_value_to_json(&CqlValue::Date(scylla::value::CqlDate(1 << 31))),
            json!("1970-01-01")
        );
        assert_eq!(time_to_string(3_723_500_000_000), "01:02:03.5");
        assert_eq!(time_to_string(0), "00:00:00");
    }

    #[test]
    fn split_cql_and_use_parsing() {
        assert_eq!(
            split_cql("SELECT * FROM t; INSERT INTO t (a) VALUES (1);"),
            vec![
                "SELECT * FROM t".to_string(),
                "INSERT INTO t (a) VALUES (1)".to_string()
            ]
        );
        // BATCH 整块不切分
        let batch = "BEGIN BATCH INSERT INTO t (a) VALUES (1); INSERT INTO t (a) VALUES (2); APPLY BATCH;";
        assert_eq!(split_cql(batch), vec![batch.to_string()]);
        assert_eq!(parse_use_keyspace("USE app_ks"), Some("app_ks".to_string()));
        assert_eq!(
            parse_use_keyspace("use \"MyKs\""),
            Some("MyKs".to_string())
        );
        assert_eq!(parse_use_keyspace("SELECT * FROM t"), None);
        assert_eq!(parse_use_keyspace("USE"), None);
    }

    #[tokio::test]
    async fn unreachable_server_is_connection_error() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(1),
            username: Some("cassandra".to_string()),
            password: Some("cassandra".to_string()),
            ..Default::default()
        };
        let err = CassandraDriver.test_connection(&p).await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
        );
        let err = CassandraDriver
            .execute(&p, "SELECT * FROM system.local")
            .await;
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
            database: Some("app_ks".to_string()),
            ..Default::default()
        };
        let err = CassandraDriver
            .table_page(&p, None, "users; DROP TABLE users", 1, 10)
            .await;
        assert!(matches!(err, Err(DbError::Query(_))));
    }
}
