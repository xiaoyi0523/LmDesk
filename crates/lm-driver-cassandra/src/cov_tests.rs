//! 覆盖率补强测试：纯函数分支、TLS 上下文、原生协议 mock 服务器全路径。

use super::*;
use lm_db::DbSession as _;
use scylla::value::{CqlDate, CqlDecimal, CqlDuration, CqlTime, CqlTimestamp, CqlVarint, Counter};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

fn params(extra: Json) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        extra,
        ..Default::default()
    }
}

const TEST_CERT_PEM: &str = "-----BEGIN CERTIFICATE-----\nMIIDCTCCAfGgAwIBAgIUATL6mDvBTZcdajsMROPzGAi8ZcwwDQYJKoZIhvcNAQEL\nBQAwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTI2MTIyMjIyNTU0OFoXDTM2MTIx\nOTIyNTU0OFowFDESMBAGA1UEAwwJbG9jYWxob3N0MIIBIjANBgkqhkiG9w0BAQEF\nAAOCAQ8AMIIBCgKCAQEAvr4WcUUkpyPaXNwyrwnv5ouTybTZKagReCBBW2ZrC4+V\nH71EU/d6S95pHKmA3KdHjmJeC/QjaM9yhUVRXhuu/64UzBwstwUUzd8ZDF3r/su+\niRwNE9oSf+nZSCkdzJo9Pz2hc1exAHOv+pWgqxil/QZrD+lnwXNE+zspD3gOsnwQ\ne5SHRuEkgkkvnts5DIbyCp0HW+IPC34UDx8UbmPRFo05soMIYbaKj9KyJKf6L0df\nH8poObYIaY3PqkdLBzOZrTbysT8DLETQc/lhxy3A/BlH0ZFd0x7by5YjJjcdq+7L\nj3//HkYmQOSzl40BE90FmxSiYwmhNDzKPNLFfzOEhwIDAQABo1MwUTAdBgNVHQ4E\nFgQUU7CB1gg5OOcXBFjV7anH0uIUAOkwHwYDVR0jBBgwFoAUU7CB1gg5OOcXBFjV\n7anH0uIUAOkwDwYDVR0TAQH/BAUwAwEB/zANBgkqhkiG9w0BAQsFAAOCAQEAdpJd\nFmU09rgkbE/5m4JCVtJbTt0segkvOzw9eAWR4sQlv07STCgsLW07nrY2aMpmmWpx\nzwoWsmaGHd3I0jaXaG7D03ilJbyPGUayvElYGdpur5tO4vqKmhOOzHoYYgaTSqqr\nFDyI/D11iNiNqBviaAIW7IxBbz+iJVPbUR06XXNNaura5BM8clqdR6FjMclZ5nx0\nXIGdFwZcKIurQmKph3qTeW0N5Y72DpQfkDccmBAtn2AUzdqdW7lVY8BlllettCIA\n+W5ijW/3j2RODacghQGn5vKEIr8TiArtzzOJoaCpXCTxvTNwuXF3hLXSfL0fRJo/\nb2sPz7fyydEJpplVGQ==\n-----END CERTIFICATE-----\n";

