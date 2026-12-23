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

// ---------------------------------------------------------------------------
// Cassandra 原生协议 mock 服务器（v4 帧）
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MockCfg {
    auth_required: bool,
    queries: Mutex<Vec<String>>,
}

struct MockServer {
    port: u16,
    cfg: Arc<MockCfg>,
}

fn w_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
fn w_long_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as i32).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
fn w_bytes(out: &mut Vec<u8>, b: Option<&[u8]>) {
    match b {
        Some(b) => {
            out.extend_from_slice(&(b.len() as i32).to_be_bytes());
            out.extend_from_slice(b);
        }
        None => out.extend_from_slice(&(-1i32).to_be_bytes()),
    }
}
fn w_short_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u16).to_be_bytes());
    out.extend_from_slice(b);
}

/// 列类型编码：(type_id, 附加参数字节)
fn type_bytes(ty: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let id: u16 = match ty {
        "ascii" => 0x0001,
        "bigint" => 0x0002,
        "blob" => 0x0003,
        "boolean" => 0x0004,
        "counter" => 0x0005,
        "decimal" => 0x0006,
        "double" => 0x0007,
        "float" => 0x0008,
        "int" => 0x0009,
        "text" => 0x000d,
        "timestamp" => 0x000b,
        "uuid" => 0x000c,
        "varchar" => 0x000d,
        "varint" => 0x000e,
        "timeuuid" => 0x000f,
        "inet" => 0x0010,
        "date" => 0x0011,
        "time" => 0x0012,
        "smallint" => 0x0013,
        "tinyint" => 0x0014,
        "duration" => 0x0015,
        _ => panic!("unknown type {ty}"),
    };
    out.extend_from_slice(&id.to_be_bytes());
    out
}

#[derive(Clone)]
enum ColType {
    Simple(&'static str),
    List(Box<ColType>),
    Set(Box<ColType>),
    Map(Box<ColType>, Box<ColType>),
    Tuple(Vec<ColType>),
    Udt(&'static str, &'static str, Vec<(&'static str, ColType)>),
}

fn write_col_type(out: &mut Vec<u8>, ty: &ColType) {
    match ty {
        ColType::Simple(name) => out.extend_from_slice(&type_bytes(name)),
        ColType::List(inner) => {
            out.extend_from_slice(&0x0020u16.to_be_bytes());
            write_col_type(out, inner);
        }
        ColType::Map(k, v) => {
            out.extend_from_slice(&0x0021u16.to_be_bytes());
            write_col_type(out, k);
            write_col_type(out, v);
        }
        ColType::Set(inner) => {
            out.extend_from_slice(&0x0022u16.to_be_bytes());
            write_col_type(out, inner);
        }
        ColType::Udt(ks, name, fields) => {
            out.extend_from_slice(&0x0030u16.to_be_bytes());
            w_string(out, ks);
            w_string(out, name);
            out.extend_from_slice(&(fields.len() as u16).to_be_bytes());
            for (fname, fty) in fields {
                w_string(out, fname);
                write_col_type(out, fty);
            }
        }
        ColType::Tuple(items) => {
            out.extend_from_slice(&0x0031u16.to_be_bytes());
            out.extend_from_slice(&(items.len() as u16).to_be_bytes());
            for item in items {
                write_col_type(out, item);
            }
        }
    }
}

type Cell = Option<Vec<u8>>;
type RowData = Vec<Cell>;

fn text_cell_bytes(s: &str) -> Cell {
    Some(s.as_bytes().to_vec())
}
fn int_cell_bytes(v: i32) -> Cell {
    Some(v.to_be_bytes().to_vec())
}

/// RESULT Rows 帧体。paging_offset 为 Some 时带 has_more + paging state。
fn rows_body(
    ks: &str,
    table: &str,
    cols: &[(&str, ColType)],
    rows: &[RowData],
    paging_offset: Option<i32>,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&2i32.to_be_bytes()); // kind Rows
    let flags: i32 = if paging_offset.is_some() { 0x0002 } else { 0 };
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&(cols.len() as i32).to_be_bytes());
    if let Some(offset) = paging_offset {
        w_bytes(&mut out, Some(&offset.to_be_bytes()));
    }
    for (name, ty) in cols {
        w_string(&mut out, ks);
        w_string(&mut out, table);
        w_string(&mut out, name);
        write_col_type(&mut out, ty);
    }
    out.extend_from_slice(&(rows.len() as i32).to_be_bytes());
    for row in rows {
        for cell in row {
            w_bytes(&mut out, cell.as_deref());
        }
    }
    out
}

fn void_body() -> Vec<u8> {
    1i32.to_be_bytes().to_vec()
}

fn error_body(code: i32, msg: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&code.to_be_bytes());
    w_string(&mut out, msg);
    out
}

