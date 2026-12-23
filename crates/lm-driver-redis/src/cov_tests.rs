//! 覆盖率补强测试（纯函数分支 + RESP mock 服务器全路径）。

use super::*;
use crate::bigkeys::{length_cmd, sort_big_keys, value_as_i64, value_as_string, BigKeyItem};
use crate::format::{decode_value, detect_format, encode_value, hex_decode, hex_dump, hex_encode, ValueFormat};
use crate::session::reply_to_result;

fn params(extra: Value) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(6379),
        extra,
        ..Default::default()
    }
}

#[test]
fn cov_conn_pure() {
    // timeout_of
    assert_eq!(timeout_of(&params(json!({}))), Duration::from_millis(10_000));
    assert_eq!(
        timeout_of(&params(json!({"timeout_ms": 2500}))),
        Duration::from_millis(2500)
    );
    // redis_mode 全别名
    for (raw, want) in [
        ("单机", RedisMode::Single),
        ("single", RedisMode::Single),
        ("standalone", RedisMode::Single),
        ("哨兵", RedisMode::Sentinel),
        ("sentinel", RedisMode::Sentinel),
        ("集群", RedisMode::Cluster),
        ("cluster", RedisMode::Cluster),
        (" cluster ", RedisMode::Cluster),
    ] {
        let p = params(json!({"config": {"redisMode": raw}}));
        assert_eq!(redis_mode(&p).unwrap(), want, "{raw}");
    }
    assert_eq!(redis_mode(&params(json!({"mode": "sentinel"}))).unwrap(), RedisMode::Sentinel);
    assert_eq!(redis_mode(&params(json!({}))).unwrap(), RedisMode::Single);
    assert!(redis_mode(&params(json!({"mode": "weird"}))).is_err());
    // 英文别名大小写敏感（UI 写入中文值，extra.mode 约定小写）
    assert!(redis_mode(&params(json!({"mode": "CLUSTER"}))).is_err());
    // cfg_str
    let p = params(json!({"config": {"a": " x ", "b": "", "c": 3}}));
    assert_eq!(cfg_str(&p, "a").as_deref(), Some("x"));
    assert_eq!(cfg_str(&p, "b"), None);
    assert_eq!(cfg_str(&p, "c"), None);
    assert_eq!(cfg_str(&p, "missing"), None);
    // seed_nodes：字符串/对象/非法/去重/config 表
    let p = params(json!({"sentinel_nodes": [
        "10.0.0.2:26380", "10.0.0.2:26380", "badport:xx", "noport",
        {"host": "10.0.0.3", "port": "26381"},
        {"host": "10.0.0.4", "port": 26382},
        {"host": "10.0.0.5", "port": "xx"},
        {"host": "", "port": 1},
        {"port": 1},
        42,
        "10.0.0.6:0",
        ":6379"
    ]}));
    let nodes = seed_nodes(&p).unwrap();
    assert_eq!(nodes[0], ("127.0.0.1".to_string(), 6379));
    assert!(nodes.contains(&("10.0.0.2".to_string(), 26380)));
    assert!(nodes.contains(&("10.0.0.3".to_string(), 26381)));
    assert!(nodes.contains(&("10.0.0.4".to_string(), 26382)));
    assert!(nodes.contains(&("10.0.0.5".to_string(), DEFAULT_PORT)));
    assert_eq!(nodes.iter().filter(|n| n.0 == "10.0.0.2").count(), 1);
    let p = params(json!({"cluster_nodes": ["10.0.0.9:7000"], "nodes": ["10.0.0.10:7001"],
        "config": {"clusterNodes": [{"host": "10.0.0.11", "port": "7002"}, {"host": "", "port": 1}]}}));
    let nodes = seed_nodes(&p).unwrap();
    assert!(nodes.contains(&("10.0.0.9".to_string(), 7000)));
    assert!(nodes.contains(&("10.0.0.10".to_string(), 7001)));
    assert!(nodes.contains(&("10.0.0.11".to_string(), 7002)));
    // 主机/端口为第一种子节点，无 host 一律报错（节点表只是补充）
    let mut p = params(json!({}));
    p.host = None;
    assert!(seed_nodes(&p).is_err());
    let mut p = params(json!({"nodes": ["10.0.0.1:6379"]}));
    p.host = Some("  ".into());
    assert!(seed_nodes(&p).is_err());
    // db_index 全来源
    assert_eq!(db_index(&params(json!({"db": 3}))), 3);
    assert_eq!(db_index(&params(json!({"db_index": 4}))), 4);
    assert_eq!(db_index(&params(json!({"db": 300}))), 255); // 超 u8 钳到 255
    assert_eq!(db_index(&params(json!({"config": {"params": [{"name": "db", "value": "5"}]}}))), 5);
    let mut p = params(json!({}));
    p.database = Some("db7".into());
    assert_eq!(db_index(&p), 7);
    p.database = Some("8".into());
    assert_eq!(db_index(&p), 8);
    p.database = Some("abc".into());
    assert_eq!(db_index(&p), 0);
    p.database = None;
    assert_eq!(db_index(&p), 0);
    // percent_encode
    assert_eq!(percent_encode("a b@c:d/e"), "a%20b%40c%3Ad%2Fe");
    assert_eq!(percent_encode("Az09-_.~"), "Az09-_.~");
    // node_url 全组合（TLS/不校验由连接参数 ssl_config 决定）
    let plain = params(json!({}));
    assert_eq!(node_url(&plain, "h", 6379, None, None, Some(0), true), "redis://h:6379/0");
    assert_eq!(node_url(&plain, "h", 6379, None, None, None, true), "redis://h:6379");
    let tls = params(json!({"tls": true, "ssl_verify_mode": "verify_full"}));
    assert_eq!(
        node_url(&tls, "h", 6379, Some("u"), Some("p@ss"), Some(2), true),
        "rediss://u:p%40ss@h:6379/2"
    );
    assert_eq!(
        node_url(&plain, "h", 6379, None, Some("p"), Some(0), false),
        "redis://:******@h:6379/0"
    );
    let insecure = params(json!({"ssl_mode": "require"}));
    assert_eq!(
        node_url(&insecure, "::1", 6379, Some("u"), None, Some(0), true),
        "rediss://u@[::1]:6379/0/#insecure"
    );
    assert_eq!(
        node_url(&plain, "[::1]", 6379, None, None, Some(0), true),
        "redis://[::1]:6379/0"
    );
    // build_url：extra.url 原样 / transport 拒绝 / 无 host
    let p = params(json!({"url": "redis://x:1/0"}));
    assert_eq!(build_url(&p, true).unwrap(), "redis://x:1/0");
    let p = params(json!({"uri": "redis://y:2/1"}));
    assert_eq!(build_url(&p, false).unwrap(), "redis://y:2/1");
    let p = params(json!({"url": "redis://x:1/0", "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
    assert!(matches!(build_url(&p, true), Err(DbError::Unsupported(_))));
    let mut p = params(json!({}));
    p.host = None;
    assert!(build_url(&p, true).is_err());
    let mut p = params(json!({"db": 3}));
    p.username = Some("user".into());
    p.password = Some("secret".into());
    assert_eq!(build_url(&p, true).unwrap(), "redis://user:secret@127.0.0.1:6379/3");
    assert!(build_url(&p, false).unwrap().contains("******"));
    // SSL → rediss + insecure 后缀（RequiredNoVerify）
    let p = params(json!({"ssl_mode": "require"}));
    assert!(build_url(&p, true).unwrap().starts_with("rediss://"));
    // node_map / rewrite_node
    let p = params(json!({"transport_node_map": {"10.0.0.1:6379": "127.0.0.1:16379", "bad": "x", "10.0.0.2:6379": "noport"}}));
    let map = node_map(&p);
    assert_eq!(map.get("10.0.0.1:6379"), Some(&("127.0.0.1".to_string(), 16379)));
    assert_eq!(map.len(), 1);
    assert_eq!(rewrite_node(&p, "10.0.0.1", 6379), ("127.0.0.1".to_string(), 16379));
    assert_eq!(rewrite_node(&p, "10.0.0.9", 6379), ("10.0.0.9".to_string(), 6379));
    assert!(node_map(&params(json!({}))).is_empty());
    // tls_certificates 分支（先校验证书文件存在，再查口令/成对）
    assert!(tls_certificates(&params(json!({}))).unwrap().is_none());
    let dir = std::env::temp_dir().join(format!("lmdesk-redis-cov-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    std::fs::write(&ca, b"CA").unwrap();
    std::fs::write(&cert, b"CERT").unwrap();
    std::fs::write(&key, b"KEY").unwrap();
    let p = params(json!({"ssl_mode": "require", "config": {"sslKeyPassword": "pw",
        "sslCert": cert.to_string_lossy(), "sslKey": key.to_string_lossy()}}));
    assert!(matches!(tls_certificates(&p), Err(DbError::Unsupported(_))));
    let p = params(json!({"ssl_mode": "require", "config": {"sslCert": cert.to_string_lossy()}}));
    assert!(tls_certificates(&p).is_err());
    let p = params(json!({"ssl_mode": "require"}));
    assert!(tls_certificates(&p).unwrap().is_none());
    let p = params(json!({"ssl_mode": "verify_ca", "config": {"sslCa": ca.to_string_lossy()}}));
    assert!(tls_certificates(&p).unwrap().is_some());
    let p = params(json!({"ssl_mode": "verify_ca", "config": {
        "sslCa": ca.to_string_lossy(), "sslCert": cert.to_string_lossy(), "sslKey": key.to_string_lossy()}}));
    assert!(tls_certificates(&p).unwrap().is_some());
    let p = params(json!({"ssl_mode": "verify_ca", "config": {"sslCa": "/tmp/lmdesk-no-such-ca.pem"}}));
    assert!(tls_certificates(&p).is_err());
    let p = params(json!({"ssl_mode": "verify_ca", "config": {
        "sslCert": cert.to_string_lossy(), "sslKey": "/tmp/lmdesk-no-such-key.pem"}}));
    assert!(tls_certificates(&p).is_err());
}

#[test]
fn cov_value_and_command() {
    use redis::Value as V;
    assert_eq!(redis_value_to_json(&V::Nil), Value::Null);
    assert_eq!(redis_value_to_json(&V::Int(7)), json!(7));
    assert_eq!(redis_value_to_json(&V::BulkString(b"hi".to_vec())), json!("hi"));
    let v = redis_value_to_json(&V::BulkString(vec![0xff, 0x00]));
    assert_eq!(v["$binary_hex"], json!("ff00"));
    assert_eq!(
        redis_value_to_json(&V::Array(vec![V::Int(1), V::Nil])),
        json!([1, null])
    );
    assert_eq!(redis_value_to_json(&V::Set(vec![V::Int(2)])), json!([2]));
    assert_eq!(redis_value_to_json(&V::SimpleString("OK".into())), json!("OK"));
    assert_eq!(redis_value_to_json(&V::Okay), json!("OK"));
    let m = redis_value_to_json(&V::Map(vec![
        (V::BulkString(b"k".to_vec()), V::Int(1)),
        (V::Int(9), V::BulkString(b"v".to_vec())),
    ]));
    assert_eq!(m["k"], json!(1));
    assert_eq!(m["9"], json!("v"));
    let attr = V::Attribute {
        data: Box::new(V::Int(3)),
        attributes: vec![],
    };
    assert_eq!(redis_value_to_json(&attr), json!(3));
    assert_eq!(redis_value_to_json(&V::Double(1.5)), json!(1.5));
    assert_eq!(redis_value_to_json(&V::Boolean(true)), json!(true));
    assert_eq!(
        redis_value_to_json(&V::VerbatimString {
            format: redis::VerbatimFormat::Text,
            text: "txt".into(),
        }),
        json!("txt")
    );
    // redis 0.32 未导出 BigInt/ServerError 类型，经 RESP3 线格式解析构造
    let big = redis::parse_redis_value(b"(123456789012345678901234567890\r\n").unwrap();
    assert!(matches!(big, V::BigNumber(_)));
    assert_eq!(
        redis_value_to_json(&big),
        json!("123456789012345678901234567890")
    );
    assert_eq!(
        redis_value_to_json(&V::Push {
            kind: redis::PushKind::Message,
            data: vec![V::BulkString(b"m".to_vec())],
        }),
        json!(["m"])
    );
    let err = redis::parse_redis_value(b"-ERR boom\r\n").unwrap();
    assert!(matches!(err, V::ServerError(_)));
    assert!(redis_value_to_json(&err).as_str().unwrap().contains("boom"));
    // parse_command
    assert_eq!(parse_command("PING").unwrap(), vec!["PING"]);
    assert_eq!(
        parse_command("SET k \"a b\" 'c d' plain").unwrap(),
        vec!["SET", "k", "a b", "c d", "plain"]
    );
    assert_eq!(
        parse_command(r#"SET k "a\"b" 'c\'d' e\\f"#).unwrap(),
        vec!["SET", "k", "a\"b", "c'd", "e\\f"]
    );
    assert_eq!(
        parse_command(r#"JSON.SET doc $ {"a": [1, 2]}"#).unwrap(),
        vec!["JSON.SET", "doc", "$", r#"{"a": [1, 2]}"#]
    );
    assert_eq!(
        parse_command("SET k [1, 2]").unwrap(),
        vec!["SET", "k", "[1, 2]"]
    );
    assert_eq!(parse_command("SET k ''").unwrap(), vec!["SET", "k", ""]);
    assert!(parse_command("").is_err());
    assert!(parse_command("   ").is_err());
    assert!(parse_command("SET k 'oops").is_err());
    assert!(parse_command("SET k \"oops").is_err());
    // query_err
    let e = redis::RedisError::from((redis::ErrorKind::TypeError, "bad type"));
    assert!(matches!(query_err(e), DbError::Query(_)));
    // parse_keyspace
    let map = parse_keyspace("# Keyspace\ndb0:keys=5,expires=1\ndb2:keys=3\nbad line\ndbx:keys=1\ndb3:other=1\n");
    assert_eq!(map.get(&0), Some(&5));
    assert_eq!(map.get(&2), Some(&3));
    assert_eq!(map.len(), 2);
    // reply_to_result
    let r = reply_to_result(&V::Int(3), "DEL");
    assert_eq!(r.affected, 3);
    let r = reply_to_result(&V::Int(0), "DEL");
    assert_eq!(r.affected, 0);
    let r = reply_to_result(&V::Int(3), "GET");
    assert_eq!(r.affected, 0);
    assert_eq!(r.rows.len(), 1);
    let r = reply_to_result(&V::Array(vec![V::Int(1), V::BulkString(b"x".to_vec())]), "LRANGE");
    assert_eq!(r.rows.len(), 2);
    let r = reply_to_result(&V::SimpleString("PONG".into()), "PING");
    assert_eq!(r.rows[0][0], json!("PONG"));
    // bigkeys 纯函数
    assert_eq!(length_cmd("string"), Some("STRLEN"));
    assert_eq!(length_cmd("hash"), Some("HLEN"));
    assert_eq!(length_cmd("list"), Some("LLEN"));
    assert_eq!(length_cmd("set"), Some("SCARD"));
    assert_eq!(length_cmd("zset"), Some("ZCARD"));
    assert_eq!(length_cmd("stream"), Some("XLEN"));
    assert_eq!(length_cmd("weird"), None);
    assert_eq!(value_as_string(&V::BulkString(b"a".to_vec())).as_deref(), Some("a"));
    assert_eq!(value_as_string(&V::SimpleString("b".into())).as_deref(), Some("b"));
    assert_eq!(value_as_string(&V::Int(1)), None);
    assert_eq!(value_as_i64(&V::Int(5)), Some(5));
    assert_eq!(value_as_i64(&V::BulkString(b" 6 ".to_vec())), Some(6));
    assert_eq!(value_as_i64(&V::BulkString(b"x".to_vec())), None);
    assert_eq!(value_as_i64(&V::Nil), None);
    let mut items = vec![
        BigKeyItem { key: "b".into(), kind: "string".into(), memory: Some(100), length: None, ttl: -1 },
        BigKeyItem { key: "a".into(), kind: "string".into(), memory: Some(100), length: None, ttl: -1 },
        BigKeyItem { key: "c".into(), kind: "string".into(), memory: None, length: None, ttl: -1 },
        BigKeyItem { key: "d".into(), kind: "string".into(), memory: Some(200), length: None, ttl: -1 },
    ];
    sort_big_keys(&mut items);
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, vec!["d", "a", "b", "c"]);
}

#[test]
fn cov_export_pure() {
    let keys = vec![
        ExportedKey { key: "s".into(), ttl: -1, value: ExportedValue::String("v".into()) },
        ExportedKey { key: "h".into(), ttl: 60, value: ExportedValue::Hash(vec![("f".into(), "1".into())]) },
        ExportedKey { key: "l".into(), ttl: -1, value: ExportedValue::List(vec!["a".into()]) },
        ExportedKey { key: "set".into(), ttl: -1, value: ExportedValue::Set(vec!["m".into()]) },
        ExportedKey { key: "z".into(), ttl: -1, value: ExportedValue::ZSet(vec![("m".into(), 1.5)]) },
        ExportedKey {
            key: "st".into(),
            ttl: -1,
            value: ExportedValue::Stream(vec![("1-0".into(), vec![("f".into(), "v".into())])]),
        },
        ExportedKey {
            key: "mod".into(),
            ttl: -1,
            value: ExportedValue::Dump { type_name: "ReJSON-RL".into(), dump_b64: "aGk=".into() },
        },
    ];
    for k in &keys {
        assert!(!k.value.kind().is_empty());
        assert!(!k.value.type_name().is_empty());
    }
    let text = exported_keys_to_json(&keys).unwrap();
    let back = parse_exported_keys(&text).unwrap();
    assert_eq!(back.len(), 7);
    assert_eq!(back[0].value, ExportedValue::String("v".into()));
    assert_eq!(back[6].value.type_name(), "ReJSON-RL");
    // 形状变体：hash 二元数组 / zset 二元数组 / stream fields 对象 / ttl 缺省与 null
    let back = parse_exported_keys(
        r#"[
          {"key":"h","type":"hash","value":[["f","1"]]},
          {"key":"z","type":"zset","ttl":null,"value":[["m",2.5]]},
          {"key":"st","type":"stream","value":[{"id":"1-0","fields":{"f":"v"}}]}
        ]"#,
    )
    .unwrap();
    assert_eq!(back[0].ttl, -1);
    assert_eq!(back[1].value, ExportedValue::ZSet(vec![("m".into(), 2.5)]));
    // 错误形状全表
    for bad in [
        "not json",
        "{}",
        "[42]",
        r#"[{"type":"string","value":"v"}]"#,
        r#"[{"key":"","type":"string","value":"v"}]"#,
        r#"[{"key":1,"type":"string","value":"v"}]"#,
        r#"[{"key":"k","value":"v"}]"#,
        r#"[{"key":"k","type":"string"}]"#,
        r#"[{"key":"k","type":"string","ttl":1.5,"value":"v"}]"#,
        r#"[{"key":"k","type":"string","value":1}]"#,
        r#"[{"key":"k","type":"hash","value":1}]"#,
        r#"[{"key":"k","type":"hash","value":[["f"]]}]"#,
        r#"[{"key":"k","type":"hash","value":{"f":1}}]"#,
        r#"[{"key":"k","type":"list","value":"x"}]"#,
        r#"[{"key":"k","type":"list","value":[1]}]"#,
        r#"[{"key":"k","type":"zset","value":{}}]"#,
        r#"[{"key":"k","type":"zset","value":[{"member":"m"}]}]"#,
        r#"[{"key":"k","type":"zset","value":[42]}]"#,
        r#"[{"key":"k","type":"stream","value":{}}]"#,
        r#"[{"key":"k","type":"stream","value":[42]}]"#,
        r#"[{"key":"k","type":"stream","value":[{"fields":[["f","v"]]}]}]"#,
        r#"[{"key":"k","type":"stream","value":[{"id":"1-0","fields":[]}]}]"#,
        r#"[{"key":"k","type":"weird","value":{}}]"#,
        r#"[{"key":"k","type":"weird","value":{"$dump_b64":"!!!"}}]"#,
    ] {
        assert!(parse_exported_keys(bad).is_err(), "{bad}");
    }
    // base64
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_decode("Zm9v").unwrap(), b"foo");
    assert_eq!(base64_decode("Zg==\n").unwrap(), b"f");
    assert!(base64_decode("Zg=").is_err());
    assert!(base64_decode("Z*==").is_err());
    assert!(base64_decode("====").is_err());
    // parse_stream_entries
    use redis::Value as V;
    assert!(parse_stream_entries(&V::Nil).unwrap().is_empty());
    let reply = V::Array(vec![V::Array(vec![
        V::BulkString(b"1-0".to_vec()),
        V::Array(vec![V::SimpleString("f".into()), V::BulkString(b"v".to_vec())]),
    ])]);
    assert_eq!(
        parse_stream_entries(&reply).unwrap(),
        vec![("1-0".to_string(), vec![("f".to_string(), "v".to_string())])]
    );
    for bad in [
        V::Int(1),
        V::Array(vec![V::Int(1)]),
        V::Array(vec![V::Array(vec![V::Int(1), V::Array(vec![])])]),
        V::Array(vec![V::Array(vec![
            V::BulkString(b"1-0".to_vec()),
            V::Int(1),
        ])]),
        V::Array(vec![V::Array(vec![
            V::BulkString(b"1-0".to_vec()),
            V::Array(vec![V::BulkString(b"f".to_vec())]),
        ])]),
        V::Array(vec![V::Array(vec![
            V::BulkString(vec![0xff]),
            V::Array(vec![]),
        ])]),
    ] {
        assert!(parse_stream_entries(&bad).is_err());
    }
    // json_str/pairs/str_array 直测
    assert!(json_str(&json!(1), "x").is_err());
    assert!(json_pairs(&json!(1), "x").is_err());
    assert!(json_str_array(&json!({}), "x").is_err());
}

#[test]
fn cov_format_pure() {
    for (raw, want) in [
        ("text", "text"), ("string", "text"), ("raw", "text"),
        ("json", "json"), ("xml", "xml"), ("php", "php"),
        ("php_serialize", "php"), ("php-serialize", "php"),
        ("msgpack", "msgpack"), ("messagepack", "msgpack"), ("mpack", "msgpack"),
        ("java", "java"), ("java_serialize", "java"), ("jdk", "java"),
        ("binary", "binary"), ("bin", "binary"), ("hex", "binary"), ("base64", "binary"),
        (" JSON ", "json"),
    ] {
        assert_eq!(ValueFormat::parse(raw).unwrap().as_str(), want, "{raw}");
    }
    assert!(ValueFormat::parse("yaml").is_err());
    // detect
    assert_eq!(detect_format(&[0xAC, 0xED, 0x00, 0x05, 0x70]), ValueFormat::Java);
    assert_eq!(detect_format(b"N;"), ValueFormat::Php);
    assert_eq!(detect_format(b"i:42;"), ValueFormat::Php);
    assert_eq!(detect_format(b"i:notanint;"), ValueFormat::Text);
    assert_eq!(detect_format(br#"{"a":1}"#), ValueFormat::Json);
    assert_eq!(detect_format(b"[1,2]"), ValueFormat::Json);
    assert_eq!(detect_format(b"<root><a>1</a></root>"), ValueFormat::Xml);
    assert_eq!(detect_format(b"<root><a></root>"), ValueFormat::Text);
    assert_eq!(detect_format(b"hello world"), ValueFormat::Text);
    assert_eq!(detect_format(&[0x92, 0x01, 0x02]), ValueFormat::MsgPack);
    assert_eq!(detect_format(&[0xff, 0xfe, 0xfd]), ValueFormat::Binary);
    // decode/encode 各格式错误与往返
    assert!(decode_value(&[0xff], Some(ValueFormat::Text)).is_err());
    assert!(decode_value(&[0xff], Some(ValueFormat::Json)).is_err());
    assert!(decode_value(b"{bad", Some(ValueFormat::Json)).is_err());
    assert!(decode_value(&[0xff], Some(ValueFormat::Xml)).is_err());
    let d = decode_value(b"plain", None).unwrap();
    assert_eq!(d.format, ValueFormat::Text);
    assert_eq!(d.value, json!("plain"));
    let d = decode_value(&[0x00, 0x41], Some(ValueFormat::Binary)).unwrap();
    assert_eq!(d.value["size"], json!(2));
    assert!(d.text.contains("0041") || d.text.contains("00 41"));
    assert_eq!(encode_value(ValueFormat::Text, &json!("x")).unwrap(), b"x");
    assert_eq!(encode_value(ValueFormat::Text, &json!(42)).unwrap(), b"42");
    assert_eq!(encode_value(ValueFormat::Json, &json!("{\"a\":1}")).unwrap(), b"{\"a\":1}");
    assert!(encode_value(ValueFormat::Json, &json!("not json")).is_err());
    assert_eq!(encode_value(ValueFormat::Json, &json!({"a": 1})).unwrap(), br#"{"a":1}"#);
    assert!(encode_value(ValueFormat::Xml, &json!("<a>")).is_err());
    assert_eq!(encode_value(ValueFormat::Xml, &json!("<a>1</a>")).unwrap(), b"<a>1</a>");
    // hex
    assert_eq!(hex_encode(&[0xab, 0x01]), "ab01");
    assert_eq!(hex_decode("0xab 01").unwrap(), vec![0xab, 0x01]);
    assert_eq!(hex_decode("AB01").unwrap(), vec![0xab, 0x01]);
    assert!(hex_decode("abc").is_err());
    assert!(hex_decode("zz").is_err());
    let dump = hex_dump(b"0123456789abcdefg");
    assert_eq!(dump.lines().count(), 2);
    assert!(hex_dump(b"").is_empty());
    // binary encode 全形状
    assert_eq!(encode_value(ValueFormat::Binary, &json!("6162")).unwrap(), b"ab");
    assert_eq!(encode_value(ValueFormat::Binary, &json!("0x61 62")).unwrap(), b"ab");
    assert_eq!(encode_value(ValueFormat::Binary, &json!("YWI=")).unwrap(), b"ab");
    assert!(encode_value(ValueFormat::Binary, &json!("!!!")).is_err());
    assert_eq!(
        encode_value(ValueFormat::Binary, &json!({"$binary_hex": "6162"})).unwrap(),
        b"ab"
    );
    assert_eq!(
        encode_value(ValueFormat::Binary, &json!({"$binary_b64": "YWI="})).unwrap(),
        b"ab"
    );
    assert!(encode_value(ValueFormat::Binary, &json!({})).is_err());
    assert_eq!(encode_value(ValueFormat::Binary, &json!([97, 98])).unwrap(), b"ab");
    assert!(encode_value(ValueFormat::Binary, &json!([256])).is_err());
    assert!(encode_value(ValueFormat::Binary, &json!(42)).is_err());
}

#[test]
fn cov_format_msgpack_php_xml() {
    // msgpack 写全宽度 + 读回
    let big_str = "x".repeat(300);
    let huge_str = "y".repeat(70_000);
    let values = vec![
        json!(null), json!(true), json!(false), json!(0), json!(127), json!(128),
        json!(255), json!(256), json!(65535), json!(65536), json!(4294967295u64),
        json!(4294967296u64), json!(-1), json!(-32), json!(-33), json!(-128),
        json!(-129), json!(-32768), json!(-32769), json!(-2147483648i64),
        json!(-2147483649i64), json!(1.5), json!("hi"), json!(big_str),
        json!(huge_str), json!([1, "a", null]), json!({"k": [1, 2]}),
        json!({"$bin_b64": "aGk="}),
        json!({"$ext_type": 5, "$ext_b64": "aGk="}),
        json!({"$map": [[1, "a"], [true, "b"]]}),
    ];
    for v in &values {
        let bytes = encode_value(ValueFormat::MsgPack, v).unwrap();
        let back = decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap();
        assert_eq!(&back.value, v, "{v}");
    }
    // ext 各长度
    for len in [1usize, 2, 4, 8, 16, 3, 300] {
        let b64 = base64_encode(&vec![7u8; len]);
        let v = json!({"$ext_type": -1, "$ext_b64": b64});
        let bytes = encode_value(ValueFormat::MsgPack, &v).unwrap();
        let back = decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap();
        assert_eq!(back.value, v);
    }
    // bin 大长度 / array/map 大头
    let v = json!({"$bin_b64": base64_encode(&vec![1u8; 300])});
    let bytes = encode_value(ValueFormat::MsgPack, &v).unwrap();
    assert_eq!(decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value, v);
    let v = json!({"$bin_b64": base64_encode(&vec![1u8; 70_000])});
    let bytes = encode_value(ValueFormat::MsgPack, &v).unwrap();
    assert_eq!(decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value, v);
    let arr: Vec<Value> = (0..20).map(|i| json!(i)).collect();
    let bytes = encode_value(ValueFormat::MsgPack, &Value::Array(arr.clone())).unwrap();
    assert_eq!(decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value, Value::Array(arr));
    let mut map = Map::new();
    for i in 0..20 {
        map.insert(format!("k{i}"), json!(i));
    }
    let bytes = encode_value(ValueFormat::MsgPack, &Value::Object(map.clone())).unwrap();
    assert_eq!(decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value, Value::Object(map));
    // msgpack 读错误/特殊
    assert!(decode_value(&[0xc1], Some(ValueFormat::MsgPack)).is_err());
    assert!(decode_value(&[0x01, 0x02], Some(ValueFormat::MsgPack)).is_err());
    assert!(decode_value(&[0xa5, b'a'], Some(ValueFormat::MsgPack)).is_err());
    assert!(decode_value(&[], Some(ValueFormat::MsgPack)).is_err());
    let deep = vec![0x91u8; 300];
    assert!(decode_value(&deep, Some(ValueFormat::MsgPack)).is_err());
    // f32 / 非有限 f64 / 非 UTF-8 str
    let mut f32b = vec![0xca];
    f32b.extend_from_slice(&1.5f32.to_be_bytes());
    assert_eq!(decode_value(&f32b, Some(ValueFormat::MsgPack)).unwrap().value, json!(1.5));
    let mut infb = vec![0xcb];
    infb.extend_from_slice(&f64::INFINITY.to_be_bytes());
    let v = decode_value(&infb, Some(ValueFormat::MsgPack)).unwrap().value;
    assert!(v.get("$msgpack_float").is_some());
    let v = decode_value(&[0xa1, 0xff], Some(ValueFormat::MsgPack)).unwrap().value;
    assert!(v.get("$bin_b64").is_some());
    // encode 错误
    assert!(encode_value(ValueFormat::MsgPack, &json!({"$bin_b64": "!!!"})).is_err());
    assert!(encode_value(ValueFormat::MsgPack, &json!({"$ext_type": 200, "$ext_b64": "aGk="})).is_err());
    assert!(encode_value(ValueFormat::MsgPack, &json!({"$ext_type": 1})).is_err());
    assert!(encode_value(ValueFormat::MsgPack, &json!({"$map": [[1]]})).is_err());

    // php 往返与分支
    for (raw, want) in [
        ("N;", json!(null)),
        ("b:1;", json!(true)),
        ("b:0;", json!(false)),
        ("i:-42;", json!(-42)),
        ("d:1.5;", json!(1.5)),
        ("d:INF;", json!({"$php_float": "INF"})),
        ("d:-INF;", json!({"$php_float": "-INF"})),
        ("d:NAN;", json!({"$php_float": "NAN"})),
        ("s:3:\"foo\";", json!("foo")),
        ("a:2:{i:0;s:1:\"a\";i:1;i:2;}", json!(["a", 2])),
        ("a:1:{s:1:\"k\";i:1;}", json!({"k": 1})),
        ("a:1:{i:5;s:1:\"x\";}", json!({"5": "x"})),
        ("O:3:\"Foo\":1:{s:1:\"x\";i:1;}", json!({"$php_class": "Foo", "props": {"x": 1}})),
        ("E:11:\"Suit:Hearts\";", json!({"$php_enum": "Suit:Hearts"})),
    ] {
        let d = decode_value(raw.as_bytes(), Some(ValueFormat::Php)).unwrap();
        assert_eq!(d.value, want, "{raw}");
        let back = encode_value(ValueFormat::Php, &d.value).unwrap();
        let d2 = decode_value(&back, Some(ValueFormat::Php)).unwrap();
        assert_eq!(d2.value, want, "roundtrip {raw}");
    }
    // 非 UTF-8 php 字符串
    let raw = b"s:1:\"\xff\";";
    let d = decode_value(raw, Some(ValueFormat::Php)).unwrap();
    assert!(d.value.get("$php_string_b64").is_some());
    assert_eq!(encode_value(ValueFormat::Php, &d.value).unwrap(), raw.to_vec());
    // php encode 分支
    assert_eq!(encode_value(ValueFormat::Php, &json!(2.0)).unwrap(), b"d:2.0;");
    assert_eq!(encode_value(ValueFormat::Php, &json!(18446744073709551615u64)).unwrap()[0], b'd');
    assert_eq!(
        encode_value(ValueFormat::Php, &json!({"5": "x", "k": 1})).unwrap(),
        b"a:2:{i:5;s:1:\"x\";s:1:\"k\";i:1;}"
    );
    assert!(encode_value(ValueFormat::Php, &json!({"$php_string_b64": "!!!"})).is_err());
    // php 错误
    for bad in [
        "", "x:1;", "b:2;", "i:abc;", "d:abc;", "s:9:\"a\";", "s:x:\"a\";",
        "a:1:{i:0;", "O:9:\"Foo\":0:{}", "E:9:\"Suit\";", "C:3:\"Foo\":0:{}",
        "r:1;", "R:1;", "i:1;extra", "N", "a:x:{}",
    ] {
        assert!(decode_value(bad.as_bytes(), Some(ValueFormat::Php)).is_err(), "{bad}");
    }

    // xml 往返与分支
    let raw = "<?xml version=\"1.0\"?><!-- c --><!DOCTYPE root [ <!ENTITY x \"y\"> ]>\
        <root a=\"1\" b='&amp;&lt;&gt;&quot;&apos;&#65;&#x42;'>text &amp; more\
        <child x=\"2\">inner</child><empty/><![CDATA[raw <data>]]></root>";
    let d = decode_value(raw.as_bytes(), Some(ValueFormat::Xml)).unwrap();
    assert_eq!(d.value["$xml"], json!("root"));
    assert_eq!(d.value["@attrs"]["b"], json!("&<>\"'AB"));
    let back = encode_value(ValueFormat::Xml, &d.value).unwrap();
    let d2 = decode_value(&back, Some(ValueFormat::Xml)).unwrap();
    assert_eq!(d2.value["$xml"], json!("root"));
    // xml encode 形状
    let v = json!({"$xml": "r", "@attrs": {"n": 1, "b": true, "z": null}, "#text": "hi <&>",
        "children": [{"$xml": "c"}, {"$xml": "d", "#text": 42}]});
    let text = String::from_utf8(encode_value(ValueFormat::Xml, &v).unwrap()).unwrap();
    assert!(text.contains("n=\"1\""));
    assert!(text.contains("<c/>"));
    for bad in [
        json!(42),
        json!({}),
        json!({"$xml": ""}),
        json!({"$xml": "a b"}),
        json!({"$xml": "r", "@attrs": 42}),
        json!({"$xml": "r", "@attrs": {"a b": "1"}}),
        json!({"$xml": "r", "@attrs": {"a": [1]}}),
        json!({"$xml": "r", "#text": [1]}),
        json!({"$xml": "r", "children": [42]}),
    ] {
        assert!(encode_value(ValueFormat::Xml, &bad).is_err(), "{bad}");
    }
    // xml decode 错误
    for bad in [
        "", "<root>", "<root></roo>", "<root a=1/>", "<root a=\"&unknown;\"/>",
        "<root a=\"&amp\"/>", "<root a=\"&#xzz;\"/>", "<root a=\"&#999999999;\"/>",
        "<root a=\"&#x110000;\"/>", "<!-- unclosed", "<?pi unclosed",
        "<root/><extra/>", "< root/>", "<root a", "<root><![CDATA[unclosed</root>",
    ] {
        assert!(decode_value(bad.as_bytes(), Some(ValueFormat::Xml)).is_err(), "{bad}");
    }
    // java：错误与基本往返（字符串/null/数组/集合从零构造）
    assert!(decode_value(b"not java", Some(ValueFormat::Java)).is_err());
    assert!(decode_value(&[0xAC, 0xED, 0x00, 0x05], Some(ValueFormat::Java)).is_err());
    for v in [json!("hello"), json!(null)] {
        let bytes = encode_value(ValueFormat::Java, &v).unwrap();
        let back = decode_value(&bytes, Some(ValueFormat::Java)).unwrap();
        assert_eq!(back.value, v, "{v}");
    }
    // 裸数组按 ArrayList 构造，解码保留 $java_class/items 结构（可再编码写回）
    let bytes = encode_value(ValueFormat::Java, &json!([1, "a", true])).unwrap();
    let back = decode_value(&bytes, Some(ValueFormat::Java)).unwrap();
    assert_eq!(back.value["$java_class"], json!("java.util.ArrayList"));
    assert_eq!(back.value["items"][0]["$java_number"], json!(1));
    assert_eq!(back.value["items"][1], json!("a"));
    assert_eq!(back.value["items"][2]["$java_number"], json!(true));
    let bytes2 = encode_value(ValueFormat::Java, &back.value).unwrap();
    let back2 = decode_value(&bytes2, Some(ValueFormat::Java)).unwrap();
    assert_eq!(back2.value, back.value);
}

// ---------------------------------------------------------------------------
// RESP mock 服务器（std 线程，二进制安全）
// ---------------------------------------------------------------------------

use std::collections::HashMap as StdMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
enum MVal {
    Str(Vec<u8>),
    Hash(Vec<(String, String)>),
    List(Vec<String>),
    Set(Vec<String>),
    ZSet(Vec<(String, f64)>),
    Stream(Vec<(String, Vec<(String, String)>)>),
}

impl MVal {
    fn kind(&self) -> &'static str {
        match self {
            MVal::Str(_) => "string",
            MVal::Hash(_) => "hash",
            MVal::List(_) => "list",
            MVal::Set(_) => "set",
            MVal::ZSet(_) => "zset",
            MVal::Stream(_) => "stream",
        }
    }
}

#[derive(Default, Clone)]
struct MockCfg {
    password: Option<String>,
    ping_reply: Option<String>,
    config_databases: Option<i64>,
    sentinel_master: Option<(String, u16)>,
}

struct MockDb {
    data: StdMap<String, MVal>,
    ttl: StdMap<String, i64>,
    module_types: StdMap<String, String>,
    json_docs: StdMap<String, String>,
}

fn seed_db() -> MockDb {
    let mut data: StdMap<String, MVal> = StdMap::new();
    let mut ttl: StdMap<String, i64> = StdMap::new();
    data.insert("name".into(), MVal::Str(b"alice".to_vec()));
    data.insert("counter".into(), MVal::Str(b"42".to_vec()));
    data.insert("binval".into(), MVal::Str(vec![0, 255, 65]));
    data.insert("jsonval".into(), MVal::Str(br#"{"a":1}"#.to_vec()));
    data.insert("phpval".into(), MVal::Str(b"a:1:{s:1:\"k\";i:1;}".to_vec()));
    data.insert("oldkeepttl".into(), MVal::Str(b"old".to_vec()));
    ttl.insert("oldkeepttl".into(), 100);
    data.insert("ttlkey".into(), MVal::Str(b"temp".to_vec()));
    ttl.insert("ttlkey".into(), 500);
    data.insert(
        "user:1".into(),
        MVal::Hash(vec![
            ("name".into(), "alice".into()),
            ("age".into(), "30".into()),
            ("raw".into(), "hello".into()),
        ]),
    );
    data.insert(
        "user:2".into(),
        MVal::Hash(vec![("name".into(), "bob".into())]),
    );
    data.insert(
        "list1".into(),
        MVal::List(vec!["a".into(), "b".into(), "c".into(), "d".into()]),
    );
    data.insert(
        "set1".into(),
        MVal::Set(vec!["m2".into(), "m1".into(), "m3".into()]),
    );
    data.insert(
        "zset1".into(),
        MVal::ZSet(vec![("a".into(), 1.0), ("b".into(), 2.5), ("c".into(), 3.0)]),
    );
    data.insert(
        "stream1".into(),
        MVal::Stream(vec![
            ("1-0".into(), vec![("f".into(), "v1".into())]),
            ("2-0".into(), vec![("f".into(), "v2".into()), ("g".into(), "w".into())]),
        ]),
    );
    for i in 0..12 {
        data.insert(format!("prefix:{i:02}"), MVal::Str(format!("v{i}").into_bytes()));
    }
    data.insert("group-x".into(), MVal::Str(b"1".to_vec()));
    data.insert("group_y".into(), MVal::Str(b"2".to_vec()));
    data.insert("plainkey".into(), MVal::Str(b"p".to_vec()));
    let mut module_types: StdMap<String, String> = StdMap::new();
    for (k, t) in [
        ("jsonkey", "ReJSON-RL"),
        ("tskey", "TSDB-TYPE"),
        ("bfkey", "MBbloom--"),
        ("cfkey", "MBbloomCF"),
        ("cmskey", "CMSk-TYPE"),
        ("tdkey", "TDIS-TYPE"),
        ("topkkey", "TopK-TYPE"),
        ("veckey", "vectorset"),
        ("weirdkey", "weirdtype"),
        ("bigdump", "weirdtype"),
        ("nodump", "weirdtype"),
        ("noenc", "weirdtype"),
        ("nomem", "weirdtype"),
        ("nodebug", "weirdtype"),
    ] {
        module_types.insert(k.into(), t.into());
        data.insert(k.into(), MVal::Str(b"module".to_vec()));
    }
    let mut json_docs: StdMap<String, String> = StdMap::new();
    json_docs.insert("jsonkey".into(), r#"{"name":"alice"}"#.into());
    MockDb { data, ttl, module_types, json_docs }
}

fn bulk(b: &[u8]) -> Vec<u8> {
    let mut out = format!("${}\r\n", b.len()).into_bytes();
    out.extend_from_slice(b);
    out.extend_from_slice(b"\r\n");
    out
}
fn simple(s: &str) -> Vec<u8> {
    format!("+{s}\r\n").into_bytes()
}
fn err_reply(s: &str) -> Vec<u8> {
    format!("-{s}\r\n").into_bytes()
}
fn int_reply(n: i64) -> Vec<u8> {
    format!(":{n}\r\n").into_bytes()
}
fn array_reply(items: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = format!("*{}\r\n", items.len()).into_bytes();
    for it in items {
        out.extend_from_slice(&it);
    }
    out
}
fn glob_match(pattern: &str, key: &str) -> bool {
    fn go(p: &[u8], k: &[u8]) -> bool {
        if p.is_empty() {
            return k.is_empty();
        }
        match p[0] {
            b'*' => (0..=k.len()).any(|i| go(&p[1..], &k[i..])),
            b'?' => !k.is_empty() && go(&p[1..], &k[1..]),
            b'\\' if p.len() > 1 => !k.is_empty() && k[0] == p[1] && go(&p[2..], &k[1..]),
            c => !k.is_empty() && k[0] == c && go(&p[1..], &k[1..]),
        }
    }
    go(pattern.as_bytes(), key.as_bytes())
}

struct ConnState {
    authed: bool,
    in_multi: bool,
    queued: Vec<Vec<Vec<u8>>>,
}

fn handle(db: &mut MockDb, cfg: &MockCfg, state: &mut ConnState, self_port: u16, args: &[Vec<u8>]) -> Vec<u8> {
    if args.is_empty() {
        return err_reply("ERR empty command");
    }
    let cmd = String::from_utf8_lossy(&args[0]).to_ascii_uppercase();
    if state.in_multi && !matches!(cmd.as_str(), "EXEC" | "DISCARD" | "MULTI") {
        state.queued.push(args.to_vec());
        return simple("QUEUED");
    }
    if cfg.password.is_some()
        && !state.authed
        && !matches!(cmd.as_str(), "AUTH" | "CLIENT" | "HELLO" | "RESET")
    {
        return err_reply("NOAUTH Authentication required.");
    }
    let a = |i: usize| args.get(i).map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
    let wrongtype = || err_reply("WRONGTYPE Operation against a key holding the wrong kind of value");
    match cmd.as_str() {
        "PING" => {
            if args.len() > 1 {
                bulk(&args[1])
            } else if let Some(r) = &cfg.ping_reply {
                simple(r)
            } else {
                simple("PONG")
            }
        }
        "ECHO" => bulk(args.get(1).map(|v| v.as_slice()).unwrap_or(b"")),
        "HELLO" => array_reply(vec![
            bulk(b"server"), bulk(b"redis"), bulk(b"version"), bulk(b"7.0.0"),
            bulk(b"proto"), int_reply(2), bulk(b"id"), int_reply(1),
            bulk(b"mode"), bulk(b"standalone"), bulk(b"role"), bulk(b"master"),
            bulk(b"modules"), array_reply(vec![]),
        ]),
        "CLIENT" => match a(1).to_ascii_uppercase().as_str() {
            "ID" => int_reply(42),
            _ => simple("OK"),
        },
        "SELECT" | "RESET" | "READONLY" | "READWRITE" | "ASKING" => simple("OK"),
        "AUTH" => {
            let given = args.last().map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
            if cfg.password.as_deref() == Some(given.as_str()) {
                state.authed = true;
                simple("OK")
            } else {
                err_reply("WRONGPASS invalid username-password pair")
            }
        }
        "MULTI" => {
            if state.in_multi {
                err_reply("ERR MULTI calls can not be nested")
            } else {
                state.in_multi = true;
                state.queued.clear();
                simple("OK")
            }
        }
        "DISCARD" => {
            state.in_multi = false;
            state.queued.clear();
            simple("OK")
        }
        "EXEC" => {
            state.in_multi = false;
            let queued = std::mem::take(&mut state.queued);
            let mut replies = Vec::new();
            for q in &queued {
                replies.push(handle(db, cfg, state, self_port, q));
            }
            array_reply(replies)
        }
        "SET" => {
            let key = a(1);
            let upper: Vec<String> = args.iter().map(|v| String::from_utf8_lossy(v).to_ascii_uppercase()).collect();
            if upper.iter().any(|x| x == "KEEPTTL") && key == "oldkeepttl" {
                return err_reply("ERR syntax error");
            }
            db.data.insert(key.clone(), MVal::Str(args.get(2).cloned().unwrap_or_default()));
            if !upper.iter().any(|x| x == "KEEPTTL") {
                db.ttl.remove(&key);
            }
            if let Some(pos) = upper.iter().position(|x| x == "EX") {
                if let Ok(secs) = a(pos + 1).parse::<i64>() {
                    db.ttl.insert(key, secs);
                }
            }
            simple("OK")
        }
        "GET" => match db.data.get(&a(1)) {
            Some(MVal::Str(v)) => bulk(v),
            Some(_) => wrongtype(),
            None => b"$-1\r\n".to_vec(),
        },
        "DEL" => {
            let mut n = 0;
            for k in &args[1..] {
                let k = String::from_utf8_lossy(k).into_owned();
                if db.data.remove(&k).is_some() {
                    db.ttl.remove(&k);
                    n += 1;
                }
            }
            int_reply(n)
        }
        "EXISTS" => int_reply(args[1..].iter().filter(|k| db.data.contains_key(&String::from_utf8_lossy(k).into_owned())).count() as i64),
        "TYPE" => {
            let key = a(1);
            if let Some(t) = db.module_types.get(&key) {
                if db.data.contains_key(&key) {
                    return simple(t);
                }
            }
            simple(db.data.get(&key).map(|v| v.kind()).unwrap_or("none"))
        }
        "TTL" | "PTTL" => {
            let key = a(1);
            if !db.data.contains_key(&key) {
                int_reply(-2)
            } else {
                int_reply(db.ttl.get(&key).copied().unwrap_or(-1))
            }
        }
        "EXPIRE" | "PEXPIRE" => {
            let key = a(1);
            if db.data.contains_key(&key) {
                db.ttl.insert(key, a(2).parse().unwrap_or(0));
                int_reply(1)
            } else {
                int_reply(0)
            }
        }
        "PERSIST" => {
            if db.ttl.remove(&a(1)).is_some() { int_reply(1) } else { int_reply(0) }
        }
        "RENAME" => match db.data.remove(&a(1)) {
            Some(v) => {
                db.data.insert(a(2), v);
                if let Some(t) = db.ttl.remove(&a(1)) {
                    db.ttl.insert(a(2), t);
                }
                if let Some(t) = db.module_types.remove(&a(1)) {
                    db.module_types.insert(a(2), t);
                }
                simple("OK")
            }
            None => err_reply("ERR no such key"),
        },
        "HSET" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::Hash(Vec::new()));
            match entry {
                MVal::Hash(pairs) => {
                    let mut added = 0;
                    let mut i = 2;
                    while i + 1 < args.len() {
                        let (f, v) = (a(i), a(i + 1));
                        if let Some(slot) = pairs.iter_mut().find(|(k, _)| *k == f) {
                            slot.1 = v;
                        } else {
                            pairs.push((f, v));
                            added += 1;
                        }
                        i += 2;
                    }
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "HGET" => match db.data.get(&a(1)) {
            Some(MVal::Hash(pairs)) => pairs
                .iter()
                .find(|(k, _)| *k == a(2))
                .map(|(_, v)| bulk(v.as_bytes()))
                .unwrap_or_else(|| b"$-1\r\n".to_vec()),
            Some(_) => wrongtype(),
            None => b"$-1\r\n".to_vec(),
        },
        "HGETALL" => match db.data.get(&a(1)) {
            Some(MVal::Hash(pairs)) => array_reply(
                pairs.iter().flat_map(|(k, v)| [bulk(k.as_bytes()), bulk(v.as_bytes())]).collect(),
            ),
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "HDEL" => match db.data.get_mut(&a(1)) {
            Some(MVal::Hash(pairs)) => {
                let before = pairs.len();
                let fields: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                pairs.retain(|(k, _)| !fields.contains(k));
                int_reply((before - pairs.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "RPUSH" | "LPUSH" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::List(Vec::new()));
            match entry {
                MVal::List(items) => {
                    for v in &args[2..] {
                        let v = String::from_utf8_lossy(v).into_owned();
                        if cmd == "RPUSH" { items.push(v) } else { items.insert(0, v) }
                    }
                    int_reply(items.len() as i64)
                }
                _ => wrongtype(),
            }
        }
        "LRANGE" => match db.data.get(&a(1)) {
            Some(MVal::List(items)) => {
                let len = items.len() as i64;
                let mut start: i64 = a(2).parse().unwrap_or(0);
                let mut stop: i64 = a(3).parse().unwrap_or(-1);
                if start < 0 { start += len; }
                if stop < 0 { stop += len; }
                let start = start.max(0) as usize;
                let stop = stop.min(len - 1);
                if stop < start as i64 {
                    array_reply(vec![])
                } else {
                    array_reply(items[start..=stop as usize].iter().map(|v| bulk(v.as_bytes())).collect())
                }
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::Set(Vec::new()));
            match entry {
                MVal::Set(members) => {
                    let mut added = 0;
                    for v in &args[2..] {
                        let v = String::from_utf8_lossy(v).into_owned();
                        if !members.contains(&v) {
                            members.push(v);
                            added += 1;
                        }
                    }
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "SMEMBERS" => match db.data.get(&a(1)) {
            Some(MVal::Set(members)) => array_reply(members.iter().map(|v| bulk(v.as_bytes())).collect()),
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SREM" => match db.data.get_mut(&a(1)) {
            Some(MVal::Set(members)) => {
                let before = members.len();
                let vals: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                members.retain(|m| !vals.contains(m));
                int_reply((before - members.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "ZADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::ZSet(Vec::new()));
            match entry {
                MVal::ZSet(pairs) => {
                    let mut added = 0;
                    let mut i = 2;
                    while i + 1 < args.len() {
                        if a(i).eq_ignore_ascii_case("NX") || a(i).eq_ignore_ascii_case("XX") {
                            i += 1;
                            continue;
                        }
                        let score: f64 = a(i).parse().unwrap_or(0.0);
                        let member = a(i + 1);
                        if let Some(slot) = pairs.iter_mut().find(|(m, _)| *m == member) {
                            slot.1 = score;
                        } else {
                            pairs.push((member, score));
                            added += 1;
                        }
                        i += 2;
                    }
                    pairs.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "ZRANGE" => match db.data.get(&a(1)) {
            Some(MVal::ZSet(pairs)) => {
                let len = pairs.len() as i64;
                let mut start: i64 = a(2).parse().unwrap_or(0);
                let mut stop: i64 = a(3).parse().unwrap_or(-1);
                if start < 0 { start += len; }
                if stop < 0 { stop += len; }
                let with_scores = args.iter().any(|v| String::from_utf8_lossy(v).eq_ignore_ascii_case("WITHSCORES"));
                let start = start.max(0) as usize;
                let stop = stop.min(len - 1);
                if stop < start as i64 {
                    array_reply(vec![])
                } else {
                    let mut items = Vec::new();
                    for (m, s) in &pairs[start..=stop as usize] {
                        items.push(bulk(m.as_bytes()));
                        if with_scores {
                            items.push(bulk(format!("{s}").as_bytes()));
                        }
                    }
                    array_reply(items)
                }
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "ZREM" => match db.data.get_mut(&a(1)) {
            Some(MVal::ZSet(pairs)) => {
                let before = pairs.len();
                let vals: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                pairs.retain(|(m, _)| !vals.contains(m));
                int_reply((before - pairs.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "XADD" => {
            let key = a(1);
            let mut id = a(2);
            if id == "*" {
                id = "1700000000000-0".into();
            }
            let mut fields = Vec::new();
            let mut i = 3;
            while i + 1 < args.len() {
                fields.push((a(i), a(i + 1)));
                i += 2;
            }
            let entry = db.data.entry(key).or_insert_with(|| MVal::Stream(Vec::new()));
            match entry {
                MVal::Stream(entries) => {
                    entries.push((id.clone(), fields));
                    bulk(id.as_bytes())
                }
                _ => wrongtype(),
            }
        }
        "XRANGE" => match db.data.get(&a(1)) {
            Some(MVal::Stream(entries)) => {
                let count = args
                    .iter()
                    .position(|v| String::from_utf8_lossy(v).eq_ignore_ascii_case("COUNT"))
                    .and_then(|pos| a(pos + 1).parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                array_reply(
                    entries
                        .iter()
                        .take(count)
                        .map(|(id, fields)| {
                            array_reply(vec![
                                bulk(id.as_bytes()),
                                array_reply(fields.iter().flat_map(|(k, v)| [bulk(k.as_bytes()), bulk(v.as_bytes())]).collect()),
                            ])
                        })
                        .collect(),
                )
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SCAN" | "HSCAN" | "SSCAN" | "ZSCAN" => {
            let (cursor_idx, pattern, count) = {
                let mut pattern = "*".to_string();
                let mut count = 10usize;
                let mut i = if cmd == "SCAN" { 2 } else { 3 };
                while i < args.len() {
                    match a(i).to_ascii_uppercase().as_str() {
                        "MATCH" => pattern = a(i + 1),
                        "COUNT" => count = a(i + 1).parse().unwrap_or(10),
                        _ => {}
                    }
                    i += 2;
                }
                (if cmd == "SCAN" { 1 } else { 2 }, pattern, count.max(1))
            };
            let cursor: usize = a(cursor_idx).parse().unwrap_or(0);
            let items: Vec<String> = match cmd.as_str() {
                "SCAN" => {
                    let mut keys: Vec<String> = db.data.keys().filter(|k| glob_match(&pattern, k)).cloned().collect();
                    keys.sort();
                    keys
                }
                "HSCAN" => match db.data.get(&a(1)) {
                    Some(MVal::Hash(pairs)) => pairs
                        .iter()
                        .filter(|(k, _)| glob_match(&pattern, k))
                        .flat_map(|(k, v)| [k.clone(), v.clone()])
                        .collect(),
                    _ => vec![],
                },
                "SSCAN" => match db.data.get(&a(1)) {
                    Some(MVal::Set(members)) => {
                        let mut m: Vec<String> = members.iter().filter(|x| glob_match(&pattern, x)).cloned().collect();
                        m.sort();
                        m
                    }
                    _ => vec![],
                },
                _ => match db.data.get(&a(1)) {
                    Some(MVal::ZSet(pairs)) => pairs
                        .iter()
                        .filter(|(m, _)| glob_match(&pattern, m))
                        .flat_map(|(m, s)| [m.clone(), format!("{s}")])
                        .collect(),
                    _ => vec![],
                },
            };
            // HSCAN/ZSCAN 按 pair 切批（items 为扁平 kv，count 指 pair 数近似）
            let step = if matches!(cmd.as_str(), "HSCAN" | "ZSCAN") { count * 2 } else { count };
            let end = (cursor + step).min(items.len());
            let batch = if cursor < items.len() { &items[cursor..end] } else { &[][..] };
            let next = if end >= items.len() { 0 } else { end };
            array_reply(vec![
                bulk(next.to_string().as_bytes()),
                array_reply(batch.iter().map(|v| bulk(v.as_bytes())).collect()),
            ])
        }
        "CONFIG" => {
            if a(1).eq_ignore_ascii_case("GET") && a(2).eq_ignore_ascii_case("databases") {
                match cfg.config_databases {
                    Some(n) => array_reply(vec![bulk(b"databases"), bulk(n.to_string().as_bytes())]),
                    None => err_reply("ERR unknown command 'CONFIG'"),
                }
            } else {
                array_reply(vec![])
            }
        }
        "INFO" => {
            let text = format!(
                "# Server\r\nredis_version:7.0.0\r\n# Keyspace\r\ndb0:keys={},expires=1,avg_ttl=0\r\ndb2:keys=3,expires=0\r\nbadline\r\ndbx:keys=9\r\n",
                db.data.len()
            );
            bulk(text.as_bytes())
        }
        "DBSIZE" => int_reply(db.data.len() as i64),
        "FLUSHALL" | "FLUSHDB" => {
            db.data.clear();
            db.ttl.clear();
            simple("OK")
        }
        "OBJECT" => {
            let key = a(2);
            if key == "noenc" || !db.data.contains_key(&key) {
                err_reply("ERR no such key")
            } else {
                bulk(b"embstr")
            }
        }
        "MEMORY" => {
            let key = a(2);
            if key == "nomem" || !db.data.contains_key(&key) {
                err_reply("ERR unknown command 'MEMORY'")
            } else {
                int_reply(100 + key.len() as i64 * 10)
            }
        }
        "DEBUG" => {
            let key = a(2);
            if key == "nodebug" || !db.data.contains_key(&key) {
                err_reply("ERR unknown command 'DEBUG'")
            } else {
                bulk(b"Value at:0x1234 refcount:1 encoding:embstr serializedlength:5 lru:100")
            }
        }
        "DUMP" => {
            let key = a(1);
            if key == "nodump" || !db.data.contains_key(&key) {
                b"$-1\r\n".to_vec()
            } else if key == "bigdump" {
                bulk(&vec![b'x'; 1_100_000])
            } else {
                bulk(format!("DUMPED:{key}").as_bytes())
            }
        }
        "RESTORE" => {
            let key = a(1);
            let ttl_ms: i64 = a(2).parse().unwrap_or(0);
            db.data.insert(key.clone(), MVal::Str(args.get(3).cloned().unwrap_or_default()));
            db.module_types.insert(key.clone(), "restored-type".into());
            if ttl_ms > 0 {
                db.ttl.insert(key, ttl_ms / 1000);
            }
            simple("OK")
        }
        "JSON.GET" => {
            let key = a(1);
            match db.json_docs.get(&key) {
                Some(doc) => bulk(doc.as_bytes()),
                None => b"$-1\r\n".to_vec(),
            }
        }
        "JSON.SET" => {
            let key = a(1);
            db.json_docs.insert(key.clone(), a(3));
            db.data.insert(key.clone(), MVal::Str(b"json".to_vec()));
            db.module_types.insert(key, "ReJSON-RL".into());
            simple("OK")
        }
        "TS.INFO" | "BF.INFO" | "CMS.INFO" | "TDIGEST.INFO" | "TOPK.INFO" => {
            array_reply(vec![bulk(b"totalSamples"), int_reply(10), bulk(b"memoryUsage"), int_reply(1024)])
        }
        "CF.INFO" => err_reply("ERR unknown command 'CF.INFO'"),
        "VCARD" => int_reply(3),
        "STRLEN" => match db.data.get(&a(1)) {
            Some(MVal::Str(v)) => int_reply(v.len() as i64),
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "HLEN" => match db.data.get(&a(1)) {
            Some(MVal::Hash(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "LLEN" => match db.data.get(&a(1)) {
            Some(MVal::List(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "SCARD" => match db.data.get(&a(1)) {
            Some(MVal::Set(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "ZCARD" => match db.data.get(&a(1)) {
            Some(MVal::ZSet(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "XLEN" => match db.data.get(&a(1)) {
            Some(MVal::Stream(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "ROLE" => array_reply(vec![bulk(b"master"), int_reply(0), array_reply(vec![])]),
        "SENTINEL" => {
            if a(1).eq_ignore_ascii_case("masters") {
                // SentinelClient 走 SENTINEL MASTERS，校验 name/ip/port/flags
                match &cfg.sentinel_master {
                    Some((host, port)) => array_reply(vec![array_reply(vec![
                        bulk(b"name"), bulk(b"mymaster"),
                        bulk(b"ip"), bulk(host.as_bytes()),
                        bulk(b"port"), bulk(port.to_string().as_bytes()),
                        bulk(b"flags"), bulk(b"master"),
                    ])]),
                    None => array_reply(vec![]),
                }
            } else if a(1).eq_ignore_ascii_case("get-master-addr-by-name") {
                match a(2).as_str() {
                    "errname" => err_reply("ERR unknown sentinel"),
                    _ => match &cfg.sentinel_master {
                        Some((host, port)) => array_reply(vec![bulk(host.as_bytes()), bulk(port.to_string().as_bytes())]), // 真实哨兵端口为 bulk string
                        None => b"*-1\r\n".to_vec(),
                    },
                }
            } else {
                array_reply(vec![])
            }
        }
        "CLUSTER" => match a(1).to_ascii_uppercase().as_str() {
            "SLOTS" => array_reply(vec![array_reply(vec![
                int_reply(0),
                int_reply(16383),
                array_reply(vec![
                    bulk(b"127.0.0.1"),
                    int_reply(self_port as i64),
                    bulk(b"node-self-id"),
                ]),
            ])]),
            "NODES" => {
                let text = format!(
                    "node-self-id 127.0.0.1:{self_port}@1 myself,master - 0 0 1 connected 0-16383\n\
                     node-slave 127.0.0.1:7001@2 slave node-self-id 0 0 2 connected\n\
                     node-fail 127.0.0.1:7002@3 master,fail - 0 0 3 disconnected\n\
                     short line\n"
                );
                bulk(text.as_bytes())
            }
            "INFO" => bulk(b"cluster_state:ok\r\ncluster_slots_assigned:16384\r\n"),
            _ => err_reply("ERR unknown CLUSTER subcommand"),
        },
        _ => err_reply(&format!("ERR unknown command '{cmd}'")),
    }
}

fn read_command(reader: &mut BufReader<std::net::TcpStream>) -> Option<Vec<Vec<u8>>> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let line = line.trim_end();
    if let Some(n) = line.strip_prefix('*') {
        let n: usize = n.parse().ok()?;
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            let mut header = String::new();
            reader.read_line(&mut header).ok()?;
            let len: i64 = header.trim().strip_prefix('$')?.parse().ok()?;
            if len < 0 {
                args.push(Vec::new());
                continue;
            }
            let mut buf = vec![0u8; len as usize + 2];
            reader.read_exact(&mut buf).ok()?;
            buf.truncate(len as usize);
            args.push(buf);
        }
        Some(args)
    } else if line.is_empty() {
        read_command(reader)
    } else {
        Some(line.split_whitespace().map(|s| s.as_bytes().to_vec()).collect())
    }
}

fn spawn_mock(cfg: MockCfg) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let db = Arc::new(Mutex::new(seed_db()));
    let cfg = Arc::new(cfg);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let db = db.clone();
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                let mut state = ConnState { authed: false, in_multi: false, queued: Vec::new() };
                while let Some(args) = read_command(&mut reader) {
                    let reply = {
                        let mut db = db.lock().unwrap();
                        handle(&mut db, &cfg, &mut state, port, &args)
                    };
                    if writer.write_all(&reply).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            });
        }
    });
    port
}

fn mock_params(port: u16, asset: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(asset.into()),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        extra: json!({"timeout_ms": 5000}),
        ..Default::default()
    }
}

#[tokio::test]
async fn cov_mock_ops_full() {
    let port = spawn_mock(MockCfg { config_databases: Some(4), ..Default::default() });
    let p = mock_params(port, "cov-redis-ops");
    let d = RedisDriver;
    assert_eq!(d.ping(&p).await.unwrap(), "PONG");
    assert_eq!(d.key_type(&p, "name").await.unwrap(), "string");
    assert_eq!(d.key_type(&p, "missing").await.unwrap(), "none");
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    assert_eq!(d.get_string(&p, "missing").await.unwrap(), None);
    d.set_string(&p, "newkey", "v1").await.unwrap();
    assert_eq!(d.get_string(&p, "newkey").await.unwrap().as_deref(), Some("v1"));
    let hash = d.hash_get_all(&p, "user:1").await.unwrap();
    assert_eq!(hash[0].0, "age");
    assert_eq!(d.list_range(&p, "list1", 0, -1).await.unwrap().len(), 4);
    assert_eq!(d.list_range(&p, "list1", 1, 2).await.unwrap(), vec!["b", "c"]);
    assert_eq!(d.set_members(&p, "set1").await.unwrap(), vec!["m1", "m2", "m3"]);
    let z = d.zset_range(&p, "zset1", 0, -1).await.unwrap();
    assert_eq!(z.len(), 3);
    assert_eq!(d.ttl(&p, "ttlkey").await.unwrap(), 500);
    assert_eq!(d.ttl(&p, "missing").await.unwrap(), -2);
    assert_eq!(d.delete(&p, &[]).await.unwrap(), 0);
    assert_eq!(d.delete(&p, &["newkey", "missing"]).await.unwrap(), 1);
    d.rename(&p, "plainkey", "renamed").await.unwrap();
    assert_eq!(d.key_type(&p, "renamed").await.unwrap(), "string");
    assert!(d.rename(&p, "missing", "x").await.is_err());
    let stream = d.stream_range(&p, "stream1", 0).await.unwrap();
    assert_eq!(stream.len(), 2);
    assert_eq!(d.stream_range(&p, "stream1", 1).await.unwrap().len(), 1);
    assert!(d.stream_range(&p, "", 0).await.is_err());
    assert!(d.stream_range(&p, "missing", 0).await.unwrap().is_empty());
    // scan 分页
    let (next, batch) = d.scan_keys(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(batch.len(), 5);
    assert_ne!(next, 0);
    let (next2, batch2) = d.scan_keys(&p, "prefix:*", next, 100).await.unwrap();
    assert_eq!(next2, 0);
    assert_eq!(batch2.len(), 7);
    let (n, b, c) = d.scan_keys_mode(&p, "prefix:*", 0, "fast").await.unwrap();
    assert_eq!((n, c), (0, 1000));
    assert_eq!(b.len(), 12);
    let (_, _, c) = d.scan_keys_mode(&p, "prefix:*", 5, "safe").await.unwrap();
    assert_eq!(c, 100);
    let (_, _, c) = d.scan_keys_mode(&p, "prefix:*", 0, "快速").await.unwrap();
    assert_eq!(c, 1000);
    assert!(d.scan_keys_mode(&p, "*", 0, "weird").await.is_err());
    // formatted get/set
    let v = d.get_value_formatted(&p, "jsonval", None, None).await.unwrap();
    assert_eq!(v["format"], json!("json"));
    let v = d.get_value_formatted(&p, "phpval", None, Some("auto")).await.unwrap();
    assert_eq!(v["format"], json!("php"));
    let v = d.get_value_formatted(&p, "user:1", Some("raw"), Some("text")).await.unwrap();
    assert_eq!(v["value"], json!("hello"));
    assert!(d.get_value_formatted(&p, "", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "missing", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "list1", None, None).await.is_err());
    assert!(d.get_value_formatted(&p, "name", Some("f"), None).await.is_err());
    assert!(d.get_value_formatted(&p, "user:1", Some("nope"), None).await.is_err());
    assert!(d.get_value_formatted(&p, "name", None, Some("yaml")).await.is_err());
    let r = d.set_value_formatted(&p, "fmtkey", None, "json", &json!({"b": 2})).await.unwrap();
    assert_eq!(r["format"], json!("json"));
    // KEEPTTL 失败回退 + TTL 恢复
    d.set_value_formatted(&p, "oldkeepttl", None, "text", &json!("new")).await.unwrap();
    assert_eq!(d.get_string(&p, "oldkeepttl").await.unwrap().as_deref(), Some("new"));
    assert_eq!(d.ttl(&p, "oldkeepttl").await.unwrap(), 100);
    d.set_value_formatted(&p, "user:1", Some("raw"), "text", &json!("world")).await.unwrap();
    assert!(d.set_value_formatted(&p, "", None, "text", &json!("x")).await.is_err());
    assert!(d.set_value_formatted(&p, "k", None, "yaml", &json!("x")).await.is_err());
    // inspect_unknown 全模块
    for key in ["jsonkey", "tskey", "bfkey", "cfkey", "cmskey", "tdkey", "topkkey", "veckey", "weirdkey", "bigdump", "nodump", "noenc", "nomem", "nodebug"] {
        let v = d.inspect_unknown(&p, key).await.unwrap();
        assert_eq!(v["key"], json!(key), "{key}");
    }
    let v = d.inspect_unknown(&p, "jsonkey").await.unwrap();
    assert_eq!(v["editable"], json!(true));
    let v = d.inspect_unknown(&p, "bigdump").await.unwrap();
    assert!(v["dump_size"].as_u64().unwrap() > 1_000_000);
    assert!(d.inspect_unknown(&p, "").await.is_err());
    assert!(d.inspect_unknown(&p, "missing").await.is_err());
    // set_json_value
    d.set_json_value(&p, "jsonkey", r#"{"name":"bob"}"#).await.unwrap();
    assert!(d.set_json_value(&p, "", "{}").await.is_err());
    assert!(d.set_json_value(&p, "jsonkey", "{bad").await.is_err());
    // export/import 往返 + progress + cancel
    let exported = d.export_keys(&p, "user:*").await.unwrap();
    let parsed = parse_exported_keys(&exported).unwrap();
    assert_eq!(parsed.len(), 2);
    let all = d.export_keys(&p, "").await.unwrap();
    assert!(parse_exported_keys(&all).unwrap().len() > 10);
    let imported = d.import_keys(&p, &exported).await.unwrap();
    assert_eq!(imported, 2);
    let dump_import = d
        .import_keys(&p, r#"[{"key":"restored1","type":"weirdtype","ttl":60,"value":{"$dump_b64":"RFVNUA=="}}]"#)
        .await
        .unwrap();
    assert_eq!(dump_import, 1);
    let empty_import = d
        .import_keys(&p, r#"[{"key":"emptyhash","type":"hash","value":{}},{"key":"emptylist","type":"list","value":[]}]"#)
        .await
        .unwrap();
    assert_eq!(empty_import, 2);
    assert!(d.import_keys(&p, "not json").await.is_err());
    let progress = Arc::new(Mutex::new(Vec::new()));
    let progress2 = progress.clone();
    let exported2 = d
        .export_keys_progress(
            &p,
            "prefix:*",
            None,
            Some(Arc::new(move |done, total| progress2.lock().unwrap().push((done, total)))),
        )
        .await
        .unwrap();
    assert_eq!(parse_exported_keys(&exported2).unwrap().len(), 12);
    assert!(!progress.lock().unwrap().is_empty());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(d.export_keys_progress(&p, "*", Some(cancel), None).await.is_err());
    // key_meta 全类型
    for (key, kind) in [
        ("name", "string"), ("user:1", "hash"), ("list1", "list"),
        ("set1", "set"), ("zset1", "zset"), ("stream1", "stream"), ("weirdkey", "weirdtype"),
    ] {
        let v = d.key_meta(&p, key).await.unwrap();
        assert_eq!(v["type"], json!(kind), "{key}");
        assert_eq!(v["exists"], json!(true));
    }
    let v = d.key_meta(&p, "missing").await.unwrap();
    assert_eq!(v["exists"], json!(false));
    let v = d.key_meta(&p, "noenc").await.unwrap();
    assert_eq!(v["encoding"], Value::Null);
    // collection_page
    let v = d.collection_page(&p, "user:1", 0, 2, "").await.unwrap();
    assert!(v["items"].as_array().unwrap().len() <= 2);
    let v = d.collection_page(&p, "set1", 0, 100, "*").await.unwrap();
    assert_eq!(v["total"], json!(3));
    let v = d.collection_page(&p, "zset1", 0, 100, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 3);
    let v = d.collection_page(&p, "list1", 0, 2, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    let v = d.collection_page(&p, "list1", 2, 2, "*").await.unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert!(d.collection_page(&p, "missing", 0, 10, "*").await.is_err());
    assert!(d.collection_page(&p, "name", 0, 10, "*").await.is_err());
    // get_bytes/set_bytes
    let v = d.get_bytes(&p, "binval").await.unwrap();
    assert_eq!(v["exists"], json!(true));
    assert_eq!(v["size"], json!(3));
    let v = d.get_bytes(&p, "missing").await.unwrap();
    assert_eq!(v["exists"], json!(false));
    let n = d.set_bytes(&p, "ttlkey", "aGk=").await.unwrap();
    assert_eq!(n, 2);
    assert_eq!(d.ttl(&p, "ttlkey").await.unwrap(), 500);
    assert!(d.set_bytes(&p, "k", "!!!").await.is_err());
    // big_keys_chunk
    let v = d.big_keys_chunk(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(v["scanned"], json!(10));
    assert!(v["total"].as_i64().unwrap() > 0);
    let v = d.big_keys_chunk(&p, "", 0, 500).await.unwrap();
    assert!(v["items"].as_array().unwrap().len() > 10);
    let v = d.big_keys_chunk(&p, "nomatch:*", 0, 100).await.unwrap();
    assert_eq!(v["scanned"], json!(0));
    evict_cached_connection(&p);
}

#[tokio::test]
async fn cov_mock_driver_session() {
    let port = spawn_mock(MockCfg { config_databases: Some(4), ..Default::default() });
    let p = mock_params(port, "cov-redis-driver");
    let d = RedisDriver;
    assert_eq!(d.kind(), "redis");
    d.test_connection(&p).await.unwrap();
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 4);
    assert_eq!(tree[0].name, "db0 · 42 keys");
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 4);
    assert!(dbs[0].has_children);
    // table_page
    let page = d.table_page(&p, None, "prefix:*", 1, 5).await.unwrap();
    assert_eq!(page.rows.len(), 5);
    assert_eq!(page.total, 12);
    let page = d.table_page(&p, Some("db0"), "prefix:*", 3, 5).await.unwrap();
    assert_eq!(page.rows.len(), 2);
    let page = d.table_page(&p, Some("0"), "", 1, 3).await.unwrap();
    assert_eq!(page.rows.len(), 3);
    let tables = d.list_tables(&p, Some("db0"), None).await.unwrap();
    assert!(tables.iter().any(|t| t.name.starts_with("prefix")));
    let tables = d.list_tables(&p, Some("db0 · 30 keys"), None).await.unwrap();
    assert!(!tables.is_empty());
    let cols = d.list_columns(&p, Some("db0"), None, "prefix").await.unwrap();
    assert_eq!(cols.len(), 12);
    let cols = d.list_columns(&p, None, None, "prefix:*").await.unwrap();
    assert_eq!(cols.len(), 12);
    let cols = d.list_columns(&p, None, None, "*").await.unwrap();
    assert!(cols.len() > 12);
    let cols = d.list_columns(&p, None, None, "").await.unwrap();
    assert!(cols.len() > 12);
    // search
    let found = d.search_objects(&p, "prefix", 5).await.unwrap();
    assert_eq!(found.len(), 5);
    assert!(d.search_objects(&p, "", 5).await.is_err()); // 空关键词明确报错
    let found = d.search_objects(&p, "prefix:0?", 50).await.unwrap();
    assert!(found.is_empty());
    // execute
    let r = d.execute(&p, "PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    let r = d.execute(&p, "SET execkey v").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("OK"));
    let r = d.execute(&p, "DEL execkey").await.unwrap();
    assert_eq!(r[0].affected, 1);
    let r = d.execute(&p, "LRANGE list1 0 -1").await.unwrap();
    assert_eq!(r[0].rows.len(), 4);
    let r = d.execute(&p, "HSET user:9 name carol").await.unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(d.execute(&p, "").await.is_err());
    assert!(d.execute(&p, "NOSUCHCMD x").await.is_err());
    let r = d.execute_limited(&p, "LRANGE list1 0 -1", 2).await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    // readonly
    let mut ro = p.clone();
    ro.asset_id = Some("cov-redis-ro".into());
    ro.extra = json!({"timeout_ms": 5000, "readonly": true});
    assert!(d.execute(&ro, "SET k v").await.is_err());
    assert!(d.execute(&ro, "GET name").await.is_ok());
    // session
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "redis");
    assert_eq!(session.server_id().as_deref(), Some("42"));
    let r = session.execute("PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    session.execute("BEGIN").await.unwrap();
    session.execute("SET txkey 1").await.unwrap();
    let r = session.execute("COMMIT").await.unwrap();
    assert!(!r.is_empty());
    session.execute("BEGIN").await.unwrap();
    session.execute("SET txkey 2").await.unwrap();
    session.execute("ROLLBACK").await.unwrap();
    assert_eq!(d.get_string(&p, "txkey").await.unwrap().as_deref(), Some("1"));
    session.execute("SELECT 0").await.unwrap();
    assert!(session.execute("").await.is_err());
    session.ping().await.unwrap();
    let state = session.state();
    assert_eq!(state.kind, "redis");
    // cancel
    assert!(d.cancel_server_query(&p, "42").await.unwrap());
    assert!(d.cancel_server_query(&p, "notanumber").await.is_err());
    // close 时在 MULTI 中发 DISCARD
    session.execute("BEGIN").await.unwrap();
    session.close().await.unwrap();
    // readonly session
    let mut ro_session = d.open_session(&ro).await.unwrap();
    assert!(ro_session.execute("SET k v").await.is_err());
    assert!(ro_session.execute("GET name").await.is_ok());
    ro_session.close().await.unwrap();
    evict_cached_connection(&p);
    evict_cached_connection(&ro);
}

#[tokio::test]
async fn cov_mock_variants_and_errors() {
    // PING 异常回复
    let port = spawn_mock(MockCfg { ping_reply: Some("HELLO".into()), ..Default::default() });
    let p = mock_params(port, "cov-redis-ping");
    let d = RedisDriver;
    assert!(d.test_connection(&p).await.is_err());
    let mut session = d.open_session(&p).await.unwrap();
    assert!(session.ping().await.is_err());
    session.close().await.unwrap();
    evict_cached_connection(&p);
    // CONFIG 被禁 → metadata 回退 16
    let port = spawn_mock(MockCfg::default());
    let p = mock_params(port, "cov-redis-noconfig");
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 16);
    evict_cached_connection(&p);
    // 认证
    let port = spawn_mock(MockCfg { password: Some("secret".into()), ..Default::default() });
    let mut p = mock_params(port, "cov-redis-auth");
    p.password = Some("secret".into());
    d.test_connection(&p).await.unwrap();
    evict_cached_connection(&p);
    let mut p = mock_params(port, "cov-redis-auth-bad");
    p.password = Some("wrong".into());
    assert!(d.test_connection(&p).await.is_err());
    let p = mock_params(port, "cov-redis-auth-none");
    assert!(d.test_connection(&p).await.is_err());
    // 连接错误分支
    let mut p = mock_params(1, "cov-redis-refused");
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"config": {"params": [{"name": "unknown_param", "value": "1"}]}});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"config": {"encoding": "bogus-encoding"}});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"mode": "weird"});
    assert!(d.test_connection(&p).await.is_err());
    p.extra = json!({"url": "redis://[invalid"});
    assert!(d.test_connection(&p).await.is_err());
    // 缓存命中/evict/clear
    let port = spawn_mock(MockCfg::default());
    let p = mock_params(port, "cov-redis-cache");
    d.test_connection(&p).await.unwrap();
    d.test_connection(&p).await.unwrap();
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    clear_connection_cache();
    d.test_connection(&p).await.unwrap();
    evict_cached_connection(&p);
    // transport 未解析
    let mut p = mock_params(port, "cov-redis-transport");
    p.extra = json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080}});
    assert!(d.test_connection(&p).await.is_err());
    // 哨兵缺主节点名
    let mut p = mock_params(port, "cov-redis-sentinel-noname");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 3000});
    assert!(d.test_connection(&p).await.is_err());
    // 集群 db!=0
    let mut p = mock_params(port, "cov-redis-cluster-db");
    p.extra = json!({"mode": "cluster", "db": 2, "timeout_ms": 3000});
    assert!(d.test_connection(&p).await.is_err());
    // 集群+transport 已解析但无 node_map
    let mut p = mock_params(port, "cov-redis-cluster-transport");
    p.extra = json!({
        "mode": "cluster", "timeout_ms": 3000,
        "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080},
        "transport_resolved": true
    });
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    // 集群种子不可达
    let mut p = mock_params(1, "cov-redis-cluster-dead");
    p.extra = json!({"mode": "cluster", "timeout_ms": 2000});
    assert!(d.test_connection(&p).await.is_err());
    // 哨兵种子不可达
    let mut p = mock_params(1, "cov-redis-sentinel-dead");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 2000, "config": {"sentinelName": "mymaster"}});
    assert!(d.test_connection(&p).await.is_err());
}

#[tokio::test]
async fn cov_mock_sentinel_cluster() {
    // 哨兵正常：mock 同时扮演哨兵与主节点
    let port = spawn_mock(MockCfg {
        sentinel_master: Some(("127.0.0.1".into(), 0)),
        config_databases: Some(2),
        ..Default::default()
    });
    // sentinel_master 端口需为 mock 自身：用第二台指向第一台
    let master_port = port;
    let sentinel_port = spawn_mock(MockCfg {
        sentinel_master: Some(("127.0.0.1".into(), master_port)),
        ..Default::default()
    });
    let d = RedisDriver;
    let mut p = mock_params(sentinel_port, "cov-redis-sentinel");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 5000, "config": {"sentinelName": "mymaster"}});
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    evict_cached_connection(&p);
    // 哨兵查不到主节点
    let port = spawn_mock(MockCfg::default());
    let mut p = mock_params(port, "cov-redis-sentinel-unknown");
    p.extra = json!({"mode": "sentinel", "timeout_ms": 3000, "config": {"sentinelName": "mymaster"}});
    assert!(d.test_connection(&p).await.is_err());
    // 集群正常
    let port = spawn_mock(MockCfg { config_databases: Some(2), ..Default::default() });
    let mut p = mock_params(port, "cov-redis-cluster");
    p.extra = json!({"mode": "cluster", "timeout_ms": 5000});
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    let page = d.table_page(&p, None, "prefix:*", 1, 5).await.unwrap();
    assert_eq!(page.total, 12);
    assert!(d.table_page(&p, Some("db2"), "*", 1, 5).await.is_err());
    let (next, batch) = d.scan_keys(&p, "prefix:*", 0, 5).await.unwrap();
    assert_eq!(batch.len(), 5);
    assert_eq!(next, 5);
    let (next, batch) = d.scan_keys(&p, "prefix:*", 10, 5).await.unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(next, 0);
    let v = d.big_keys_chunk(&p, "prefix:*", 0, 100).await.unwrap();
    assert!(v["items"].as_array().unwrap().len() >= 10);
    let r = d.execute(&p, "PING").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!("PONG"));
    let found = d.search_objects(&p, "prefix", 3).await.unwrap();
    assert_eq!(found.len(), 3);
    let tables = d.list_tables(&p, Some("db0"), None).await.unwrap();
    assert!(!tables.is_empty());
    let cols = d.list_columns(&p, None, None, "prefix").await.unwrap();
    assert_eq!(cols.len(), 12);
    let mut session = d.open_session(&p).await.unwrap();
    session.execute("PING").await.unwrap();
    session.close().await.unwrap();
    evict_cached_connection(&p);
    // 哨兵 via node_map 改写
    let master_port = spawn_mock(MockCfg::default());
    let sentinel_port = spawn_mock(MockCfg {
        sentinel_master: Some(("10.0.0.2".into(), 6379)),
        ..Default::default()
    });
    let mut p = mock_params(26379, "cov-redis-via-map");
    p.host = Some("10.0.0.1".into());
    p.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080,
        "transport_resolved": true,
        "config": {"sentinelName": "mymaster"},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}"),
            "10.0.0.2:6379": format!("127.0.0.1:{master_port}")
        }
    });
    d.test_connection(&p).await.unwrap();
    assert_eq!(d.get_string(&p, "name").await.unwrap().as_deref(), Some("alice"));
    evict_cached_connection(&p);
    // via_map 主节点不在改写表
    let mut p2 = p.clone();
    p2.asset_id = Some("cov-redis-via-map-missing".into());
    p2.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080,
        "transport_resolved": true,
        "config": {"sentinelName": "mymaster"},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}")
        }
    });
    assert!(matches!(d.test_connection(&p2).await, Err(DbError::Unsupported(_))));
    // via_map 第一哨兵不可达、第二成功；第一哨兵查不到、第二成功
    let mut p3 = p.clone();
    p3.asset_id = Some("cov-redis-via-map-retry".into());
    p3.extra = json!({
        "mode": "sentinel", "timeout_ms": 5000,
        "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 18080,
        "transport_resolved": true,
        "sentinel_nodes": ["10.0.0.1:26379"],
        "config": {"sentinelName": "mymaster"},
        "transport_node_map": {
            "10.0.0.1:26379": format!("127.0.0.1:{sentinel_port}"),
            "10.0.0.2:6379": format!("127.0.0.1:{master_port}")
        }
    });
    p3.host = Some("127.0.0.1".into());
    p3.port = Some(1);
    d.test_connection(&p3).await.unwrap();
    evict_cached_connection(&p3);
}
