//! MongoDB 驱动
//!
//! - 连接：由参数拼 `mongodb://` 连接串（也可用 `extra.uri` 直接给完整串），
//! `extra.auth_source` / `extra.replica_set` / `extra.tls` 透传，
//! `extra.timeout_ms` 同时作为 server selection 与 connect 超时（默认 10000）。
//! - 元数据：database → collection 两级树（指定了 `database` 时只列该库）。
//! - 表分页：对 collection 做 `find` 分页，文档字段并集为列，BSON 转 JSON。
//! - `execute`：MongoDB 不支持 SQL，明确返回 [`DbError::Unsupported`]；
//! 查询文档请用 [`MongoDriver::find_documents`]；运维信息用
//! [`MongoDriver::server_status`] / [`MongoDriver::list_users`] /
//! [`MongoDriver::list_indexes`]。

use std::time::Duration;

use async_trait::async_trait;
use futures_util::TryStreamExt;
use lm_db::{
normalize_page, page_offset, sort_search_objects, ConnCache, ConnectionParams, DbDriver,
DbError, QueryResult, Result, SearchObject, TablePage, TreeNode,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{ClientOptions, Tls, TlsOptions};
use mongodb::Client;
use serde_json::{json, Map, Value};

pub const DEFAULT_PORT: u16 = 27017;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;

/// MongoDB 驱动（Client 按连接 id 缓存复用，见 [`evict_cached_connection`]）。
#[derive(Debug, Default, Clone, Copy)]
pub struct MongoDriver;

mod conn;
pub use conn::*;
mod convert;
pub use convert::*;
mod ops;
mod import;
pub use import::*;
mod driver_impl;
mod mongosh;
mod session;
#[cfg(test)]
mod cov_tests;
#[cfg(test)]
mod tests {
use super::*;

fn params() -> ConnectionParams {
ConnectionParams {
asset_id: None,
host: Some("mongo.example.com".to_string()),
port: Some(27018),
username: Some("admin".to_string()),
password: Some("p@ss:w".to_string()),
database: Some("app".to_string()),
extra: json!({}),
..Default::default()
}
}

#[test]
fn kind_is_mongo() {
assert_eq!(MongoDriver.kind(), "mongo");
}

#[test]
fn connection_string_encodes_password() {
let uri = build_connection_string(&params(), true).unwrap();
assert_eq!(
uri,
"mongodb://admin:p%40ss%3Aw@mongo.example.com:27018/app"
);
}

#[test]
fn connection_string_masks_password_by_default() {
let uri = build_connection_string(&params(), false).unwrap();
assert!(!uri.contains("p%40ss"), "{uri}");
assert!(uri.contains("******"), "{uri}");
}

#[test]
fn connection_string_defaults() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
username: Some("root".to_string()),
password: Some("x".to_string()),
..Default::default()
};
let uri = build_connection_string(&p, true).unwrap();
assert_eq!(uri, "mongodb://root:x@127.0.0.1:27017/?authSource=admin");
}

#[test]
fn connection_string_extra_uri_wins() {
let mut p = params();
p.extra = json!({"uri": "mongodb+srv://cluster.example.net/app"});
assert_eq!(
build_connection_string(&p, true).unwrap(),
"mongodb+srv://cluster.example.net/app"
);
}

#[test]
fn bson_document_to_json() {
let doc = doc! {
"_id": mongodb::bson::oid::ObjectId::parse_str("507f1f77bcf86cd799439011").unwrap(),
"n": 42i64,
"tags": ["a", "b"],
"nested": {"ok": true},
"nothing": Bson::Null,
};
let v = bson_to_json(&Bson::Document(doc));
assert_eq!(v["_id"], "507f1f77bcf86cd799439011");
assert_eq!(v["n"], 42);
assert_eq!(v["tags"], json!(["a", "b"]));
assert_eq!(v["nested"]["ok"], true);
assert_eq!(v["nothing"], Value::Null);
}