const TEST_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQC+vhZxRSSnI9pc\n3DKvCe/mi5PJtNkpqBF4IEFbZmsLj5UfvURT93pL3mkcqYDcp0eOYl4L9CNoz3KF\nRVFeG67/rhTMHCy3BRTN3xkMXev+y76JHA0T2hJ/6dlIKR3Mmj0/PaFzV7EAc6/6\nlaCrGKX9BmsP6WfBc0T7OykPeA6yfBB7lIdG4SSCSS+e2zkMhvIKnQdb4g8LfhQP\nHxRuY9EWjTmygwhhtoqP0rIkp/ovR18fymg5tghpjc+qR0sHM5mtNvKxPwMsRNBz\n+WHHLcD8GUfRkV3THtvLliMmNx2r7suPf/8eRiZA5LOXjQET3QWbFKJjCaE0PMo8\n0sV/M4SHAgMBAAECggEAHai0F6fPM7gU97R7oxER/xC8CbS3wczy7nFhiENMKM+K\nOhW1frLwDsUGJiFLOsQ+EatFAWnUabM8FPH63X3Df9lDPZux7kF5gyuKGwytqgBn\nX61/cRNLJh2oHhramdpv5JoCNUuw56eVeQr0ITajdM0fL6m06vUwCDqiP1gFPQZd\nK8MG/m/vfH6TCd9RVu8LYULzbRg62ZXLWYB/iwT1bLlJBqWbgG7sFDQhGVLlDhkx\nuEXbLPmDX7d+M2xcAgRwvh/reHuAQs3HZj8hIHvZDTx4u+hQBbnLcw0IGs7uyAB6\nFNinsD/WG/BPzluGxs6IPXVgF3tyOsCwh5IwhtWNFQKBgQD+DVYETeoqVvUWgqDi\nsmkpudGm2uA5SANjaoiHZjRH3Q6kCxsqUnOwA+v9mJ6DL4a5pmhoaunXh07CNkKN\nQlxflOo2jaBhcbgOWwTd8VlwcelCZ8l54KkpxexAJ1Bf5jmj050z4DUrT1F8UElI\nfFSu5BoojY48eKDnlcREYLOZqwKBgQDANHwqbtLhMA/3ybuRuF/4Nuk6pRCodjO8\ndIJtcPrOuyQUDdwzeLKeYKMId2Mmwuby1iEWNTNOQey04IqnIAH6IlTo2F59mK9l\nQrTMMdmNMYIhnXRWmbKff7qp9iVELHKk5LPKdBoXH3yJpbZ48DqGHoA/DacP0UDJ\ntoalKvU8lQKBgQCLVfUfVzxfDGJPfkWPEBrtb6S0xsbDo+N32y4WVM/Huk4VWqID\njEU2/G+qHtKRULerisEow7qNIwDnM6s8nnDbW2k5kmOsDhrMhM8eiwhqy48LhLDT\nz4v4BT2V0fobHsHuQFmv4gBHSLGAZOhMgSRQ53oRU9H3CJH3cgS7G+5lEQKBgFfQ\n4xYkEldutSz6T6exfK+UrxTrS+QcNWEaPmkwYHdJy58aAgzGTZ3M+1An8/ZGwGwc\n53sVDX7o4fR2TwMyvZSCURcdnHZ351M1mhNdh09aWmFvZjMXACSdoDR9UOOIB01N\nbNPIHg+IhEcDno48/BBBKUklvLmeWqKOsZAPQ4LNAoGBAMrC1iCbYjGbWC3+H/x+\nYuTt/YD9tb5dZrVXZ42EGDXwvAH7DZ0D6oOF41aWY8CHXB5nG6YVRnTeKdemPP/H\ni45VGUzTTQD7lBoRmW8BfwJsoexSOseBzoT3Jwh4Pp3vM4+d6wUETw88sgS398yH\nkwJxj+B47AEC/NhHZFDHE46B\n-----END PRIVATE KEY-----\n";

