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
    // DbPointer 字段在 bson crate 里是 pub(crate)，只能经 Extended JSON 反序列化构造
    let ptr_doc = json_to_document(&json!({
        "p": {"$dbPointer": {"$ref": "db.coll", "$id": {"$oid": "507f1f77bcf86cd799439011"}}}
    }))
    .unwrap();
    let ptr = ptr_doc.get("p").unwrap().clone();
    assert!(matches!(ptr, Bson::DbPointer(_)));
    assert!(bson_to_json(&ptr)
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


// —— 以下为按主题拆分出的子模块 ——
mod mock_server;
#[allow(unused_imports)] use mock_server::*;
mod mock_cases;
#[allow(unused_imports)] use mock_cases::*;
