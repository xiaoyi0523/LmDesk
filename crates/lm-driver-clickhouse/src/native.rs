//! ClickHouse 原生 TCP 协议（9000）客户端实现。
//!
//! 实现子集（够查询/元数据/INSERT VALUES 用）：
//! - Hello 握手（声明 revision 54448，按协商 revision 解析服务端
//!   Hello 的 timezone/display_name/version_patch 条件字段）
//! - Query 包：ClientInfo、Settings（参数表真下发）、stage/compression、
//!   查询文本、空 Data 块；INSERT 时接收 sample block 后回送数据块
//! - 服务端包：Data / Exception（嵌套）/ Progress / Pong /
//!   EndOfStream / ProfileInfo / Totals / Extremes / Log /
//!   TableColumns / PartUUIDs / ProfileEvents
//! - Block 列式编解码：数值/字符串/Date/DateTime/Decimal/UUID/
//!   Enum/IPv4/IPv6/Nullable/LowCardinality/Array/Tuple/Map/Nested
//! - Ping/Pong 探活
//!
//! 支持原生 TLS（9440，rustls）与 LZ4/ZSTD 压缩（CityHash128 校验，
//! `extra.compression=lz4|zstd` opt-in）。不支持 AggregateFunction 等无法通用解码的
//! 类型（明确报错，不假装）。无真服务器时以 mock 协议单测覆盖
//! （tests/native_mock.rs）。

use std::time::Duration;

