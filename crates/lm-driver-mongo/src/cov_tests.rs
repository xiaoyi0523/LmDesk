//! 覆盖率补强测试：连接串分支、mongosh 解析、OP_MSG mock 服务器全路径。

use super::mongosh::{is_write_method, parse_mongosh, parse_relaxed_json, split_mongosh, MongoshStmt};
use super::*;
use lm_db::DbSession as _;
use mongodb::bson::{doc, Bson, Document};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

fn base_params(extra: Value) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        extra,
        ..Default::default()
    }
}

#[test]
fn connection_string_branches() {
    // extra.uri / connection_string 原样；与 transport 组合拒绝
    let p = base_params(json!({"uri": "mongodb://h:1/db"}));
    assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://h:1/db");
    let p = base_params(json!({"connection_string": "mongodb://h:2/db"}));
    assert_eq!(build_connection_string(&p, false).unwrap(), "mongodb://h:2/db");
    let p = base_params(json!({
        "uri": "mongodb://h/db", "transport_resolved": true,
        "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}
    }));
    assert!(matches!(
        build_connection_string(&p, true),
        Err(DbError::Unsupported(_))
    ));
    // transport 未解析先被守卫拦
    let p = base_params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
    assert!(build_connection_string(&p, true).is_err());
    // 无 host
    let p = ConnectionParams::default();
    assert!(build_connection_string(&p, true).is_err());
    // SRV 模式：无端口
    let mut p = base_params(json!({"config": {"srvMode": true}}));
    p.host = Some("cluster.example.net".into());
    p.database = Some("app".into());
    assert_eq!(
        build_connection_string(&p, true).unwrap(),
        "mongodb+srv://cluster.example.net/app"
    );
    // SRV + transport 拒绝
    let p = base_params(json!({
        "transport_resolved": true,
        "config": {"srvMode": true, "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}
    }));
    assert!(matches!(
        build_connection_string(&p, true),
        Err(DbError::Unsupported(_))
    ));
    // SRV + 集群节点表冲突
    let p = base_params(json!({"config": {
        "srvMode": true,
        "clusterNodes": [{"host": "n1", "port": 27017}]
    }}));
    assert!(matches!(
        build_connection_string(&p, true),
        Err(DbError::Connection(_))
    ));
    // 集群节点表：字符串/数字端口、非法端口回默认、空 host 行过滤
    let p = base_params(json!({"config": {"clusterNodes": [
        {"host": "n1", "port": "27018"},
        {"host": "n2", "port": 27019},
        {"host": "n3", "port": 99999},
        {"host": "  ", "port": 27017},
        {"port": 27017}
    ]}}));
    assert_eq!(
        build_connection_string(&p, true).unwrap(),
        "mongodb://n1:27018,n2:27019,n3:27017/"
    );
    // 集群节点 + transport 拒绝
    let p = base_params(json!({
        "transport_resolved": true,
        "config": {
            "clusterNodes": [{"host": "n1"}],
            "proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": 1080
        }
    }));
    assert!(matches!(
        build_connection_string(&p, true),
        Err(DbError::Unsupported(_))
    ));
    // IPv6 方括号 / 已带方括号
    let mut p = base_params(json!({}));
    p.host = Some("::1".into());
    assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://[::1]:27017/");
    p.host = Some("[::1]".into());
    assert_eq!(build_connection_string(&p, true).unwrap(), "mongodb://[::1]:27017/");
    // 用户名无密码 / 密码打码与明文 / 空用户名
    let mut p = base_params(json!({}));
    p.username = Some("user name".into());
    assert_eq!(
        build_connection_string(&p, true).unwrap(),
        "mongodb://user%20name@127.0.0.1:27017/?authSource=admin"
    );
    p.password = Some("p@ss".into());
    p.database = Some("app db".into());
    assert_eq!(
        build_connection_string(&p, true).unwrap(),
        "mongodb://user%20name:p%40ss@127.0.0.1:27017/app%20db"
    );
    assert!(build_connection_string(&p, false).unwrap().contains(":******@"));
    p.username = Some(String::new());
    assert!(!build_connection_string(&p, true).unwrap().contains('@'));
    // 参数表白名单 + 生成项不覆盖
    let p = base_params(json!({"config": {
        "replicaSet": "rs-config",
        "readPreference": "secondary",
        "directConnection": true,
        "params": [
            {"name": "replicaSet", "value": "rs-table"},
            {"name": "authSource", "value": "authdb"},
            {"name": "appName", "value": "my app"}
        ]
    }}));
    let uri = build_connection_string(&p, true).unwrap();
    assert!(uri.contains("replicaSet=rs-table"), "{uri}");
    assert!(!uri.contains("rs-config"), "{uri}");
    assert!(uri.contains("authSource=authdb"), "{uri}");
    assert!(uri.contains("appName=my%20app"), "{uri}");
    assert!(uri.contains("readPreference=secondary"), "{uri}");
    assert!(uri.contains("directConnection=true"), "{uri}");
    // 未知参数报错
    let p = base_params(json!({"params": {"bogus": "1"}}));
    assert!(matches!(
        build_connection_string(&p, true),
        Err(DbError::Unsupported(_))
    ));
    // extra.auth_source / replica_set 生成项
    let p = base_params(json!({"auth_source": "ad", "replica_set": "rs1"}));
    let uri = build_connection_string(&p, true).unwrap();
    assert!(uri.contains("authSource=ad"), "{uri}");
    assert!(uri.contains("replicaSet=rs1"), "{uri}");
    // SSL 启用 → tls=true
    let p = base_params(json!({"config": {"sslEnabled": true}}));
    assert!(build_connection_string(&p, true).unwrap().contains("tls=true"));
    // cfg_str/cfg_bool/timeout_of/percent_encode
    let p = base_params(json!({"config": {"replicaSet": "  rs  ", "srvMode": true, "timeout": 3}}));
    assert_eq!(cfg_str(&p, "replicaSet").as_deref(), Some("rs"));
    assert_eq!(cfg_str(&p, "missing"), None);
    assert!(cfg_bool(&p, "srvMode"));
    assert!(!cfg_bool(&p, "missing"));
    assert_eq!(timeout_of(&p), Duration::from_secs(3));
    assert_eq!(percent_encode("Az09-_.~"), "Az09-_.~");
    assert_eq!(percent_encode("a/b"), "a%2Fb");
}

#[test]
fn convert_and_import_pure_branches() {
    // documents_to_page 空
    let page = documents_to_page(vec![], 0);
    assert!(page.columns.is_empty() && page.rows.is_empty());
    // json_to_document 非对象 / 坏 Extended JSON
    assert!(json_to_document(&json!([1, 2])).is_err());
    assert!(json_to_document(&json!("str")).is_err());
    assert!(json_to_document(&json!({"$oid": "not-hex"})).is_err());
    let doc = json_to_document(&json!({
        "_id": {"$oid": "507f1f77bcf86cd799439011"},
        "n": {"$numberLong": "42"},
        "d": {"$date": "2024-01-01T00:00:00Z"}
    }))
    .unwrap();
    assert!(matches!(doc.get("_id"), Some(Bson::ObjectId(_))));
    assert_eq!(doc.get_i64("n").unwrap(), 42);
    // extract_users 缺 users
    assert!(extract_users(&doc! {"ok": 1}).is_err());
    assert!(extract_users(&doc! {"users": "nope"}).is_err());
    // bson_to_json DbPointer / Decimal128 / Timestamp
    let ptr: mongodb::bson::DbPointer = serde_json::from_value(json!({
        "$dbPointer": {"$ref": "db.coll", "$id": {"$oid": "507f1f77bcf86cd799439011"}}
    }))
    .unwrap();
    assert!(bson_to_json(&Bson::DbPointer(ptr))
        .as_str()
        .unwrap()
        .contains("db.coll"));
}

#[tokio::test]
async fn import_validation_branches() {
    let driver = MongoDriver;
    let p = base_params(json!({}));
    assert!(driver
        .import_documents(&p, "", "coll", vec![])
        .await
        .is_err());
    assert!(driver
        .import_documents(&p, "db", " ", vec![])
        .await
        .is_err());
    // 全部转换失败：不连库直接返回报告
    let report = driver
        .import_documents(
            &p,
            "db",
            "coll",
            vec![(1, json!([1])), (2, json!("x"))],
        )
        .await
        .unwrap();
    assert_eq!(report.inserted, 0);
    assert_eq!(report.failed, 2);
    assert_eq!(report.errors[0].index, 1);
    // 空 docs
    let report = driver.import_documents(&p, "db", "coll", vec![]).await.unwrap();
    assert_eq!(report.inserted, 0);
}

#[tokio::test]
async fn connect_error_branches() {
    // encoding 非法
    let p = base_params(json!({"config": {"encoding": "不存在的编码xyz"}}));
    assert!(connect(&p).await.is_err());
    // 连接串解析失败
    let p = base_params(json!({"uri": "mongodb://[invalid"}));
    assert!(matches!(connect(&p).await, Err(DbError::Connection(_))));
    // TLS cert != key → Unsupported（文件需存在过 check_cert_files）
    let cert = temp_file("mongo-cert.pem", "cert");
    let key = temp_file("mongo-key.pem", "key");
    let p = base_params(json!({"config": {
        "sslEnabled": true, "sslCert": cert, "sslKey": key
    }}));
    assert!(matches!(connect(&p).await, Err(DbError::Unsupported(_))));
    // TLS VerifyFull + transport 已解析 → Unsupported
    let p = base_params(json!({
        "transport_resolved": true,
        "config": {
            "sslEnabled": true, "sslMode": "VerifyFull",
            "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080
        }
    }));
    assert!(matches!(connect(&p).await, Err(DbError::Unsupported(_))));
    // TLS 证书文件不存在
    let p = base_params(json!({"config": {
        "sslEnabled": true, "sslCa": "/nonexistent/ca.pem"
    }}));
    assert!(matches!(connect(&p).await, Err(DbError::Connection(_))));
}

fn temp_file(name: &str, content: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "lmdesk-cov-mongo-{}-{name}",
        std::process::id()
    ));
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn mongosh_parse_branches() {
    // split_mongosh: 字符串内分号、括号深度、转义、空
    assert_eq!(split_mongosh("").len(), 0);
    assert_eq!(split_mongosh(" ; ; ").len(), 0);
    assert_eq!(
        split_mongosh("db.a.find({x: \";\"}); db.b.find({y: 'a\\';b'})").len(),
        2
    );
    assert_eq!(split_mongosh("db.a.find({x: [1;2]})").len(), 1);
    // parse_relaxed_json: 空、标准、宽松、坏
    assert_eq!(parse_relaxed_json("  ").unwrap(), Value::Null);
    assert_eq!(parse_relaxed_json("{\"a\":1}").unwrap(), json!({"a": 1}));
    assert_eq!(
        parse_relaxed_json("{a: 'x', $gt: 2, nested: {b: \"y\"}}").unwrap(),
        json!({"a": "x", "$gt": 2, "nested": {"b": "y"}})
    );
    assert_eq!(
        parse_relaxed_json("{d: ISODate(\"2024-01-01T00:00:00Z\")}").unwrap(),
        json!({"d": {"$date": "2024-01-01T00:00:00Z"}})
    );
    assert_eq!(
        parse_relaxed_json("{_id: ObjectId('507f1f77bcf86cd799439011')}").unwrap(),
        json!({"_id": {"$oid": "507f1f77bcf86cd799439011"}})
    );
    assert!(parse_relaxed_json("{a: }").is_err());
    // 单引号内双引号与转义
    assert_eq!(
        parse_relaxed_json("{a: 'say \"hi\"'}").unwrap(),
        json!({"a": "say \"hi\""})
    );
    // parse_mongosh 各形状
    assert_eq!(
        parse_mongosh("use \"app\"").unwrap(),
        MongoshStmt::UseDb("app".into())
    );
    assert!(parse_mongosh("use ").is_err());
    assert!(matches!(
        parse_mongosh("SELECT 1"),
        Err(DbError::Unsupported(_))
    ));
    assert!(matches!(
        parse_mongosh("db.runCommand({ping: 1})").unwrap(),
        MongoshStmt::RunCommand(_)
    ));
    assert!(matches!(
        parse_mongosh("db.runCommand()").unwrap(),
        MongoshStmt::RunCommand(Value::Null)
    ));
    assert!(matches!(
        parse_mongosh("db.createCollection(\"c\", {capped: true})").unwrap(),
        MongoshStmt::CreateCollection { .. }
    ));
    assert!(parse_mongosh("db.createCollection()").is_err());
    assert_eq!(
        parse_mongosh("db.getCollectionNames()").unwrap(),
        MongoshStmt::GetCollectionNames
    );
    assert!(matches!(
        parse_mongosh("db.getCollection(\"users\").find({})").unwrap(),
        MongoshStmt::Collection { .. }
    ));
    assert!(parse_mongosh("db.getCollection().find({})").is_err());
    assert!(parse_mongosh("db.users").is_err());
    assert!(parse_mongosh("db..find({})").is_err());
    assert!(parse_mongosh("db.users.find").is_err());
    assert!(parse_mongosh("db.users.find({}).sort").is_err());
    assert!(parse_mongosh("db.users.find({").is_err());
    assert!(parse_mongosh("db.runCommand").is_err());
    // is_write_method
    for m in [
        "insertOne", "insertMany", "updateOne", "updateMany", "replaceOne",
        "deleteOne", "deleteMany", "bulkWrite", "createIndex", "dropIndex",
        "drop", "renameCollection",
    ] {
        assert!(is_write_method(m), "{m}");
    }
    for m in ["find", "aggregate", "countDocuments", "distinct", "explain"] {
        assert!(!is_write_method(m), "{m}");
    }
}

