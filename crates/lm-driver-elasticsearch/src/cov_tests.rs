//! 覆盖率补强测试：纯函数、client 构建分支、HTTP mock 全路径。

use super::rest::*;
use super::*;
use lm_db::DbSession as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

fn base_params(extra: Json) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        extra,
        ..Default::default()
    }
}

fn temp_file(name: &str, content: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "lmdesk-cov-es-{}-{name}",
        std::process::id()
    ));
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn conn_pure_branches() {
    // scheme 三来源
    assert_eq!(scheme(&base_params(json!({"config": {"sslEnabled": true}}))), "https");
    assert_eq!(scheme(&base_params(json!({"scheme": "HTTPS"}))), "https");
    assert_eq!(scheme(&base_params(json!({"scheme": "http"}))), "http");
    assert_eq!(scheme(&base_params(json!({"scheme": "bogus"}))), "http");
    let mut p = base_params(json!({}));
    p.host = Some("https://es.example.com".into());
    assert_eq!(scheme(&p), "https");
    p.host = Some("es.example.com".into());
    assert_eq!(scheme(&p), "http");
    // host_part 前缀剥离/尾斜杠/IPv6
    assert_eq!(host_part("http://h1/"), "h1");
    assert_eq!(host_part("https://h2///"), "h2");
    assert_eq!(host_part("HTTP://h3"), "h3");
    assert_eq!(host_part("HTTPS://h4"), "h4");
    assert_eq!(host_part("::1"), "[::1]");
    assert_eq!(host_part("[::1]"), "[::1]");
    assert_eq!(host_part("  h5  "), "h5");
    // percent_encode 保留 *, 
    assert_eq!(percent_encode("logs-*,users"), "logs-*,users");
    assert_eq!(percent_encode("a b/c"), "a%20b%2Fc");
    // base_url tlsServerName 优先 / 无 host 报错
    let p = base_params(json!({"config": {"tlsServerName": "es.internal"}}));
    assert_eq!(base_url(&p).unwrap(), "http://127.0.0.1:9200".replace("127.0.0.1", "es.internal"));
    assert!(base_url(&ConnectionParams::default()).is_err());
    // url basePath + 参数表 + 已有 ? 用 &
    let p = base_params(json!({"config": {
        "basePath": "/es/",
        "params": [{"name": "pretty", "value": "true"}, {"name": "timeout", "value": "5s"}]
    }}));
    assert_eq!(
        url(&p, "/_cat/indices?format=json").unwrap(),
        "http://127.0.0.1:9200/es/_cat/indices?format=json&pretty=true&timeout=5s"
    );
    assert_eq!(
        url(&p, "/logs/_search").unwrap(),
        "http://127.0.0.1:9200/es/logs/_search?pretty=true&timeout=5s"
    );
    // 未知参数 / encoding 非法
    let p = base_params(json!({"params": {"bogus": "1"}}));
    assert!(url(&p, "/").is_err());
    let p = base_params(json!({"config": {"encoding": "不存在的编码xyz"}}));
    assert!(url(&p, "/").is_err());
    // index_filter / paths
    let mut p = base_params(json!({}));
    assert_eq!(index_filter(&p), None);
    assert_eq!(indices_path(&p), "/_cat/indices?format=json&h=index,docs.count,store.size,pri.store.size&bytes=b");
    assert_eq!(mapping_path(&p), "/_mapping");
    p.database = Some(" logs-* ".into());
    assert_eq!(index_filter(&p), Some("logs-*"));
    assert_eq!(indices_path(&p), "/_cat/indices/logs-*?format=json&h=index,docs.count,store.size,pri.store.size&bytes=b");
    assert_eq!(mapping_path(&p), "/logs-*/_mapping");
    assert_eq!(search_path("my index"), "/my%20index/_search");
    // status_err 全形状
    assert!(matches!(
        status_err(reqwest::StatusCode::UNAUTHORIZED, "{\"error\":{\"type\":\"security_exception\",\"reason\":\"missing auth\"}}"),
        DbError::Connection(_)
    ));
    assert!(matches!(
        status_err(reqwest::StatusCode::FORBIDDEN, "{\"error\":\"forbidden text\"}"),
        DbError::Connection(_)
    ));
    let e = status_err(reqwest::StatusCode::BAD_REQUEST, "{\"error\":{\"reason\":\"only reason\"}}");
    assert!(matches!(e, DbError::Query(m) if m.contains("only reason")));
    let e = status_err(reqwest::StatusCode::BAD_REQUEST, "{\"error\":{\"type\":\"only_type\"}}");
    assert!(matches!(e, DbError::Query(m) if m.contains("only_type")));
    let e = status_err(reqwest::StatusCode::BAD_REQUEST, "{\"error\":{}}");
    assert!(matches!(e, DbError::Query(_)));
    let long = "x".repeat(600);
    let e = status_err(reqwest::StatusCode::INTERNAL_SERVER_ERROR, &long);
    assert!(matches!(e, DbError::Query(m) if m.len() < 560));
    // validate_index
    assert_eq!(ElasticsearchDriver::validate_index(" logs-1 ").unwrap(), "logs-1");
    for bad in ["", ".hidden", "Logs", "a/b", "a b", "a*b", "a?b", "a:b", "a,b", "a#b"] {
        assert!(ElasticsearchDriver::validate_index(bad).is_err(), "{bad}");
    }
}