fn frame(stream: i16, opcode: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x84, 0];
    out.extend_from_slice(&stream.to_be_bytes());
    out.push(opcode);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn u8(&mut self) -> u8 {
        let v = self.buf.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        v
    }
    fn u16(&mut self) -> u16 {
        let v = u16::from_be_bytes([
            self.buf.get(self.pos).copied().unwrap_or(0),
            self.buf.get(self.pos + 1).copied().unwrap_or(0),
        ]);
        self.pos += 2;
        v
    }
    fn i32(&mut self) -> i32 {
        let mut b = [0u8; 4];
        for (i, byte) in b.iter_mut().enumerate() {
            *byte = self.buf.get(self.pos + i).copied().unwrap_or(0);
        }
        self.pos += 4;
        i32::from_be_bytes(b)
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let len = self.i32();
        if len < 0 {
            return None;
        }
        let start = self.pos;
        self.pos += len as usize;
        Some(self.buf.get(start..self.pos).unwrap_or(&[]).to_vec())
    }
    fn short_bytes(&mut self) -> Vec<u8> {
        let len = self.u16() as usize;
        let start = self.pos;
        self.pos += len;
        self.buf.get(start..self.pos).unwrap_or(&[]).to_vec()
    }
    fn string(&mut self) -> String {
        String::from_utf8_lossy(&self.short_bytes()).into_owned()
    }
    fn long_string(&mut self) -> String {
        String::from_utf8_lossy(&self.bytes().unwrap_or_default()).into_owned()
    }
}

/// 解析 QUERY/EXECUTE 的 query params，返回 (page_size, paging_offset)。
fn parse_query_params(r: &mut Reader) -> (Option<i32>, Option<i32>) {
    let _consistency = r.u16();
    let flags = r.u8();
    if flags & 0x01 != 0 {
        let count = r.u16();
        for _ in 0..count {
            if flags & 0x40 != 0 {
                let _name = r.string();
            }
            let _value = r.bytes();
        }
    }
    let page_size = if flags & 0x04 != 0 { Some(r.i32()) } else { None };
    let paging = if flags & 0x08 != 0 {
        r.bytes()
            .filter(|b| b.len() == 4)
            .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    } else {
        None
    };
    (page_size, paging)
}

fn paged(
    ks: &str,
    table: &str,
    cols: &[(&str, ColType)],
    all_rows: Vec<RowData>,
    page_size: Option<i32>,
    paging_offset: Option<i32>,
) -> Vec<u8> {
    let offset = paging_offset.unwrap_or(0).max(0) as usize;
    let size = page_size.filter(|s| *s > 0).map(|s| s as usize);
    match size {
        Some(size) if offset + size < all_rows.len() => {
            let slice = &all_rows[offset..offset + size];
            rows_body(ks, table, cols, slice, Some((offset + size) as i32))
        }
        Some(size) => {
            let end = (offset + size).min(all_rows.len());
            let slice = if offset <= all_rows.len() {
                &all_rows[offset..end]
            } else {
                &[]
            };
            rows_body(ks, table, cols, slice, None)
        }
        None => rows_body(ks, table, cols, &all_rows, None),
    }
}

fn uuid_bytes() -> Vec<u8> {
    vec![
        0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x42, 0x34, 0x92, 0x34, 0x12, 0x34, 0x56, 0x78, 0x9a,
        0xbc,
    ]
}

fn collection_bytes(items: &[Cell]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as i32).to_be_bytes());
    for item in items {
        w_bytes(&mut out, item.as_deref());
    }
    out
}