// ---------------------------------------------------------------------------
// MongoDB OP_MSG mock 服务器
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MockCfg {
    sessions_supported: bool,
    commands: Mutex<Vec<String>>,
}

struct MockServer {
    port: u16,
    cfg: Arc<MockCfg>,
}

fn bson_bytes(doc: &Document) -> Vec<u8> {
    let mut out = Vec::new();
    doc.to_writer(&mut out).unwrap();
    out
}

fn read_bson(buf: &[u8], pos: &mut usize) -> Option<Document> {
    if buf.len() < *pos + 4 {
        return None;
    }
    let len = i32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
    if len < 5 || buf.len() < *pos + len as usize {
        return None;
    }
    let slice = &buf[*pos..*pos + len as usize];
    *pos += len as usize;
    Document::from_reader(&mut &slice[..]).ok()
}

fn users_docs() -> Vec<Document> {
    (1..=5)
        .map(|i| {
            doc! {
                "_id": i,
                "name": format!("user{i}"),
                "age": 20 + i,
                "score": 1.5f64,
                "active": i % 2 == 0,
            }
        })
        .collect()
}

fn sample_docs() -> Vec<Document> {
    vec![
        doc! {
            "_id": mongodb::bson::oid::ObjectId::new(),
            "name": "alice",
            "age": 30i32,
            "big": 9_000_000_000i64,
            "score": 2.5f64,
            "active": true,
            "created": mongodb::bson::DateTime::now(),
            "tags": ["a", "b"],
            "profile": {"city": "武汉"},
            "misc": Bson::Null,
            "blob": Bson::Binary(mongodb::bson::Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![1, 2] }),
        },
        doc! { "_id": 2, "name": "bob", "age": "thirty" },
    ]
}