fn ensure_crypto() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn temp_file(name: &str, content: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "lmdesk-cov-cassandra-{}-{name}",
        std::process::id()
    ));
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn pure_helpers_branches() {
    // host/username/keyspace 空白过滤与 trim
    let p = ConnectionParams {
        host: Some("  ".into()),
        username: Some("  bob ".into()),
        database: Some(" ks ".into()),
        ..Default::default()
    };
    assert_eq!(host(&p), "127.0.0.1");
    assert_eq!(username(&p), Some("bob"));
    assert_eq!(keyspace(&p), Some("ks"));
    let p2 = ConnectionParams {
        username: Some(" ".into()),
        database: Some("".into()),
        ..Default::default()
    };
    assert_eq!(username(&p2), None);
    assert_eq!(keyspace(&p2), None);
    // contact_points: 已带方括号的 IPv6、空数组回退、非字符串项过滤
    let v6 = ConnectionParams {
        host: Some("[::1]".into()),
        port: Some(9043),
        ..Default::default()
    };
    assert_eq!(contact_points(&v6), vec!["[::1]:9043".to_string()]);
    let empty = params(json!({"contact_points": []}));
    assert_eq!(contact_points(&empty), vec!["127.0.0.1:9042".to_string()]);
    let mixed = params(json!({"contact_points": [123, null, " 10.0.0.9:9042 "]}));
    assert_eq!(contact_points(&mixed), vec!["10.0.0.9:9042".to_string()]);
    // percent_encode 保留 unreserved、编码其余（含 UTF-8 字节）
    assert_eq!(percent_encode("Az09-._~"), "Az09-._~");
    assert_eq!(percent_encode("a b/c"), "a%20b%2Fc");
    assert_eq!(percent_encode("é"), "%C3%A9");
    // dsn: 用户无密码、密码空串
    let mut p3 = params(json!({}));
    p3.username = Some("u".into());
    assert_eq!(dsn(&p3), "cassandra://u@127.0.0.1:9042");
    p3.password = Some(String::new());
    assert_eq!(dsn(&p3), "cassandra://u@127.0.0.1:9042");
    // validate_ident / quote_ident / string_literal
    assert!(validate_ident("users").is_ok());
    for bad in ["", "  ", "a;b", "a\"b", "a\0b", "a\nb", "a\rb"] {
        assert!(matches!(validate_ident(bad), Err(DbError::Query(_))), "{bad:?}");
    }
    assert_eq!(quote_ident("MyTable"), "\"MyTable\"");
    assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    assert_eq!(string_literal("o'clock"), "'o''clock'");
    assert_eq!(string_literal("plain"), "'plain'");
    // column_sort_key 四类
    assert_eq!(column_sort_key("partition_key", 2), (0, 2));
    assert_eq!(column_sort_key("clustering", 1), (1, 1));
    assert_eq!(column_sort_key("static", -1), (2, -1));
    assert_eq!(column_sort_key("regular", -1), (3, -1));
    assert_eq!(column_sort_key("whatever", 5), (3, 5));
    // base64 填充分支
    assert_eq!(base64_encode(&[]), "base64:");
    assert_eq!(base64_encode(&[0xff]), "base64:/w==");
    assert_eq!(base64_encode(&[0xff, 0xff]), "base64://8=");
    assert_eq!(base64_encode(&[1, 2, 3, 4]), "base64:AQIDBA==");
    // f64_json 非有限走字符串
    assert_eq!(f64_json(1.5), json!(1.5));
    assert_eq!(f64_json(f64::NAN), json!("NaN"));
    assert_eq!(f64_json(f64::INFINITY), json!("inf"));
    assert_eq!(f64_json(f64::NEG_INFINITY), json!("-inf"));
    // text_cell/int_cell 越界与非文本
    let result = QueryResult::new(
        vec!["a".into(), "b".into()],
        vec![vec![json!("x"), json!(7)], vec![json!(null), json!("s")]],
    );
    assert_eq!(text_cell(&result, 0, 0), "x");
    assert_eq!(text_cell(&result, 9, 0), "");
    assert_eq!(text_cell(&result, 0, 9), "");
    assert_eq!(text_cell(&result, 1, 0), "");
    assert_eq!(int_cell(&result, 0, 1), 7);
    assert_eq!(int_cell(&result, 9, 1), -1);
    assert_eq!(int_cell(&result, 1, 1), -1);
    // decimal scale=0 / 负数 / 负 scale 负数 / 恰好等长
    assert_eq!(decimal_to_string(&[0x7b], 0), "123");
    assert_eq!(decimal_to_string(&[0x85], 2), "-1.23");
    assert_eq!(decimal_to_string(&[0x85], -1), "-1230");
    assert_eq!(decimal_to_string(&[0x7b], 3), "0.123");
    assert_eq!(decimal_to_string(&[0], 2), "0.00");
    // time_to_string 分数尾零与整秒
    assert_eq!(time_to_string(86_399_999_999_999), "23:59:59.999999999");
    assert_eq!(time_to_string(3_600_000_000_000), "01:00:00");
    assert_eq!(time_to_string(1_500_000_000), "00:00:01.5");
    // split_cql UNLOGGED/COUNTER BATCH 与空
    let unlogged = "BEGIN UNLOGGED BATCH INSERT INTO t (a) VALUES (1); APPLY BATCH;";
    assert_eq!(split_cql(unlogged), vec![unlogged.to_string()]);
    let counter = "begin counter batch update t set c = c + 1; apply batch;";
    assert_eq!(split_cql(counter), vec![counter.to_string()]);
    assert!(split_cql("  ; ; ").is_empty());
    // parse_use_keyspace 空/多词/转义引号/分号尾
    assert_eq!(parse_use_keyspace("USE"), None);
    assert_eq!(parse_use_keyspace("USE a b"), None);
    assert_eq!(parse_use_keyspace("USE ks;"), Some("ks".into()));
    assert_eq!(parse_use_keyspace("use \"a\"\"b\""), Some("a\"b".into()));
    assert_eq!(parse_use_keyspace(""), None);
    // paging_cache_key 无 asset_id 走 host:port:user
    let key = paging_cache_key(&p3, "ks", "t", 10);
    assert_eq!(key, "127.0.0.1:9042:u|ks|t|10");
}

