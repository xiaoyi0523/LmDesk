//! Elasticsearch 驱动（REST，默认 9200）
//!
//! 直接用 reqwest 调 REST 接口，不引入官方 elasticsearch crate：
//! - `test_connection`：`GET /`；`metadata_tree`：`_cat/indices` 列索引
//!   （隐藏 `.` 开头的系统索引）+ `_mapping` 取字段，索引=表、字段=列
//!   （嵌套 `properties` 展开为点分列名）；填了 `database` 时只看该
//!   索引/索引模式。`table_page`：PIT（point in time）+ `_shard_doc`
//!   排序分页，列为 `_id` + `_source` 字段并集。浅页在 PIT 内用
//!   `from`/`size`，深页（超出 `index.max_result_window` 默认
//!   10000）用 `search_after` 逐批走，不再被结果窗口截断报错；
//!   顺序翻页（导出）缓存 PIT + 游标续走，保证同一快照不重不漏。
//!   PIT 不可用（ES < 7.10 等）时浅页回退无 PIT 的 `from`/`size`，
//!   深页回退无 PIT 的 `search_after` 并如实报错。
//! - `execute` 二选一（按输入形状自动分派）：
//!   1. SQL：以 `SELECT`/`WITH`/`SHOW`/`DESCRIBE` 开头走
//!      `POST /_sql?format=json`（需集群装 SQL 插件，ES 默认带）；
//!      多条 SQL 用分号切分逐条执行。
//!   2. DSL JSON：以 `{` 开头的 JSON 原样作为请求体
//!      `POST /{database 或 _all}/_search`，结果按 hits 展开。
//! - 认证：HTTP Basic（填了用户名时）或 `extra.api_key`
//!   （`Authorization: ApiKey ...`）。`extra.scheme=https` 开 TLS
//!   （ES 8 默认 HTTPS），`extra.ssl_verify=false` 跳过自签名校验。
//! - reqwest 关掉默认特性（无 system-proxy）且 builder 显式
//!   `no_proxy()`，不读 egress 代理环境变量，本地/内网地址直连。

use std::time::Duration;

use async_trait::async_trait;
use lm_db::{
    normalize_page, page_offset, sort_search_objects, split_sql_statements, ConnectionParams,
    DbDriver, DbError, QueryResult, Result, SearchObject, TablePage, TableStats, TreeNode,
};
use serde_json::{json, Value as Json};

/// Elasticsearch 驱动（无状态）。
#[derive(Debug, Default, Clone, Copy)]
pub struct ElasticsearchDriver;

const DEFAULT_PORT: u16 = 9200;

