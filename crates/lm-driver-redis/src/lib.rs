//! Redis 驱动
//!
//! - 连接：单机由参数拼 `redis://` / `rediss://` URL；哨兵模式经
//! SentinelClient 查主节点，集群模式经 ClusterClient 路由
//! （主机/端口填任一哨兵/集群节点，`extra.sentinel_nodes` /
//! `extra.cluster_nodes` 可补多节点种子）。DB 编号取 `extra.db`，
//! 或 `database` 字段里的数字（集群只能 db0）。连接/响应超时取
//! 高级页连接超时或 `extra.timeout_ms`。SSL 证书路径（CA/客户端
//! 证书）真下发 rustls；代理/SSH 隧道经应用层转发（单机模式，
//! 哨兵/集群节点发现会绕过转发故明确不支持组合）。
//! - [`DbDriver`]：元数据列 `db0..dbN` 及键数（`INFO keyspace`）；
//! 表分页把 `table` 当键 pattern 扫描（`schema` 可传 `db3` / `3` 选库）；
//! `execute` 解析简单命令文本（如 `PING` / `GET k` / `SET k v`）并执行。
//! - 专用 API：[`RedisDriver::scan_keys`]、[`RedisDriver::key_type`]、
//! [`RedisDriver::get_string`] / [`RedisDriver::set_string`]、
//! [`RedisDriver::hash_get_all`]、[`RedisDriver::list_range`]、
//! [`RedisDriver::set_members`]、[`RedisDriver::zset_range`]、
//! [`RedisDriver::ttl`]、[`RedisDriver::delete`]、[`RedisDriver::rename`]、
//! [`RedisDriver::stream_range`]、[`RedisDriver::export_keys`] /
//! [`RedisDriver::import_keys`]（JSON `[{key,type,ttl,value}]` 往返）。

/// string 值格式查看/编辑：XML/PHP 序列化/MsgPack/Java 序列化/二进制。
pub mod format;

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
normalize_page, ConnCache, ConnectionParams, DbDriver, DbError, QueryResult, Result, TablePage,
TreeNode,
};
use redis::aio::{ConnectionLike, MultiplexedConnection};
use redis::{AsyncCommands, Value as RedisValue};
use serde_json::{json, Map, Value};

pub const DEFAULT_PORT: u16 = 6379;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// table_page 全量扫描键的上限，防止超大库一次拉爆内存。
const MAX_SCAN_KEYS: usize = 100_000;

/// Redis 驱动（连接按连接 id 缓存复用，见 [`evict_cached_connection`]）。
#[derive(Debug, Default, Clone, Copy)]
pub struct RedisDriver;

mod conn;
pub use conn::*;
mod value;
pub use value::*;
mod bigkeys;
mod ops;
pub(crate) use ops::*;
mod export;
pub use export::*;
mod driver_impl;
mod session;
#[cfg(test)]
mod cov_tests;
#[cfg(test)]
pub(crate) use driver_impl::*;
#[cfg(test)]
mod tests {
use super::*;

fn params() -> ConnectionParams {
ConnectionParams {
asset_id: None,
host: Some("redis.example.com".to_string()),
port: Some(6380),
username: Some("default".to_string()),
password: Some("p@ss".to_string()),
database: Some("2".to_string()),
extra: json!({}),
pool_size: None,
}
}

#[test]
fn kind_is_redis() {
assert_eq!(RedisDriver.kind(), "redis");
}

#[test]
fn url_with_auth_and_db() {
assert_eq!(
build_url(&params(), true).unwrap(),
"redis://default:p%40ss@redis.example.com:6380/2"
);
let masked = build_url(&params(), false).unwrap();
assert!(!masked.contains("p%40ss"), "{masked}");
}

#[test]
fn url_defaults_and_password_only() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
password: Some("secret".to_string()),
..Default::default()
};
assert_eq!(build_url(&p, true).unwrap(), "redis://:secret@127.0.0.1:6379/0");
assert_eq!(db_index(&p), 0);
}

#[test]
fn url_tls_and_extra_db() {
let mut p = params();
p.extra = json!({"tls": true, "db": 5});
assert_eq!(db_index(&p), 5);
assert!(build_url(&p, true).unwrap().starts_with("rediss://"));
assert!(build_url(&p, true).unwrap().contains("/5")); // Require 不校验带 /#insecure 后缀
}

