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
        (" CLUSTER ", RedisMode::Cluster),
    ] {
        let p = params(json!({"config": {"redisMode": raw}}));
        assert_eq!(redis_mode(&p).unwrap(), want, "{raw}");
    }
    assert_eq!(redis_mode(&params(json!({"mode": "sentinel"}))).unwrap(), RedisMode::Sentinel);
    assert_eq!(redis_mode(&params(json!({}))).unwrap(), RedisMode::Single);
    assert!(redis_mode(&params(json!({"mode": "weird"}))).is_err());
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
        "config": {"clusterNodes": [{"name": "10.0.0.11", "value": "7002"}, {"name": "bad", "value": "xx"}]}}));
    let nodes = seed_nodes(&p).unwrap();
    assert!(nodes.contains(&("10.0.0.9".to_string(), 7000)));
    assert!(nodes.contains(&("10.0.0.10".to_string(), 7001)));
    assert!(nodes.contains(&("10.0.0.11".to_string(), 7002)));
    // 无 host 且无节点报错；只有节点可
    let mut p = params(json!({}));
    p.host = None;
    assert!(seed_nodes(&p).is_err());
    let mut p = params(json!({"nodes": ["10.0.0.1:6379"]}));
    p.host = Some("  ".into());
    assert_eq!(seed_nodes(&p).unwrap(), vec![("10.0.0.1".to_string(), 6379)]);
    // db_index 全来源
    assert_eq!(db_index(&params(json!({"db": 3}))), 3);
    assert_eq!(db_index(&params(json!({"db_index": 4}))), 4);
    assert_eq!(db_index(&params(json!({"db": 300}))), 0);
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
    // node_url 全组合（SSL/insecure 由 params 的 ssl_mode 决定）
    let plain = params(json!({}));
    let tls = params(json!({"ssl_mode": "verify_ca"}));
    let insecure = params(json!({"ssl_mode": "require"}));
    assert_eq!(node_url(&plain, "h", 6379, None, None, Some(0), true), "redis://h:6379/0");
    assert_eq!(
        node_url(&tls, "h", 6379, Some("u"), Some("p@ss"), Some(2), true),
        "rediss://u:p%40ss@h:6379/2"
    );
    assert_eq!(
        node_url(&plain, "h", 6379, None, Some("p"), Some(0), false),
        "redis://:******@h:6379/0"
    );
    assert_eq!(
        node_url(&insecure, "::1", 6379, Some("u"), None, Some(0), true),
        "rediss://u@[::1]:6379/0#insecure"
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
    // tls_certificates 分支
    assert!(tls_certificates(&params(json!({}))).unwrap().is_none());
    let p = params(json!({"ssl_mode": "require", "config": {"sslKeyPassword": "pw", "sslCert": "/tmp/x", "sslKey": "/tmp/y"}}));
    assert!(matches!(tls_certificates(&p), Err(DbError::Unsupported(_))));
    let p = params(json!({"ssl_mode": "require", "config": {"sslCert": "/tmp/x"}}));
    assert!(tls_certificates(&p).is_err());
    let p = params(json!({"ssl_mode": "require"}));
    assert!(tls_certificates(&p).unwrap().is_none());
    let dir = std::env::temp_dir().join(format!("lmdesk-redis-cov-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    std::fs::write(&ca, b"CA").unwrap();
    std::fs::write(&cert, b"CERT").unwrap();
    std::fs::write(&key, b"KEY").unwrap();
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
    // redis 0.32 未导出 BigInt/ServerError 类型，经 RESP 解析构造同分支
    let big = redis::parse_redis_value(b"(123456789012345678901234567890\r\n").unwrap();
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
    // 裸数组按 ArrayList 构造，解回带 $java_class/items 的对象形状
    // （与 format.rs 既有往返测试同口径，不还原成裸数组）
    let bytes = encode_value(ValueFormat::Java, &json!([1, "a", true])).unwrap();
    let back = decode_value(&bytes, Some(ValueFormat::Java)).unwrap();
    assert_eq!(back.value["$java_class"], json!("java.util.ArrayList"));
    assert_eq!(back.value["items"].as_array().unwrap().len(), 3);
    assert_eq!(back.value["items"][1], json!("a"));
}


use std::collections::HashMap as StdMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

// —— 以下为按主题拆分出的子模块 ——
mod mock_server;
#[allow(unused_imports)] use mock_server::*;
mod mock_cases;
#[allow(unused_imports)] use mock_cases::*;