#[test]
fn json_to_document_extended_json() {
let doc = json_to_document(&json!({
"_id": {"$oid": "507f1f77bcf86cd799439011"},
"created": {"$date": "2026-12-21T10:00:00Z"},
"big": {"$numberLong": "9007199254740993"},
"price": {"$numberDecimal": "12.30"},
"plain": 42,
"nested": {"tags": ["a", "b"], "ok": true},
"bare_id": "507f1f77bcf86cd799439011"
})).unwrap();
assert!(matches!(doc.get("_id"), Some(Bson::ObjectId(_))), "{doc:?}");
assert!(matches!(doc.get("created"), Some(Bson::DateTime(_))), "{doc:?}");
assert_eq!(doc.get("big"), Some(&Bson::Int64(9007199254740993)));
assert!(matches!(doc.get("price"), Some(Bson::Decimal128(_))), "{doc:?}");
// 裸 hex 字符串不猜类型，保持字符串
assert_eq!(doc.get("bare_id"), Some(&Bson::String("507f1f77bcf86cd799439011".into())));
// 非对象/坏 $oid 报错
assert!(json_to_document(&json!([1, 2])).is_err());
assert!(json_to_document(&json!({"_id": {"$oid": "not-hex"}})).is_err());
}

#[tokio::test]
async fn import_documents_validation_and_conversion_errors() {
// 参数校验先于连接
assert!(MongoDriver.import_documents(&params(), "", "c", vec![]).await.is_err());
assert!(MongoDriver.import_documents(&params(), "db", " ", vec![]).await.is_err());
// 全部文档转换失败时不连服务器，逐条收集报告
let report = MongoDriver.import_documents(&params(), "db", "c", vec![
(1, json!({"_id": {"$oid": "bad"}})),
(2, json!([1, 2])),
]).await.unwrap();
assert_eq!(report.inserted, 0);
assert_eq!(report.failed, 2);
assert_eq!(report.errors[0].index, 1);
assert_eq!(report.errors[1].index, 2);
}

#[tokio::test]
async fn execute_is_unsupported() {
let err = MongoDriver
.execute(&params(), "SELECT 1")
.await
.unwrap_err();
assert!(matches!(err, DbError::Unsupported(_)), "{err}");
}


#[test]
fn extract_users_from_reply() {
let reply = doc! {
"users": [
{"user": "admin", "db": "admin", "roles": [{"role": "root", "db": "admin"}]},
{"user": "app", "db": "app", "roles": []},
],
"ok": 1.0,
};
let users = extract_users(&reply).unwrap();
assert_eq!(users.as_array().unwrap().len(), 2);
assert_eq!(users[0]["user"], "admin");
assert_eq!(users[0]["roles"][0]["role"], "root");
assert_eq!(users[1]["db"], "app");
// 空用户列表合法；缺 users 字段报错
assert_eq!(extract_users(&doc! {"users": [], "ok": 1.0}).unwrap(), json!([]));
assert!(extract_users(&doc! {"ok": 1.0}).is_err());
}

#[tokio::test]
async fn unreachable_server_status_users_indexes_err() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
extra: json!({"timeout_ms": 500}),
..Default::default()
};
assert!(MongoDriver.server_status(&p).await.is_err());
assert!(MongoDriver.list_users(&p).await.is_err());
assert!(MongoDriver.list_indexes(&p, "app", "users").await.is_err());
// 参数校验先于连接
assert!(MongoDriver.list_indexes(&p, "", "users").await.is_err());
assert!(MongoDriver.list_indexes(&p, "app", " ").await.is_err());
}

#[tokio::test]
async fn unreachable_server_returns_connection_error() {
let p = ConnectionParams {
host: Some("127.0.0.1".to_string()),
port: Some(1),
extra: json!({"timeout_ms": 500}),
..Default::default()
};
let err = MongoDriver.test_connection(&p).await.unwrap_err();
assert!(matches!(err, DbError::Connection(_)), "{err}");
}

