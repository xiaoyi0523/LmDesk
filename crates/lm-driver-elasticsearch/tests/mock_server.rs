//! Elasticsearch 驱动本地 mock HTTP 服务器测试：真跑 REST 请求/响应，
//! 覆盖连接、元数据树、分页、SQL/DSL 执行、认证与错误状态。


use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_elasticsearch::ElasticsearchDriver;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Debug)]
struct Recorded {
    path: String,
    authorization: Option<String>,
    body: String,
}

/// 极简 HTTP/1.1 mock：keep-alive 循环读请求，按 handler 返回 (status, headers, body)。
async fn start_mock<F>(handler: F) -> (u16, Arc<Mutex<Vec<Recorded>>>)
where
    F: Fn(&Recorded) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded2 = recorded.clone();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let recorded = recorded2.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                handle_conn(stream, recorded, handler).await;
            });
        }
    });
    (port, recorded)
}

async fn handle_conn<F>(
    stream: TcpStream,
    recorded: Arc<Mutex<Vec<Recorded>>>,
    handler: Arc<F>,
) where
    F: Fn(&Recorded) -> (u16, Vec<(String, String)>, String) + Send + Sync,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    loop {
        let mut request_line = String::new();
        match reader.read_line(&mut request_line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if request_line.trim().is_empty() {
            continue;
        }
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();
        let mut content_length = 0usize;
        let mut authorization = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-length" => content_length = v.trim().parse().unwrap_or(0),
                    "authorization" => authorization = Some(v.trim().to_string()),
                    _ => {}
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body).await.is_err() {
            return;
        }
        let req = Recorded {
            path,
            authorization,
            body: String::from_utf8_lossy(&body).into_owned(),
        };
        recorded.lock().unwrap().push(req.clone());
        let (status, headers, resp_body) = handler(&req);
        let reason = match status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            404 => "Not Found",
            _ => "Error",
        };
        let mut resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n",
            resp_body.len()
        );
        for (k, v) in headers {
            resp.push_str(&format!("{k}: {v}\r\n"));
        }
        resp.push_str("\r\n");
        resp.push_str(&resp_body);
        if write_half.write_all(resp.as_bytes()).await.is_err() {
            return;
        }
    }
}

fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("elastic".into()),
        password: Some("pw123".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock(|req| {
        let path = req.path.as_str();
        if path == "/" {
            (
                200,
                vec![],
                json!({"cluster_name": "mock", "version": {"number": "8.11.0"}}).to_string(),
            )
        } else if path.starts_with("/_cat/indices") {
            (
                200,
                vec![],
                json!([{"index": "users"}, {"index": ".kibana"}, {"index": "orders"}])
                    .to_string(),
            )
        } else if path.ends_with("/_mapping") || path == "/_mapping" {
            (
                200,
                vec![],
                json!({
                    "users": {"mappings": {"properties": {
                        "name": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                        "addr": {"properties": {"city": {"type": "keyword"}}}
                    }}},
                    "orders": {"mappings": {"properties": {"total": {"type": "double"}}}}
                })
                .to_string(),
            )
        } else if path == "/users/_search" {
            // 校验分页请求体
            let body: serde_json::Value = serde_json::from_str(&req.body).unwrap_or(json!({}));
            assert_eq!(body["from"], json!(50));
            assert_eq!(body["size"], json!(50));
            (
                200,
                vec![],
                json!({"hits": {"total": {"value": 2}, "hits": [
                    {"_id": "1", "_source": {"name": "小明", "age": 30}},
                    {"_id": "2", "_source": {"name": "小红"}}
                ]}})
                .to_string(),
            )
        } else if path == "/_all/_search" {
            (
                200,
                vec![],
                json!({"hits": {"total": {"value": 1}, "hits": [
                    {"_id": "9", "_source": {"name": "DSL结果"}}
                ]}})
                .to_string(),
            )
        } else if path.starts_with("/_sql") {
            (
                200,
                vec![],
                json!({"columns": [{"name": "name", "type": "text"}], "rows": [["小明"], ["小红"]]})
                    .to_string(),
            )
        } else if path.contains("missing") {
            (
                404,
                vec![],
                json!({"error": {"type": "index_not_found_exception", "reason": "no such index [missing]"}})
                    .to_string(),
            )
        } else {
            (404, vec![], json!({"error": {"reason": "unknown path"}}).to_string())
        }
    })
    .await;
    let p = params(port);
    let d = ElasticsearchDriver;

    d.test_connection(&p).await.unwrap();

    // 元数据：系统索引隐藏，嵌套字段展开
    let tree = d.metadata_tree(&p).await.unwrap();
    let names: Vec<&str> = tree.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["users", "orders"]);
    let users = &tree[0];
    let cols: Vec<&str> = users.children.iter().map(|c| c.name.as_str()).collect();
    assert!(cols.contains(&"name"), "{cols:?}");
    assert!(cols.contains(&"name.keyword"), "{cols:?}");
    assert!(cols.contains(&"addr.city"), "{cols:?}");

    // 分页（第 2 页 -> from=50）
    let page = d.table_page(&p, None, "users", 2, 50).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns[0], "_id");
    assert_eq!(page.rows[0][0], json!("1"));
    // 缺字段填 Null
    let age_idx = page.columns.iter().position(|c| c == "age").unwrap();
    assert_eq!(page.rows[1][age_idx], serde_json::Value::Null);

    // SQL 执行
    let results = d.execute(&p, "SELECT name FROM users").await.unwrap();
    assert_eq!(results[0].columns, ["name"]);
    assert_eq!(results[0].rows.len(), 2);

    // DSL 执行
    let results = d
        .execute(&p, "{\"query\": {\"match_all\": {}}, \"size\": 1}")
        .await
        .unwrap();
    assert_eq!(results[0].rows[0][0], json!("9"));

    // 索引不存在 -> Query 错误带 reason
    match d.table_page(&p, None, "missing", 1, 10).await {
        Err(DbError::Query(msg)) => assert!(msg.contains("no such index"), "{msg}"),
        other => panic!("应为 Query 错误，实际 {other:?}"),
    }
    // 非法索引名连接前拒绝
    assert!(matches!(
        d.table_page(&p, None, "a/b", 1, 10).await,
        Err(DbError::Query(_))
    ));
    // 坏 DSL JSON
    assert!(matches!(
        d.execute(&p, "{not json").await,
        Err(DbError::Query(_))
    ));

    // Basic 认证带上了（elastic:pw123）
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter()
            .all(|r| r.authorization.as_deref() == Some("Basic ZWxhc3RpYzpwdzEyMw==")),
        "{reqs:?}"
    );
}

#[tokio::test]
async fn mock_not_elasticsearch_and_auth_failure() {
    // 200 但不是 ES
    let (port, _) = start_mock(|_req| (200, vec![], json!({"hello": "world"}).to_string())).await;
    let d = ElasticsearchDriver;
    assert!(matches!(
        d.test_connection(&params(port)).await,
        Err(DbError::Connection(_))
    ));

    // 401 -> 连接错误
    let (port, _) = start_mock(|_req| {
        (
            401,
            vec![],
            json!({"error": {"reason": "missing authentication credentials"}}).to_string(),
        )
    })
    .await;
    assert!(matches!(
        d.test_connection(&params(port)).await,
        Err(DbError::Connection(_))
    ));
}

#[tokio::test]
async fn mock_api_key_auth_header() {
    let (port, recorded) = start_mock(|_req| {
        (
            200,
            vec![],
            json!({"cluster_name": "mock", "version": {"number": "8.0"}}).to_string(),
        )
    })
    .await;
    let mut p = params(port);
    p.username = None;
    p.password = None;
    p.extra = json!({"api_key": "test-api-key"});
    ElasticsearchDriver.test_connection(&p).await.unwrap();
    let reqs = recorded.lock().unwrap().clone();
    assert_eq!(
        reqs[0].authorization.as_deref(),
        Some("ApiKey test-api-key")
    );
}
