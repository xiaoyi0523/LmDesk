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

// ---------------------------------------------------------------------------
// HTTP mock 服务器
// ---------------------------------------------------------------------------

const TOTAL_DOCS: u64 = 12_000;

#[derive(Default)]
struct MockCfg {
    non_es: bool,
    opaque_id: Mutex<Option<String>>,
    task_polls: Mutex<u32>,
    requests: Mutex<Vec<String>>,
}

struct MockServer {
    port: u16,
    cfg: Arc<MockCfg>,
}

fn search_response(offset: u64, size: u64, with_sort: bool, pit_id: Option<&str>) -> Json {
    let end = (offset + size).min(TOTAL_DOCS);
    let hits: Vec<Json> = (offset..end)
        .map(|i| {
            let mut hit = json!({
                "_index": "logs",
                "_id": format!("doc{i}"),
                "_source": {"n": i, "title": format!("title{i}")},
            });
            if with_sort {
                hit["sort"] = json!([i]);
            }
            hit
        })
        .collect();
    let mut resp = json!({
        "took": 1,
        "hits": {
            "total": {"value": TOTAL_DOCS, "relation": "eq"},
            "hits": hits,
        }
    });
    if let Some(id) = pit_id {
        resp["pit_id"] = json!(id);
    }
    resp
}

fn err_json(ty: &str, reason: &str) -> String {
    json!({"error": {"type": ty, "reason": reason}, "status": 400}).to_string()
}

/// 返回 (status, content_type, body)
fn dispatch(
    cfg: &MockCfg,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, &'static str, String) {
    let (path_only, _query) = path.split_once('?').unwrap_or((path, ""));
    cfg.requests
        .lock()
        .unwrap()
        .push(format!("{method} {path}"));
    let json_body: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    match (method, path_only) {
        ("GET", "/") => {
            if cfg.non_es {
                (200, "application/json", json!({"hello": "world"}).to_string())
            } else {
                (
                    200,
                    "application/json",
                    json!({
                        "name": "mock-node",
                        "cluster_name": "mock-cluster",
                        "version": {"number": "8.11.0"},
                        "tagline": "You Know, for Search",
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "/_cat/indices") => (
            200,
            "application/json",
            json!([
                {"index": "logs"},
                {"index": "users"},
                {"index": ".system"},
            ])
            .to_string(),
        ),
        ("GET", "/_mapping") => (
            200,
            "application/json",
            json!({
                "logs": {"mappings": {"properties": {
                    "title": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                    "n": {"type": "long"},
                    "user": {"properties": {"name": {"type": "text"}}}
                }}},
                "users": {"mappings": {"properties": {"name": {"type": "keyword"}}}}
            })
            .to_string(),
        ),
        ("POST", "/_search") => {
            // PIT 内搜索
            let pit_id = json_body
                .get("pit")
                .and_then(|p| p.get("id"))
                .and_then(Json::as_str)
                .unwrap_or_default();
            if pit_id == "expired-pit" {
                return (
                    404,
                    "application/json",
                    err_json("search_context_missing_exception", "pit expired"),
                );
            }
            let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
            let offset = if let Some(after) = json_body.get("search_after") {
                after
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Json::as_u64)
                    .map(|v| v + 1)
                    .unwrap_or(0)
            } else {
                json_body.get("from").and_then(Json::as_u64).unwrap_or(0)
            };
            let with_sort = pit_id != "nosort-pit";
            (
                200,
                "application/json",
                search_response(offset, size, with_sort, Some(pit_id)).to_string(),
            )
        }
        ("POST", "/_sql") => {
            let query = json_body
                .get("query")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if query.contains("errmarker") {
                return (400, "application/json", err_json("parsing_exception", "bad sql"));
            }
            (
                200,
                "application/json",
                json!({
                    "columns": [{"name": "n", "type": "long"}, {"name": "title", "type": "text"}],
                    "rows": [[1, "a"], [2, "b"], [3, "c"], [4, "d"], [5, "e"]],
                })
                .to_string(),
            )
        }
        ("POST", "/_bulk") => (
            200,
            "application/json",
            json!({
                "took": 1, "errors": true,
                "items": [
                    {"index": {"_index": "logs", "_id": "1", "status": 201}},
                    {"index": {"_index": "logs", "_id": "2", "status": 409,
                               "error": {"type": "version_conflict", "reason": "dup"}}}
                ]
            })
            .to_string(),
        ),
        ("POST", "/_msearch") => (
            200,
            "application/json",
            json!({"responses": [{"hits": {"total": {"value": 0}, "hits": []}}]}).to_string(),
        ),
        ("POST", "/_reindex") => {
            let dest = json_body
                .pointer("/dest/index")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if path.contains("wait_for_completion=false") {
                return match dest {
                    "notask" => (200, "application/json", json!({}).to_string()),
                    "dstfail" => (
                        200,
                        "application/json",
                        json!({"task": "node1:fail"}).to_string(),
                    ),
                    _ => (
                        200,
                        "application/json",
                        json!({"task": "node1:123"}).to_string(),
                    ),
                };
            }
            match dest {
                "timeout-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": true, "total": 5, "created": 2}).to_string(),
                ),
                "fail-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 5, "created": 4,
                           "failures": [{"cause": {"reason": "boom"}}]})
                    .to_string(),
                ),
                "partial-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 10, "created": 3, "failures": []})
                        .to_string(),
                ),
                "err-idx" => (
                    500,
                    "application/json",
                    err_json("reindex_error", "reindex blew up"),
                ),
                _ => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 5, "created": 5, "failures": []})
                        .to_string(),
                ),
            }
        }
        ("POST", "/_aliases") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("GET", "/_tasks") => {
            let opaque = cfg.opaque_id.lock().unwrap().clone().unwrap_or_default();
            (
                200,
                "application/json",
                json!({
                    "nodes": {
                        "node1": {
                            "name": "mock-node",
                            "tasks": {
                                "node1:42": {
                                    "node": "node1", "id": 42,
                                    "headers": {"X-Opaque-Id": opaque},
                                },
                                "node1:43": {
                                    "node": "node1", "id": 43,
                                    "headers": {"X-Opaque-Id": "someone-else"},
                                }
                            }
                        }
                    },
                    "extra": [{"node": "node1", "id": 44,
                               "headers": {"X-Opaque-Id": opaque}}],
                })
                .to_string(),
            )
        }
        _ => dispatch_index(cfg, method, path, path_only, body, &json_body),
    }
}