mod conn;
pub use conn::*;
mod query;
pub(crate) use query::*;
mod paging;
pub(crate) use paging::*;
mod driver_impl;
mod rest;
pub use rest::rename_index_via_alias;
mod session;
#[cfg(test)]
mod cov_tests;
#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ConnectionParams {
        ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn kind_and_url_building() {
        assert_eq!(ElasticsearchDriver.kind(), "elasticsearch");
        assert_eq!(base_url(&params()).unwrap(), "http://127.0.0.1:9200");
        assert_eq!(indices_path(&params()), "/_cat/indices?format=json&h=index,docs.count,store.size,pri.store.size&bytes=b");
        assert_eq!(mapping_path(&params()), "/_mapping");
        assert_eq!(search_path("logs-2026.12"), "/logs-2026.12/_search");
        assert_eq!(search_path("logs-*"), "/logs-*/_search");

        let p = ConnectionParams {
            host: Some("es.example.com".to_string()),
            port: Some(9243),
            database: Some("app logs".to_string()),
            extra: json!({"scheme": "https"}),
            ..Default::default()
        };
        assert_eq!(base_url(&p).unwrap(), "https://es.example.com:9243");
        assert_eq!(
            indices_path(&p),
            "/_cat/indices/app%20logs?format=json&h=index,docs.count,store.size,pri.store.size&bytes=b"
        );
        assert_eq!(mapping_path(&p), "/app%20logs/_mapping");

        let v6 = ConnectionParams {
            host: Some("::1".to_string()),
            ..Default::default()
        };
        assert_eq!(base_url(&v6).unwrap(), "http://[::1]:9200");
        assert!(matches!(
            base_url(&ConnectionParams::default()),
            Err(DbError::Connection(_))
        ));
    }

    #[test]
    fn request_body_building() {
        assert_eq!(
            search_body(3, 20),
            json!({"from": 40, "size": 20, "track_total_hits": true,
                   "query": {"match_all": {}}})
        );
        assert_eq!(search_body(0, 0)["from"], json!(0));
        assert_eq!(search_body(0, 0)["size"], json!(50));
        assert_eq!(sql_body("SELECT 1"), json!({"query": "SELECT 1"}));
        assert_eq!(classify_execute("  {\"query\":{}}"), ExecuteKind::Dsl);
        assert_eq!(classify_execute("SELECT * FROM logs"), ExecuteKind::Sql);
        assert_eq!(classify_execute("SHOW TABLES"), ExecuteKind::Sql);
    }

    #[test]
    fn deep_paging_bodies_and_walk_plan() {
        // max_result_window=10000：from+size 超过即深页
        assert!(!is_deep_page(10, 1000)); // 9000+1000=10000 恰好可达
        assert!(is_deep_page(11, 1000));
        assert!(!is_deep_page(200, 50));
        assert!(is_deep_page(201, 50));
        // PIT 请求体：sort _shard_doc、search_after 透传、无 from
        let body = pit_search_body("pit1", 1000, None, Some(&json!([12345])));
        assert_eq!(body["pit"]["id"], json!("pit1"));
        assert_eq!(body["sort"], json!([{"_shard_doc": "asc"}]));
        assert_eq!(body["search_after"], json!([12345]));
        assert!(body.get("from").is_none());
        let body = pit_search_body("pit1", 50, Some(100), None);
        assert_eq!(body["from"], json!(100));
        assert!(body.get("search_after").is_none());
        // 逐批走计划：大跳过段按 1000 批丢弃，尾段连目标页一起取
        assert_eq!(deep_walk_step(11_000, 1000), (1000, 1000));
        assert_eq!(deep_walk_step(1000, 50), (1000, 1000));
        assert_eq!(deep_walk_step(999, 50), (1049, 999));
        assert_eq!(deep_walk_step(0, 50), (50, 0));
        // hit sort 游标提取
        assert_eq!(hit_sort(&json!({"_id": "1", "sort": [42]})), Some(json!([42])));
        assert_eq!(hit_sort(&json!({"_id": "1"})), None);
    }

    /// 模拟 ES 的 PIT + search_after：总 25000 篇，sort 值即序号。
    /// 验证深页（第 12 页/每页 1000）逐批走、顺序下一页走缓存续走，
    /// 且全程不发 from 超窗口的请求。
    #[tokio::test]
    async fn deep_page_via_pit_search_after_mock() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests: std::sync::Arc<std::sync::Mutex<Vec<(String, Json)>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (header_end, content_length) = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break (0, 0);
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&buf[..pos]).to_string();
                        let len = headers
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if buf.len() >= pos + 4 + len {
                            break (pos + 4, len);
                        }
                    }
                };
                if header_end == 0 {
                    continue;
                }
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let body: Json =
                    serde_json::from_slice(&buf[header_end..header_end + content_length])
                        .unwrap_or(Json::Null);
                recorded.lock().unwrap().push((path.clone(), body.clone()));
                let response = if path.contains("/_pit") {
                    json!({ "id": "pit-mock-1" })
                } else {
                    let size = body["size"].as_u64().unwrap_or(0) as usize;
                    let start = match body.get("search_after") {
                        Some(after) => after[0].as_u64().unwrap_or(0) as usize + 1,
                        None => body["from"].as_u64().unwrap_or(0) as usize,
                    };
                    let hits: Vec<Json> = (start..(start + size).min(25_000))
                        .map(|i| {
                            json!({
                                "_id": i.to_string(),
                                "_source": { "n": i },
                                "sort": [i]
                            })
                        })
                        .collect();
                    json!({
                        "pit_id": "pit-mock-1",
                        "hits": { "total": { "value": 25000, "relation": "eq" }, "hits": hits }
                    })
                };
                let payload = response.to_string();
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n{payload}",
                        payload.len()
                    )
                    .as_bytes(),
                );
            }
        });
        let p = ConnectionParams {
            asset_id: Some("lm-test-es-deep".to_string()),
            host: Some("127.0.0.1".to_string()),
            port: Some(port),
            ..Default::default()
        };
        // 第 12 页（offset 11000，深页）：逐批 search_after
        let page12 = ElasticsearchDriver
            .table_page(&p, None, "logs", 12, 1000)
            .await
            .unwrap();
        assert_eq!(page12.total, 25_000);
        assert_eq!(page12.rows.len(), 1000);
        let n_idx = page12.columns.iter().position(|c| c == "n").unwrap();
        assert_eq!(page12.rows[0][n_idx], json!(11_000));
        assert_eq!(page12.rows[999][n_idx], json!(11_999));
        // 顺序下一页走游标缓存：只多一次 search 请求
        let before = requests.lock().unwrap().len();
        let page13 = ElasticsearchDriver
            .table_page(&p, None, "logs", 13, 1000)
            .await
            .unwrap();
        assert_eq!(page13.rows[0][n_idx], json!(12_000));
        let after = requests.lock().unwrap().len();
        assert_eq!(after - before, 1, "续走应只发一次 search");
        // 全程：PIT 只创建一次、无 from 超窗口请求、深走用了 search_after
        let reqs = requests.lock().unwrap();
        assert_eq!(
            reqs.iter().filter(|(path, _)| path.contains("/_pit")).count(),
            1
        );
        for (_, body) in reqs.iter() {
            if let Some(from) = body.get("from").and_then(Json::as_u64) {
                assert!(from + body["size"].as_u64().unwrap_or(0) <= 10_000);
            }
        }
        assert!(reqs
            .iter()
            .any(|(_, body)| body.get("search_after").is_some()));
    }

    #[test]
    fn parse_metadata_responses() {
        let cat = json!([
            {"index": "logs", "docs.count": "8642", "store.size": "25794969", "pri.store.size": "12897484"},
            {"index": ".kibana"}, {"index": "users", "docs.count": "12"}
        ]);
        assert_eq!(parse_indices(&cat), vec!["logs", "users"]);
        let nodes = parse_index_nodes(&cat);
        assert_eq!(nodes.len(), 2);
        let stats = nodes[0].stats.as_ref().expect("logs 应带统计");
        assert_eq!(stats.table_rows, Some(8642));
        assert_eq!(stats.data_length, Some(25794969));
        assert_eq!(stats.primary_size, Some(12897484));

        let mapping = json!({
            "logs": {"mappings": {"properties": {
                "title": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                "user": {"properties": {"name": {"type": "keyword"}}},
                "ts": {"type": "date"}
            }}},
            "users": {"mappings": {"properties": {"id": {"type": "long"}}}}
        });
        let tree = build_tree(parse_index_nodes(&cat), &mapping);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].name, "logs");
        assert_eq!(tree[0].kind, "table");
        let fields: Vec<&str> = tree[0].children.iter().map(|c| c.name.as_str()).collect();
        assert!(fields.contains(&"title"), "{fields:?}");
        assert!(fields.contains(&"title.keyword"), "{fields:?}");
        assert!(fields.contains(&"user"), "{fields:?}");
        assert!(fields.contains(&"user.name"), "{fields:?}");
        assert!(tree[0].children.iter().all(|c| c.kind == "column"));
        assert_eq!(tree[1].children[0].name, "id");
        assert_eq!(tree[0].column_count, Some(tree[0].children.len() as u64));
    }

    #[test]
    fn parse_search_and_sql_responses() {
        let v = json!({"hits": {"total": {"value": 3, "relation": "eq"}, "hits": [
            {"_id": "1", "_source": {"title": "a", "n": 1}},
            {"_id": "2", "_source": {"title": "b", "extra": true}}
        ]}});
        let (columns, rows, total) = parse_search_response(&v);
        assert_eq!(total, 3);
        assert_eq!(columns[0], "_id");
        assert!(columns.contains(&"title".to_string()));
        assert!(columns.contains(&"extra".to_string()));
        assert_eq!(rows[0][0], json!("1"));
        // 缺字段填 Null
        let extra_idx = columns.iter().position(|c| c == "extra").unwrap();
        assert_eq!(rows[0][extra_idx], Json::Null);
        assert_eq!(rows[1][extra_idx], json!(true));

        // 旧版 total 为数字
        let v = json!({"hits": {"total": 1, "hits": []}});
        assert_eq!(parse_search_response(&v).2, 1);

        let v = json!({"columns": [{"name": "id", "type": "long"}],
                       "rows": [[1], [2]]});
        let r = parse_sql_response(&v);
        assert_eq!(r.columns, vec!["id"]);
        assert_eq!(r.rows, vec![vec![json!(1)], vec![json!(2)]]);
    }

    #[test]
    fn status_error_classification() {
        let body = r#"{"error":{"type":"index_not_found_exception","reason":"no such index [x]"},"status":404}"#;
        match status_err(reqwest::StatusCode::NOT_FOUND, body) {
            DbError::Query(msg) => assert!(msg.contains("no such index"), "{msg}"),
            other => panic!("404 应为 Query，实际 {other:?}"),
        }
        assert!(matches!(
            status_err(reqwest::StatusCode::UNAUTHORIZED, "{}"),
            DbError::Connection(_)
        ));
    }

    #[tokio::test]
    async fn unreachable_server_is_connection_error() {
        let p = ConnectionParams {
            host: Some("127.0.0.1".to_string()),
            port: Some(59992),
            ..Default::default()
        };
        let err = ElasticsearchDriver.test_connection(&p).await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "不可达地址必须返回连接错误（非 Unsupported），实际: {err:?}"
        );
        let err = ElasticsearchDriver
            .execute(&p, "SELECT * FROM logs")
            .await;
        assert!(
            matches!(err, Err(DbError::Connection(_))),
            "execute 不可达必须返回连接错误，实际: {err:?}"
        );
    }
    #[test]
    fn index_name_validation() {
        assert!(ElasticsearchDriver::validate_index("logs-2026.12").is_ok());
        assert!(ElasticsearchDriver::validate_index("").is_err());
        assert!(ElasticsearchDriver::validate_index(".kibana").is_err());
        assert!(ElasticsearchDriver::validate_index("Logs").is_err());
        assert!(ElasticsearchDriver::validate_index("a/b").is_err());
    }

}
