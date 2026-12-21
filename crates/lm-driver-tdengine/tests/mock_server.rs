//! TDengine 驱动本地 mock HTTP 服务器测试：真跑 taosAdapter REST 请求/响应，
//! 覆盖连接、元数据树、分页、写入、认证与错误码（3.x 与 2.x 形状）。


use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_tdengine::TdengineDriver;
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
        database: Some("power".into()),
        ..Default::default()
    }
}

/// TDengine 3.x 成功响应形状。
fn td_ok(meta: &[(&str, &str)], data: serde_json::Value) -> String {
    let column_meta: Vec<_> = meta
        .iter()
        .map(|(name, ty)| json!([name, ty, 8]))
        .collect();
    json!({"code": 0, "column_meta": column_meta, "data": data, "rows": data.as_array().map(|a| a.len()).unwrap_or(0)})
        .to_string()
}

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock(|req| {
        let sql = req.body.as_str();
        if sql.contains("server_version") {
            (200, vec![], td_ok(&[("server_version()", "VARCHAR")], json!([["3.3.0"]])))
        } else if sql == "SHOW DATABASES" {
            (
                200,
                vec![],
                td_ok(
                    &[("name", "VARCHAR")],
                    json!([["information_schema"], ["power"], ["performance_schema"]]),
                ),
            )
        } else if sql == "SHOW TABLES" {
            (200, vec![], td_ok(&[("table_name", "VARCHAR")], json!([["meters"]])))
        } else if sql == "SHOW STABLES" {
            (200, vec![], td_ok(&[("stable_name", "VARCHAR")], json!([["meters"]])))
        } else if sql.starts_with("DESCRIBE") {
            (
                200,
                vec![],
                td_ok(
                    &[("field", "VARCHAR"), ("type", "VARCHAR")],
                    json!([["ts", "TIMESTAMP"], ["current", "FLOAT"], ["location", "BINARY"]]),
                ),
            )
        } else if sql.contains("COUNT(*)") {
            (200, vec![], td_ok(&[("count(*)", "BIGINT")], json!([[2]])))
        } else if sql.contains("bad_table") {
            (
                400,
                vec![],
                json!({"code": 9728, "desc": "Table does not exist: bad_table"}).to_string(),
            )
        } else if sql.starts_with("SELECT * FROM") {
            (
                200,
                vec![],
                td_ok(
                    &[("ts", "TIMESTAMP"), ("current", "FLOAT")],
                    json!([["2024-01-01 00:00:00.000", 10.5], ["2024-01-01 00:01:00.000", 11.0]]),
                ),
            )
        } else if sql.starts_with("INSERT") {
            (200, vec![], td_ok(&[("affected_rows", "INT")], json!([[3]])))
        } else if sql.contains("bad_table") {
            (
                400,
                vec![],
                json!({"code": 9728, "desc": "Table does not exist: bad_table"}).to_string(),
            )
        } else {
            (200, vec![], td_ok(&[("x", "INT")], json!([[1]])))
        }
    })
    .await;
    let p = params(port);
    let d = TdengineDriver;

    d.test_connection(&p).await.unwrap();

    // 元数据：系统库隐藏，表/超级表去重，DESCRIBE 取列
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "power");
    assert_eq!(tree[0].children.len(), 1);
    let meters = &tree[0].children[0];
    assert_eq!(meters.name, "meters");
    assert_eq!(
        meters.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["ts", "current", "location"]
    );

    let page = d.table_page(&p, None, "meters", 1, 50).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["ts", "current"]);
    assert_eq!(page.rows[0][1], json!(10.5));

    // 写入 affected_rows
    let results = d
        .execute(&p, "INSERT INTO meters VALUES (now, 1.0)")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 3);

    // 服务端错误码 -> Query 错误带 desc
    match d.execute(&p, "SELECT * FROM bad_table").await {
        Err(DbError::Query(msg)) => assert!(msg.contains("9728"), "{msg}"),
        other => panic!("应为 Query 错误，实际 {other:?}"),
    }

    // 请求侧：默认 root/taosdata Basic 认证；execute 带默认库路径
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter()
            .all(|r| r.authorization.as_deref() == Some("Basic cm9vdDp0YW9zZGF0YQ==")),
        "{reqs:?}"
    );
    assert!(
        reqs.iter().any(|r| r.path == "/rest/sql/power"),
        "execute 应带默认库: {reqs:?}"
    );
    assert!(
        reqs.iter().any(|r| r.path == "/rest/sql"),
        "元数据 SHOW DATABASES 不带库: {reqs:?}"
    );
}

#[tokio::test]
async fn mock_auth_failure_is_connection_error() {
    let (port, _) = start_mock(|_req| (401, vec![], "unauthorized".into())).await;
    let d = TdengineDriver;
    assert!(matches!(
        d.test_connection(&params(port)).await,
        Err(DbError::Connection(_))
    ));
}

#[tokio::test]
async fn mock_v2_response_shape() {
    // 2.x 形状：status/head/data
    let (port, _) = start_mock(|_req| {
        (
            200,
            vec![],
            json!({"status": "succ", "head": ["server_version()"], "data": [["2.6.0"]], "rows": 1})
                .to_string(),
        )
    })
    .await;
    TdengineDriver.test_connection(&params(port)).await.unwrap();
}