fn dispatch_index(
    cfg: &MockCfg,
    method: &str,
    path: &str,
    path_only: &str,
    body: &str,
    json_body: &Json,
) -> (u16, &'static str, String) {
    let segments: Vec<&str> = path_only.trim_start_matches('/').split('/').collect();
    let index = segments.first().copied().unwrap_or_default();
    let action = segments.get(1).copied().unwrap_or_default();
    // _cat/indices[/过滤]：format=json 回 JSON，否则文本表格
    if method == "GET" && path_only.starts_with("/_cat/indices") {
        if path.contains("format=json") {
            return (
                200,
                "application/json",
                json!([
                    {"index": "logs"},
                    {"index": "users"},
                    {"index": ".system"},
                ])
                .to_string(),
            );
        }
        return (
            200,
            "text/plain",
            "health status index\ngreen open logs\nyellow open users\n".to_string(),
        );
    }
    // _tasks/{node:id} 轮询与 _tasks/{node:id}/_cancel
    if index == "_tasks" && segments.len() >= 2 {
        if segments.last() == Some(&"_cancel") {
            return (
                200,
                "application/json",
                json!({"node_failures": []}).to_string(),
            );
        }
        let task_id = segments[1];
        if task_id.ends_with(":fail") {
            return (
                200,
                "application/json",
                json!({"completed": true,
                       "response": {"failures": [{"cause": {"reason": "x"}}]}})
                .to_string(),
            );
        }
        let mut polls = cfg.task_polls.lock().unwrap();
        *polls += 1;
        if *polls < 2 {
            return (
                200,
                "application/json",
                json!({"completed": false}).to_string(),
            );
        }
        return (
            200,
            "application/json",
            json!({"completed": true, "response": {"failures": []}}).to_string(),
        );
    }
    match (method, action) {
        ("GET", "_cat") => (
            200,
            "text/plain",
            "health status index\ngreen open logs\nyellow open users\n".to_string(),
        ),
        ("POST", "_pit") => match index {
            "nopit" | "nopitfail" | "nosortnopit" => (
                404,
                "application/json",
                err_json("illegal_argument_exception", "pit not supported"),
            ),
            "pitnoid" => (200, "application/json", json!({}).to_string()),
            "nosort" => (
                200,
                "application/json",
                json!({"id": "nosort-pit"}).to_string(),
            ),
            _ => (
                200,
                "application/json",
                json!({"id": "pit-1"}).to_string(),
            ),
        },
        ("POST", "_search") => {
            if body.contains("errmarker") {
                return (400, "application/json", err_json("parsing_exception", "bad dsl"));
            }
            match index {
                "erridx" => {
                    return (500, "application/json", err_json("search_error", "boom"));
                }
                "badjson" => return (200, "application/json", "not json at all".to_string()),
                "emptybody" => return (200, "application/json", String::new()),
                "emptyidx" => {
                    return (
                        200,
                        "application/json",
                        json!({"hits": {"total": {"value": 0}, "hits": []}}).to_string(),
                    );
                }
                _ => {}
            }
            let has_sort = json_body.get("sort").is_some();
            if (index == "nopitfail" || index == "nosortnopit") && has_sort {
                if index == "nosortnopit" {
                    // 无 PIT + 无 sort 游标
                    let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
                    let offset = json_body
                        .get("search_after")
                        .and_then(|a| a.as_array())
                        .and_then(|a| a.first())
                        .and_then(Json::as_u64)
                        .map(|v| v + 1)
                        .unwrap_or(0);
                    return (
                        200,
                        "application/json",
                        search_response(offset, size, false, None).to_string(),
                    );
                }
                return (
                    400,
                    "application/json",
                    err_json("illegal_argument_exception", "_shard_doc requires pit"),
                );
            }
            let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
            let offset = if let Some(after) = json_body.get("search_after") {
                after
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Json::as_u64)
                    .map(|v| v + 1)
                    .unwrap_or(0)
            } else {
                json_body.get("from").and_then(Json::as_u64).unwrap_or(0)
            };
            (
                200,
                "application/json",
                search_response(offset, size, true, None).to_string(),
            )
        }
        ("GET", "_mapping") => (
            200,
            "application/json",
            json!({
                index: {"mappings": {"properties": {
                    "title": {"type": "text"},
                    "n": {"type": "long"}
                }}}
            })
            .to_string(),
        ),
        ("GET", "_settings") => {
            if index == "nosettings" {
                (404, "application/json", err_json("index_not_found", "no settings"))
            } else {
                (
                    200,
                    "application/json",
                    json!({
                        index: {"settings": {"index": {
                            "number_of_shards": "1",
                            "number_of_replicas": "0",
                            "uuid": "abc-uuid",
                            "creation_date": "1700000000000"
                        }}}
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "_count") => {
            let count = if index.contains("mismatch") || index == "dstcount" {
                3
            } else {
                5
            };
            (200, "application/json", json!({"count": count}).to_string())
        }
        ("POST", "_doc") => (
            201,
            "application/json",
            json!({"_index": index, "_id": "1", "result": "created"}).to_string(),
        ),
        ("PUT", "_mapping") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("DELETE", "_doc") => (
            200,
            "application/json",
            json!({"result": "deleted"}).to_string(),
        ),
        ("HEAD", "") => match index {
            "taken" | "logs" | "users" => (200, "application/json", String::new()),
            "headerr" => (500, "application/json", String::new()),
            _ => (404, "application/json", String::new()),
        },
        ("PUT", "") => {
            if index == "existing" {
                (
                    400,
                    "application/json",
                    err_json("resource_already_exists_exception", "already exists"),
                )
            } else {
                (
                    200,
                    "application/json",
                    json!({"acknowledged": true, "index": index}).to_string(),
                )
            }
        }
        ("DELETE", "") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("GET", "") => {
            // 索引定义（rename via alias）/ _tasks/{id} / 错误端点
            if index == "_tasks" {
                let task_id = segments.get(1).copied().unwrap_or_default();
                if task_id == "fail" {
                    return (
                        200,
                        "application/json",
                        json!({"completed": true,
                               "response": {"failures": [{"cause": {"reason": "x"}}]}})
                        .to_string(),
                    );
                }
                let mut polls = cfg.task_polls.lock().unwrap();
                *polls += 1;
                if *polls < 2 {
                    return (
                        200,
                        "application/json",
                        json!({"completed": false}).to_string(),
                    );
                }
                return (
                    200,
                    "application/json",
                    json!({"completed": true, "response": {"failures": []}}).to_string(),
                );
            }
            match index {
                "missing-src" => (200, "application/json", json!({}).to_string()),
                "err401" => (
                    401,
                    "application/json",
                    err_json("security_exception", "missing authentication"),
                ),
                "err403" => (
                    403,
                    "application/json",
                    err_json("security_exception", "forbidden"),
                ),
                "err500" => (500, "text/plain", "internal boom".to_string()),
                _ => (
                    200,
                    "application/json",
                    json!({
                        index: {
                            "mappings": {"properties": {"title": {"type": "text"}}},
                            "settings": {"index": {
                                "uuid": "u1", "creation_date": "1",
                                "provided_name": index, "version": {"created": "8110000"},
                                "number_of_shards": "1", "number_of_replicas": "0"
                            }}
                        }
                    })
                    .to_string(),
                ),
            }
        }
        ("POST", "_cancel") => (
            200,
            "application/json",
            json!({"node_failures": []}).to_string(),
        ),
        _ => {
            let _ = path;
            (
                404,
                "application/json",
                err_json("not_found", &format!("no route {method} {path_only}")),
            )
        }
    }
}

fn handle_conn(stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    loop {
        let mut request_line = String::new();
        match reader.read_line(&mut request_line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if request_line.trim().is_empty() {
            continue;
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }
        let body_text = String::from_utf8_lossy(&body).into_owned();
        let (status, content_type, resp_body) = dispatch(&cfg, &method, &path, &body_text);
        let reason = match status {
            200 => "OK",
            201 => "Created",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            _ => "Internal Server Error",
        };
        let resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
            resp_body.len(),
            resp_body
        );
        if writer.write_all(resp.as_bytes()).is_err() {
            return;
        }
    }
}

fn spawn_mock(non_es: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        non_es,
        ..Default::default()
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
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_driver_full_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-1");
    let driver = ElasticsearchDriver;
    driver.test_connection(&p).await.unwrap();
    assert!(driver.list_databases(&p).await.unwrap().is_empty());

    let tree = driver.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 2);
    let logs = tree.iter().find(|n| n.name == "logs").unwrap();
    let cols: Vec<&str> = logs.children.iter().map(|n| n.name.as_str()).collect();
    assert!(cols.contains(&"title.keyword") && cols.contains(&"user.name"));
    // 带索引过滤
    let mut filtered = mock_params(&server, "cov-es-filter");
    filtered.database = Some("logs".into());
    let tree = driver.metadata_tree(&filtered).await.unwrap();
    assert!(!tree.is_empty());
    let tables = driver.list_tables(&p, None, None).await.unwrap();
    assert_eq!(tables.len(), 2);
    assert!(tables[0].has_children);
    let cols = driver.list_columns(&p, None, None, "logs").await.unwrap();
    assert_eq!(cols.len(), 2);
    assert!(driver.list_columns(&p, None, None, "Bad Index").await.is_err());

    // table_page PIT 浅页 + 顺序续走 + 回第 1 页
    let page1 = driver.table_page(&p, None, "logs", 1, 3).await.unwrap();
    assert_eq!(page1.rows.len(), 3);
    assert_eq!(page1.total, TOTAL_DOCS as i64);
    assert_eq!(page1.columns[0], "_id");
    let page2 = driver.table_page(&p, None, "logs", 2, 3).await.unwrap();
    assert_eq!(page2.rows[0][1], json!(3));
    let page1_again = driver.table_page(&p, None, "logs", 1, 3).await.unwrap();
    assert_eq!(page1_again.rows[0][1], json!(0));
    // 游标缓存 PIT 过期 → 重走
    let key = cursor_cache_key(&p, "logs", 3);
    cursor_cache_put(&key, 2, "expired-pit".into(), json!([2]));
    let page2 = driver.table_page(&p, None, "logs", 2, 3).await.unwrap();
    assert_eq!(page2.rows[0][1], json!(3));
    // 深页 PIT search_after
    let deep = driver.table_page(&p, None, "logs", 21, 500).await.unwrap();
    assert_eq!(deep.rows.len(), 500);
    assert_eq!(deep.rows[0][1], json!(10000));
    // 深页超出末尾
    let beyond = driver.table_page(&p, None, "logs", 30, 500).await.unwrap();
    assert!(beyond.rows.is_empty());
    // 无 PIT 深页回退成功
    let deep = driver.table_page(&p, None, "nopit", 21, 500).await.unwrap();
    assert_eq!(deep.rows.len(), 500);
    // 无 PIT 深页回退也失败 → 合并错误
    assert!(driver.table_page(&p, None, "nopitfail", 21, 500).await.is_err());
    // 无 PIT 浅页 from/size
    let shallow = driver.table_page(&p, None, "nopitfail", 2, 3).await.unwrap();
    assert_eq!(shallow.rows[0][1], json!(3));
    // PIT 响应缺 id → 浅页回退
    let shallow = driver.table_page(&p, None, "pitnoid", 1, 3).await.unwrap();
    assert_eq!(shallow.rows.len(), 3);
    // 深页缺 sort 游标
    assert!(driver.table_page(&p, None, "nosort", 21, 500).await.is_err());
    assert!(driver
        .table_page(&p, None, "nosortnopit", 21, 500)
        .await
        .is_err());
    // 空索引 / 非法索引
    let empty = driver.table_page(&p, None, "emptyidx", 1, 10).await.unwrap();
    assert!(empty.rows.is_empty());
    assert!(driver.table_page(&p, None, "", 1, 10).await.is_err());
    assert!(driver.table_page(&p, None, "a/b", 1, 10).await.is_err());
    // 搜索错误 / 坏 JSON / 空 body
    assert!(driver.table_page(&p, None, "erridx", 1, 10).await.is_err());
    let bad = driver.execute(&p, "GET /badjson/_search").await;
    assert!(bad.is_err());

    // search_objects
    let hits = driver.search_objects(&p, "log", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "logs"));
    let hits = driver.search_objects(&filtered, "user", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "users"));
    assert!(driver.search_objects(&p, "  ", 10).await.is_err());
    // 通配转义不报错
    let _ = driver.search_objects(&p, "lo*s?x\\y", 10).await.unwrap();

    clear_connection_cache();
}