fn alltypes_row() -> (Vec<(&'static str, ColType)>, RowData) {
    use ColType::*;
    let cols: Vec<(&str, ColType)> = vec![
        ("c_ascii", Simple("ascii")),
        ("c_bigint", Simple("bigint")),
        ("c_blob", Simple("blob")),
        ("c_bool", Simple("boolean")),
        ("c_counter", Simple("counter")),
        ("c_decimal", Simple("decimal")),
        ("c_double", Simple("double")),
        ("c_float", Simple("float")),
        ("c_inet", Simple("inet")),
        ("c_int", Simple("int")),
        ("c_list", List(Box::new(Simple("int")))),
        (
            "c_map",
            Map(Box::new(Simple("varchar")), Box::new(Simple("int"))),
        ),
        ("c_set", Set(Box::new(Simple("varchar")))),
        ("c_text", Simple("text")),
        ("c_ts", Simple("timestamp")),
        ("c_timeuuid", Simple("timeuuid")),
        ("c_uuid", Simple("uuid")),
        ("c_varchar", Simple("varchar")),
        ("c_varint", Simple("varint")),
        ("c_date", Simple("date")),
        ("c_time", Simple("time")),
        ("c_smallint", Simple("smallint")),
        ("c_tinyint", Simple("tinyint")),
        ("c_duration", Simple("duration")),
        (
            "c_tuple",
            Tuple(vec![Simple("int"), Simple("varchar")]),
        ),
        (
            "c_map_dup",
            Map(Box::new(Simple("int")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_uuid",
            Map(Box::new(Simple("uuid")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_timeuuid",
            Map(Box::new(Simple("timeuuid")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_inet",
            Map(Box::new(Simple("inet")), Box::new(Simple("varchar"))),
        ),
        (
            "c_udt",
            Udt(
                "app_ks",
                "addr",
                vec![("city", Simple("varchar")), ("zip", Simple("int"))],
            ),
        ),
        ("c_null", Simple("varchar")),
    ];
    // decimal: scale i32 + varint bytes(12345)
    let mut decimal = Vec::new();
    decimal.extend_from_slice(&2i32.to_be_bytes());
    decimal.extend_from_slice(&[0x30, 0x39]);
    // duration: vint(zigzag) months=1 days=2 nanos=3
    let duration = vec![0x02, 0x04, 0x06];
    // tuple: 逐元素 bytes
    let mut tuple = Vec::new();
    w_bytes(&mut tuple, Some(&7i32.to_be_bytes()));
    w_bytes(&mut tuple, Some(b"seven"));
    // map dup keys
    let mut map_dup = Vec::new();
    map_dup.extend_from_slice(&2i32.to_be_bytes());
    for v in ["a", "b"] {
        w_bytes(&mut map_dup, Some(&1i32.to_be_bytes()));
        w_bytes(&mut map_dup, Some(v.as_bytes()));
    }
    let mut map_uuid = Vec::new();
    map_uuid.extend_from_slice(&1i32.to_be_bytes());
    w_bytes(&mut map_uuid, Some(&uuid_bytes()));
    w_bytes(&mut map_uuid, Some(b"u"));
    let mut map_inet = Vec::new();
    map_inet.extend_from_slice(&1i32.to_be_bytes());
    w_bytes(&mut map_inet, Some(&[10, 0, 0, 1]));
    w_bytes(&mut map_inet, Some(b"ip"));
    let mut udt = Vec::new();
    w_bytes(&mut udt, Some("武汉".as_bytes()));
    w_bytes(&mut udt, None);
    let row: RowData = vec![
        text_cell_bytes("ascii-val"),
        Some(9_000_000_000i64.to_be_bytes().to_vec()),
        Some(vec![1, 2, 3]),
        Some(vec![1]),
        Some(42i64.to_be_bytes().to_vec()),
        Some(decimal),
        Some(2.5f64.to_be_bytes().to_vec()),
        Some(0.5f32.to_be_bytes().to_vec()),
        Some(vec![192, 168, 1, 1]),
        int_cell_bytes(-7),
        Some(collection_bytes(&[int_cell_bytes(1), int_cell_bytes(2)])),
        Some({
            let mut m = Vec::new();
            m.extend_from_slice(&1i32.to_be_bytes());
            w_bytes(&mut m, Some(b"k"));
            w_bytes(&mut m, Some(&1i32.to_be_bytes()));
            m
        }),
        Some(collection_bytes(&[text_cell_bytes("s1")])),
        text_cell_bytes("text-val"),
        Some(0i64.to_be_bytes().to_vec()),
        Some(uuid_bytes()),
        Some(uuid_bytes()),
        text_cell_bytes("varchar-val"),
        Some(vec![0x01, 0x00]),
        Some((1u32 << 31).to_be_bytes().to_vec()),
        Some(3_723_500_000_000i64.to_be_bytes().to_vec()),
        Some(3i16.to_be_bytes().to_vec()),
        Some(vec![0xfc]),
        Some(duration),
        Some(tuple),
        Some(map_dup),
        Some(map_uuid.clone()),
        Some(map_uuid),
        Some(map_inet),
        Some(udt),
        None,
    ];
    (cols, row)
}

/// 按 CQL 内容分派响应帧体 + opcode。
fn dispatch_query(cql: &str, page_size: Option<i32>, paging: Option<i32>) -> (u8, Vec<u8>) {
    use ColType::*;
    let upper = cql.to_ascii_uppercase();
    if cql.contains("errmarker") {
        return (0x00, error_body(0x2200, "mock invalid query errmarker"));
    }
    if upper.trim_start().starts_with("USE ") {
        let ks = cql
            .trim()
            .trim_start_matches(|c: char| c.is_alphabetic())
            .trim()
            .trim_matches('"')
            .trim_end_matches(';');
        let mut body = Vec::new();
        body.extend_from_slice(&3i32.to_be_bytes());
        w_string(&mut body, ks);
        return (0x08, body);
    }
    if cql.contains("system.local") && cql.contains("release_version") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("release_version", Simple("varchar"))],
                &[vec![text_cell_bytes("4.1.0")]],
                None,
            ),
        );
    }
    if cql.contains("schema_version") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("schema_version", Simple("uuid"))],
                &[vec![Some(uuid_bytes())]],
                None,
            ),
        );
    }
    if cql.contains("FROM system.local") && cql.contains("rpc_address") {
        let cols: Vec<(&str, ColType)> = vec![
            ("host_id", Simple("uuid")),
            ("rpc_address", Simple("inet")),
            ("data_center", Simple("varchar")),
            ("rack", Simple("varchar")),
            ("tokens", Set(Box::new(Simple("varchar")))),
            ("cluster_name", Simple("varchar")),
        ];
        let row = vec![
            Some(uuid_bytes()),
            Some(vec![127, 0, 0, 1]),
            text_cell_bytes("dc1"),
            text_cell_bytes("rack1"),
            Some(collection_bytes(&[text_cell_bytes("12345")])),
            text_cell_bytes("mock-cluster"),
        ];
        return (0x08, paged("system", "local", &cols, vec![row], page_size, paging));
    }
    if cql.contains("FROM system.peers") {
        let cols: Vec<(&str, ColType)> = vec![
            ("host_id", Simple("uuid")),
            ("rpc_address", Simple("inet")),
            ("data_center", Simple("varchar")),
            ("rack", Simple("varchar")),
            ("tokens", Set(Box::new(Simple("varchar")))),
        ];
        return (0x08, rows_body("system", "peers", &cols, &[], None));
    }
    if cql.contains("host_id") && cql.contains("system.local") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("host_id", Simple("uuid"))],
                &[vec![Some(uuid_bytes())]],
                None,
            ),
        );
    }
    if cql.contains("system_schema.keyspaces") {
        let rows: Vec<RowData> = ["app_ks", "system", "empty_ks", "zeta_ks"]
            .iter()
            .map(|ks| vec![text_cell_bytes(ks)])
            .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "keyspaces",
                &[("keyspace_name", Simple("varchar"))],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.tables") {
        if cql.contains("comment") && !cql.contains("WHERE") {
            // metadata_tree 全量表（带 comment）
            let rows: Vec<RowData> = [
                ("app_ks", "users", ""),
                ("app_ks", "orders", "订单表"),
                ("zeta_ks", "logs", ""),
                ("system", "local", ""),
            ]
            .iter()
            .map(|(ks, t, c)| vec![text_cell_bytes(ks), text_cell_bytes(t), text_cell_bytes(c)])
            .collect();
            return (
                0x08,
                paged(
                    "system_schema",
                    "tables",
                    &[
                        ("keyspace_name", Simple("varchar")),
                        ("table_name", Simple("varchar")),
                        ("comment", Simple("varchar")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("comment") {
            let rows: Vec<RowData> = if cql.contains("'zeta_ks'") {
                vec![vec![text_cell_bytes("logs"), None]]
            } else if cql.contains("'empty_ks'") {
                vec![]
            } else {
                vec![
                    vec![text_cell_bytes("users"), text_cell_bytes("")],
                    vec![text_cell_bytes("orders"), text_cell_bytes("订单表")],
                ]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "tables",
                    &[
                        ("table_name", Simple("varchar")),
                        ("comment", Simple("varchar")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        let rows: Vec<RowData> = [
            ("app_ks", "users"),
            ("app_ks", "orders"),
            ("zeta_ks", "logs"),
            ("system", "local"),
        ]
        .iter()
        .map(|(ks, t)| vec![text_cell_bytes(ks), text_cell_bytes(t)])
        .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "tables",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("table_name", Simple("varchar")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.views") {
        if cql.contains("WHERE") {
            let rows: Vec<RowData> = if cql.contains("'app_ks'") {
                vec![vec![text_cell_bytes("users_view")]]
            } else {
                vec![]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "views",
                    &[("view_name", Simple("varchar"))],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        let rows: Vec<RowData> = [("app_ks", "users_view"), ("system", "x_view")]
            .iter()
            .map(|(ks, v)| vec![text_cell_bytes(ks), text_cell_bytes(v)])
            .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "views",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("view_name", Simple("varchar")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.columns") {
        if cql.contains("keyspace_name = ") {
            // table_page 列查询
            let rows: Vec<RowData> = if cql.contains("'emptytbl'") || cql.contains("'ghost'") {
                vec![]
            } else {
                vec![
                    vec![text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                    vec![text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                    vec![text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                ]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("table_name=") {
            // list_columns
            let rows: Vec<RowData> = vec![
                vec![text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                vec![text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                vec![text_cell_bytes("note"), text_cell_bytes("static"), int_cell_bytes(-1)],
            ];
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("WHERE") {
            // list_tables 列聚合
            let rows: Vec<RowData> = vec![
                vec![text_cell_bytes("users"), text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                vec![text_cell_bytes("users"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("users"), text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                vec![text_cell_bytes("orders"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("users_view"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
            ];
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("table_name", Simple("varchar")),
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        // metadata_tree 全量列
        let rows: Vec<RowData> = [
            ("app_ks", "users", "name", "regular", -1),
            ("app_ks", "users", "id", "partition_key", 0),
            ("app_ks", "users", "created", "clustering", 0),
            ("app_ks", "users", "note", "static", -1),
            ("app_ks", "orders", "id", "partition_key", 0),
            ("app_ks", "users_view", "id", "partition_key", 0),
            ("zeta_ks", "logs", "ts", "partition_key", 0),
            ("app_ks", "ghost_table", "x", "regular", -1),
            ("system", "local", "key", "partition_key", 0),
        ]
        .iter()
        .map(|(ks, t, c, kind, pos)| {
            vec![
                text_cell_bytes(ks),
                text_cell_bytes(t),
                text_cell_bytes(c),
                text_cell_bytes(kind),
                int_cell_bytes(*pos),
            ]
        })
        .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "columns",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("table_name", Simple("varchar")),
                    ("column_name", Simple("varchar")),
                    ("kind", Simple("varchar")),
                    ("position", Simple("int")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("\"users\"") || cql.contains("FROM users") {
        let rows: Vec<RowData> = (1..=5)
            .map(|i| {
                vec![
                    int_cell_bytes(i),
                    text_cell_bytes(&format!("user{i}")),
                    Some(1_700_000_000_000i64.to_be_bytes().to_vec()),
                ]
            })
            .collect();
        return (
            0x08,
            paged(
                "app_ks",
                "users",
                &[
                    ("id", Simple("int")),
                    ("name", Simple("varchar")),
                    ("created", Simple("timestamp")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("emptytbl") {
        return (
            0x08,
            rows_body(
                "app_ks",
                "emptytbl",
                &[("id", Simple("int")), ("name", Simple("varchar"))],
                &[],
                None,
            ),
        );
    }
    if cql.contains("alltypes") {
        let (cols, row) = alltypes_row();
        return (0x08, rows_body("app_ks", "alltypes", &cols, &[row], None));
    }
    if cql.contains("manyrows") {
        let rows: Vec<RowData> = (1..=10).map(|i| vec![int_cell_bytes(i)]).collect();
        return (
            0x08,
            paged("app_ks", "manyrows", &[("id", Simple("int"))], rows, page_size, paging),
        );
    }
    if upper.trim_start().starts_with("SELECT") {
        let rows: Vec<RowData> = vec![
            vec![int_cell_bytes(1), text_cell_bytes("one")],
            vec![int_cell_bytes(2), None],
        ];
        return (
            0x08,
            paged(
                "app_ks",
                "t",
                &[("id", Simple("int")), ("name", Simple("varchar"))],
                rows,
                page_size,
                paging,
            ),
        );
    }
    // 写语句 / BATCH / DDL → Void
    (0x08, void_body())
}

fn handle_conn(mut stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    loop {
        let mut header = [0u8; 9];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let stream_id = i16::from_be_bytes([header[2], header[3]]);
        let opcode = header[4];
        let len = u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as usize;
        let mut body = vec![0u8; len];
        if len > 0 && stream.read_exact(&mut body).is_err() {
            return;
        }
        let (resp_opcode, resp_body): (u8, Vec<u8>) = match opcode {
            0x05 => {
                // OPTIONS → SUPPORTED multimap
                let mut out = Vec::new();
                out.extend_from_slice(&2u16.to_be_bytes());
                w_string(&mut out, "CQL_VERSION");
                out.extend_from_slice(&1u16.to_be_bytes());
                w_string(&mut out, "3.0.0");
                w_string(&mut out, "COMPRESSION");
                out.extend_from_slice(&0u16.to_be_bytes());
                (0x06, out)
            }
            0x01 => {
                if cfg.auth_required {
                    let mut out = Vec::new();
                    w_string(&mut out, "org.apache.cassandra.auth.PasswordAuthenticator");
                    (0x03, out)
                } else {
                    (0x02, Vec::new())
                }
            }
            0x0f => {
                // AUTH_RESPONSE: bytes \0user\0pass
                let mut r = Reader { buf: &body, pos: 0 };
                let token = r.bytes().unwrap_or_default();
                if token.windows(9).any(|w| w == b"wrongpass") {
                    (0x00, error_body(0x0100, "bad credentials"))
                } else {
                    let mut out = Vec::new();
                    w_bytes(&mut out, Some(&[]));
                    (0x10, out)
                }
            }
            0x0b => (0x02, Vec::new()), // REGISTER → READY
            0x07 => {
                let mut r = Reader { buf: &body, pos: 0 };
                let cql = r.long_string();
                let (page_size, paging) = parse_query_params(&mut r);
                cfg.queries.lock().unwrap().push(cql.clone());
                dispatch_query(&cql, page_size, paging)
            }
            0x09 => {
                // PREPARE → Prepared
                let mut r = Reader { buf: &body, pos: 0 };
                let cql = r.long_string();
                cfg.queries.lock().unwrap().push(format!("PREPARE {cql}"));
                if cql.contains("errmarker") {
                    (0x00, error_body(0x2200, "prepare failed errmarker"))
                } else {
                    let bind_ty = if cql.contains("prep_bigint") {
                        "bigint"
                    } else if cql.contains("prep_bool") {
                        "boolean"
                    } else if cql.contains("prep_double") {
                        "double"
                    } else {
                        "varchar"
                    };
                    let bind_count = cql.matches('?').count().max(1);
                    let mut out = Vec::new();
                    out.extend_from_slice(&4i32.to_be_bytes()); // kind Prepared
                    w_short_bytes(&mut out, b"prep-id-1");
                    // prepared metadata
                    out.extend_from_slice(&0i32.to_be_bytes()); // flags
                    out.extend_from_slice(&(bind_count as i32).to_be_bytes());
                    out.extend_from_slice(&0i32.to_be_bytes()); // pk count
                    for i in 0..bind_count {
                        w_string(&mut out, "app_ks");
                        w_string(&mut out, "t");
                        w_string(&mut out, &format!("bind{i}"));
                        write_col_type(&mut out, &ColType::Simple(bind_ty));
                    }
                    // result metadata: 0 列
                    out.extend_from_slice(&0i32.to_be_bytes());
                    out.extend_from_slice(&0i32.to_be_bytes());
                    (0x08, out)
                }
            }
            0x0a => {
                // EXECUTE
                let mut r = Reader { buf: &body, pos: 0 };
                let _id = r.short_bytes();
                let _ = parse_query_params(&mut r);
                cfg.queries.lock().unwrap().push("EXECUTE".into());
                (0x08, void_body())
            }
            0x0d => {
                cfg.queries.lock().unwrap().push("BATCH".into());
                (0x08, void_body())
            }
            _ => (0x00, error_body(0x000a, "unknown opcode")),
        };
        if stream
            .write_all(&frame(stream_id, resp_opcode, &resp_body))
            .is_err()
        {
            return;
        }
    }
}

fn spawn_mock(auth_required: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        auth_required,
        queries: Mutex::new(Vec::new()),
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
        database: Some("app_ks".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_driver_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-cass-1");
    let driver = CassandraDriver;
    driver.test_connection(&p).await.unwrap();
    // 缓存命中：第二次 connect 直接走缓存
    driver.test_connection(&p).await.unwrap();

    let tree = driver.metadata_tree(&p).await.unwrap();
    let ks_names: Vec<&str> = tree.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(ks_names, vec!["app_ks", "empty_ks", "zeta_ks"]);
    let app = &tree[0];
    let table_names: Vec<&str> = app.children.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(table_names, vec!["orders", "users", "users_view"]);
    let users = app.children.iter().find(|n| n.name == "users").unwrap();
    let col_names: Vec<&str> = users.children.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(col_names, vec!["id", "created", "note", "name"]);
    let view = app.children.iter().find(|n| n.name == "users_view").unwrap();
    assert_eq!(view.kind, "view");

    let dbs = driver.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        vec!["app_ks", "empty_ks", "zeta_ks"]
    );
    assert!(dbs[0].has_children);

    let tables = driver.list_tables(&p, Some("app_ks"), None).await.unwrap();
    let names: Vec<&str> = tables.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["orders", "users", "users_view"]);
    let orders = tables.iter().find(|n| n.name == "orders").unwrap();
    assert_eq!(orders.comment.as_deref(), Some("订单表"));
    // 有注释时主键也不丢（stats.primary_key，不再借 comment 通道）
    assert_eq!(orders.stats.as_ref().and_then(|s| s.primary_key.as_deref()), Some("id"));
    let users_t = tables.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users_t.comment, None);
    assert_eq!(
        users_t.stats.as_ref().and_then(|s| s.primary_key.as_deref()),
        Some("id, created")
    );
    assert_eq!(users_t.column_count, Some(3));
    // zeta: comment null 且无 pk 列聚合 → comment None；empty_ks 空
    let zeta = driver.list_tables(&p, Some("zeta_ks"), None).await.unwrap();
    assert_eq!(zeta.len(), 1);
    assert_eq!(zeta[0].comment, None);
    let empty = driver.list_tables(&p, Some("empty_ks"), None).await.unwrap();
    assert!(empty.is_empty());
    // database 缺省走 params.database；都缺 → Query 错误
    assert_eq!(driver.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_ks = mock_params(&server, "cov-cass-noks");
    no_ks.database = None;
    assert!(matches!(
        driver.list_tables(&no_ks, None, None).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.list_tables(&p, Some("bad;ks"), None).await,
        Err(DbError::Query(_))
    ));

    let cols = driver
        .list_columns(&p, Some("app_ks"), None, "users")
        .await
        .unwrap();
    assert_eq!(
        cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        vec!["id", "created", "note", "name"]
    );
    assert!(matches!(
        driver.list_columns(&no_ks, None, None, "users").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.list_columns(&p, Some("app_ks"), None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    // table_page 顺序翻页（缓存续走）+ 跳页 + 超出末页 + 空表
    let page1 = driver.table_page(&p, Some("app_ks"), "users", 1, 2).await.unwrap();
    assert_eq!(page1.rows.len(), 2);
    assert!(page1.has_next && !page1.total_known);
    assert_eq!(page1.columns, vec!["id", "name", "created"]);
    let page2 = driver.table_page(&p, Some("app_ks"), "users", 2, 2).await.unwrap();
    assert_eq!(page2.rows.len(), 2);
    assert_eq!(page2.rows[0][0], json!(3));
    let page3 = driver.table_page(&p, Some("app_ks"), "users", 3, 2).await.unwrap();
    assert_eq!(page3.rows.len(), 1);
    assert!(!page3.has_next);
    // 跳页从头逐页丢弃
    let jump = driver.table_page(&p, Some("app_ks"), "users", 3, 2).await.unwrap();
    assert_eq!(jump.rows.len(), 1);
    // 超出末页：确切总数
    let beyond = driver.table_page(&p, Some("app_ks"), "users", 9, 2).await.unwrap();
    assert!(beyond.rows.is_empty());
    assert!(beyond.total_known);
    assert_eq!(beyond.total, 5);
    // 空表：元数据列名兜底（mock 对 emptytbl 列查询回 0 行 → 结果列名）
    let empty_page = driver
        .table_page(&p, Some("app_ks"), "emptytbl", 1, 10)
        .await
        .unwrap();
    assert!(empty_page.rows.is_empty());
    assert_eq!(empty_page.columns, vec!["id", "name"]);
    // 未指定 keyspace / 非法 ks
    assert!(matches!(
        driver.table_page(&no_ks, None, "users", 1, 10).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.table_page(&p, Some("bad;ks"), "users", 1, 10).await,
        Err(DbError::Query(_))
    ));

    // execute 多条 + USE + 写语句 + 错误
    let results = driver
        .execute(&p, "SELECT id, name FROM t; INSERT INTO t (id) VALUES (3); USE zeta_ks")
        .await
        .unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].rows.len(), 2);
    assert_eq!(results[0].rows[1][1], Json::Null);
    assert_eq!(results[1].affected, 0);
    assert_eq!(results[2].affected, 0);
    // BATCH 整块
    let results = driver
        .execute(
            &p,
            "BEGIN BATCH INSERT INTO t (id) VALUES (1); INSERT INTO t (id) VALUES (2); APPLY BATCH;",
        )
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    // 空 CQL
    assert!(matches!(
        driver.execute(&p, "  ; ").await,
        Err(DbError::Query(_))
    ));
    // 服务端错误
    assert!(matches!(
        driver.execute(&p, "SELECT errmarker FROM t").await,
        Err(DbError::Query(_))
    ));
    // USE 非法 keyspace
    assert!(matches!(
        driver.execute(&p, "USE \"bad;ks\"").await,
        Err(DbError::Query(_))
    ));
    // readonly 拦截写
    let mut ro = mock_params(&server, "cov-cass-ro");
    ro.extra = json!({"readonly": true});
    assert!(driver.execute(&ro, "INSERT INTO t (id) VALUES (1)").await.is_err());
    assert!(driver.execute(&ro, "SELECT id FROM t").await.is_ok());

    // execute_limited 截断与不截断、USE、写语句、空
    let limited = driver
        .execute_limited(&p, "SELECT id FROM manyrows", 3)
        .await
        .unwrap();
    assert_eq!(limited[0].rows.len(), 3);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(3));
    let full = driver
        .execute_limited(&p, "SELECT id FROM manyrows", 50)
        .await
        .unwrap();
    assert_eq!(full[0].rows.len(), 10);
    assert!(!full[0].truncated);
    let mixed = driver
        .execute_limited(&p, "USE app_ks; INSERT INTO t (id) VALUES (1)", 5)
        .await
        .unwrap();
    assert_eq!(mixed.len(), 2);
    assert!(matches!(
        driver.execute_limited(&p, "", 5).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        driver.execute_limited(&p, "SELECT errmarker FROM manyrows", 5).await,
        Err(DbError::Query(_))
    ));

    // alltypes 全类型行
    let all = driver.execute(&p, "SELECT * FROM alltypes").await.unwrap();
    let row = &all[0].rows[0];
    let col = |name: &str| {
        let idx = all[0].columns.iter().position(|c| c == name).unwrap();
        row[idx].clone()
    };
    assert_eq!(col("c_ascii"), json!("ascii-val"));
    assert_eq!(col("c_bigint"), json!(9_000_000_000i64));
    assert_eq!(col("c_blob"), json!("base64:AQID"));
    assert_eq!(col("c_bool"), json!(true));
    assert_eq!(col("c_counter"), json!(42));
    assert_eq!(col("c_decimal"), json!("123.45"));
    assert_eq!(col("c_double"), json!(2.5));
    assert_eq!(col("c_float"), json!(0.5));
    assert_eq!(col("c_inet"), json!("192.168.1.1"));
    assert_eq!(col("c_list"), json!([1, 2]));
    assert_eq!(col("c_map"), json!({"k": 1}));
    assert_eq!(col("c_set"), json!(["s1"]));
    assert_eq!(col("c_ts"), json!("1970-01-01 00:00:00.000Z"));
    assert_eq!(col("c_date"), json!("1970-01-01"));
    assert_eq!(col("c_time"), json!("01:02:03.5"));
    assert_eq!(col("c_smallint"), json!(3));
    assert_eq!(col("c_tinyint"), json!(-4));
    assert_eq!(col("c_duration"), json!("1mo2d3ns"));
    assert_eq!(col("c_tuple"), json!([7, "seven"]));
    assert_eq!(col("c_map_dup"), json!([[1, "a"], [1, "b"]]));
    assert_eq!(col("c_varint"), json!("256"));
    assert_eq!(col("c_null"), Json::Null);
    assert_eq!(col("c_udt"), json!({"city": "武汉", "zip": null}));
    // uuid/timeuuid/inet 作 map 键
    assert!(col("c_map_uuid").is_object());
    assert!(col("c_map_timeuuid").is_object());
    assert_eq!(col("c_map_inet"), json!({"10.0.0.1": "ip"}));
    assert!(col("c_uuid").as_str().unwrap().contains('-'));
    assert!(col("c_timeuuid").as_str().unwrap().contains('-'));

    // evict / clear 缓存
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
async fn mock_auth_paths() {
    let server = spawn_mock(true);
    let mut p = mock_params(&server, "cov-cass-auth");
    p.username = Some("cassandra".into());
    p.password = Some("secret".into());
    CassandraDriver.test_connection(&p).await.unwrap();
    clear_connection_cache();
    // 错误密码
    let mut bad = mock_params(&server, "cov-cass-auth-bad");
    bad.username = Some("cassandra".into());
    bad.password = Some("wrongpass".into());
    assert!(matches!(
        CassandraDriver.test_connection(&bad).await,
        Err(DbError::Connection(_))
    ));
    clear_connection_cache();
}

#[tokio::test]
async fn mock_session_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-cass-session");
    let driver = CassandraDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "cassandra");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("cassandra-"));
    let state = session.state();
    assert!(state.connected);
    assert_eq!(state.database.as_deref(), Some("app_ks"));
    assert!(!state.in_transaction);
    session.ping().await.unwrap();

    // 普通查询与写
    let r = session.execute("SELECT id, name FROM t").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    // BEGIN 缓冲 → COMMIT 拼 BATCH
    let r = session
        .execute("BEGIN; INSERT INTO t (id) VALUES (1); INSERT INTO t (id) VALUES (2)")
        .await
        .unwrap();
    assert_eq!(r.len(), 3);
    assert!(session.state().in_transaction);
    // 重复 BEGIN 报错
    assert!(session.execute("BEGIN").await.is_err());
    // 缓冲中读语句直执行
    let r = session.execute("SELECT id FROM t").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(!session.state().in_transaction);
    let queries = server.cfg.queries.lock().unwrap().clone();
    assert!(queries.iter().any(|q| q.contains("BEGIN BATCH")));
    // 空 COMMIT / ROLLBACK 无缓冲
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    // BEGIN 后 ROLLBACK 丢弃计数
    session.execute("BEGIN").await.unwrap();
    session.execute("INSERT INTO t (id) VALUES (9)").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(r[0].columns[0].contains("已丢弃"));
    // USE 切 keyspace
    session.execute("USE zeta_ks").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("zeta_ks"));
    assert!(session.execute("USE \"bad;ks\"").await.is_err());
    // 空语句与服务端错误
    assert!(session.execute(" ; ").await.is_err());
    assert!(session.execute("SELECT errmarker FROM t").await.is_err());
    // prepared 批量：各 JSON 类型
    let done = session
        .execute_prepared_batch(
            "INSERT INTO t (v) VALUES (?)",
            vec![vec![json!("a")], vec![json!("b")], vec![json!(null)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 3);
    // 同 cql 复用 prepared 缓存
    let done = session
        .execute_prepared_batch("INSERT INTO t (v) VALUES (?)", vec![vec![json!("c")]])
        .await
        .unwrap();
    assert_eq!(done, 1);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_bigint (v) VALUES (?)",
            vec![vec![json!(123)], vec![json!(-5)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_bool (v) VALUES (?)",
            vec![vec![json!(true)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 1);
    let done = session
        .execute_prepared_batch(
            "INSERT INTO prep_double (v) VALUES (?)",
            vec![vec![json!(1.5)], vec![json!(18446744073709551615u64)]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    // 对象/数组 → Text
    let done = session
        .execute_prepared_batch(
            "INSERT INTO t (v) VALUES (?)",
            vec![vec![json!({"x": 1})], vec![json!([1, 2])]],
        )
        .await
        .unwrap();
    assert_eq!(done, 2);
    // prepare 失败
    assert!(session
        .execute_prepared_batch("INSERT INTO errmarker (v) VALUES (?)", vec![vec![json!("a")]])
        .await
        .is_err());
    // cancel 已注册会话
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    // cancel 不存在
    assert!(driver
        .cancel_server_query(&p, "cassandra-nonexistent")
        .await
        .is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    // close 后 cancel 报错
    assert!(driver.cancel_server_query(&p, &server_id).await.is_err());
}

#[tokio::test]
async fn mock_session_readonly_and_cancel_interrupt() {
    let server = spawn_mock(false);
    let mut p = mock_params(&server, "cov-cass-session-ro");
    p.extra = json!({"readonly": true});
    let mut session = CassandraDriver.open_session(&p).await.unwrap();
    assert!(session.execute("INSERT INTO t (id) VALUES (1)").await.is_err());
    assert!(session
        .execute_prepared_batch("INSERT INTO t (v) VALUES (?)", vec![vec![json!("a")]])
        .await
        .is_err());
    session.close().await.unwrap();
}