#[test]
fn connection_string_variants() {
// 无用户：无 userinfo、无 authSource
let p = ConnectionParams { host: Some("127.0.0.1".into()), ..Default::default() };
assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://127.0.0.1:27017/");
// 有用户无密码
let p = ConnectionParams {
host: Some("127.0.0.1".into()),
username: Some("app".into()),
database: Some("appdb".into()),
..Default::default()
};
assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://app@127.0.0.1:27017/appdb");
// IPv6 + replicaSet/tls/authSource 组合
let p = ConnectionParams {
host: Some("::1".into()),
port: Some(27018),
username: Some("app".into()),
password: Some("x".into()),
extra: json!({ "auth_source": "admin db", "replica_set": "rs0", "tls": true }),
..Default::default()
};
assert_eq!(
build_connection_string(&p, true).unwrap(),
"mongodb://app:x@[::1]:27018/?authSource=admin%20db&replicaSet=rs0&tls=true"
);
// connection_string 别名同样优先；缺主机报错
let mut p = params();
p.extra = json!({ "connection_string": "mongodb://other:27017/db" });
assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://other:27017/db");
assert!(matches!(
build_connection_string(&ConnectionParams::default(), true),
Err(DbError::Connection(_))
));
// timeout 解析
assert_eq!(timeout_of(&params()), Duration::from_millis(10_000));
let mut p = params();
p.extra = json!({ "timeout_ms": 500 });
assert_eq!(timeout_of(&p), Duration::from_millis(500));
p.extra = json!({ "timeout_ms": 0 });
assert_eq!(timeout_of(&p), Duration::from_millis(10_000));
}

#[test]
fn bson_to_json_all_variants() {
use mongodb::bson::{Binary, Decimal128, JavaScriptCodeWithScope, Regex, Timestamp};
assert_eq!(bson_to_json(&Bson::Double(1.5)), json!(1.5));
assert_eq!(bson_to_json(&Bson::Symbol("sym".into())), json!("sym"));
assert_eq!(bson_to_json(&Bson::JavaScriptCode("x=1".into())), json!("x=1"));
assert_eq!(
bson_to_json(&Bson::JavaScriptCodeWithScope(JavaScriptCodeWithScope {
code: "y=2".into(),
scope: doc! { "y": 2 },
})),
json!("y=2")
);
assert_eq!(bson_to_json(&Bson::Int32(-7)), json!(-7));
assert_eq!(bson_to_json(&Bson::Undefined), Value::Null);
assert_eq!(
bson_to_json(&Bson::RegularExpression(Regex { pattern: "^a.*".into(), options: "i".into() })),
json!("/^a.*/i")
);
assert_eq!(
bson_to_json(&Bson::Timestamp(Timestamp { time: 1700000000, increment: 3 })),
json!({ "$timestamp": { "t": 1700000000u32, "i": 3u32 } })
);
assert_eq!(
bson_to_json(&Bson::Binary(Binary {
subtype: mongodb::bson::spec::BinarySubtype::Generic,
bytes: vec![0x00, 0xff, 0x10],
})),
json!("00ff10")
);
let dt = mongodb::bson::DateTime::from_millis(1_700_000_000_000);
assert_eq!(bson_to_json(&Bson::DateTime(dt)), json!("2023-11-14T22:13:20Z"));
let dec: Decimal128 = "123.45".parse().unwrap();
assert_eq!(bson_to_json(&Bson::Decimal128(dec)), json!("123.45"));
assert_eq!(bson_to_json(&Bson::MaxKey), json!("$maxKey"));
assert_eq!(bson_to_json(&Bson::MinKey), json!("$minKey"));
}

#[test]
fn documents_to_page_field_union() {
let page = documents_to_page(
vec![
doc! { "_id": 1, "name": "a" },
doc! { "_id": 2, "age": 30 },
doc! { "_id": 3, "name": "c", "age": 40 },
],
3,
);
assert_eq!(page.columns, ["_id", "name", "age"]);
assert_eq!(page.total, 3);
assert_eq!(page.rows[0], vec![json!(1), json!("a"), Value::Null]);
assert_eq!(page.rows[1], vec![json!(2), Value::Null, json!(30)]);
let empty = documents_to_page(vec![], 0);
assert!(empty.columns.is_empty() && empty.rows.is_empty() && empty.total == 0);
// users 字段不是数组同样报错
assert!(extract_users(&doc! { "users": "oops" }).is_err());
}