#[tokio::test]
async fn mock_execute_input_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-exec");
    let driver = ElasticsearchDriver;
    assert!(driver.execute(&p, "  ").await.is_err());
    // SQL 多条 + limit 追加/已有 LIMIT 不追加 + 截断
    let r = driver
        .execute(&p, "SELECT n FROM logs; SELECT n FROM logs LIMIT 5")
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].rows.len(), 5);
    let r = driver
        .execute_limited(&p, "SELECT n FROM logs", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    let r = driver
        .execute_limited(&p, "SELECT n FROM logs LIMIT 5", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(driver.execute(&p, "SELECT errmarker FROM logs").await.is_err());
    // DSL 无 size / 有 size 取小 / 坏 JSON / 错误
    let r = driver
        .execute_limited(&p, "{\"query\": {\"match_all\": {}}, \"size\": 100}", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    let r = driver
        .execute_limited(&p, "{\"query\": {\"match_all\": {}}}", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = driver.execute(&p, "{\"query\": {\"match_all\": {}}, \"size\": 2}").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(driver.execute(&p, "{bad json").await.is_err());
    assert!(driver
        .execute(&p, "{\"query\": {\"match\": {\"x\": \"errmarker\"}}}")
        .await
        .is_err());
    // DSL 带索引过滤
    let mut filtered = mock_params(&server, "cov-es-exec-filter");
    filtered.database = Some("logs".into());
    let r = driver.execute(&filtered, "{\"size\": 1}").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // REST 多块 + limit 截断
    let r = driver
        .execute_limited(
            &p,
            "GET /_cat/indices?v\n\nPOST /logs/_search\n{\"size\": 5}",
            1,
        )
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[1].rows.len(), 1);
    assert!(r[1].truncated);
    // REST 各形状
    let r = driver.execute(&p, "GET /logs/_count").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver
        .execute(&p, "POST /logs/_doc\n{\"title\": \"hi\"}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "HEAD /logs").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = driver.execute(&p, "GET _cat/indices?v").await.unwrap();
    assert_eq!(r[0].columns, vec!["health", "status", "index"]);
    let r = driver
        .execute(&p, "POST /_bulk\n{\"index\": {\"_index\": \"logs\", \"_id\": \"1\"}}\n{\"title\": \"a\"}\n{\"index\": {\"_index\": \"logs\", \"_id\": \"2\"}}\n{\"title\": \"b\"}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert_eq!(r[0].affected, 1);
    let r = driver
        .execute(&p, "POST /_msearch\n{\"index\": \"logs\"}\n{\"query\": {\"match_all\": {}}}")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "PUT /newidx").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = driver.execute(&p, "DELETE /logs/_doc/1").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // REST 错误状态
    assert!(matches!(
        driver.execute(&p, "GET /err401").await,
        Err(DbError::Connection(_))
    ));
    assert!(matches!(
        driver.execute(&p, "GET /err403").await,
        Err(DbError::Connection(_))
    ));
    assert!(matches!(
        driver.execute(&p, "GET /err500").await,
        Err(DbError::Query(_))
    ));
    assert!(driver.execute(&p, "GET /emptybody/_search").await.is_ok());
    // readonly: SQL 写拦截 / REST 写拦截 / 读放行
    let mut ro = mock_params(&server, "cov-es-ro");
    ro.extra = json!({"readonly": true});
    assert!(driver.execute(&ro, "DELETE FROM logs WHERE n = 1").await.is_err());
    assert!(driver.execute(&ro, "PUT /newidx").await.is_err());
    assert!(driver.execute(&ro, "POST /logs/_doc\n{}").await.is_err());
    assert!(driver
        .execute(&ro, "POST /logs/_search\n{\"size\": 1}")
        .await
        .is_ok());
    clear_connection_cache();
}

#[tokio::test]
async fn mock_index_admin_paths() {
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-es-admin");
    let driver = ElasticsearchDriver;
    driver.create_index(&p, "newidx").await.unwrap();
    assert!(driver.create_index(&p, "existing").await.is_err());
    assert!(driver.create_index(&p, "Bad").await.is_err());
    driver.delete_index(&p, "newidx").await.unwrap();
    // rename_index 成功
    let r = driver.rename_index(&p, "logs", "logs2").await.unwrap();
    assert_eq!(r["created"], json!(5));
    // 同名 / 目标已存在 / HEAD 错误
    assert!(driver.rename_index(&p, "logs", "logs").await.is_err());
    assert!(driver.rename_index(&p, "logs", "taken").await.is_err());
    assert!(driver.rename_index(&p, "logs", "headerr").await.is_err());
    // settings 读取失败容忍
    let r = driver.rename_index(&p, "nosettings", "nosettings2").await.unwrap();
    assert_eq!(r["created"], json!(5));
    // reindex 各失败形态（删目标保源）
    assert!(driver.rename_index(&p, "logs", "timeout-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "fail-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "partial-idx").await.is_err());
    assert!(driver.rename_index(&p, "logs", "err-idx").await.is_err());
    // rename via alias 成功（轮询两次）
    let r = rename_index_via_alias(&p, "logs", "logs-alias-target")
        .await
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    // 源不存在 / 缺 task / failures / 计数不一致
    assert!(rename_index_via_alias(&p, "missing-src", "dst1").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "notask").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "dstfail").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "dstcount").await.is_err());
    assert!(rename_index_via_alias(&p, "", "dst").await.is_err());
    assert!(rename_index_via_alias(&p, "logs", "logs").await.is_err());
    let mut ro = mock_params(&server, "cov-es-admin-ro");
    ro.extra = json!({"readonly": true});
    assert!(rename_index_via_alias(&ro, "logs", "dst").await.is_err());
    clear_connection_cache();
}