#[test]
fn sentinel_cluster_mode_and_nodes() {
    let mut p = params();
    p.extra = json!({"config": {"redisMode": "哨兵", "sentinelName": "mymaster"}});
    assert_eq!(redis_mode(&p).unwrap(), RedisMode::Sentinel);
    p.extra = json!({"config": {"redisMode": "集群"}, "cluster_nodes": ["10.0.0.2:7001", {"host": "10.0.0.3", "port": 7002}]});
    assert_eq!(redis_mode(&p).unwrap(), RedisMode::Cluster);
    let nodes = seed_nodes(&p).unwrap();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[1], ("10.0.0.2".to_string(), 7001));
    p.extra = json!({"config": {"redisMode": "bogus"}});
    assert!(redis_mode(&p).is_err());
}

#[tokio::test]
async fn sentinel_without_master_name_and_cluster_db_rejected() {
    let mut p = params();
    p.extra = json!({"config": {"redisMode": "哨兵"}});
    let err = RedisDriver.test_connection(&p).await.unwrap_err();
    assert!(err.to_string().contains("主节点名称"), "{err}");
    p.extra = json!({"config": {"redisMode": "集群"}, "db": 3});
    let err = RedisDriver.test_connection(&p).await.unwrap_err();
    assert!(err.to_string().contains("db0"), "{err}");
    // 哨兵 + 代理组合明确不支持
    p.extra = json!({"config": {"redisMode": "哨兵", "sentinelName": "m", "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}});
    let err = RedisDriver.test_connection(&p).await.unwrap_err();
    assert!(
        err.to_string().contains("不能组合") || err.to_string().contains("拒绝直连"),
        "{err}"
    );
}

#[test]
fn parse_simple_commands() {
assert_eq!(parse_command("PING").unwrap(), vec!["PING"]);
assert_eq!(
parse_command("SET greeting 'hello world'").unwrap(),
vec!["SET", "greeting", "hello world"]
);
assert_eq!(
parse_command("GET k").unwrap(),
vec!["GET", "k"]
);
assert!(parse_command("SET k 'oops").is_err());
assert!(parse_command(" ").is_err());
// RedisJSON：JSON 参数整体保留引号与内部空格
assert_eq!(
parse_command(r#"JSON.SET doc $ {"name": "alice", "tags": ["a", "b"]}"#).unwrap(),
vec!["JSON.SET", "doc", "$", r#"{"name": "alice", "tags": ["a", "b"]}"#]
);
}

#[test]
fn parse_keyspace_info() {
let info = "# Keyspace\r\ndb0:keys=12,expires=3,avg_ttl=0\r\ndb2:keys=1,expires=0,avg_ttl=0\r\n";
let map = parse_keyspace(info);
assert_eq!(map.get(&0), Some(&12));
assert_eq!(map.get(&2), Some(&1));
assert_eq!(map.get(&1), None);
}


#[test]
fn export_json_roundtrip_all_types() {
let keys = vec![
ExportedKey { key: "s".into(), ttl: -1, value: ExportedValue::String("hello".into()) },
ExportedKey {
key: "h".into(),
ttl: 60,
value: ExportedValue::Hash(vec![
("a".into(), "1".into()),
("b".into(), "2".into()),
]),
},
ExportedKey {
key: "l".into(),
ttl: -1,
value: ExportedValue::List(vec!["x".into(), "y".into()]),
},
ExportedKey {
key: "set1".into(),
ttl: 0,
value: ExportedValue::Set(vec!["m1".into(), "m2".into()]),
},
ExportedKey {
key: "z".into(),
ttl: 3600,
value: ExportedValue::ZSet(vec![("alice".into(), 1.5), ("bob".into(), 2.0)]),
},
ExportedKey {
key: "st".into(),
ttl: -1,
value: ExportedValue::Stream(vec![
(
"1700000000000-0".into(),
vec![("temp".into(), "21".into()), ("hum".into(), "40".into())],
),
("1700000000001-0".into(), vec![("temp".into(), "22".into())]),
]),
},
];
let json = exported_keys_to_json(&keys).unwrap();
// 形状抽查：[{key,type,ttl,value}]
let parsed_json: Value = serde_json::from_str(&json).unwrap();
assert_eq!(parsed_json[0]["type"], "string");
assert_eq!(parsed_json[1]["value"]["a"], "1");
assert_eq!(parsed_json[4]["value"][0]["member"], "alice");
assert_eq!(parsed_json[5]["value"][0]["id"], "1700000000000-0");
assert_eq!(parsed_json[5]["value"][0]["fields"][0], json!(["temp", "21"]));
// 往返等值（hash 导出已排序、stream fields 二元数组保序）
assert_eq!(parse_exported_keys(&json).unwrap(), keys);
}

#[test]
fn parse_export_rejects_bad_shapes() {
for bad in [
"{}",
"not json",
r#"[{"key":"","type":"string","value":"v"}]"#,
r#"[{"key":"k","type":"bitmap","value":"v"}]"#,
r#"[{"key":"k","type":"string"}]"#,
r#"[{"key":"k","type":"list","value":[1]}]"#,
r#"[{"key":"k","type":"zset","value":[{"member":"a","score":"x"}]}]"#,
r#"[{"key":"k","type":"stream","value":[{"id":"1-0","fields":{}}]}]"#,
r#"[{"key":"k","type":"string","ttl":1.5,"value":"v"}]"#,
] {
assert!(parse_exported_keys(bad).is_err(), "{bad}");
}
// ttl 缺省 -1；hash 二元数组与 zset 二元数组兼容
let ok = parse_exported_keys(
r#"[{"key":"h","type":"hash","value":[["f","v"]]},
    {"key":"z","type":"zset","value":[["a",1]]}]"#,
)
.unwrap();
assert_eq!(ok[0].ttl, -1);
assert_eq!(ok[0].value, ExportedValue::Hash(vec![("f".into(), "v".into())]));
assert_eq!(ok[1].value, ExportedValue::ZSet(vec![("a".into(), 1.0)]));
assert!(parse_exported_keys("[]").unwrap().is_empty());
}

#[test]
fn base64_and_dump_roundtrip() {
    for data in [&b""[..], b"f", b"fo", b"foo", b"\x00\xff\xfe binary \x01"] {
        assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
    }
    assert!(base64_decode("!!!").is_err());
    assert!(base64_decode("abc").is_err());
    let keys = vec![ExportedKey {
        key: "doc:1".into(),
        ttl: 60,
        value: ExportedValue::Dump {
            type_name: "ReJSON-RL".into(),
            dump_b64: base64_encode(b"\x00dump-bytes"),
        },
    }];
    let json = exported_keys_to_json(&keys).unwrap();
    assert!(json.contains("ReJSON-RL"), "{json}");
    assert!(json.contains("$dump_b64"), "{json}");
    let back = parse_exported_keys(&json).unwrap();
    assert_eq!(back, keys);
    // 未知类型无 dump 仍报错
    assert!(parse_exported_keys(
        r#"[{"key":"k","type":"ReJSON-RL","ttl":-1,"value":{}}]"#
    )
    .is_err());
}

#[test]
fn parse_stream_reply() {
let reply = RedisValue::Array(vec![RedisValue::Array(vec![
RedisValue::BulkString(b"1700000000000-0".to_vec()),
RedisValue::Array(vec![
RedisValue::BulkString(b"temp".to_vec()),
RedisValue::BulkString(b"21".to_vec()),
]),
])]);
assert_eq!(
parse_stream_entries(&reply).unwrap(),
vec![(
"1700000000000-0".to_string(),
vec![("temp".to_string(), "21".to_string())]
)]
);
assert!(parse_stream_entries(&RedisValue::Nil).unwrap().is_empty());
let odd = RedisValue::Array(vec![RedisValue::Array(vec![
RedisValue::BulkString(b"1-0".to_vec()),
RedisValue::Array(vec![RedisValue::BulkString(b"only-field".to_vec())]),
])]);
assert!(parse_stream_entries(&odd).is_err());
}

#[tokio::test]
async fn unreachable_export_import_stream_err() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
extra: json!({"timeout_ms": 500}),
..Default::default()
};
assert!(RedisDriver.stream_range(&p, "st", 10).await.is_err());
assert!(RedisDriver.export_keys(&p, "*").await.is_err());
assert!(RedisDriver
.import_keys(&p, r#"[{"key":"k","type":"string","ttl":-1,"value":"v"}]"#)
.await
.is_err());
// 导入 JSON 先校验：坏 JSON 在连服务器前就 Err
assert!(RedisDriver.import_keys(&p, "oops").await.is_err());
assert!(RedisDriver.stream_range(&p, "", 0).await.is_err());
}

#[tokio::test]
async fn unreachable_server_returns_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
extra: json!({"timeout_ms": 500}),
..Default::default()
};
let err = RedisDriver.test_connection(&p).await.unwrap_err();
assert!(matches!(err, DbError::Connection(_)), "{err}");
}
}
