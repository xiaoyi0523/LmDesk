//! ClickHouse 驱动本地 mock HTTP 服务器测试：真跑 HTTP 请求/响应，
//! 覆盖连接、元数据树、分页、查询/写入、认证与错误状态。

use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_clickhouse::ClickhouseDriver;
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

fn ch_json(meta: &[(&str, &str)], data: serde_json::Value) -> String {
    let meta: Vec<_> = meta
        .iter()
        .map(|(name, ty)| json!({"name": name, "type": ty}))
        .collect();
    json!({"meta": meta, "data": data, "rows": data.as_array().map(|a| a.len()).unwrap_or(0)})
        .to_string()
}

fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("default".into()),
        password: Some("pw123".into()),
        database: Some("app".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock(|req| {
        let sql = req.body.as_str();
        if sql.contains("system.databases") {
            (
                200,
                vec![],
                ch_json(&[("name", "String")], json!([{"name": "app"}, {"name": "empty_db"}])),
            )
        } else if sql.contains("system.tables") {
            (
                200,
                vec![],
                ch_json(
                    &[("database", "String"), ("name", "String"), ("engine", "String")],
                    json!([
                        {"database": "app", "name": "users", "engine": "MergeTree"},
                        {"database": "app", "name": "v_users", "engine": "View"}
                    ]),
                ),
            )
        } else if sql.contains("system.columns") {
            (
                200,
                vec![],
                ch_json(
                    &[("database", "String"), ("table", "String"), ("name", "String")],
                    json!([
                        {"database": "app", "table": "users", "name": "id"},
                        {"database": "app", "table": "users", "name": "name"},
                        {"database": "app", "table": "v_users", "name": "id"}
                    ]),
                ),
            )
        } else if sql.contains("count()") {
            (200, vec![], ch_json(&[("c", "UInt64")], json!([{"c": "2"}])))
        } else if sql.contains("bad_table") {
            (
                400,
                vec![],
                "Code: 60. DB::Exception: Table app.bad_table does not exist.".into(),
            )
        } else if sql.starts_with("SELECT * FROM") {
            (
                200,
                vec![],
                ch_json(
                    &[("id", "UInt64"), ("name", "String")],
                    json!([{"id": "1", "name": "小明"}, {"id": "2", "name": "小红"}]),
                ),
            )
        } else if sql.starts_with("INSERT") {
            (
                200,
                vec![(
                    "X-ClickHouse-Summary".into(),
                    "{\"written_rows\":\"3\"}".into(),
                )],
                String::new(),
            )
        } else if sql.contains("bad_table") {
            (
                400,
                vec![],
                "Code: 60. DB::Exception: Table app.bad_table does not exist.".into(),
            )
        } else {
            (200, vec![], ch_json(&[("1", "UInt8")], json!([{"1": 1}])))
        }
    })
    .await;
    let p = params(port);
    let d = ClickhouseDriver;

    d.test_connection(&p).await.unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 2);
    let app = tree.iter().find(|n| n.name == "app").unwrap();
    assert_eq!(app.kind, "database");
    let users = app.children.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(
        users.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "name"]
    );
    let view = app.children.iter().find(|n| n.name == "v_users").unwrap();
    assert_eq!(view.kind, "view");

    let page = d.table_page(&p, None, "users", 1, 50).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "name"]);
    assert_eq!(page.rows[0], vec![json!("1"), json!("小明")]);

    // 查询 + 写入多语句
    let results = d
        .execute(&p, "SELECT 1; INSERT INTO users VALUES (3, 'x')")
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[1].affected, 3);

    // 服务端错误 -> Query 错误且带详情
    match d.execute(&p, "SELECT * FROM bad_table").await {
        Err(DbError::Query(msg)) => assert!(msg.contains("does not exist"), "{msg}"),
        other => panic!("应为 Query 错误，实际 {other:?}"),
    }

    // 请求侧校验：database 参数、default_format、Basic 认证都带上了
    let reqs = recorded.lock().unwrap().clone();
    assert!(reqs.iter().all(|r| r.path.contains("database=app")), "{reqs:?}");
    assert!(
        reqs.iter().any(|r| r.path.contains("default_format=JSON")),
        "查询应带 default_format: {reqs:?}"
    );
    // Basic default:pw123
    assert!(
        reqs.iter()
            .all(|r| r.authorization.as_deref() == Some("Basic ZGVmYXVsdDpwdzEyMw==")),
        "{reqs:?}"
    );
}

#[tokio::test]
async fn mock_auth_failure_is_connection_error() {
    let (port, _recorded) = start_mock(|_req| {
        (
            401,
            vec![],
            "Code: 516. DB::Exception: default: Authentication failed.".into(),
        )
    })
    .await;
    let d = ClickhouseDriver;
    assert!(matches!(
        d.test_connection(&params(port)).await,
        Err(DbError::Connection(_))
    ));
}