fn cursor_reply(ns: &str, batch: Vec<Document>, id: i64, first: bool) -> Document {
    let batch_key = if first { "firstBatch" } else { "nextBatch" };
    doc! {
        "cursor": {
            "id": id,
            "ns": ns,
            batch_key: batch.into_iter().map(Bson::Document).collect::<Vec<_>>(),
        },
        "ok": 1.0,
    }
}

fn error_reply(code: i32, msg: &str) -> Document {
    doc! { "ok": 0.0, "errmsg": msg, "code": code, "codeName": "MockError" }
}

fn dispatch(cfg: &MockCfg, cmd: &Document, sections: &[(String, Vec<Document>)]) -> Document {
    let name = cmd.keys().next().cloned().unwrap_or_default();
    let db = cmd.get_str("$db").unwrap_or("admin").to_string();
    cfg.commands
        .lock()
        .unwrap()
        .push(format!("{db}.{name}"));
    let section_docs = |ident: &str| -> Vec<Document> {
        sections
            .iter()
            .find(|(id, _)| id == ident)
            .map(|(_, docs)| docs.clone())
            .unwrap_or_default()
    };
    match name.as_str() {
        "hello" | "isMaster" | "ismaster" => {
            let mut reply = doc! {
                "isWritablePrimary": true,
                "helloOk": true,
                "maxBsonObjectSize": 16777216i32,
                "maxMessageSizeBytes": 48000000i32,
                "maxWriteBatchSize": 100000i32,
                "localTime": mongodb::bson::DateTime::now(),
                "connectionId": 1i32,
                "minWireVersion": 0i32,
                "maxWireVersion": 21i32,
                "readOnly": false,
                "ok": 1.0,
            };
            if cfg.sessions_supported {
                reply.insert("logicalSessionTimeoutMinutes", 30i32);
            }
            reply
        }
        "ping" | "endSessions" | "killCursors" | "commitTransaction"
        | "abortTransaction" | "dropIndexes" | "collMod" => doc! { "ok": 1.0 },
        "listDatabases" => doc! {
            "databases": [
                {"name": "app", "sizeOnDisk": 1024i64, "empty": false},
                {"name": "admin", "sizeOnDisk": 1024i64, "empty": false},
                {"name": "errdb", "sizeOnDisk": 0i64, "empty": true},
            ],
            "totalSize": 2048i64,
            "ok": 1.0,
        },
        "listCollections" => {
            if db == "errdb" {
                return error_reply(13, "not authorized on errdb");
            }
            let filter_name = cmd
                .get_document("filter")
                .ok()
                .and_then(|f| f.get_str("name").ok())
                .map(str::to_string);
            let batch: Vec<Document> = match filter_name.as_deref() {
                Some("users") => vec![doc! {
                    "name": "users", "type": "collection",
                    "options": {
                        "validator": {"$jsonSchema": {"bsonType": "object"}},
                        "validationLevel": "moderate",
                        "validationAction": "warn",
                    },
                }],
                Some("orders") => vec![doc! { "name": "orders", "type": "collection" }],
                Some(_) => vec![],
                None => vec![
                    doc! { "name": "users", "type": "collection" },
                    doc! { "name": "orders", "type": "collection" },
                    doc! { "name": "view1", "type": "view" },
                ],
            };
            cursor_reply(&format!("{db}.$cmd.listCollections"), batch, 0, true)
        }
        "listIndexes" => {
            let coll = cmd.get_str("listIndexes").unwrap_or_default();
            match coll {
                "missingcoll" => error_reply(26, "ns does not exist"),
                "errcoll" => error_reply(13, "not authorized"),
                "cursorerr" => cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![doc! { "v": 2, "key": {"_id": 1}, "name": "_id_" }],
                    999,
                    true,
                ),
                _ => cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![
                        doc! { "v": 2, "key": {"_id": 1}, "name": "_id_" },
                        doc! {
                            "v": 2, "key": {"name": 1}, "name": "name_1",
                            "unique": true, "sparse": true, "expireAfterSeconds": 3600i64,
                        },
                    ],
                    0,
                    true,
                ),
            }
        }
        "find" => {
            let coll = cmd.get_str("find").unwrap_or_default().to_string();
            let filter = cmd.get_document("filter").cloned().unwrap_or_default();
            if filter.contains_key("__error") {
                return error_reply(2, "bad filter __error");
            }
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let skip = cmd.get_i64("skip").unwrap_or(0).max(0) as usize;
            let limit = cmd.get_i64("limit").unwrap_or(0);
            let all = users_docs();
            if coll == "bigcoll" {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    all[..2].to_vec(),
                    777,
                    true,
                );
            }
            if coll == "cursorerr" {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    all[..1].to_vec(),
                    888,
                    true,
                );
            }
            let sliced: Vec<Document> = all
                .into_iter()
                .skip(skip)
                .take(if limit > 0 {
                    limit as usize
                } else if limit < 0 {
                    1
                } else {
                    usize::MAX
                })
                .collect();
            cursor_reply(&format!("{db}.{coll}"), sliced, 0, true)
        }
        "getMore" => {
            let id = cmd.get_i64("getMore").unwrap_or(0);
            let coll = cmd.get_str("collection").unwrap_or_default();
            match id {
                777 => cursor_reply(
                    &format!("{db}.{coll}"),
                    users_docs()[2..4].to_vec(),
                    0,
                    false,
                ),
                888 => error_reply(13, "cursor died"),
                999 => error_reply(26, "ns does not exist"),
                _ => cursor_reply(&format!("{db}.{coll}"), vec![], 0, false),
            }
        }
        "aggregate" => {
            let coll = cmd.get_str("aggregate").unwrap_or_default().to_string();
            let pipeline: Vec<Document> = cmd
                .get_array("pipeline")
                .map(|arr| {
                    arr.iter()
                        .filter_map(|b| b.as_document().cloned())
                        .collect()
                })
                .unwrap_or_default();
            let has = |key: &str| pipeline.iter().any(|stage| stage.contains_key(key));
            if pipeline
                .iter()
                .any(|s| s.to_string().contains("__error"))
            {
                return error_reply(2, "bad pipeline __error");
            }
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            if has("$sample") {
                return cursor_reply(&format!("{db}.{coll}"), sample_docs(), 0, true);
            }
            if has("$group") || has("$count") {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![doc! { "_id": 1, "n": 5i64 }],
                    0,
                    true,
                );
            }
            if pipeline.iter().any(|s| s.to_string().contains("__many")) {
                let docs: Vec<Document> = (0..1005).map(|i| doc! { "_id": i }).collect();
                return cursor_reply(&format!("{db}.{coll}"), docs, 0, true);
            }
            cursor_reply(
                &format!("{db}.{coll}"),
                vec![
                    doc! { "_id": "a", "total": 3 },
                    doc! { "_id": "b", "total": 4 },
                ],
                0,
                true,
            )
        }
        "count" => doc! { "n": 5, "ok": 1.0 },
        "distinct" => {
            if cmd.get_str("key").unwrap_or_default() == "__error" {
                error_reply(2, "bad distinct")
            } else {
                doc! { "values": ["a", "b", 1], "ok": 1.0 }
            }
        }
        "insert" => {
            let coll = cmd.get_str("insert").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let docs = section_docs("documents");
            let mut write_errors = Vec::new();
            for (i, d) in docs.iter().enumerate() {
                if d.get_str("_id").unwrap_or_default() == "dup" {
                    write_errors.push(doc! {
                        "index": i as i32, "code": 11000,
                        "errmsg": "E11000 duplicate key",
                    });
                }
            }
            let n = docs.len() - write_errors.len();
            let mut reply = doc! { "n": n as i32, "ok": 1.0 };
            if !write_errors.is_empty() {
                reply.insert(
                    "writeErrors",
                    write_errors.into_iter().map(Bson::Document).collect::<Vec<_>>(),
                );
            }
            reply
        }
        "update" => {
            let coll = cmd.get_str("update").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let updates = section_docs("updates");
            let upsert = updates
                .first()
                .and_then(|u| u.get_bool("upsert").ok())
                .unwrap_or(false);
            let mut reply = doc! { "n": 2, "nModified": 1, "ok": 1.0 };
            if upsert {
                reply.insert(
                    "upserted",
                    vec![Bson::Document(doc! { "index": 0, "_id": "up1" })],
                );
            }
            reply
        }
        "delete" => {
            let coll = cmd.get_str("delete").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            doc! { "n": 2, "ok": 1.0 }
        }
        "create" => {
            if cmd.get_str("create").unwrap_or_default() == "existing" {
                error_reply(48, "collection already exists")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "drop" => {
            if cmd.get_str("drop").unwrap_or_default() == "missingcoll" {
                error_reply(26, "ns not found")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "renameCollection" => {
            if cmd.get_str("to").unwrap_or_default().contains("existing") {
                error_reply(48, "target exists")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "createIndexes" => doc! {
            "createdCollectionAutomatically": false,
            "numIndexesBefore": 1,
            "numIndexesAfter": 2,
            "ok": 1.0,
        },
        "serverStatus" => doc! {
            "host": "mock-host", "version": "7.0.0", "uptime": 123i64, "ok": 1.0,
        },
        "usersInfo" => doc! {
            "users": [{"user": "alice", "db": "admin", "roles": []}],
            "ok": 1.0,
        },
        "collStats" => {
            let coll = cmd.get_str("collStats").unwrap_or_default();
            match coll {
                "view1" => error_reply(166, "view has no collStats"),
                "users" => doc! {
                    "count": 5i64, "size": 100i32, "storageSize": 4096i64,
                    "nindexes": 2i32, "ok": 1.0,
                },
                _ => doc! {
                    "count": 3i64, "size": 50i64, "storageSize": 2048i64,
                    "totalIndexSize": 1024i64, "nindexes": 1i64, "ok": 1.0,
                },
            }
        }
        "currentOp" => {
            let comment = cmd
                .get_str("command.comment")
                .unwrap_or_default()
                .to_string();
            if comment.contains("badreply") {
                doc! { "ok": 1.0 }
            } else if comment.contains("empty") {
                doc! { "inprog": [], "ok": 1.0 }
            } else if comment.contains("killfail") {
                doc! { "inprog": [{"opid": 999}], "ok": 1.0 }
            } else {
                doc! {
                    "inprog": [{"opid": 42}, {"no_opid": true}, {"opid": "str"}],
                    "ok": 1.0,
                }
            }
        }
        "killOp" => {
            if cmd.get_i32("op").unwrap_or(0) == 999 {
                error_reply(2, "killOp failed")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "explain" => doc! {
            "queryPlanner": {"winningPlan": {"stage": "COLLSCAN"}},
            "ok": 1.0,
        },
        _ => error_reply(59, &format!("no such command: {name}")),
    }
}

fn handle_conn(mut stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    let mut next_id = 1000i32;
    loop {
        let mut header = [0u8; 16];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let request_id = i32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let op_code = i32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if len < 16 || len > 48_000_000 {
            return;
        }
        let mut body = vec![0u8; len - 16];
        if !body.is_empty() && stream.read_exact(&mut body).is_err() {
            return;
        }
        next_id += 1;
        let response: Vec<u8> = match op_code {
            2013 => {
                // OP_MSG
                let mut pos = 4usize; // flagBits
                let mut cmd = Document::new();
                let mut sections: Vec<(String, Vec<Document>)> = Vec::new();
                while pos < body.len() {
                    let kind = body[pos];
                    pos += 1;
                    match kind {
                        0 => {
                            if let Some(doc) = read_bson(&body, &mut pos) {
                                cmd = doc;
                            } else {
                                break;
                            }
                        }
                        1 => {
                            if body.len() < pos + 4 {
                                break;
                            }
                            let size = i32::from_le_bytes([
                                body[pos],
                                body[pos + 1],
                                body[pos + 2],
                                body[pos + 3],
                            ]) as usize;
                            let end = (pos + size).min(body.len());
                            let mut p = pos + 4;
                            let mut ident = String::new();
                            while p < end && body[p] != 0 {
                                ident.push(body[p] as char);
                                p += 1;
                            }
                            p += 1;
                            let mut docs = Vec::new();
                            while p < end {
                                match read_bson(&body, &mut p) {
                                    Some(doc) => docs.push(doc),
                                    None => break,
                                }
                            }
                            sections.push((ident, docs));
                            pos = end;
                        }
                        _ => break,
                    }
                }
                let reply = dispatch(&cfg, &cmd, &sections);
                let mut payload = Vec::new();
                payload.extend_from_slice(&0u32.to_le_bytes()); // flagBits
                payload.push(0u8); // section kind 0
                payload.extend_from_slice(&bson_bytes(&reply));
                let mut out = Vec::new();
                out.extend_from_slice(&((16 + payload.len()) as i32).to_le_bytes());
                out.extend_from_slice(&next_id.to_le_bytes());
                out.extend_from_slice(&request_id.to_le_bytes());
                out.extend_from_slice(&2013i32.to_le_bytes());
                out.extend_from_slice(&payload);
                out
            }
            2004 => {
                // OP_QUERY（旧式握手兜底）
                let mut pos = 4usize; // flags
                while pos < body.len() && body[pos] != 0 {
                    pos += 1;
                }
                pos += 1 + 8; // cstring + skip/return
                let cmd = read_bson(&body, &mut pos).unwrap_or_default();
                let reply = dispatch(&cfg, &cmd, &[]);
                let reply_bytes = bson_bytes(&reply);
                let mut payload = Vec::new();
                payload.extend_from_slice(&0i32.to_le_bytes()); // responseFlags
                payload.extend_from_slice(&0i64.to_le_bytes()); // cursorId
                payload.extend_from_slice(&0i32.to_le_bytes()); // startingFrom
                payload.extend_from_slice(&1i32.to_le_bytes()); // numberReturned
                payload.extend_from_slice(&reply_bytes);
                let mut out = Vec::new();
                out.extend_from_slice(&((16 + payload.len()) as i32).to_le_bytes());
                out.extend_from_slice(&next_id.to_le_bytes());
                out.extend_from_slice(&request_id.to_le_bytes());
                out.extend_from_slice(&1i32.to_le_bytes()); // OP_REPLY
                out.extend_from_slice(&payload);
                out
            }
            _ => return,
        };
        if stream.write_all(&response).is_err() {
            return;
        }
    }
}

fn spawn_mock(sessions_supported: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        sessions_supported,
        commands: Mutex::new(Vec::new()),
    });
    let cfg2 = cfg.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(s) => {
                    let cfg = cfg2.clone();
                    std::thread::spawn(move || handle_conn(s, cfg));
                }
                Err(_) => break,
            }
        }
    });
    MockServer { port, cfg }
}

