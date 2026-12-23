//! AI Agent 专项审计回归：A04 步数/调用上限、A05 流不完整不执行、
//! A06 上下文预算真上限、A11 原文豁免逐结果判定、A15 index/schema。
//! 全部 mock 模型 + 计数执行器，不连真实服务。

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lm_ai::{
    build_request_payload, build_request_payload_with_tools, run_agent, tool_definitions,
    AgentEvent, AgentOptions, AiClient, ChatMessage, ModelConfig, StaticApprover, ToolExecutor,
    ToolOutcome,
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

/// 脚本化 mock：handler(第几次请求, 请求原文) -> (content_type, body)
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

fn tool_delta(index: usize, id: &str, name: &str, args: &str) -> Value {
    json!({"choices": [{"delta": {"tool_calls": [{
        "index": index, "id": id, "type": "function",
        "function": {"name": name, "arguments": args}
    }]}}]})
}

fn finish(reason: &str) -> Value {
    json!({"choices": [{"delta": {}, "finish_reason": reason}]})
}

fn content_delta(text: &str) -> Value {
    json!({"choices": [{"delta": {"content": text}}]})
}

/// 计数执行器：记录执行过的工具名，结果可定制。
struct CountingExecutor {
    executed: Arc<Mutex<Vec<String>>>,
    result: ToolOutcome,
}

impl CountingExecutor {
    fn new(result: ToolOutcome) -> (Self, Arc<Mutex<Vec<String>>>) {
        let executed = Arc::new(Mutex::new(Vec::new()));
        (
            CountingExecutor {
                executed: executed.clone(),
                result,
            },
            executed,
        )
    }
}

impl ToolExecutor for CountingExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        _args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<ToolOutcome, String>> + Send + 'a>> {
        let name = name.to_string();
        let executed = self.executed.clone();
        let result = self.result.clone();
        Box::pin(async move {
            executed.lock().unwrap().push(name);
            Ok(result)
        })
    }
    fn approval(&self, _name: &str, _args: &Value) -> lm_ai::ApprovalDecision {
        lm_ai::ApprovalDecision::Direct
    }
}

async fn run(
    base: String,
    stream: bool,
    options: &AgentOptions,
    executor: &dyn ToolExecutor,
) -> (lm_ai::Result<lm_ai::AgentOutcome>, Vec<AgentEvent>) {
    let mut events = Vec::new();
    let outcome = run_agent(
        &AiClient::new(),
        &config(base, stream),
        &[ChatMessage::user("本轮目标：查一下")],
        executor,
        &StaticApprover(true),
        options,
        Arc::new(AtomicBool::new(false)),
        |e| events.push(e),
    )
    .await;
    (outcome, events)
}

/// A04：max_steps=1，第二轮（收尾轮、无工具定义）模型仍返回
/// tool_calls，一律不执行，stopped_reason=step_limit 并明示清单。
#[tokio::test]
async fn a04_final_round_tool_calls_never_execute() {
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[
            tool_delta(0, "c1", "ls", "{\"path\":\"/tmp\"}"),
            finish("tool_calls"),
        ]),
        // 收尾轮仍调工具（审计复现路径）
        _ => sse(&[
            tool_delta(0, "c2", "ls", "{\"path\":\"/tmp\"}"),
            finish("tool_calls"),
        ]),
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let options = AgentOptions {
        max_steps: 1,
        ..Default::default()
    };
    let (outcome, events) = run(base, true, &options, &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.stopped_reason, "step_limit");
    assert_eq!(outcome.executed_tool_calls, 1, "只有第一轮执行");
    assert_eq!(executed.lock().unwrap().len(), 1);
    assert_eq!(captured.lock().unwrap().len(), 2, "收尾后不再发第三轮");
    assert!(
        events.iter().any(|e| matches!(e, AgentEvent::Content { delta }
            if delta.contains("未执行") && delta.contains("ls"))),
        "应明示未执行清单: {events:?}"
    );
}

