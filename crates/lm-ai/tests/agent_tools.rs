//! mock 模型测工具循环全流程：流式 tool_calls 分片拼装、tool 结果
//! 回填、审批批准/拒绝/超时、步数上限、停止生成、非流式工具调用。

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm_ai::{
    run_agent, AgentEvent, AgentOptions, AiClient, Approver, ApprovalRequest, ChatMessage,
    LocalTools, ModelConfig, StaticApprover, ToolExecutor, ToolOutcome,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn config(base_url: String, stream: bool) -> ModelConfig {
    ModelConfig {
        id: "m1".into(),
        name: "mock".into(),
        base_url,
        api_key: "sk-mock".into(),
        model: "mock-model".into(),
        stream,
        ..Default::default()
    }
}

/// 脚本化 mock OpenAI 服务：handler(第几次请求, 请求原文) -> (content_type, body)。
/// 捕获全部请求原文供断言回填内容。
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

fn delta(value: Value) -> Value {
    json!({"choices": [{"delta": value}]})
}

/// 假执行器：execute_sql 返回固定行，其余转本机执行器（write/render_chart/ls 真跑）。
struct FakeExecutor {
    local: LocalTools,
    executed: Arc<Mutex<Vec<String>>>,
}

impl ToolExecutor for FakeExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<ToolOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            self.executed.lock().unwrap().push(name.to_string());
            if name == "execute_sql" {
                return Ok(ToolOutcome::ok(
                    json!([{"columns": ["n"], "rows": [[42]], "affected": 0}]).to_string(),
                ));
            }
            self.local.execute(name, args).await
        })
    }
}

fn fake_executor() -> (FakeExecutor, Arc<Mutex<Vec<String>>>) {
    let executed = Arc::new(Mutex::new(Vec::new()));
    (
        FakeExecutor {
            local: LocalTools::default(),
            executed: executed.clone(),
        },
        executed,
    )
}

fn event_kinds(events: &[AgentEvent]) -> Vec<String> {
    events
        .iter()
        .map(|e| {
            serde_json::to_value(e).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn full_tool_loop_stream_approval_and_cards() {
    let dir = std::env::temp_dir().join(format!(
        "lm-ai-agent-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("out.txt");
    let target_text = target.display().to_string();

    let (base, captured) = spawn_mock(move |index, _request| match index {
        // 第 1 轮：推理 + 正文 + 两个工具调用（参数分片）
        0 => sse(&[
            delta(json!({"reasoning_content": "先查数再画图"})),
            delta(json!({"content": "我来查一下"})),
            delta(json!({"tool_calls": [{
                "index": 0, "id": "call_sql", "type": "function",
                "function": {"name": "execute_", "arguments": "{\"asset_id\":\"a1\",\"sql\":\"SEL"}
            }]})),
            delta(json!({"tool_calls": [{
                "index": 0,
                "function": {"name": "sql", "arguments": "ECT 42\"}"}
            }]})),
            delta(json!({"tool_calls": [{
                "index": 1, "id": "call_chart", "type": "function",
                "function": {"name": "render_chart", "arguments": "{\"title\":\"结果\",\"labels\":[\"n\"],\"series\":[{\"name\":\"值\",\"data\":[42]}]}"}
            }]})),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}],
                   "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}}),
        ]),
        // 第 2 轮：写文件（危险，走审批）
        1 => sse(&[
            delta(json!({"tool_calls": [{
                "index": 0, "id": "call_write", "type": "function",
                "function": {"name": "write", "arguments": json!({
                    "path": target_text, "content": "答案是 42\n"
                }).to_string()}
            }]})),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
        ]),
        // 第 3 轮：收尾
        _ => sse(&[
            delta(json!({"content": "完成，答案是 42"})),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}],
                   "usage": {"prompt_tokens": 20, "completion_tokens": 8, "total_tokens": 28}}),
        ]),
    })
    .await;

    let (executor, executed) = fake_executor();
    let mut events: Vec<AgentEvent> = Vec::new();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, true),
        &[ChatMessage::user("查一下并写到文件")],
        &executor,
        &StaticApprover(true),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |e| events.push(e),
    )
    .await
    .unwrap();

    assert_eq!(outcome.stopped_reason, "stop");
    assert_eq!(outcome.steps, 3);
    assert_eq!(outcome.tool_calls, 3);
    assert_eq!(outcome.executed_tool_calls, 3);
    assert_eq!(outcome.content, "完成，答案是 42");
    assert_eq!(outcome.usage.unwrap().total_tokens, 43);
    assert_eq!(
        executed.lock().unwrap().clone(),
        vec!["execute_sql", "render_chart", "write"]
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "答案是 42\n");

    let kinds = event_kinds(&events);
    for expected in [
        "thinking",
        "content",
        "tool_args",
        "tool_start",
        "tool_result",
        "chart",
        "approval_request",
        "approval_resolved",
        "fileChanges",
        "done",
    ] {
        assert!(kinds.iter().any(|k| k == expected), "缺事件 {expected}: {kinds:?}");
    }
    // 只读工具不审批，write 审批一次
    assert_eq!(
        kinds.iter().filter(|k| *k == "approval_request").count(),
        1
    );

    // 回填断言：第 2 次请求含 tool 结果 + reasoning_content + 拼好的参数
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].contains("\"tools\""), "首轮应带 tools 定义");
    assert!(requests[0].contains("list_db_objects"), "应含 36 工具定义");
    for name in ["open_designer", "create_automation_draft", "open_terminal_prefill"] {
        assert!(requests[0].contains(name), "首轮 tools 应含新增工具 {name}");
    }
    assert!(requests[1].contains("\"role\":\"tool\""), "{}", requests[1]);
    assert!(requests[1].contains("call_sql"));
    assert!(requests[1].contains("42"), "tool 结果应回填");
    assert!(
        requests[1].contains("先查数再画图"),
        "reasoning_content 应回填"
    );
    assert!(requests[2].contains("call_write"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn approval_reject_and_timeout_feed_back() {
    // 拒绝：write 不执行，拒绝说明回填，模型收尾
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[delta(json!({"tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": {"name": "write", "arguments": "{\"path\":\"/tmp/lm-ai-reject.txt\",\"content\":\"x\"}"}
        }]}))]),
        _ => sse(&[delta(json!({"content": "好的，不写了"}))]),
    })
    .await;
    let (executor, executed) = fake_executor();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, true),
        &[ChatMessage::user("写文件")],
        &executor,
        &StaticApprover(false),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.executed_tool_calls, 0);
    assert!(executed.lock().unwrap().is_empty());
    assert!(!std::path::Path::new("/tmp/lm-ai-reject.txt").exists());
    assert!(captured.lock().unwrap()[1].contains("用户拒绝"));

    // 超时：审批器一直不答，1 秒超时按拒绝
    struct PendingApprover;
    impl Approver for PendingApprover {
        fn approve<'a>(
            &'a self,
            _request: &'a ApprovalRequest,
        ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                true
            })
        }
    }
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[delta(json!({"tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": {"name": "delete", "arguments": "{\"path\":\"/tmp/x\"}"}
        }]}))]),
        _ => sse(&[delta(json!({"content": "超时了"}))]),
    })
    .await;
    let (executor, _) = fake_executor();
    let options = AgentOptions {
        approval_timeout_secs: 1,
        ..Default::default()
    };
    let mut events = Vec::new();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, true),
        &[ChatMessage::user("删文件")],
        &executor,
        &PendingApprover,
        &options,
        Arc::new(AtomicBool::new(false)),
        |e| events.push(e),
    )
    .await
    .unwrap();
    assert_eq!(outcome.executed_tool_calls, 0);
    assert!(captured.lock().unwrap()[1].contains("未在 1 秒内确认"));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ApprovalResolved { timed_out: true, approved: false, .. }
    )));
}