fn mock_params(server: &MockServer, asset: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(asset.into()),
        host: Some("127.0.0.1".into()),
        port: Some(server.port),
        database: Some("app".into()),
        extra: json!({"config": {"directConnection": true}}),
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_driver_full_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-1");
    let driver = MongoDriver;
    driver.test_connection(&p).await.unwrap();
    driver.test_connection(&p).await.unwrap(); // 缓存命中

    let tree = driver.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "app");
    assert_eq!(tree[0].children.len(), 3);
    // 未指定 database：列全部库，errdb 子节点留空
    let mut all = mock_params(&server, "cov-mongo-all");
    all.database = None;
    let tree = driver.metadata_tree(&all).await.unwrap();
    assert_eq!(tree.len(), 3);
    let errdb = tree.iter().find(|n| n.name == "errdb").unwrap();
    assert!(errdb.children.is_empty());
    let dbs = driver.list_databases(&all).await.unwrap();
    assert_eq!(dbs.len(), 3);
    assert!(dbs[0].has_children);
    let dbs = driver.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 1);

    let tables = driver.list_tables(&p, Some("app"), None).await.unwrap();
    assert_eq!(tables.len(), 3);
    assert_eq!(driver.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_db = mock_params(&server, "cov-mongo-nodb");
    no_db.database = None;
    assert!(driver.list_tables(&no_db, None, None).await.is_err());
    assert!(driver.list_tables(&p, Some("errdb"), None).await.is_err());

    let cols = driver.list_columns(&p, Some("app"), None, "users").await.unwrap();
    let names: Vec<&str> = cols.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"name") && names.contains(&"blob"));
    let name_col = cols.iter().find(|n| n.name == "name").unwrap();
    assert_eq!(name_col.comment.as_deref(), Some("string · 2/2"));
    let age_col = cols.iter().find(|n| n.name == "age").unwrap();
    assert_eq!(age_col.comment.as_deref(), Some("int|string · 2/2"));
    assert!(driver.list_columns(&no_db, None, None, "users").await.is_err());

    // table_page / find_documents
    let page = driver.table_page(&p, Some("app"), "users", 1, 2).await.unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.total, 5);
    let page = driver.table_page(&p, None, "users", 3, 2).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(driver.table_page(&no_db, None, "users", 1, 2).await.is_err());
    let page = driver
        .find_documents(&p, "app", "users", json!({"age": {"$gt": 20}}), 1, 10)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 5);
    assert!(driver
        .find_documents(&p, "app", "users", json!([1]), 1, 10)
        .await
        .is_err());
    assert!(driver
        .find_documents(&p, "app", "users", json!({"__error": 1}), 1, 10)
        .await
        .is_err());
    // cursor getMore 续读
    let page = driver
        .find_documents(&p, "app", "bigcoll", Value::Null, 1, 10)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 4);
    // getMore 错误
    assert!(driver
        .find_documents(&p, "app", "cursorerr", Value::Null, 1, 10)
        .await
        .is_err());

    // query_documents sort/limit clamp
    let page = driver
        .query_documents(&p, "app", "users", json!({}), Some(json!({"age": -1})), 3)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 3);
    let page = driver
        .query_documents(&p, "app", "users", Value::Null, Some(Value::Null), 0)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(driver
        .query_documents(&p, "app", "users", json!([1]), None, 5)
        .await
        .is_err());
    assert!(driver
        .query_documents(&p, "app", "users", json!({}), Some(json!([1])), 5)
        .await
        .is_err());

    // aggregate_documents
    let page = driver
        .aggregate_documents(&p, "app", "users", json!([{"$group": {"_id": "$active"}}]))
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    let page = driver
        .aggregate_documents(&p, "app", "users", json!([{"$match": {"__many": 1}}]))
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1000);
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!({"$match": {}}))
        .await
        .is_err());
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!([1]))
        .await
        .is_err());
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!([{"$match": {"__error": 1}}]))
        .await
        .is_err());

    // server_status / list_users
    let status = driver.server_status(&p).await.unwrap();
    assert_eq!(status["version"], json!("7.0.0"));
    let users = driver.list_users(&p).await.unwrap();
    assert_eq!(users[0]["user"], json!("alice"));

    // list_indexes 全分支
    let indexes = driver.list_indexes(&p, "app", "users").await.unwrap();
    assert_eq!(indexes.as_array().unwrap().len(), 2);
    let empty = driver.list_indexes(&p, "app", "missingcoll").await.unwrap();
    assert_eq!(empty, json!([]));
    let empty = driver.list_indexes(&p, "app", "cursorerr").await.unwrap();
    assert_eq!(empty, json!([]));
    assert!(driver.list_indexes(&p, "app", "errcoll").await.is_err());
    assert!(driver.list_indexes(&p, "", "users").await.is_err());
    assert!(driver.list_indexes(&p, "app", "").await.is_err());

    // collection_stats（视图 error 项）
    let stats = driver.collection_stats(&p, "app").await.unwrap();
    let arr = stats.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    let users_stat = arr.iter().find(|s| s["name"] == "users").unwrap();
    assert_eq!(users_stat["count"], json!(5));
    assert_eq!(users_stat["size"], json!(100));
    assert_eq!(users_stat["total_index_size"], Value::Null);
    let view_stat = arr.iter().find(|s| s["name"] == "view1").unwrap();
    assert!(view_stat["error"].is_string());
    assert!(driver.collection_stats(&p, "").await.is_err());
    assert!(driver.collection_stats(&p, "errdb").await.is_err());

    // get_validator / set_validator
    let v = driver.get_validator(&p, "app", "users").await.unwrap();
    assert_eq!(v["validation_level"], json!("moderate"));
    assert_eq!(v["validation_action"], json!("warn"));
    assert!(v["validator"].is_object());
    let v = driver.get_validator(&p, "app", "orders").await.unwrap();
    assert_eq!(v["validation_level"], json!("strict"));
    assert_eq!(v["validator"], Value::Null);
    assert!(driver.get_validator(&p, "app", "missing").await.is_err());
    assert!(driver.get_validator(&p, "", "users").await.is_err());
    driver
        .set_validator(&p, "app", "users", json!({"$jsonSchema": {}}), "strict", "error")
        .await
        .unwrap();
    assert!(driver
        .set_validator(&p, "app", "users", json!({}), "bogus", "error")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "app", "users", json!({}), "strict", "bogus")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "app", "users", json!([1]), "strict", "error")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "", "users", json!({}), "strict", "error")
        .await
        .is_err());

    // create/drop/rename collection
    driver.create_collection(&p, "app", "newcoll").await.unwrap();
    assert!(driver.create_collection(&p, "app", "existing").await.is_err());
    assert!(driver.create_collection(&p, "", "x").await.is_err());
    driver.drop_collection(&p, "app", "users").await.unwrap();
    let _ = driver.drop_collection(&p, "app", "missingcoll").await;
    assert!(driver.drop_collection(&p, "app", "").await.is_err());
    driver
        .rename_collection(&p, "app", "users", "users2")
        .await
        .unwrap();
    assert!(driver
        .rename_collection(&p, "app", "users", "existing")
        .await
        .is_err());
    assert!(driver
        .rename_collection(&p, "app", "users", "users")
        .await
        .is_err());
    assert!(driver.rename_collection(&p, "app", "users", "").await.is_err());

    // search_objects
    let hits = driver.search_objects(&p, "user", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "users" && h.kind == "collection"));
    let hits = driver.search_objects(&all, "app", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "app" && h.kind == "database"));
    let hits = driver.search_objects(&all, "err", 1).await.unwrap();
    assert!(hits.len() <= 1);
    assert!(driver.search_objects(&p, "  ", 10).await.is_err());

    // import_documents 落库：成功 + dup writeErrors + errcoll 整批失败
    let report = driver
        .import_documents(
            &p,
            "app",
            "users",
            vec![
                (1, json!({"_id": 101, "name": "x"})),
                (2, json!({"_id": "dup"})),
                (3, json!([1])),
            ],
        )
        .await
        .unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(report.failed, 2);
    let report = driver
        .import_documents(&p, "app", "errcoll", vec![(1, json!({"_id": 1}))])
        .await
        .unwrap();
    assert_eq!(report.inserted, 0);
    assert_eq!(report.failed, 1);

    // evict/clear
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
async fn mock_mongosh_full_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-shell");
    let driver = MongoDriver;
    let run = |sql: &'static str| {
        let p = p.clone();
        async move { driver.execute(&p, sql).await }
    };
    // find + projection + chain
    let r = run("db.users.find({age: {$gt: 20}}, {name: 1}).sort({age: -1}).skip(1).batchSize(2).limit(3)")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 3);
    let r = run("db.users.findOne({name: 'user1'})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.find({}).bogusChain(1)").await.is_err());
    assert!(run("db.users.find({}).limit('x')").await.is_err());
    assert!(run("db.users.find({}).skip(-1)").await.is_err());
    assert!(run("db.users.find({}).batchSize('x')").await.is_err());
    assert!(run("db.errcoll.find({})").await.is_err());
    // execute_limited 截断
    let r = driver
        .execute_limited(&p, "db.users.find({})", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    assert_eq!(r[0].row_limit, Some(2));
    let r = driver
        .execute_limited(&p, "db.users.aggregate([{$match: {}}])", 1)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(r[0].truncated);
    // aggregate
    let r = run("db.users.aggregate([{$group: {_id: '$active', total: {$sum: 1}}}])")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.aggregate({})").await.is_err());
    assert!(run("db.errcoll.aggregate([])").await.is_err());
    // insert/update/delete
    let r = run("db.users.insertOne({_id: 201, name: 'new'})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.insertMany([{_id: 202}, {_id: 203}])").await.unwrap();
    assert_eq!(r[0].affected, 1); // value_result 单行
    assert!(run("db.users.insertMany({})").await.is_err());
    assert!(run("db.errcoll.insertOne({_id: 1})").await.is_err());
    let r = run("db.users.updateOne({_id: 1}, {$set: {name: 'x'}})").await.unwrap();
    assert_eq!(r[0].affected, 1);
    let r = run("db.users.updateMany({}, {$set: {a: 1}}, {upsert: true})")
        .await
        .unwrap();
    assert_eq!(r[0].affected, 1);
    let r = run("db.users.replaceOne({_id: 1}, {name: 'y'}, {upsert: true})")
        .await
        .unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(run("db.errcoll.updateOne({}, {})").await.is_err());
    let r = run("db.users.deleteOne({_id: 1})").await.unwrap();
    assert_eq!(r[0].affected, 2);
    let r = run("db.users.deleteMany({})").await.unwrap();
    assert_eq!(r[0].affected, 2);
    assert!(run("db.errcoll.deleteOne({})").await.is_err());
    // bulkWrite 全形状 + 形状错误 + 单项失败
    let r = run(
        "db.users.bulkWrite([{insertOne: {document: {_id: 301}}}, {updateOne: {filter: {_id: 1}, update: {$set: {a: 1}}, upsert: true}}, {deleteOne: {filter: {_id: 2}}}, {replaceOne: {filter: {_id: 3}, replacement: {name: 'z'}}}, {updateMany: {filter: {}, update: {$set: {b: 2}}}}, {deleteMany: {filter: {}}}])",
    )
    .await
    .unwrap();
    assert!(r[0].affected >= 5);
    assert!(run("db.users.bulkWrite({})").await.is_err());
    assert!(run("db.users.bulkWrite([42])").await.is_err());
    assert!(run("db.errcoll.bulkWrite([{insertOne: {document: {_id: 1}}}])")
        .await
        .is_err());
    // createIndex / getIndexes / dropIndex
    let r = run("db.users.createIndex({name: 1}, {name: 'name_1', unique: true, sparse: true, expireAfterSeconds: 60})")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.createIndex({age: -1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.getIndexes()").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = run("db.missingcoll.getIndexes()").await.unwrap();
    assert!(r[0].rows.is_empty());
    let r = run("db.cursorerr.listIndexes()").await.unwrap();
    assert!(r[0].rows.is_empty());
    assert!(run("db.errcoll.getIndexes()").await.is_err());
    run("db.users.dropIndex('name_1')").await.unwrap();
    assert!(run("db.users.dropIndex()").await.is_err());
    // countDocuments / distinct
    let r = run("db.users.countDocuments({})").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!(5));
    let r = run("db.users.distinct('name')").await.unwrap();
    assert_eq!(r[0].rows.len(), 3);
    assert!(run("db.users.distinct()").await.is_err());
    assert!(run("db.users.distinct('__error')").await.is_err());
    // drop / renameCollection
    run("db.users.drop()").await.unwrap();
    run("db.users.renameCollection('users2', true)").await.unwrap();
    assert!(run("db.users.renameCollection()").await.is_err());
    assert!(run("db.users.renameCollection('existing')").await.is_err());
    // explain 三形态
    let r = run("db.users.explain('queryPlanner').find({age: 1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.explain().aggregate([{$match: {}}])").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.explain()").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.explain().insertOne({})").await.is_err());
    // 未知方法
    assert!(matches!(
        run("db.users.bogusMethod({})").await,
        Err(DbError::Unsupported(_))
    ));
    // runCommand / createCollection / getCollectionNames / use 切库
    let r = run("db.runCommand({ping: 1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.runCommand({bogusCmd: 1})").await.is_err());
    run("db.createCollection('newcoll', {capped: true, size: 1024})")
        .await
        .unwrap();
    assert!(run("db.createCollection('existing')").await.is_err());
    let r = run("db.getCollectionNames()").await.unwrap();
    assert_eq!(r[0].rows.len(), 3);
    let r = run("use zeta; db.getCollectionNames()").await.unwrap();
    assert_eq!(r.len(), 2);
    // 空语句 / readonly
    assert!(driver.execute(&p, " ; ").await.is_err());
    let mut ro = mock_params(&server, "cov-mongo-shell-ro");
    ro.extra = json!({"readonly": true, "config": {"directConnection": true}});
    assert!(driver
        .execute(&ro, "db.users.insertOne({_id: 1})")
        .await
        .is_err());
    assert!(driver.execute(&ro, "db.createCollection('x')").await.is_err());
    assert!(driver.execute(&ro, "db.users.find({})").await.is_ok());
    clear_connection_cache();
}