#[test]
fn query_pure_branches() {
    assert_eq!(
        search_after_body(10, None),
        json!({"sort": [{"_shard_doc": "asc"}], "size": 10, "track_total_hits": true, "query": {"match_all": {}}})
    );
    let body = search_after_body(5, Some(&json!([42])));
    assert_eq!(body["search_after"], json!([42]));
    // flatten_properties 非对象 / fields 多字段
    let mut out = Vec::new();
    flatten_properties(&json!("nope"), "", &mut out);
    assert!(out.is_empty());
    flatten_properties(
        &json!({"title": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                "user": {"properties": {"name": {"type": "text"}}}}),
        "",
        &mut out,
    );
    assert!(out.contains(&"title.keyword".to_string()));
    assert!(out.contains(&"user.name".to_string()));
    // mapping_fields 缺失
    assert!(mapping_fields(&json!({}), "logs").is_empty());
    assert!(mapping_fields(&json!({"logs": {}}), "logs").is_empty());
    // search_hits total 数字/对象/缺失
    assert_eq!(search_hits(&json!({"hits": {"total": 7, "hits": []}})).0, 7);
    assert_eq!(
        search_hits(&json!({"hits": {"total": {"value": 9}, "hits": []}})).0,
        9
    );
    assert_eq!(search_hits(&json!({})).0, 0);
    assert!(search_hits(&json!({"hits": {"total": "x"}})).1.is_empty());
    // hit_sort
    assert_eq!(hit_sort(&json!({"sort": [1]})), Some(json!([1])));
    assert_eq!(hit_sort(&json!({"sort": 1})), None);
    assert_eq!(hit_sort(&json!({})), None);
    // hits_to_rows 无 _source / 无 _id
    let (cols, rows) = hits_to_rows(&[json!({"_id": "1"}), json!({"_source": {"a": 1}})]);
    assert_eq!(cols, vec!["_id", "a"]);
    assert_eq!(rows[0], vec![json!("1"), Json::Null]);
    assert_eq!(rows[1], vec![Json::Null, json!(1)]);
    let (cols, rows) = hits_to_rows(&[]);
    assert_eq!(cols, vec!["_id"]);
    assert!(rows.is_empty());
    // parse_sql_response 缺列/行非数组
    let r = parse_sql_response(&json!({}));
    assert!(r.columns.is_empty() && r.rows.is_empty());
    let r = parse_sql_response(&json!({
        "columns": [{"name": "a"}, {"type": "long"}],
        "rows": [[1], "bad"]
    }));
    assert_eq!(r.columns, vec!["a"]);
    assert_eq!(r.rows.len(), 2);
    assert!(r.rows[1].is_empty());
    // cursor cache key/put/take/超限清空
    let p = base_params(json!({}));
    let key = cursor_cache_key(&p, "logs", 10);
    assert!(key.contains("logs|10"));
    let mut p2 = base_params(json!({}));
    p2.asset_id = Some("asset-1".into());
    assert_eq!(cursor_cache_key(&p2, "logs", 10), "asset:asset-1|logs|10");
    cursor_cache_put("cov-key-1", 2, "pit".into(), json!([1]));
    assert_eq!(cursor_cache_take("cov-key-1").unwrap().0, 2);
    assert!(cursor_cache_take("cov-key-1").is_none());
    for i in 0..70 {
        cursor_cache_put(&format!("cov-fill-{i}"), 2, "pit".into(), json!([i]));
    }
    // 超 64 清空后只剩后写入的
    assert!(cursor_cache_take("cov-fill-0").is_none());
    clear_connection_cache();
    // parse_indices 非数组
    assert!(parse_indices(&json!({})).is_empty());
    assert_eq!(
        parse_indices(&json!([{"index": "a"}, {"index": ".sys"}, {"other": 1}])),
        vec!["a"]
    );
}