#[test]
fn cql_value_all_variants() {
    use std::net::IpAddr;
    assert_eq!(cql_value_to_json(&CqlValue::Ascii("a".into())), json!("a"));
    assert_eq!(cql_value_to_json(&CqlValue::Counter(Counter(-9))), json!(-9));
    assert_eq!(
        cql_value_to_json(&CqlValue::Date(CqlDate(0))),
        json!("<date out of range: 0>")
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Date(CqlDate(u32::MAX))),
        json!("<date out of range: 4294967295>")
    );
    assert_eq!(cql_value_to_json(&CqlValue::Double(2.5)), json!(2.5));
    assert_eq!(cql_value_to_json(&CqlValue::Double(f64::NAN)), json!("NaN"));
    assert_eq!(cql_value_to_json(&CqlValue::Float(0.5)), json!(0.5));
    assert_eq!(
        cql_value_to_json(&CqlValue::Float(f32::INFINITY)),
        json!("inf")
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Duration(CqlDuration {
            months: 1,
            days: 2,
            nanoseconds: 3
        })),
        json!("1mo2d3ns")
    );
    assert_eq!(cql_value_to_json(&CqlValue::Empty), json!(""));
    assert_eq!(cql_value_to_json(&CqlValue::BigInt(-1)), json!(-1));
    assert_eq!(cql_value_to_json(&CqlValue::SmallInt(3)), json!(3));
    assert_eq!(cql_value_to_json(&CqlValue::TinyInt(-4)), json!(-4));
    assert_eq!(
        cql_value_to_json(&CqlValue::Timestamp(CqlTimestamp(i64::MAX))),
        json!(format!("<timestamp out of range: {}>", i64::MAX))
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Inet("10.0.0.1".parse::<IpAddr>().unwrap())),
        json!("10.0.0.1")
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Set(vec![CqlValue::Text("x".into())])),
        json!(["x"])
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Vector(vec![CqlValue::Float(1.0)])),
        json!([1.0])
    );
    // Map 非标量键 → 键值对数组
    assert_eq!(
        cql_value_to_json(&CqlValue::Map(vec![(
            CqlValue::List(vec![CqlValue::Int(1)]),
            CqlValue::Text("v".into())
        )])),
        json!([[[1], "v"]])
    );
    // Map 重复键 → 键值对数组
    assert_eq!(
        cql_value_to_json(&CqlValue::Map(vec![
            (CqlValue::Text("k".into()), CqlValue::Int(1)),
            (CqlValue::Text("k".into()), CqlValue::Int(2)),
        ])),
        json!([["k", 1], ["k", 2]])
    );
    // Map 标量键全家
    for (key, expect) in [
        (CqlValue::Ascii("a".into()), "a"),
        (CqlValue::Boolean(true), "true"),
        (CqlValue::Int(1), "1"),
        (CqlValue::BigInt(2), "2"),
        (CqlValue::SmallInt(3), "3"),
        (CqlValue::TinyInt(4), "4"),
        (CqlValue::Counter(Counter(5)), "5"),
        (
            CqlValue::Inet("::1".parse::<IpAddr>().unwrap()),
            "::1",
        ),
    ] {
        assert_eq!(
            cql_value_to_json(&CqlValue::Map(vec![(key, CqlValue::Int(0))])),
            json!({ expect: 0 })
        );
    }
    assert_eq!(map_key_to_string(&CqlValue::Double(1.0)), None);
    assert_eq!(map_key_to_string(&CqlValue::Empty), None);
    // UDT 含 null 字段
    assert_eq!(
        cql_value_to_json(&CqlValue::UserDefinedType {
            keyspace: "ks".into(),
            name: "addr".into(),
            fields: vec![
                ("city".into(), Some(CqlValue::Text("武汉".into()))),
                ("zip".into(), None),
            ],
        }),
        json!({"city": "武汉", "zip": null})
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Time(CqlTime(3_723_000_000_000))),
        json!("01:02:03")
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Decimal(
            CqlDecimal::from_signed_be_bytes_slice_and_exponent(&[0x30, 0x39], 2)
        )),
        json!("123.45")
    );
    assert_eq!(
        cql_value_to_json(&CqlValue::Varint(
            CqlVarint::from_signed_bytes_be_slice(&[0])
        )),
        json!("0")
    );
}