/// A04：单轮调用数上限与总执行数上限，超限回填错误不执行。
#[tokio::test]
async fn a04_per_round_and_total_caps() {
    // 单轮上限 2，模型一轮发 3 个
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[
            tool_delta(0, "c1", "ls", "{}"),
            tool_delta(1, "c2", "ls", "{}"),
            tool_delta(2, "c3", "ls", "{}"),
            finish("tool_calls"),
        ]),
        _ => sse(&[content_delta("好"), finish("stop")]),
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let options = AgentOptions {
        max_tool_calls_per_round: 2,
        ..Default::default()
    };
    let (outcome, _) = run(base, true, &options, &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.executed_tool_calls, 2);
    assert_eq!(executed.lock().unwrap().len(), 2);
    assert!(
        captured.lock().unwrap()[1].contains("单轮工具调用上限"),
        "超限调用应回填错误明示"
    );

    // 总执行上限 1：第二轮调用不执行并强制收尾
    let (base, _captured) = spawn_mock(|index, request| {
        if request.contains("\"tools\"") {
            sse(&[
                tool_delta(0, &format!("c{index}"), "ls", "{}"),
                finish("tool_calls"),
            ])
        } else {
            sse(&[content_delta("收尾"), finish("stop")])
        }
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let options = AgentOptions {
        max_steps: 10,
        max_total_tool_executions: 1,
        ..Default::default()
    };
    let (outcome, _) = run(base, true, &options, &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.executed_tool_calls, 1);
    assert_eq!(executed.lock().unwrap().len(), 1);
    assert_eq!(outcome.stopped_reason, "tool_limit");
}

/// A05：SSE 只有工具参数分片、EOF 无 finish_reason 无 [DONE]
/// => 报错流不完整，工具不执行。
#[tokio::test]
async fn a05_incomplete_sse_never_executes() {
    let body = format!(
        "data: {}\n\n",
        tool_delta(0, "c1", "ls", "{\"path\":\"/tmp\"}")
    );
    let (base, _) = spawn_mock(move |_, _| ("text/event-stream".to_string(), body.clone())).await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, _) = run(base, true, &AgentOptions::default(), &executor).await;
    let err = outcome.unwrap_err();
    assert!(err.to_string().contains("流不完整"), "{err}");
    assert!(executed.lock().unwrap().is_empty(), "不完整流不得执行工具");

    // 兼容：只有 finish_reason、无 [DONE] 也算完整回合
    let body = format!(
        "data: {}\n\ndata: {}\n\n",
        tool_delta(0, "c1", "ls", "{}"),
        finish("tool_calls")
    );
    let done_body = format!(
        "data: {}\n\ndata: {}\n\n",
        content_delta("完成"),
        finish("stop")
    );
    let (base, _) = spawn_mock(move |index, _| {
        (
            "text/event-stream".to_string(),
            if index == 0 { body.clone() } else { done_body.clone() },
        )
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, _) = run(base, true, &AgentOptions::default(), &executor).await;
    assert_eq!(outcome.unwrap().stopped_reason, "stop");
    assert_eq!(executed.lock().unwrap().len(), 1);
}

/// A05：finish_reason=length 带 tool_calls 不执行（流式与非流式）。
#[tokio::test]
async fn a05_length_finish_never_executes() {
    let (base, _) = spawn_mock(|_, _| {
        sse(&[
            tool_delta(0, "c1", "ls", "{}"),
            finish("length"),
        ])
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, events) = run(base, true, &AgentOptions::default(), &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.stopped_reason, "incomplete");
    assert_eq!(outcome.executed_tool_calls, 0);
    assert!(executed.lock().unwrap().is_empty());
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Content { delta }
        if delta.contains("未执行"))));

    // 非流式同口径
    let (base, _) = spawn_mock(|_, _| {
        let body = json!({"choices": [{
            "message": {"role": "assistant", "content": null, "tool_calls": [{
                "id": "c1", "type": "function",
                "function": {"name": "ls", "arguments": "{}"}
            }]},
            "finish_reason": "content_filter"
        }]});
        ("application/json".to_string(), body.to_string())
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, _) = run(base, false, &AgentOptions::default(), &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.stopped_reason, "incomplete");
    assert!(executed.lock().unwrap().is_empty());
}

/// A06：context_window=2048、max_tokens=1024、输入 5000 中文字
/// => 报错不原样发送；历史可截断时保留本轮目标且 payload 在预算内。
#[test]
fn a06_context_budget_is_hard_cap() {
    let mut cfg = config("https://api.example.com/v1".into(), true);
    cfg.context_window = Some(2048);
    cfg.max_tokens = Some(1024);
    let long = "中".repeat(5000);
    let err = build_request_payload(&cfg, &[ChatMessage::user(long.clone())]).unwrap_err();
    assert!(err.to_string().contains("预算"), "{err}");
    // 带工具 schema 时同样不原样发送
    let tools = tool_definitions(None);
    assert!(
        build_request_payload_with_tools(&cfg, &[ChatMessage::user(long)], &tools).is_err()
    );

    // 历史很长但本轮目标短：截断历史、保留目标、payload 不含旧内容
    cfg.context_window = Some(8192);
    let mut msgs = vec![ChatMessage::system("系统规则")];
    for i in 0..10 {
        msgs.push(ChatMessage::user(format!("旧问题{i} {}", "旧".repeat(1000))));
        msgs.push(ChatMessage::assistant("旧回答".repeat(500)));
    }
    msgs.push(ChatMessage::user("本轮目标：查订单"));
    let payload = build_request_payload(&cfg, &msgs).unwrap();
    let text = payload.to_string();
    assert!(text.contains("本轮目标：查订单"), "本轮目标必须保留");
    assert!(!text.contains("旧问题0"), "旧历史应被截断");
    assert!(text.len() < 20_000, "payload 应在预算量级内: {}", text.len());
}

