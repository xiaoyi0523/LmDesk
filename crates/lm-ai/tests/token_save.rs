//! 省 token 三招集成测：工具输出压缩回填 + fetch_tool_result 取回、
//! 同调用重复去重、schema_index 一次探测建索引后查询不重复探测。

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lm_ai::{
    run_agent, AgentEvent, AgentOptions, AiClient, ChatMessage, ModelConfig, StaticApprover,
    ToolExecutor, ToolOutcome,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn config(base_url: String) -> ModelConfig {
    ModelConfig {
        id: "m1".into(),
        name: "mock".into(),
        base_url,
        api_key: "test-key".into(),
        model: "mock-model".into(),
        stream: true,
        ..Default::default()
    }
}

async fn spawn_mock<F>(handler: F) -> (String, Arc<Mutex<Vec<String>>>)
where
    F: Fn(usize, &str) -> (String, String) + Send + Sync + 'static,
{
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured2 = captured.clone();
    let counter = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(handler);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let captured = captured2.clone();
            let counter = counter.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf: Vec<u8> = Vec::new();
                let mut tmp = [0u8; 8192];
                let header_end = loop {
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        }
                    }
                };
                let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_length: usize = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_length {
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&buf).to_string();
                let index = counter.fetch_add(1, Ordering::SeqCst);
                captured.lock().unwrap().push(request.clone());
                let (content_type, body) = handler(index, &request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/v1"), captured)
}

fn sse(chunks: &[Value]) -> (String, String) {
    let mut body = String::new();
    for chunk in chunks {
        body.push_str(&format!("data: {chunk}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    ("text/event-stream".to_string(), body)
}

fn tool_call(id: &str, name: &str, args: Value) -> Value {
    json!({"choices": [{"delta": {"tool_calls": [{
        "index": 0, "id": id, "type": "function",
        "function": {"name": name, "arguments": args.to_string()}
    }]}}]})
}

struct BigExecutor {
    executed: Arc<Mutex<Vec<String>>>,
}

impl ToolExecutor for BigExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        _args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<ToolOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            self.executed.lock().unwrap().push(name.to_string());
            match name {
                "execute_sql" => {
                    let rows: Vec<Value> = (0..500)
                        .map(|i| json!({"id": i, "name": format!("user-{i}"), "balance": i * 10}))
                        .collect();
                    Ok(ToolOutcome::ok(serde_json::to_string(&rows).unwrap()))
                }
                "list_db_objects" => Ok(ToolOutcome::ok(
                    json!([{
                        "name": "shop", "kind": "database", "children": [
                            {"name": "orders", "kind": "table", "children": [
                                {"name": "id", "kind": "bigint", "children": []},
                                {"name": "user_id", "kind": "bigint", "children": []}
                            ]},
                            {"name": "users", "kind": "table", "children": [
                                {"name": "id", "kind": "bigint", "children": []}
                            ]}
                        ]
                    }])
                    .to_string(),
                )),
                other => Err(format!("unexpected tool {other}")),
            }
        })
    }
}

#[tokio::test]
async fn compact_fetch_and_dedup() {
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[tool_call(
            "c1",
            "execute_sql",
            json!({"asset_id": "a1", "sql": "SELECT * FROM users"}),
        )]),
        1 => sse(&[
            tool_call(
                "c2",
                "fetch_tool_result",
                json!({"ref_id": "r1", "offset": 20000, "limit": 20000}),
            ),
            json!({"choices": [{"delta": {"tool_calls": [{
                "index": 1, "id": "c3", "type": "function",
                "function": {"name": "execute_sql",
                    "arguments": "{\"asset_id\":\"a1\",\"sql\":\"SELECT * FROM users\"}"}
            }]}}]}),
        ]),
        _ => sse(&[json!({"choices": [{"delta": {"content": "查完了"}}]})]),
    })
    .await;
    let executed = Arc::new(Mutex::new(Vec::new()));
    let executor = BigExecutor {
        executed: executed.clone(),
    };
    let mut events = Vec::new();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base),
        &[ChatMessage::user("查 users 表")],
        &executor,
        &StaticApprover(true),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |ev| events.push(ev),
    )
    .await
    .unwrap();
    assert_eq!(outcome.content, "查完了");
    assert!(outcome.saved_chars > 5_000, "saved={}", outcome.saved_chars);
    let requests = captured.lock().unwrap();
    // 第二轮回填的是压缩摘要：有行数与 fetch 引用，没有尾部行原文
    assert!(requests[1].contains("共 500 行"), "{}", &requests[1][..500]);
    assert!(requests[1].contains("fetch_tool_result"));
    assert!(!requests[1].contains("user-250"));
    // 第三轮：fetch 取回尾部原文 + 同调用重复去重说明
    assert!(requests[2].contains("user-499"));
    assert!(requests[2].contains("完全相同，未重复携带"));
    // Done 事件带节省量
    assert!(events.iter().any(|ev| matches!(
        ev,
        AgentEvent::Done { saved_chars, .. } if *saved_chars > 5_000
    )));
}

#[tokio::test]
async fn schema_index_probes_once() {
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[tool_call(
            "c1",
            "schema_index",
            json!({"asset_id": "a1", "query": "user_id"}),
        )]),
        1 => sse(&[tool_call(
            "c2",
            "schema_index",
            json!({"asset_id": "a1", "query": "users"}),
        )]),
        _ => sse(&[json!({"choices": [{"delta": {"content": "结构清楚了"}}]})]),
    })
    .await;
    let executed = Arc::new(Mutex::new(Vec::new()));
    let executor = BigExecutor {
        executed: executed.clone(),
    };
    let outcome = run_agent(
        &AiClient::new(),
        &config(base),
        &[ChatMessage::user("orders 表结构")],
        &executor,
        &StaticApprover(true),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.content, "结构清楚了");
    // 只探测一次 list_db_objects，第二次查询走索引
    let calls = executed.lock().unwrap();
    assert_eq!(
        calls.iter().filter(|n| *n == "list_db_objects").count(),
        1,
        "{calls:?}"
    );
    let requests = captured.lock().unwrap();
    assert!(requests[1].contains("orders(id bigint, user_id bigint)"));
    assert!(requests[2].contains("users(id bigint)"));
}