#[test]
fn session_builder_branches() {
    ensure_crypto();
    // 参数表全下发
    let p = params(json!({"config": {"params": [
        {"name": "datacenter", "value": "dc1"},
        {"name": "keyspace", "value": "app_ks"},
        {"name": "tcp_nodelay", "value": "true"},
        {"name": "keepalive_interval_secs", "value": "30"}
    ]}}));
    assert!(session_builder(&p).is_ok());
    let p = params(json!({"params": {"tcp_nodelay": "0", "keepalive_interval_secs": "5"}}));
    assert!(session_builder(&p).is_ok());
    // keepalive 非法
    let p = params(json!({"params": {"keepalive_interval_secs": "abc"}}));
    assert!(matches!(session_builder(&p), Err(DbError::Connection(_))));
    // 未知参数报错
    let p = params(json!({"params": {"bogus": "1"}}));
    assert!(matches!(session_builder(&p), Err(DbError::Unsupported(_))));
    // keyspace 参数非法 → Connection（Query 映射）
    let p = params(json!({"params": {"keyspace": "bad;ks"}}));
    assert!(matches!(session_builder(&p), Err(DbError::Connection(_))));
    // datacenter extra 空白忽略
    let p = params(json!({"datacenter": "  "}));
    assert!(session_builder(&p).is_ok());
    // 用户名无密码
    let mut p = params(json!({}));
    p.username = Some("onlyuser".into());
    assert!(session_builder(&p).is_ok());
    // transport 未解析 → Unsupported
    let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
    assert!(matches!(session_builder(&p), Err(DbError::Unsupported(_))));
    // transport 已解析 + contact_points 组合拒绝
    let p = params(json!({
        "transport_resolved": true,
        "contact_points": ["127.0.0.1:9042"],
        "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}
    }));
    assert!(matches!(session_builder(&p), Err(DbError::Unsupported(_))));
    // SSL key_password → Unsupported（需 cert/key 文件存在过 check_cert_files）
    let cert = temp_file("cert.pem", TEST_CERT_PEM);
    let key = temp_file("key.pem", TEST_KEY_PEM);
    let p = params(json!({"config": {
        "sslEnabled": true, "sslCert": cert, "sslKey": key, "sslKeyPassword": "pw"
    }}));
    assert!(matches!(session_builder(&p), Err(DbError::Unsupported(_))));
    // SSL cert/key 不成对 → Connection
    let p = params(json!({"config": {"sslEnabled": true, "sslCert": cert}}));
    assert!(matches!(session_builder(&p), Err(DbError::Connection(_))));
    let p = params(json!({"config": {"sslEnabled": true, "sslKey": key}}));
    assert!(matches!(session_builder(&p), Err(DbError::Connection(_))));
    // SSL 全套（CA+cert+key）构建成功
    let p = params(json!({"config": {
        "sslEnabled": true, "sslCa": cert, "sslCert": cert, "sslKey": key
    }}));
    assert!(session_builder(&p).is_ok());
    // SSL 仅启用无证书（系统根 + no client auth）
    let p = params(json!({"config": {"sslEnabled": true}}));
    assert!(session_builder(&p).is_ok());
    // encoding 非法
    let p = params(json!({"config": {"encoding": "不存在的编码xyz"}}));
    assert!(session_builder(&p).is_err());
}