#[tokio::test]
async fn mock_session_true_transaction() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-session-tx");
    let driver = MongoDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "mongo");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("lmdesk-mongo-"));
    assert_eq!(session.state().database.as_deref(), Some("app"));
    session.ping().await.unwrap();
    let r = session.execute("db.users.find({})").await.unwrap();
    assert_eq!(r[0].rows.len(), 5);
    session.execute("use zeta").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("zeta"));
    session.execute("use app").await.unwrap();
    // 真事务
    session.execute("BEGIN").await.unwrap();
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    // 事务内写 Unsupported
    assert!(matches!(
        session.execute("db.users.insertOne({_id: 1})").await,
        Err(DbError::Unsupported(_))
    ));
    // 事务内读可执行
    session.execute("db.users.find({})").await.unwrap();
    session.execute("COMMIT").await.unwrap();
    assert!(!session.state().in_transaction);
    // ROLLBACK 真事务
    session.execute("START TRANSACTION").await.unwrap();
    session.execute("ROLLBACK").await.unwrap();
    assert!(!session.state().in_transaction);
    // 无事务 COMMIT/ROLLBACK
    session.execute("COMMIT").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(session.execute(" ; ").await.is_err());
    // cancel：currentOp 命中 + killOp
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    assert!(driver.cancel_server_query(&p, "empty").await.is_err());
    assert!(driver.cancel_server_query(&p, "badreply").await.is_err());
    assert!(driver.cancel_server_query(&p, "killfail").await.is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    clear_connection_cache();
}