#[tokio::test]
async fn param_validation_before_connect() {
let p = params();
// filter 必须是 JSON 对象
for bad in [json!(42), json!("x"), json!([1, 2]), json!(true)] {
assert!(matches!(
MongoDriver.find_documents(&p, "app", "c", bad, 1, 10).await,
Err(DbError::Query(_))
));
}
// table_page 无数据库名
let mut p2 = params();
p2.database = None;
assert!(matches!(
MongoDriver.table_page(&p2, None, "c", 1, 10).await,
Err(DbError::Query(_))
));
assert!(matches!(
MongoDriver.table_page(&p2, Some(""), "c", 1, 10).await,
Err(DbError::Query(_))
));
// 缓存失效/清空对未缓存参数不报错
let p3 = ConnectionParams { asset_id: Some("lm-cov-never-cached".into()), ..Default::default() };
assert!(!evict_cached_connection(&p3));
clear_connection_cache();
}

/// 真 MongoDB 集成测试：需 `LM_MONGO_PW`（SSH 隧道 27018 -> Altare
/// MongoDB，用户 lmtest，认证库 admin）。无 env 时跳过（不失败）。
/// 文档写入用 mongodb 客户端直连（驱动本身无写 API，与联调程序一致）。
#[tokio::test]
async fn live_mongo_full_path() {
let Ok(password) = std::env::var("LM_MONGO_PW") else {
eprintln!("跳过 live_mongo_full_path：未设置 LM_MONGO_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-cov-mongo".into()),
host: Some("127.0.0.1".into()),
port: Some(27018),
username: Some("lmtest".into()),
password: Some(password.clone()),
database: Some("admin".into()),
..Default::default()
};
let d = MongoDriver;
d.test_connection(&p).await.unwrap();

let mut wrong = p.clone();
wrong.asset_id = None;
wrong.password = Some("lm-cov-wrong-password".into());
wrong.extra = json!({ "timeout_ms": 5000 });
assert!(d.test_connection(&wrong).await.is_err());

// 直连写入测试文档 + 索引
let uri = build_connection_string(&p, true).unwrap();
let client = Client::with_uri_str(&uri).await.unwrap();
let coll = client.database("lmtest").collection::<Document>("lm_cov_c");
let _ = coll.drop().await;
coll.insert_many(vec![
doc! { "_id": 1, "name": "alpha", "age": 30, "tags": ["a", "b"] },
doc! { "_id": 2, "name": "beta", "age": 40 },
doc! { "_id": 3, "name": "gamma", "extra": { "ok": true } },
])
.await
.unwrap();
coll.create_index(
mongodb::IndexModel::builder()
.keys(doc! { "name": 1 })
.options(mongodb::options::IndexOptions::builder().name("lm_cov_name_idx".to_string()).build())
.build(),
)
.await
.unwrap();

// 元数据：指定库只列该库；未指定列全部库（含 lmtest 及其集合）
let tree = d.metadata_tree(&p).await.unwrap();
assert_eq!(tree.len(), 1);
assert_eq!(tree[0].name, "admin");
let mut p_all = p.clone();
p_all.asset_id = Some("lm-cov-mongo-all".into());
p_all.database = None;
let tree = d.metadata_tree(&p_all).await.unwrap();
let lmtest = tree.iter().find(|n| n.name == "lmtest").expect("应含 lmtest 库");
assert!(lmtest.children.iter().any(|c| c.name == "lm_cov_c" && c.kind == "collection"));

// 分页与过滤查询
let page = d.table_page(&p, Some("lmtest"), "lm_cov_c", 1, 2).await.unwrap();
assert_eq!(page.total, 3);
assert_eq!(page.rows.len(), 2);
assert!(page.columns.contains(&"name".to_string()));
let page2 = d.table_page(&p, Some("lmtest"), "lm_cov_c", 2, 2).await.unwrap();
assert_eq!(page2.rows.len(), 1);
let found = d
.find_documents(&p, "lmtest", "lm_cov_c", json!({ "age": { "$gte": 35 } }), 1, 10)
.await
.unwrap();
assert_eq!(found.total, 1);
let name_idx = found.columns.iter().position(|c| c == "name").unwrap();
assert_eq!(found.rows[0][name_idx], json!("beta"));
let all = d.find_documents(&p, "lmtest", "lm_cov_c", Value::Null, 1, 10).await.unwrap();
assert_eq!(all.total, 3);

// 运维信息
let status = d.server_status(&p).await.unwrap();
assert!(status.get("version").is_some(), "{status}");
let users = d.list_users(&p).await.unwrap();
assert!(users.as_array().is_some_and(|a| !a.is_empty()), "{users}");
let indexes = d.list_indexes(&p, "lmtest", "lm_cov_c").await.unwrap();
let names: Vec<&str> = indexes
.as_array()
.unwrap()
.iter()
.filter_map(|i| i.get("name").and_then(Value::as_str))
.collect();
assert!(names.contains(&"_id_") && names.contains(&"lm_cov_name_idx"), "{names:?}");

// 缓存失效后重连
assert!(evict_cached_connection(&p));
assert!(!evict_cached_connection(&p));
d.test_connection(&p).await.unwrap();
clear_connection_cache();
d.test_connection(&p).await.unwrap();

let _ = coll.drop().await;
}
/// 真 Mongo 文档导入集成测试：JSON（含 $oid）+ CSV 转文档落库、
/// 重复 _id 逐条失败其余入库。需 LM_MONGO_PW（隧道 27018），无 env 跳过。
#[tokio::test]
async fn live_mongo_import_documents() {
let Ok(password) = std::env::var("LM_MONGO_PW") else {
eprintln!("跳过 live_mongo_import_documents：未设置 LM_MONGO_PW");
return;
};
let p = ConnectionParams {
asset_id: Some("lm-ddl-mongo".into()),
host: Some("127.0.0.1".into()),
port: Some(27018),
username: Some("lmtest".into()),
password: Some(password),
database: Some("admin".into()),
..Default::default()
};
let d = MongoDriver;
let uri = build_connection_string(&p, true).unwrap();
let client = Client::with_uri_str(&uri).await.unwrap();
let coll = client.database("lmtest").collection::<Document>("lm_import_c");
let _ = coll.drop().await;

let docs = lm_db::transfer::parse_json_documents(
r#"[{"_id":{"$oid":"507f1f77bcf86cd799439011"},"name":"甲","age":30},
{"_id":2,"name":"乙"},
{"_id":2,"name":"重复"}]"#).unwrap();
let report = d.import_documents(&p, "lmtest", "lm_import_c",
docs.into_iter().enumerate().map(|(i, doc)| (i + 1, doc)).collect()).await.unwrap();
assert_eq!(report.inserted, 2, "{report:?}");
assert_eq!(report.failed, 1, "{report:?}");
assert_eq!(report.errors[0].index, 3);

let (csv_docs, csv_errors) = lm_db::transfer::csv_to_documents(
"name,age\n丙,40\n丁,\n", true).unwrap();
assert!(csv_errors.is_empty());
let report = d.import_documents(&p, "lmtest", "lm_import_c", csv_docs).await.unwrap();
assert_eq!(report.inserted, 2, "{report:?}");

let page = d.table_page(&p, Some("lmtest"), "lm_import_c", 1, 10).await.unwrap();
assert_eq!(page.total, 4);
let id_idx = page.columns.iter().position(|c| c == "_id").unwrap();
assert!(page.rows.iter().any(|r| r[id_idx] == json!("507f1f77bcf86cd799439011")));
let _ = coll.drop().await;
}

}