#[test]
fn rest_pure_branches() {
    // classify_input: 小写方法不算 REST、路径带括号
    assert_eq!(classify_input("get /_cat/indices"), InputKind::Sql);
    assert_eq!(classify_input("GET indices"), InputKind::Rest);
    assert_eq!(classify_input("GET foo(bar)"), InputKind::Sql);
    assert_eq!(classify_input("  {\"query\":{}}"), InputKind::Dsl);
    assert_eq!(classify_input(""), InputKind::Sql);
    // split_rest_blocks: 块前杂行忽略、body 空行、多块
    let blocks = split_rest_blocks(
        "杂行忽略\nGET /_cat/indices?v\n\nPOST /logs/_search\n{\"query\":{}}\n\nDELETE /logs\n",
    );
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].body, None);
    assert!(blocks[1].body.as_deref().unwrap().contains("query"));
    assert_eq!(blocks[2].method, "DELETE");
    let blocks = split_rest_blocks("GET /x\n   \n");
    assert_eq!(blocks[0].body, None);
    assert!(split_rest_blocks("").is_empty());
    assert!(split_rest_blocks("只有杂行").is_empty());
    // is_write_block 豁免端点
    let block = |method: &str, path: &str| RestBlock {
        method: method.into(),
        path: path.into(),
        body: None,
    };
    assert!(is_write_block(&block("PUT", "/logs")));
    assert!(is_write_block(&block("DELETE", "/logs")));
    assert!(is_write_block(&block("POST", "/logs/_doc")));
    for path in [
        "/logs/_search", "/_cat/indices", "/_sql", "/logs/_count",
        "/logs/_mapping", "/_analyze", "/logs/_validate/query", "/logs/_explain/1",
    ] {
        assert!(!is_write_block(&block("POST", path)), "{path}");
    }
    assert!(!is_write_block(&block("GET", "/logs")));
    assert!(!is_write_block(&block("HEAD", "/logs")));
    // parse_cat_text: 空/无表头/单行
    let r = parse_cat_text("");
    assert!(r.columns.is_empty());
    let r = parse_cat_text("green open logs\n yellow open users\n");
    // 首行全标识符 → 当表头（已知口径）
    assert_eq!(r.columns, vec!["green", "open", "logs"]);
    let r = parse_cat_text("123 456\n789 012\n");
    assert_eq!(r.columns, vec!["c1", "c2"]);
    assert_eq!(r.rows.len(), 2);
    let r = parse_cat_text("only one line");
    assert_eq!(r.columns, vec!["c1", "c2", "c3"]);
    assert_eq!(r.rows.len(), 1);
    // json_to_result 各形状
    let r = json_to_result(&json!({"hits": {"total": {"value": 1}, "hits": [{"_id": "1", "_source": {"a": 1}}]}}));
    assert_eq!(r.rows.len(), 1);
    let r = json_to_result(&json!({"items": [
        {"index": {"_index": "logs", "_id": "1", "status": 201}},
        {"index": {"_index": "logs", "_id": "2", "status": 409, "error": {"reason": "dup"}}},
        {"bogus": {}}
    ]}));
    assert_eq!(r.rows.len(), 3);
    assert_eq!(r.affected, 2);
    let r = json_to_result(&json!([{"a": 1}, {"b": 2}]));
    assert_eq!(r.columns, vec!["a", "b"]);
    assert_eq!(r.rows[0][1], Json::Null);
    let r = json_to_result(&json!([1, "x"]));
    assert_eq!(r.columns, vec!["value"]);
    assert_eq!(r.rows.len(), 2);
    let r = json_to_result(&json!({"a": 1, "b": 2}));
    assert_eq!(r.rows.len(), 1);
    let r = json_to_result(&json!(42));
    assert_eq!(r.rows[0][0], json!(42));
    let r = json_to_result(&json!("text"));
    assert_eq!(r.rows[0][0], json!("text"));
}