#[tokio::test]
async fn mock_session_compensation_batch() {
    // hello 不带 logicalSessionTimeoutMinutes → start_session 失败退补偿批
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-mongo-session-comp");
    let driver = MongoDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    let r = session.execute("BEGIN").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    // 写缓冲
    session
        .execute("db.users.insertOne({_id: 401})")
        .await
        .unwrap();
    session
        .execute("db.users.updateOne({_id: 1}, {$set: {a: 1}})")
        .await
        .unwrap();
    // 读直执行
    session.execute("db.users.find({})").await.unwrap();
    let r = session.execute("COMMIT").await.unwrap();
    assert!(r[0].affected >= 1);
    assert!(!session.state().in_transaction);
    // ROLLBACK 丢弃
    session.execute("BEGIN").await.unwrap();
    session
        .execute("db.users.insertOne({_id: 402})")
        .await
        .unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    // 补偿批中途失败定位
    session.execute("BEGIN").await.unwrap();
    session
        .execute("db.users.insertOne({_id: 403})")
        .await
        .unwrap();
    session
        .execute("db.errcoll.insertOne({_id: 404})")
        .await
        .unwrap();
    let err = session.execute("COMMIT").await;
    assert!(err.is_err());
    session.close().await.unwrap();
    // readonly 会话
    let mut ro = mock_params(&server, "cov-mongo-session-ro");
    ro.extra = json!({"readonly": true, "config": {"directConnection": true}});
    let mut session = driver.open_session(&ro).await.unwrap();
    assert!(session
        .execute("db.users.insertOne({_id: 1})")
        .await
        .is_err());
    session.close().await.unwrap();
    clear_connection_cache();
}