#[tokio::test]
async fn step_limit_forces_final_round_without_tools() {
    let (base, captured) = spawn_mock(|index, request| {
        if request.contains("\"tools\"") {
            sse(&[delta(json!({"tool_calls": [{
                "index": 0, "id": format!("c{index}"), "type": "function",
                "function": {"name": "ls", "arguments": "{\"path\":\"/tmp\"}"}
            }]}))])
        } else {
            sse(&[delta(json!({"content": "步数到限，总结如下"}))])
        }
    })
    .await;
    let (executor, executed) = fake_executor();
    let options = AgentOptions {
        max_steps: 2,
        ..Default::default()
    };
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, true),
        &[ChatMessage::user("一直列目录")],
        &executor,
        &StaticApprover(true),
        &options,
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.stopped_reason, "step_limit");
    assert_eq!(outcome.steps, 3, "2 轮工具 + 1 轮强制收尾");
    assert_eq!(executed.lock().unwrap().len(), 2);
    assert_eq!(captured.lock().unwrap().len(), 3);
    assert!(!captured.lock().unwrap()[2].contains("\"tools\""));
}

#[tokio::test]
async fn cancel_during_approval_stops() {
    struct PendingApprover;
    impl Approver for PendingApprover {
        fn approve<'a>(
            &'a self,
            _request: &'a ApprovalRequest,
        ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                true
            })
        }
    }
    let (base, _) = spawn_mock(|_, _| {
        sse(&[delta(json!({"tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": {"name": "bash", "arguments": "{\"command\":\"rm -rf /tmp/x\"}"}
        }]}))])
    })
    .await;
    let (executor, _) = fake_executor();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel2.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let err = run_agent(
        &AiClient::new(),
        &config(base, true),
        &[ChatMessage::user("删东西")],
        &executor,
        &PendingApprover,
        &AgentOptions::default(),
        cancel,
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(matches!(err, lm_ai::AiError::Cancelled), "{err}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn non_stream_tool_calls_loop() {
    let (base, _) = spawn_mock(|index, _| {
        let body = if index == 0 {
            json!({"choices": [{
                "message": {"role": "assistant", "content": null, "tool_calls": [{
                    "id": "c1", "type": "function",
                    "function": {"name": "ls", "arguments": "{\"path\":\"/tmp\"}"}
                }]},
                "finish_reason": "tool_calls"
            }]})
        } else {
            json!({"choices": [{
                "message": {"role": "assistant", "content": "列完了"},
                "finish_reason": "stop"
            }]})
        };
        ("application/json".to_string(), body.to_string())
    })
    .await;
    let (executor, executed) = fake_executor();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, false),
        &[ChatMessage::user("列 /tmp")],
        &executor,
        &StaticApprover(true),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.content, "列完了");
    assert_eq!(executed.lock().unwrap().clone(), vec!["ls"]);
}