use lm_db::{DbError, QueryResult, Result};
use serde_json::{json, Value as Json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 客户端声明的协议 revision（54448 = WITH_DISTRIBUTED_DEPTH）。
/// 不声明更高版本，避免 Addendum(54458)/Parameters(54459) 等
/// 新握手字段；服务端按 min(客户端, 服务端) 协商序列化格式。
pub const CLIENT_REVISION: u64 = 54448;

const REV_CLIENT_INFO: u64 = 54032;
const REV_SERVER_TIMEZONE: u64 = 54058;
const REV_QUOTA_KEY: u64 = 54060;
const REV_SERVER_DISPLAY_NAME: u64 = 54372;
const REV_VERSION_PATCH: u64 = 54401;
const REV_SETTINGS_AS_STRINGS: u64 = 54429;
const REV_INTERSERVER_SECRET: u64 = 54441;
const REV_DISTRIBUTED_DEPTH: u64 = 54448;
const REV_OPENTELEMETRY: u64 = 54442;
const REV_CLIENT_WRITE_INFO: u64 = 54420;

// 客户端包类型
const CLIENT_HELLO: u64 = 0;
const CLIENT_QUERY: u64 = 1;
const CLIENT_DATA: u64 = 2;
const CLIENT_CANCEL: u64 = 3;
const CLIENT_PING: u64 = 4;

// 服务端包类型
const SERVER_HELLO: u64 = 0;
const SERVER_DATA: u64 = 1;
const SERVER_EXCEPTION: u64 = 2;
const SERVER_PROGRESS: u64 = 3;
const SERVER_PONG: u64 = 4;
const SERVER_END_OF_STREAM: u64 = 5;
const SERVER_PROFILE_INFO: u64 = 6;
const SERVER_TOTALS: u64 = 7;
const SERVER_EXTREMES: u64 = 8;
const SERVER_TABLES_STATUS: u64 = 9;
const SERVER_LOG: u64 = 10;
const SERVER_TABLE_COLUMNS: u64 = 11;
const SERVER_PART_UUIDS: u64 = 12;
const SERVER_PROFILE_EVENTS: u64 = 14;

/// 原生协议连接参数。
#[derive(Debug, Clone, Default)]
pub struct NativeTls {
    pub ca: Option<String>,
    pub cert: Option<String>,
    pub key: Option<String>,
    pub skip_verify: bool,
    pub server_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NativeParams {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub settings: Vec<(String, String)>,
    pub connect_timeout: Duration,
    pub query_timeout: Duration,
    pub tls: Option<NativeTls>,
    pub compression: Compression,
}

/// 服务端 Hello 信息。
#[derive(Debug, Clone)]
pub struct ServerHello {
    pub name: String,
    pub version_major: u64,
    pub version_minor: u64,
    pub revision: u64,
    pub timezone: Option<String>,
    pub display_name: Option<String>,
    pub version_patch: Option<u64>,
}

/// 一个 Block（列名/类型 + 行）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Block {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Json>>,
}

mod compress;
pub use compress::*;
mod codec;
pub use codec::*;
mod block_read;
pub use block_read::*;
mod block_write;
pub(crate) use block_write::*;
mod session;
pub use session::*;
mod insert;
pub use insert::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_parsing() {
        assert_eq!(
            parse_type("Nullable(LowCardinality(String))").unwrap(),
            ColType::Nullable(Box::new(ColType::LowCardinality(Box::new(
                ColType::String
            ))))
        );
        assert_eq!(
            parse_type("Array(Tuple(id UInt64, name String))").unwrap(),
            ColType::Array(Box::new(ColType::Tuple(vec![
                (Some("id".into()), ColType::UInt(64)),
                (Some("name".into()), ColType::String),
            ])))
        );
        assert_eq!(
            parse_type("Map(String, Int32)").unwrap(),
            ColType::Map(Box::new(ColType::String), Box::new(ColType::Int(32)))
        );
        assert_eq!(
            parse_type("Decimal(10, 2)").unwrap(),
            ColType::Decimal(10, 2)
        );
        assert_eq!(
            parse_type("Enum8('a' = 1, 'b' = 2)").unwrap(),
            ColType::Enum(vec![("a".into(), 1), ("b".into(), 2)], false)
        );
        assert!(parse_type("AggregateFunction(sum, UInt64)").is_err());
    }

    #[test]
    fn date_decimal_uuid_helpers() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(19723), "2024-01-01");
        assert_eq!(parse_date("2024-01-01"), Some(19723));
        assert_eq!(format_datetime(1704067200), "2024-01-01 00:00:00");
        assert_eq!(parse_datetime("2024-01-01 00:00:00"), Some(1704067200));
        assert_eq!(format_decimal(&12345i32.to_le_bytes(), 2), "123.45");
        assert_eq!(format_decimal(&(-5i32).to_le_bytes(), 2), "-0.05");
        let uuid = parse_uuid("550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(format_uuid(&uuid), "550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(big_int_string(&u128::MAX.to_le_bytes(), false), u128::MAX.to_string());
        assert_eq!(big_int_string(&i128::MIN.to_le_bytes(), true), i128::MIN.to_string());
    }

    #[test]
    fn insert_values_parsing() {
        let (head, rows) =
            parse_insert_values("INSERT INTO t (id, name) VALUES (1, 'a'), (2, 'b''c'), (3, NULL)")
                .unwrap();
        assert_eq!(head, "INSERT INTO t (id, name) VALUES");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec![json!(1), json!("a")]);
        assert_eq!(rows[1][1], json!("b'c"));
        assert_eq!(rows[2][1], Json::Null);
        assert!(parse_insert_values("INSERT INTO t SELECT * FROM s").is_none());
        assert!(parse_insert_values("SELECT * FROM t WHERE x = 'VALUES'").is_none());
    }

    #[test]
    fn block_write_read_roundtrip_via_bytes() {
        // write_block 后用内存 Reader 不便（需 TcpStream），
        // 这里只验证写出字节含列名/类型且可重复写
        let block = Block {
            columns: vec![
                ("id".into(), "UInt64".into()),
                ("name".into(), "Nullable(String)".into()),
                ("tags".into(), "Array(String)".into()),
                ("lc".into(), "LowCardinality(String)".into()),
            ],
            rows: vec![
                vec![json!(1), json!("a"), json!(["x", "y"]), json!("red")],
                vec![json!(2), Json::Null, json!([]), json!("red")],
            ],
        };
        let mut out = Vec::new();
        write_block(&mut out, &block).unwrap();
        assert!(out.windows(2).any(|w| w == b"id"));
        assert!(out.windows(6).any(|w| w == b"UInt64"));
    }
}