#[test]
fn tls_context_branches() {
    ensure_crypto();
    let cert = temp_file("tls-cert.pem", TEST_CERT_PEM);
    let key = temp_file("tls-key.pem", TEST_KEY_PEM);
    let garbage = temp_file("garbage.pem", "not a pem at all");
    let bad_b64 = temp_file(
        "badb64.pem",
        "-----BEGIN CERTIFICATE-----\n!!!not-base64!!!\n-----END CERTIFICATE-----\n",
    );
    let fake_cert = temp_file(
        "fake.pem",
        "-----BEGIN CERTIFICATE-----\naGVsbG8=\n-----END CERTIFICATE-----\n",
    );
    let ssl = |ca: Option<String>, cert: Option<String>, key: Option<String>, verify| {
        lm_db::SslConfig {
            enabled: true,
            verify,
            ca,
            cert,
            key,
            key_password: None,
            host_name: None,
        }
    };
    use lm_db::SslVerify::*;
    // CA 不存在
    assert!(matches!(
        tls_context(&ssl(Some("/nonexistent/ca.pem".into()), None, None, VerifyCa)),
        Err(DbError::Connection(_))
    ));
    // CA 无证书内容（空 roots 也能建？roots.add 不被调用 → Ok）
    let _ = tls_context(&ssl(Some(garbage.clone()), None, None, VerifyCa));
    // CA base64 坏 → 解析失败
    assert!(matches!(
        tls_context(&ssl(Some(bad_b64), None, None, VerifyCa)),
        Err(DbError::Connection(_))
    ));
    // CA 证书字节不合法 → roots.add 失败
    assert!(matches!(
        tls_context(&ssl(Some(fake_cert.clone()), None, None, VerifyCa)),
        Err(DbError::Connection(_))
    ));
    // CA 真证书
    assert!(tls_context(&ssl(Some(cert.clone()), None, None, VerifyCa)).is_ok());
    // 无 CA 系统根
    assert!(tls_context(&ssl(None, None, None, VerifyFull)).is_ok());
    // RequiredNoVerify 走 NoVerify 校验器
    assert!(tls_context(&ssl(None, None, None, RequiredNoVerify)).is_ok());
    // client cert 不存在 / key 不存在
    assert!(matches!(
        tls_context(&ssl(None, Some("/nonexistent/c.pem".into()), Some(key.clone()), VerifyCa)),
        Err(DbError::Connection(_))
    ));
    assert!(matches!(
        tls_context(&ssl(None, Some(cert.clone()), Some("/nonexistent/k.pem".into()), VerifyCa)),
        Err(DbError::Connection(_))
    ));
    // client cert 解析失败
    assert!(matches!(
        tls_context(&ssl(
            None,
            Some(temp_file("badcert.pem", "-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----\n")),
            Some(key.clone()),
            VerifyCa
        )),
        Err(DbError::Connection(_))
    ));
    // client key 解析失败
    assert!(matches!(
        tls_context(&ssl(
            None,
            Some(cert.clone()),
            Some(temp_file("badkey.pem", "-----BEGIN PRIVATE KEY-----\n!!!\n-----END PRIVATE KEY-----\n")),
            VerifyCa
        )),
        Err(DbError::Connection(_))
    ));
    // key 文件无私钥
    assert!(matches!(
        tls_context(&ssl(None, Some(cert.clone()), Some(garbage.clone()), VerifyCa)),
        Err(DbError::Connection(_))
    ));
    // cert/key 匹配成功
    assert!(tls_context(&ssl(None, Some(cert.clone()), Some(key.clone()), VerifyCa)).is_ok());
    // cert 为假证书 + 真 key → 不匹配
    assert!(matches!(
        tls_context(&ssl(None, Some(fake_cert), Some(key), VerifyCa)),
        Err(DbError::Connection(_))
    ));
}


// —— 以下为按主题拆分出的子模块 ——
mod mock_codec;
#[allow(unused_imports)] use mock_codec::*;
mod mock_dispatch;
#[allow(unused_imports)] use mock_dispatch::*;
mod mock_cases;
#[allow(unused_imports)] use mock_cases::*;