#[tokio::test]
async fn mock_session_and_cancel_paths() {
    let server = spawn_mock(false);
    let mut p = mock_params(&server, "cov-es-session");
    p.database = Some("logs".into());
    let driver = ElasticsearchDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "elasticsearch");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("lmdesk-es-"));
    assert_eq!(session.state().database.as_deref(), Some("logs"));
    session.ping().await.unwrap();
    // REST 读 / DSL / SQL
    let r = session.execute("GET /_cat/indices?v").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("{\"size\": 2}").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = session.execute("SELECT n FROM logs").await.unwrap();
    assert_eq!(r[0].rows.len(), 5);
    assert!(session.execute("{bad").await.is_err());
    // USE 切索引
    session.execute("USE users").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("users"));
    let r = session.execute("{\"size\": 1}").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    // BEGIN 缓冲写、读直执行、COMMIT 逐条
    session.execute("BEGIN").await.unwrap();
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    session
        .execute("POST /logs/_doc\n{\"title\": \"a\"}")
        .await
        .unwrap();
    session.execute("PUT /newidx").await.unwrap();
    let r = session.execute("GET /logs/_count").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r.len(), 2);
    assert!(!session.state().in_transaction);
    // ROLLBACK 丢弃
    session.execute("START TRANSACTION").await.unwrap();
    session.execute("DELETE /logs").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    // 无缓冲 COMMIT/ROLLBACK
    let r = session.execute("COMMIT").await.unwrap();
    assert!(r.is_empty());
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    // COMMIT 中途失败定位
    session.execute("BEGIN").await.unwrap();
    session.execute("PUT /newidx2").await.unwrap();
    session.execute("GET /err500").await.unwrap_err();
    session.execute("PUT /existing").await.unwrap();
    assert!(session.execute("COMMIT").await.is_err());
    // cancel 命中两个任务
    *server.cfg.opaque_id.lock().unwrap() = Some(server_id.clone());
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    let requests = server.cfg.requests.lock().unwrap().clone();
    assert!(requests.iter().any(|r| r.contains("/_tasks/node1:42/_cancel")));
    assert!(requests.iter().any(|r| r.contains("/_tasks/node1:44/_cancel")));
    assert!(driver
        .cancel_server_query(&p, "lmdesk-es-nonexistent")
        .await
        .is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    // readonly 会话 SQL 写拦截
    let mut ro = mock_params(&server, "cov-es-session-ro");
    ro.extra = json!({"readonly": true});
    let mut session = driver.open_session(&ro).await.unwrap();
    assert!(session
        .execute("DELETE FROM logs WHERE n = 1")
        .await
        .is_err());
    assert!(session.execute("PUT /newidx").await.is_err());
    session.close().await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
async fn mock_non_es_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-es-nones");
    assert!(matches!(
        ElasticsearchDriver.test_connection(&p).await,
        Err(DbError::Connection(_))
    ));
    assert!(ElasticsearchDriver.open_session(&p).await.is_err());
    clear_connection_cache();
}