/// A06 工具轮：工具结果超长时按预算摘要截断，本轮目标不被丢弃。
#[tokio::test]
async fn a06_tool_round_truncates_to_budget_keeps_goal() {
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[tool_delta(0, "c1", "ls", "{}"), finish("tool_calls")]),
        _ => sse(&[content_delta("好"), finish("stop")]),
    })
    .await;
    let (executor, _) = CountingExecutor::new(ToolOutcome::ok("结".repeat(50_000)));
    let mut cfg = config(base, true);
    cfg.context_window = Some(16_384);
    cfg.max_tokens = Some(1024);
    let outcome = run_agent(
        &AiClient::new(),
        &cfg,
        &[ChatMessage::user("本轮目标：查一下")],
        &executor,
        &StaticApprover(true),
        &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.stopped_reason, "stop");
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].contains("本轮目标"), "工具轮截断不得丢本轮目标");
    assert!(
        requests[1].len() < 60_000,
        "第二轮请求应按预算截断: {}",
        requests[1].len()
    );
}

/// A15：tool_calls index 越界报错不执行；参数 schema 不合规
/// （缺必填/类型错/未知参数）回填错误不执行。
#[tokio::test]
async fn a15_index_and_schema_validation() {
    // index=100 越界
    let (base, _) = spawn_mock(|_, _| {
        sse(&[tool_delta(100, "c1", "ls", "{}"), finish("tool_calls")])
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, _) = run(base, true, &AgentOptions::default(), &executor).await;
    let err = outcome.unwrap_err();
    assert!(err.to_string().contains("index"), "{err}");
    assert!(executed.lock().unwrap().is_empty());

    // schema：缺必填 sql、未知参数、类型错误，逐轮回填后收尾
    let (base, captured) = spawn_mock(|index, _| match index {
        0 => sse(&[
            tool_delta(0, "c1", "execute_sql", "{\"asset_id\":\"a1\"}"),
            finish("tool_calls"),
        ]),
        1 => sse(&[
            tool_delta(0, "c2", "ls", "{\"path\":\"/tmp\",\"bogus\":1}"),
            finish("tool_calls"),
        ]),
        2 => sse(&[
            tool_delta(0, "c3", "webSearch", "{\"query\":\"x\",\"count\":\"8\"}"),
            finish("tool_calls"),
        ]),
        _ => sse(&[content_delta("改好了"), finish("stop")]),
    })
    .await;
    let (executor, executed) = CountingExecutor::new(ToolOutcome::ok("ok"));
    let (outcome, _) = run(base, true, &AgentOptions::default(), &executor).await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.executed_tool_calls, 0, "不合规参数一律不执行");
    assert!(executed.lock().unwrap().is_empty());
    let reqs = captured.lock().unwrap().join("\n");
    assert!(reqs.contains("缺少必填参数 sql"), "{reqs}");
    assert!(reqs.contains("未知参数 bogus"), "{reqs}");
    assert!(reqs.contains("应为 integer"), "{reqs}");
}

/// A11：原文豁免逐结果判定——来源命中名单才豁免；旧会话级开关
/// 单独置 true 不再豁免；来源不在名单一律脱敏。
#[tokio::test]
async fn a11_raw_exempt_is_per_outcome() {
    async fn run_once(
        outcome: ToolOutcome,
        options: AgentOptions,
    ) -> String {
        let (base, captured) = spawn_mock(|index, _| match index {
            0 => sse(&[tool_delta(0, "c1", "ls", "{}"), finish("tool_calls")]),
            _ => sse(&[content_delta("好"), finish("stop")]),
        })
        .await;
        let (executor, _) = CountingExecutor::new(outcome);
        let (result, _) = run(base, true, &options, &executor).await;
        result.unwrap();
        let joined = captured.lock().unwrap().join("");
        joined
    }

    // 来源命中名单 + 执行器断言 => 原文回填
    let reqs = run_once(
        ToolOutcome::ok("password=hunter2").with_source_asset("asset-1", true),
        AgentOptions {
            raw_exempt_asset_ids: vec!["asset-1".into()],
            ..Default::default()
        },
    )
    .await;
    assert!(reqs.contains("hunter2"), "命中名单应原文回填");

    // 来源不在名单 => 脱敏
    let reqs = run_once(
        ToolOutcome::ok("password=hunter2").with_source_asset("asset-2", true),
        AgentOptions {
            raw_exempt_asset_ids: vec!["asset-1".into()],
            ..Default::default()
        },
    )
    .await;
    assert!(!reqs.contains("hunter2"), "来源不在名单必须脱敏");

    // 旧开关单独 true、无来源 => 脱敏（不再全豁免）
    let reqs = run_once(
        ToolOutcome::ok("password=hunter2"),
        AgentOptions {
            raw_result_exempt: true,
            ..Default::default()
        },
    )
    .await;
    assert!(!reqs.contains("hunter2"), "旧会话级开关不得单独豁免");

    // 来源命中但执行器未断言可豁免 => 脱敏
    let reqs = run_once(
        ToolOutcome::ok("password=hunter2").with_source_asset("asset-1", false),
        AgentOptions {
            raw_exempt_asset_ids: vec!["asset-1".into()],
            ..Default::default()
        },
    )
    .await;
    assert!(!reqs.contains("hunter2"), "未断言可豁免必须脱敏");
}