#[test]
fn client_build_branches() {
    clear_connection_cache();
    // 普通构建 + 缓存命中
    let p = base_params(json!({"config": {"timeout": 7}}));
    assert!(client(&p).is_ok());
    assert!(client(&p).is_ok());
    // skip_verify 三来源
    let p = base_params(json!({"ssl_verify": false, "config": {"timeout": 8}}));
    assert!(client(&p).is_ok());
    let p = base_params(json!({"ssl_verify": "false", "config": {"timeout": 9}}));
    assert!(client(&p).is_ok());
    let p = base_params(json!({"config": {"sslEnabled": true, "sslMode": "不校验", "timeout": 11}}));
    assert!(client(&p).is_ok());
    // transport 未解析
    let p = base_params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
    assert!(client(&p).is_err());
    // VerifyFull + transport 无 tlsServerName → Unsupported
    let p = base_params(json!({
        "transport_resolved": true,
        "config": {"sslEnabled": true, "sslMode": "VerifyFull",
                   "proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}
    }));
    assert!(matches!(client(&p), Err(DbError::Unsupported(_))));
    // key_password → Unsupported
    let cert = temp_file("es-cert.pem", "cert");
    let key = temp_file("es-key.pem", "key");
    let p = base_params(json!({"config": {
        "sslEnabled": true, "sslCert": cert, "sslKey": key, "sslKeyPassword": "pw"
    }}));
    assert!(matches!(client(&p), Err(DbError::Unsupported(_))));
    // cert/key 不成对
    let p = base_params(json!({"config": {"sslEnabled": true, "sslCert": cert}}));
    assert!(matches!(client(&p), Err(DbError::Connection(_))));
    // CA 文件不存在（check_cert_files 先拦）
    let p = base_params(json!({"config": {"sslEnabled": true, "sslCa": "/nonexistent/ca.pem"}}));
    assert!(matches!(client(&p), Err(DbError::Connection(_))));
    // CA 内容垃圾 → from_pem 解析失败
    let garbage = temp_file("es-garbage.pem", "not a pem");
    let p = base_params(json!({"config": {
        "sslEnabled": true, "sslCa": garbage, "timeout": 13
    }}));
    assert!(matches!(client(&p), Err(DbError::Connection(_))));
    // client cert/key 垃圾 → Identity 解析失败
    let p = base_params(json!({"config": {
        "sslEnabled": true, "sslCert": garbage, "sslKey": garbage, "timeout": 14
    }}));
    assert!(matches!(client(&p), Err(DbError::Connection(_))));
    // tlsServerName resolve 成功
    let p = base_params(json!({"config": {"tlsServerName": "localhost", "timeout": 15}}));
    assert!(client(&p).is_ok());
    // evict/clear
    let _ = evict_cached_connection(&p);
    clear_connection_cache();
    let _ = evict_cached_connection(&p);
}


// —— 以下为按主题拆分出的子模块 ——
mod mock_server;
#[allow(unused_imports)] use mock_server::*;
mod mock_cases;
#[allow(unused_imports)] use mock_cases::*;
