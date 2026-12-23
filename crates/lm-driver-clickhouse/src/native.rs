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

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[tokio::test]
    async fn reader_codec_paths() {
        // varuint/string/i32 往返
        let mut out = Vec::new();
        for v in [0u64, 1, 127, 128, 300, 16384, u64::MAX] {
            write_varuint(&mut out, v);
        }
        write_string(&mut out, "héllo");
        out.extend_from_slice(&(-42i32).to_le_bytes());
        let mut reader = Reader::from_bytes(out);
        for v in [0u64, 1, 127, 128, 300, 16384, u64::MAX] {
            assert_eq!(reader.read_varuint().await.unwrap(), v);
        }
        assert_eq!(reader.read_string().await.unwrap(), "héllo");
        assert_eq!(reader.read_i32().await.unwrap(), -42);
        // 内存耗尽
        let err = reader.read_u8().await.unwrap_err().to_string();
        assert!(err.contains("耗尽"), "{err}");
        // VarUInt 过长
        let mut reader = Reader::from_bytes(vec![0xff; 10]);
        assert!(reader
            .read_varuint()
            .await
            .unwrap_err()
            .to_string()
            .contains("VarUInt 过长"));
        // 字符串过长
        let mut out = Vec::new();
        write_varuint(&mut out, 512 * 1024 * 1024 + 1);
        let mut reader = Reader::from_bytes(out);
        assert!(reader
            .read_string()
            .await
            .unwrap_err()
            .to_string()
            .contains("字符串过长"));
        // 流关闭
        let mut reader = Reader::new(Box::pin(tokio::io::empty()));
        assert!(reader
            .read_u8()
            .await
            .unwrap_err()
            .to_string()
            .contains("连接被服务端关闭"));
        // 分段到达 + 缓冲 drain 路径
        let (mut tx, rx) = tokio::io::duplex(64);
        let mut reader = Reader::new(Box::pin(rx));
        tx.write_all(b"ab").await.unwrap();
        assert_eq!(reader.read_exact(2).await.unwrap(), b"ab");
        tx.write_all(b"cde").await.unwrap();
        assert_eq!(reader.read_exact(3).await.unwrap(), b"cde");
    }

    #[test]
    fn parse_type_all_and_errors() {
        let cases: Vec<(&str, ColType)> = vec![
            ("Bool", ColType::Bool),
            ("Int8", ColType::Int(8)),
            ("Int16", ColType::Int(16)),
            ("Int32", ColType::Int(32)),
            ("Int64", ColType::Int(64)),
            ("Int128", ColType::Int(128)),
            ("Int256", ColType::Int(256)),
            ("UInt8", ColType::UInt(8)),
            ("UInt16", ColType::UInt(16)),
            ("UInt32", ColType::UInt(32)),
            ("UInt64", ColType::UInt(64)),
            ("UInt128", ColType::UInt(128)),
            ("UInt256", ColType::UInt(256)),
            ("Float32", ColType::Float(32)),
            ("Float64", ColType::Float(64)),
            ("String", ColType::String),
            ("FixedString(16)", ColType::FixedString(16)),
            ("Date", ColType::Date),
            ("Date32", ColType::Date32),
            ("DateTime", ColType::DateTime),
            ("DateTime('UTC')", ColType::DateTime),
            ("DateTime64(9)", ColType::DateTime64(9)),
            ("Decimal(38, 10)", ColType::Decimal(38, 10)),
            ("Decimal32(2)", ColType::Decimal(9, 2)),
            ("Decimal64(4)", ColType::Decimal(18, 4)),
            ("Decimal128(6)", ColType::Decimal(38, 6)),
            ("Decimal256(8)", ColType::Decimal(76, 8)),
            ("UUID", ColType::Uuid),
            ("IPv4", ColType::IPv4),
            ("IPv6", ColType::IPv6),
            (
                "Enum16('x' = -1, 'y' = 300)",
                ColType::Enum(vec![("x".into(), -1), ("y".into(), 300)], true),
            ),
            (
                "Enum('a' = 1)",
                ColType::Enum(vec![("a".into(), 1)], false),
            ),
            (
                "Nested(a Int32, b String)",
                ColType::Array(Box::new(ColType::Tuple(vec![
                    (Some("a".into()), ColType::Int(32)),
                    (Some("b".into()), ColType::String),
                ]))),
            ),
            ("SimpleAggregateFunction(any, String)", ColType::String),
            ("  Int32  ", ColType::Int(32)),
            (
                "Tuple(Int32, String)",
                ColType::Tuple(vec![(None, ColType::Int(32)), (None, ColType::String)]),
            ),
            (
                "Tuple(`weird` Int32)",
                ColType::Tuple(vec![(Some("weird".into()), ColType::Int(32))]),
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(parse_type(raw).unwrap(), expected, "{raw}");
        }
        for raw in [
            "FixedString(x)",
            "FixedString()",
            "DateTime64(x)",
            "DateTime64()",
            "Decimal(x, 2)",
            "Decimal(10, x)",
            "Decimal(10)",
            "Decimal32(x)",
            "Enum8(nope)",
            "Enum8('a' = x)",
            "Nullable()",
            "Array()",
            "Map(String)",
            "SimpleAggregateFunction(any)",
            "AggregateFunction(sum, UInt64)",
            "Ring",
            "Tuple(Bogus)",
        ] {
            assert!(parse_type(raw).is_err(), "{raw}");
        }
        // split_top_level: 引号/转义/嵌套/空
        assert_eq!(
            split_top_level("'a,b', 'c\\'d', Map(String, Int32), x"),
            vec!["'a,b'", "'c\\'d'", "Map(String, Int32)", "x"]
        );
        assert!(split_top_level("").is_empty());
        assert_eq!(split_top_level("  a  "), vec!["a"]);
        // split_tuple_field 已知类型名不误判为字段名
        assert_eq!(split_tuple_field("String").0, None);
        assert_eq!(
            split_tuple_field("name Nullable(String)"),
            (Some("name".into()), "Nullable(String)")
        );
    }

    #[tokio::test]
    async fn block_roundtrip_all_types() {
        let columns: Vec<(String, String)> = [
            ("b", "Bool"),
            ("i8", "Int8"),
            ("i16", "Int16"),
            ("i32", "Int32"),
            ("i64", "Int64"),
            ("i128", "Int128"),
            ("i256", "Int256"),
            ("u8", "UInt8"),
            ("u16", "UInt16"),
            ("u32", "UInt32"),
            ("u64", "UInt64"),
            ("u128", "UInt128"),
            ("u256", "UInt256"),
            ("f32", "Float32"),
            ("f64", "Float64"),
            ("s", "String"),
            ("fs", "FixedString(4)"),
            ("d", "Date"),
            ("d32", "Date32"),
            ("dt", "DateTime"),
            ("dt64", "DateTime64(3)"),
            ("dec", "Decimal(10, 2)"),
            ("dec32", "Decimal32(2)"),
            ("dec64", "Decimal64(4)"),
            ("dec128", "Decimal128(2)"),
            ("dec256", "Decimal256(2)"),
            ("uuid", "UUID"),
            ("ip4", "IPv4"),
            ("ip6", "IPv6"),
            ("e8", "Enum8('a' = 1, 'b' = 2)"),
            ("e16", "Enum16('x' = 300, 'y' = -1)"),
            ("nul", "Nullable(Int32)"),
            ("lc", "LowCardinality(String)"),
            ("lcnull", "LowCardinality(Nullable(String))"),
            ("arr", "Array(Nullable(Int32))"),
            ("arr2", "Array(Array(String))"),
            ("tup", "Tuple(Int32, String)"),
            ("tupn", "Tuple(id UInt64, name String)"),
            ("map", "Map(String, Int32)"),
            ("mapn", "Map(Int32, String)"),
            ("nested", "Nested(a Int32, b String)"),
            ("saf", "SimpleAggregateFunction(any, String)"),
        ]
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect();
        let row = vec![
            json!(true),
            json!(-5),
            json!(-300),
            json!(-70000),
            json!(-5000000000i64),
            json!(i128::MIN.to_string()),
            json!("-170141183460469231731687303715884105727"),
            json!(255),
            json!(65535),
            json!(4294967295u64),
            json!(u64::MAX.to_string()),
            json!(u128::MAX.to_string()),
            json!("1152921504606846975"),
            json!(1.5),
            json!(-2.25),
            json!("héllo"),
            json!("ab"),
            json!("2024-02-29"),
            json!("1960-01-15"),
            json!("2024-01-01 12:34:56"),
            json!("2024-01-01 00:00:00.123"),
            json!("123.45"),
            json!("-0.05"),
            json!("1.2300"),
            json!("999999999999999999999999999999999999.99"),
            json!("-1.00"),
            json!("550e8400-e29b-41d4-a716-446655440000"),
            json!("192.168.1.20"),
            json!("::1"),
            json!("b"),
            json!("x"),
            Json::Null,
            json!("red"),
            Json::Null,
            json!([1, null, 3]),
            json!([["a"], []]),
            json!([7, "seven"]),
            json!({"id": 9, "name": "nine"}),
            json!({"k": 3}),
            json!({"1": "one"}),
            json!([{"a": 1, "b": "x"}, {"a": 2, "b": "y"}]),
            json!("agg"),
        ];
        let block = Block {
            columns: columns.clone(),
            rows: vec![row.clone(), row],
        };
        let mut out = Vec::new();
        write_block(&mut out, &block).unwrap();
        let mut reader = Reader::from_bytes(out);
        let back = read_block(&mut reader).await.unwrap();
        assert_eq!(back.columns, columns);
        assert_eq!(back.rows.len(), 2);
        let r = &back.rows[0];
        assert_eq!(r[0], json!(true));
        assert_eq!(r[5], json!(i128::MIN.to_string()));
        assert_eq!(r[6], json!("-170141183460469231731687303715884105727"));
        assert_eq!(r[10], json!(u64::MAX.to_string()));
        assert_eq!(r[11], json!(u128::MAX.to_string()));
        assert_eq!(r[16], json!("ab"));
        assert_eq!(r[17], json!("2024-02-29"));
        assert_eq!(r[18], json!("1960-01-15"));
        assert_eq!(r[20], json!("2024-01-01 00:00:00.123"));
        assert_eq!(r[21], json!("123.45"));
        assert_eq!(r[22], json!("-0.05"));
        assert_eq!(r[23], json!("1.2300"));
        assert_eq!(r[24], json!("999999999999999999999999999999999999.99"));
        assert_eq!(r[26], json!("550e8400-e29b-41d4-a716-446655440000"));
        assert_eq!(r[27], json!("192.168.1.20"));
        assert_eq!(r[28], json!("::1"));
        assert_eq!(r[29], json!("b"));
        assert_eq!(r[30], json!("x"));
        assert_eq!(r[31], Json::Null);
        assert_eq!(r[32], json!("red"));
        assert_eq!(r[33], Json::Null);
        assert_eq!(r[34], json!([1, null, 3]));
        assert_eq!(r[35], json!([["a"], []]));
        assert_eq!(r[36], json!([7, "seven"]));
        assert_eq!(r[37], json!({"id": 9, "name": "nine"}));
        assert_eq!(r[38], json!({"k": 3}));
        assert_eq!(r[39], json!({"1": "one"}));
        assert_eq!(r[40], json!([{"a": 1, "b": "x"}, {"a": 2, "b": "y"}]));
        // 空块与未知类型写失败
        let mut out = Vec::new();
        write_block(&mut out, &Block::default()).unwrap();
        let mut reader = Reader::from_bytes(out);
        assert_eq!(read_block(&mut reader).await.unwrap(), Block::default());
        let bad = Block {
            columns: vec![("x".into(), "Ring".into())],
            rows: vec![],
        };
        assert!(write_block(&mut Vec::new(), &bad).is_err());
        // BlockInfo 未知字段
        let mut out = Vec::new();
        write_varuint(&mut out, 9);
        let mut reader = Reader::from_bytes(out);
        assert!(read_block(&mut reader)
            .await
            .unwrap_err()
            .to_string()
            .contains("BlockInfo"));
        // 截断块
        let mut reader = Reader::from_bytes(vec![0, 1]);
        assert!(read_block(&mut reader).await.is_err());
    }

    #[tokio::test]
    async fn read_column_edge_values() {
        // Float64 非有限 / Float32 NaN
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&f64::INFINITY.to_le_bytes());
        bytes.extend_from_slice(&f64::NEG_INFINITY.to_le_bytes());
        bytes.extend_from_slice(&f64::NAN.to_le_bytes());
        let mut reader = Reader::from_bytes(bytes);
        let vals = read_column(&mut reader, &ColType::Float(64), 3).await.unwrap();
        assert_eq!(vals, vec![json!("inf"), json!("-inf"), json!("NaN")]);
        let mut reader = Reader::from_bytes(f32::NAN.to_le_bytes().to_vec());
        let vals = read_column(&mut reader, &ColType::Float(32), 1).await.unwrap();
        assert_eq!(vals, vec![Json::Null]);
        // Enum 未知值回退数字字符串
        let mut reader = Reader::from_bytes(vec![7u8]);
        let vals = read_column(
            &mut reader,
            &ColType::Enum(vec![("a".into(), 1)], false),
            1,
        )
        .await
        .unwrap();
        assert_eq!(vals, vec![json!("7")]);
        // FixedString 全零 / 内嵌零
        let mut reader = Reader::from_bytes(vec![0, 0, b'a', 0, b'b', 0]);
        let vals = read_column(&mut reader, &ColType::FixedString(3), 2)
            .await
            .unwrap();
        assert_eq!(vals, vec![json!(""), json!("a\0b")]);
        // LowCardinality: 无字典标志 -> Null；行数不一致；索引类型异常
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u64.to_le_bytes());
        write_varuint(&mut bytes, 2);
        bytes.extend_from_slice(&[0, 1]);
        let mut reader = Reader::from_bytes(bytes);
        let vals = read_low_cardinality(&mut reader, &ColType::String, 2)
            .await
            .unwrap();
        assert_eq!(vals, vec![Json::Null, Json::Null]);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&((1u64 << 10) | (1 << 9)).to_le_bytes());
        write_varuint(&mut bytes, 1);
        write_string(&mut bytes, "only");
        write_varuint(&mut bytes, 5);
        let mut reader = Reader::from_bytes(bytes);
        assert!(read_low_cardinality(&mut reader, &ColType::String, 2)
            .await
            .unwrap_err()
            .to_string()
            .contains("行数不一致"));
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(7u64 | (1 << 10)).to_le_bytes());
        write_varuint(&mut bytes, 0);
        write_varuint(&mut bytes, 1);
        let mut reader = Reader::from_bytes(bytes);
        assert!(read_low_cardinality(&mut reader, &ColType::String, 1)
            .await
            .unwrap_err()
            .to_string()
            .contains("索引类型异常"));
        // LC 宽索引（UInt16/32/64 索引宽度）手工构造
        for (kind, width) in [(1u64, 2usize), (2, 4), (3, 8)] {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&(kind | (1 << 10) | (1 << 9)).to_le_bytes());
            write_varuint(&mut bytes, 2);
            write_string(&mut bytes, "a");
            write_string(&mut bytes, "b");
            write_varuint(&mut bytes, 1);
            bytes.extend_from_slice(&1u64.to_le_bytes()[..width]);
            let mut reader = Reader::from_bytes(bytes);
            let vals = read_low_cardinality(&mut reader, &ColType::String, 1)
                .await
                .unwrap();
            assert_eq!(vals, vec![json!("b")]);
        }
        // Array 零行
        let mut reader = Reader::from_bytes(Vec::new());
        let vals = read_column(
            &mut reader,
            &ColType::Array(Box::new(ColType::Int(32))),
            0,
        )
        .await
        .unwrap();
        assert!(vals.is_empty());
    }

    #[test]
    fn write_helpers_edge() {
        assert_eq!(json_text(&json!("s")), "s");
        assert_eq!(json_text(&Json::Null), "");
        assert_eq!(json_text(&json!(42)), "42");
        assert_eq!(json_text(&json!(true)), "true");
        // int_json 符号扩展与大值
        assert_eq!(int_json(&[0xff], true), json!(-1));
        assert_eq!(int_json(&[0xff, 0x7f], true), json!(32767));
        assert_eq!(int_json(&u64::MAX.to_le_bytes(), false), json!(u64::MAX.to_string()));
        assert_eq!(int_json(&[0u8; 16], true), json!("0"));
        assert_eq!(big_int_string(&[0xff; 32], true), "-1");
        assert_eq!(big_int_string(&[0], false), "0");
        // write_int_bytes 各 Json 形态
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!(-1), 16);
        assert_eq!(out, vec![0xff; 16]);
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!(u64::MAX), 8);
        assert_eq!(out, vec![0xff; 8]);
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!("-123"), 4);
        assert_eq!(out, (-123i32).to_le_bytes());
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!("12a3"), 2);
        assert_eq!(out, 123u16.to_le_bytes());
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!(true), 1);
        assert_eq!(out, vec![1]);
        let mut out = Vec::new();
        write_int_bytes(&mut out, &Json::Null, 2);
        assert_eq!(out, vec![0, 0]);
        let mut out = Vec::new();
        write_int_bytes(&mut out, &json!(1.5), 2);
        assert_eq!(out, vec![0, 0]);
        // decimal 格式化/写入边界
        assert_eq!(format_decimal(&0i32.to_le_bytes(), 2), "0.00");
        assert_eq!(format_decimal(&100i32.to_le_bytes(), 0), "100");
        assert_eq!(format_decimal(&(-100i32).to_le_bytes(), 2), "-1.00");
        let mut out = Vec::new();
        write_decimal_bytes(&mut out, "0.001", 2, 4);
        assert_eq!(out, 0i32.to_le_bytes());
        let mut out = Vec::new();
        write_decimal_bytes(&mut out, "-0", 2, 4);
        assert_eq!(out, 0i32.to_le_bytes());
        let mut out = Vec::new();
        write_decimal_bytes(&mut out, " 12.3 ", 2, 4);
        assert_eq!(out, 1230i32.to_le_bytes());
        // uuid 非法输入
        assert_eq!(parse_uuid("not-a-uuid"), [0u8; 16]);
        assert_eq!(
            format_uuid(&[0u8; 16]),
            "00000000-0000-0000-0000-000000000000"
        );
        // 日期/时间边界
        assert_eq!(format_date(-1), "1969-12-31");
        assert_eq!(parse_date("1969-12-31"), Some(-1));
        assert_eq!(parse_date("bad"), None);
        assert_eq!(parse_date("2024-13-01").is_some(), true);
        assert_eq!(format_datetime(-1), "1969-12-31 23:59:59");
        assert_eq!(parse_datetime("2024-01-01T01:02:03"), parse_datetime("2024-01-01 01:02:03"));
        assert_eq!(parse_datetime("2024-01-01"), Some(1704067200));
        assert_eq!(parse_datetime("2024-01-01 01:02:03.999"), Some(1704067200 + 3723));
        assert_eq!(parse_datetime("nope"), None);
    }

    #[test]
    fn insert_values_edge() {
        let (head, rows) = parse_insert_values(
            "insert into t values (1, 'a\\nb\\tc\\rd\\\\e', TRUE, false, -3, 18446744073709551615, 1.5e3, bare);",
        )
        .unwrap();
        assert!(head.to_ascii_uppercase().ends_with("VALUES"));
        assert_eq!(rows[0][1], json!("a\nb\tc\rd\\e"));
        assert_eq!(rows[0][2], json!(true));
        assert_eq!(rows[0][3], json!(false));
        assert_eq!(rows[0][5], json!(u64::MAX));
        assert_eq!(rows[0][6], json!(1500.0));
        assert_eq!(rows[0][7], json!("bare"));
        assert!(parse_insert_values("INSERT INTO t VALUESX (1)").is_none());
        assert!(parse_insert_values("INSERT INTO t (a) SELECT 1").is_none());
        assert!(parse_insert_values("INSERT INTO t VALUES (1").is_none());
        assert!(parse_insert_values("INSERT INTO t VALUES 1").is_none());
        assert!(parse_insert_values("INSERT INTO t VALUES ").is_none());
        assert!(parse_insert_values("DELETE FROM t WHERE x='VALUES (1)'").is_none());
        // VALUES 在列名引号里不误判，真正的在后面
        let (_, rows) =
            parse_insert_values("INSERT INTO t (note) VALUES ('VALUES (x)')").unwrap();
        assert_eq!(rows[0][0], json!("VALUES (x)"));
        assert_eq!(parse_literal(" NULL "), Json::Null);
        assert_eq!(parse_literal("'a\\'b'"), json!("a'b"));
        assert_eq!(parse_literal("'trail\\'"), json!("trail\\"));
        assert!(split_tuples("(1), (2)").is_some());
        assert!(split_tuples("x").is_none());
        assert!(split_tuples("(1").is_none());
    }

    #[tokio::test]
    async fn compression_frames_and_errors() {
        for (raw, expected) in [
            (None, Compression::None),
            (Some(""), Compression::None),
            (Some(" NONE "), Compression::None),
            (Some("0"), Compression::None),
            (Some("false"), Compression::None),
            (Some("lz4"), Compression::Lz4),
            (Some("1"), Compression::Lz4),
            (Some("TRUE"), Compression::Lz4),
            (Some("zstd"), Compression::Zstd),
        ] {
            assert_eq!(Compression::parse(raw).unwrap(), expected);
        }
        assert!(Compression::parse(Some("brotli")).is_err());
        assert!(!Compression::None.enabled());
        assert!(Compression::Lz4.enabled());
        assert_eq!(compress_frame(Compression::None, b"raw").unwrap(), b"raw");
        for method in [Compression::Lz4, Compression::Zstd] {
            let data = b"frame payload ".repeat(20);
            let frame = compress_frame(method, &data).unwrap();
            let mut reader = Reader::from_bytes(frame.clone());
            assert_eq!(read_compressed_frame(&mut reader).await.unwrap(), data);
            // 坏 checksum
            let mut bad = frame.clone();
            bad[0] ^= 0xff;
            let mut reader = Reader::from_bytes(bad);
            assert!(read_compressed_frame(&mut reader)
                .await
                .unwrap_err()
                .to_string()
                .contains("校验失败"));
        }
        // 未知方法字节（checksum 正确）
        let mut frame = vec![0x01u8];
        frame.extend_from_slice(&10u32.to_le_bytes());
        frame.extend_from_slice(&1u32.to_le_bytes());
        frame.push(b'x');
        let mut wire = city_hash128(&frame).to_vec();
        wire.extend_from_slice(&frame);
        let mut reader = Reader::from_bytes(wire);
        assert!(read_compressed_frame(&mut reader)
            .await
            .unwrap_err()
            .to_string()
            .contains("未知压缩方法"));
        // 帧大小异常（太小/太大）
        for size in [5u32, (1 << 30) + 1] {
            let mut wire = vec![0u8; 16];
            wire.push(0x82);
            wire.extend_from_slice(&size.to_le_bytes());
            wire.extend_from_slice(&0u32.to_le_bytes());
            let mut reader = Reader::from_bytes(wire);
            assert!(read_compressed_frame(&mut reader)
                .await
                .unwrap_err()
                .to_string()
                .contains("大小异常"));
        }
        // 载荷损坏但 checksum 正确 -> 解压失败
        for method in [0x82u8, 0x90] {
            let payload = vec![0xffu8; 20];
            let mut frame = vec![method];
            frame.extend_from_slice(&((payload.len() + 9) as u32).to_le_bytes());
            frame.extend_from_slice(&100u32.to_le_bytes());
            frame.extend_from_slice(&payload);
            let mut wire = city_hash128(&frame).to_vec();
            wire.extend_from_slice(&frame);
            let mut reader = Reader::from_bytes(wire);
            assert!(read_compressed_frame(&mut reader).await.is_err());
        }
        // city hash 各长度路径确定性
        for len in [0usize, 1, 7, 8, 15, 16, 17, 31, 32, 63, 64, 95, 96, 127, 128, 129, 255, 256, 300] {
            let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            assert_eq!(city_hash128(&data), city_hash128(&data), "len {len}");
            if len > 0 {
                let mut other = data.clone();
                other[len - 1] ^= 1;
                assert_ne!(city_hash128(&data), city_hash128(&other), "len {len}");
            }
        }
    }
}
