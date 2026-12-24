use super::*;

/// 脚本化 mock：handler(index, request) -> (status_line, content_type, body)
pub(super) async fn spawn_mock<F>(handler: F) -> (String, Arc<Mutex<Vec<String>>>)
where F: Fn(usize, &str) -> (String, String, String) + Send + Sync + 'static {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap2 = captured.clone();
    let counter = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(handler);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            let cap = cap2.clone(); let counter = counter.clone(); let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf: Vec<u8> = Vec::new();
                let mut tmp = [0u8; 8192];
                let header_end = loop {
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break pos + 4; }
                        }
                    }
                };
                let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let len: usize = headers.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok()).flatten()
                }).unwrap_or(0);
                while buf.len() < header_end + len {
                    match socket.read(&mut tmp).await { Ok(0) | Err(_) => break, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                }
                let req = String::from_utf8_lossy(&buf).to_string();
                let idx = counter.fetch_add(1, Ordering::SeqCst);
                cap.lock().unwrap().push(req.clone());
                let (status, ctype, body) = handler(idx, &req);
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/v1"), captured)
}

pub(super) fn cfg(base: String, stream: bool) -> ModelConfig {
    ModelConfig { base_url: base, api_key: "sk-secret-9999".into(), model: "m".into(),
        stream, ..Default::default() }
}

#[tokio::test]
pub(super) async fn client_http_error_statuses_and_scrubbing() {
    for (status, hint) in [("400 Bad Request", "请求参数"), ("403 Forbidden", "无权"),
        ("404 Not Found", "不存在"), ("408 Request Timeout", "超时"), ("429 Too Many", "限流"),
        ("500 Internal", "内部错误"), ("502 Bad Gateway", "内部错误"), ("418 Teapot", "请求失败")] {
        let status_owned = status.to_string();
        let (base, _) = spawn_mock(move |_, _| (status_owned.clone(), "application/json".into(),
            r#"{"error":{"message":"boom sk-secret-9999 header-secret proxy-secret"}}"#.into())).await;
        let mut c = cfg(base, false);
        c.custom_headers = vec![lm_ai::CustomHeader { name: "X-T".into(), value: "header-secret".into() }];
        // proxy 密码打码走 scrub_config：不真走代理时无法注入，改由错误体含密码段验证需配置 proxy；
        // 这里只验证 api_key 与 header 值被打码
        let err = AiClient::new().chat_stream(&c, &[ChatMessage::user("hi")],
            Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains(hint), "{status}: {msg}");
        assert!(!msg.contains("sk-secret-9999") && !msg.contains("header-secret"), "{msg}");
    }
    // 错误体三种形状 + 非 JSON + 空
    for body in [r#"{"message":"top level"}"#, r#"{"error":"plain error"}"#, "raw text error", ""] {
        let body_owned = body.to_string();
        let (base, _) = spawn_mock(move |_, _| ("500 Internal".into(), "text/plain".into(), body_owned.clone())).await;
        let err = AiClient::new().test_connection(&cfg(base, true)).await.unwrap_err();
        assert!(err.to_string().contains("500"), "{body}: {err}");
    }
    // test_connection 非 JSON / 无 data / id 非字符串
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "application/json".into(), "not json".into())).await;
    assert!(matches!(AiClient::new().test_connection(&cfg(base, true)).await.unwrap_err(), AiError::Parse(_)));
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "application/json".into(),
        r#"{"data":[{"id":"a"},{"name":"b"},{"id":3}]}"#.into())).await;
    let out = AiClient::new().test_connection(&cfg(base, true)).await.unwrap();
    assert_eq!(out.models, vec!["a"]);
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "application/json".into(), "{}".into())).await;
    assert_eq!(AiClient::new().test_connection(&cfg(base, true)).await.unwrap().model_count, 0);
    // 空模型名 / 空 base_url / 坏请求头 / 预取消
    let mut c = cfg("http://127.0.0.1:1/v1".into(), true); c.model = "  ".into();
    assert!(AiClient::new().chat_stream(&c, &[ChatMessage::user("x")], Arc::new(AtomicBool::new(false)), |_| {}).await.is_err());
    assert!(AiClient::new().chat_payload(&c, json!({}), Arc::new(AtomicBool::new(false)), |_| {}).await.is_err());
    let c = cfg("".into(), true);
    assert!(AiClient::new().test_connection(&c).await.is_err());
    let mut c = cfg("http://127.0.0.1:1/v1".into(), true);
    c.custom_headers = vec![lm_ai::CustomHeader { name: "Authorization".into(), value: "x".into() }];
    assert!(AiClient::new().test_connection(&c).await.is_err());
    let c = cfg("http://127.0.0.1:1/v1".into(), true);
    assert!(matches!(AiClient::new().chat_payload(&c, json!({}), Arc::new(AtomicBool::new(true)), |_| {}).await.unwrap_err(), AiError::Cancelled));
    // 连接拒绝 -> Network 友好文案
    let err = AiClient::new().test_connection(&cfg("http://127.0.0.1:1/v1".into(), true)).await.unwrap_err();
    assert!(matches!(err, AiError::Network(_)), "{err}");
    // 无 api_key 不带 Authorization；空名请求头跳过
    let (base, captured) = spawn_mock(|_, _| ("200 OK".into(), "application/json".into(),
        r#"{"choices":[{"message":{"content":"ok"}}]}"#.into())).await;
    let mut c = cfg(base, false); c.api_key = "".into();
    AiClient::new().chat_stream(&c, &[ChatMessage::user("hi")], Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    // 空名自定义请求头被拒绝
    c.custom_headers = vec![lm_ai::CustomHeader { name: " ".into(), value: "x".into() }];
    assert!(AiClient::new().chat_stream(&c, &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.is_err());
    assert!(!captured.lock().unwrap()[0].to_lowercase().contains("authorization"));
    // Default client
    let _ = AiClient::default();
}

#[tokio::test]
pub(super) async fn client_sse_and_completion_variants() {
    // SSE: 注释/event 行、空 data、非 JSON、reasoning 旧字段、function_call、tool_calls 多 index、finish_reason
    let sse_body = concat!(
        ": heartbeat\n",
        "event: message\n",
        "data:\n\n",
        "data: not-json\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\"旧推理\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"function_call\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"ls\\\"}\"}}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"答\"},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2,\"total_tokens\":3}}\n\n",
        "data: [DONE]\n\n",
    );
    let (base, _) = spawn_mock(move |_, _| ("200 OK".into(), "text/event-stream".into(), sse_body.into())).await;
    let mut deltas = Vec::new();
    let out = AiClient::new().chat_stream_events(&cfg(base, true), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |d| deltas.push(d)).await.unwrap();
    assert_eq!(out.content, "答");
    assert_eq!(out.reasoning_content, "旧推理");
    assert_eq!(out.tool_calls[0].name, "bash");
    assert_eq!(out.finish_reason.as_deref(), Some("tool_calls"));
    assert!(deltas.iter().any(|d| matches!(d, ChatDelta::ToolCallArgs { .. })));
    // SSE error 字段（含密钥打码）/ error:null 忽略
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "text/event-stream".into(),
        "data: {\"error\":{\"message\":\"fail sk-secret-9999\"}}\n\n".into())).await;
    let err = AiClient::new().chat_stream(&cfg(base, true), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap_err();
    assert!(!err.to_string().contains("sk-secret-9999"), "{err}");
    // SSE 无 [DONE] 无 finish_reason、最后一行无换行 => 流不完整报错（A05）
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "text/event-stream".into(),
        "data: {\"choices\":[{\"delta\":{\"content\":\"尾\"}}]}".into())).await;
    let err = AiClient::new().chat_stream(&cfg(base, true), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("流不完整"), "{err}");
    // 只有 finish_reason、无 [DONE] 也算完整回合
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "text/event-stream".into(),
        "data: {\"choices\":[{\"delta\":{\"content\":\"尾\"},\"finish_reason\":\"stop\"}]}".into())).await;
    let out = AiClient::new().chat_stream(&cfg(base, true), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert_eq!(out.content, "尾");
    // 非流式：分段 content、reasoning 旧字段、tool_calls 参数为对象、function_call
    let body = json!({"choices": [{"message": {"content": [{"type": "text", "text": "A"}, {"type": "image"}, {"text": "B"}],
        "reasoning": "想", "tool_calls": [{"id": "c1", "function": {"name": "ls", "arguments": {"path": "/tmp"}}},
        {"function": {"name": "pwd"}}]}, "finish_reason": "tool_calls"}],
        "usage": {"prompt_tokens": 1}}).to_string();
    let (base, _) = spawn_mock(move |_, _| ("200 OK".into(), "application/json".into(), body.clone())).await;
    let mut kinds = Vec::new();
    let out = AiClient::new().chat_stream_events(&cfg(base, false), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |d| kinds.push(format!("{d:?}"))).await.unwrap();
    assert_eq!(out.content, "AB");
    assert_eq!(out.reasoning_content, "想");
    assert_eq!(out.tool_calls.len(), 2);
    assert!(out.tool_calls[0].arguments.contains("/tmp"));
    assert_eq!(out.tool_calls[1].arguments, "");
    assert_eq!(kinds.len(), 4); // reasoning + content + 2 tool args
    let body = json!({"choices": [{"message": {"content": null,
        "function_call": {"name": "bash", "arguments": "{}"}}}]}).to_string();
    let (base, _) = spawn_mock(move |_, _| ("200 OK".into(), "application/json".into(), body.clone())).await;
    let out = AiClient::new().chat_stream(&cfg(base, false), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert_eq!(out.tool_calls[0].name, "bash");
    // 非流式错误形状
    for body in ["not json", "{}", r#"{"error":{"message":"bad sk-secret-9999"}}"#,
        r#"{"choices":[]}"#, r#"{"choices":[{"message":{"content":123}}]}"#] {
        let owned = body.to_string();
        let (base, _) = spawn_mock(move |_, _| ("200 OK".into(), "application/json".into(), owned.clone())).await;
        let r = AiClient::new().chat_stream(&cfg(base, false), &[ChatMessage::user("hi")],
            Arc::new(AtomicBool::new(false)), |_| {}).await;
        if body.contains("123") {
            assert_eq!(r.unwrap().content, "");
        } else {
            let err = r.unwrap_err();
            assert!(!err.to_string().contains("sk-secret-9999"), "{err}");
        }
    }
    // usage 非对象忽略
    let (base, _) = spawn_mock(|_, _| ("200 OK".into(), "application/json".into(),
        r#"{"choices":[{"message":{"content":"x"}}],"usage":"nope"}"#.into())).await;
    let out = AiClient::new().chat_stream(&cfg(base, false), &[ChatMessage::user("hi")],
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert!(out.usage.is_none());
}

pub(super) struct ScriptExecutor {
    pub(super) approval: Option<ApprovalDecision>,
    pub(super) result: std::result::Result<ToolOutcome, String>,
    pub(super) seen: Arc<Mutex<Vec<(String, Value)>>>,
}
impl ToolExecutor for ScriptExecutor {
    fn execute<'a>(&'a self, name: &'a str, args: &'a Value)
        -> Pin<Box<dyn Future<Output = std::result::Result<ToolOutcome, String>> + Send + 'a>> {
        let name = name.to_string(); let args = args.clone();
        let seen = self.seen.clone();
        let result = match &self.result {
            Ok(o) => Ok(o.clone()),
            Err(e) => Err(e.clone()),
        };
        Box::pin(async move { seen.lock().unwrap().push((name, args)); result })
    }
    fn approval(&self, name: &str, args: &Value) -> ApprovalDecision {
        self.approval.clone().unwrap_or_else(|| classify_tool(name, args))
    }
}

pub(super) fn tool_sse(name: &str, args: &str) -> (String, String, String) {
    let body = format!("data: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "", "function": {"name": name, "arguments": args}}]}}]}));
    ("200 OK".into(), "text/event-stream".into(), body)
}
pub(super) fn done_sse(text: &str) -> (String, String, String) {
    ("200 OK".into(), "text/event-stream".into(),
        format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices": [{"delta": {"content": text}}]})))
}

#[tokio::test]
pub(super) async fn agent_block_bad_args_disabled_and_errors() {
    // Block + 参数非法 JSON + 未启用工具 + 执行器 Err，逐轮回填后收尾
    let (base, captured) = spawn_mock(|idx, _| match idx {
        0 => tool_sse("bash", "{\"command\":\"ls\"}"),
        1 => tool_sse("ls", "{bad json"),
        2 => tool_sse("write", "{\"path\":\"/tmp/x\",\"__approved_private\":true,\"__evil\":1}"),
        3 => tool_sse("ls", "{\"path\":\"/tmp\"}"),
        _ => done_sse("收尾"),
    }).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let executor = ScriptExecutor {
        approval: Some(ApprovalDecision::Block("只读模式".into())),
        result: Err("执行失败".into()), seen: seen.clone(),
    };
    // 第 1 轮 Block；但 approval 固定 Block 会拦全部——改用 enabled 限制验证未启用：
    // 这里 enabled 只含 ls/bash，write 未启用；ls 参数非法；bash 被 Block
    let options = AgentOptions { enabled_tools: Some(vec!["ls".into(), "bash".into()]), ..Default::default() };
    let mut events = Vec::new();
    let out = run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &executor, &StaticApprover(true), &options, Arc::new(AtomicBool::new(false)),
        |e| events.push(e)).await.unwrap();
    assert_eq!(out.stopped_reason, "stop");
    assert_eq!(out.tool_calls, 4);
    assert_eq!(out.executed_tool_calls, 0);
    let reqs = captured.lock().unwrap().join("\n");
    assert!(reqs.contains("已被拦截") && reqs.contains("不是合法 JSON") && reqs.contains("未启用"), "{reqs}");
    assert!(seen.lock().unwrap().is_empty());
    // 执行器 Err + 卡片/独立事件 + 脱敏回填 + 结果截断
    let (base, captured) = spawn_mock(|idx, _| match idx {
        0 => tool_sse("ls", "{\"path\":\"/tmp\"}"),
        _ => done_sse("好"),
    }).await;
    let executor = ScriptExecutor { approval: Some(ApprovalDecision::Direct),
        result: Ok(ToolOutcome::error(format!("password=hunter2 {}", "长".repeat(5000)))
            .with_card(json!({"k": 1}))
            .with_event(AgentEvent::Todo { todos: json!([]) })
            .with_event(AgentEvent::Diff { path: "f".into(), diff: "+x".into() })
            .with_event(AgentEvent::SshTunnel { tunnel: json!({}) })
            .with_event(AgentEvent::FileChanges { changes: json!([]) })),
        seen: Arc::new(Mutex::new(Vec::new())) };
    let options = AgentOptions { tool_result_cap_chars: 100, ..Default::default() };
    let mut events = Vec::new();
    let out = run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &executor, &StaticApprover(true), &options, Arc::new(AtomicBool::new(false)),
        |e| events.push(e)).await.unwrap();
    assert_eq!(out.executed_tool_calls, 1);
    let reqs = captured.lock().unwrap().join("\n");
    assert!(!reqs.contains("hunter2"), "回填应脱敏");
    assert!(reqs.contains("截断"));
    let kinds: Vec<String> = events.iter().map(|e| serde_json::to_value(e).unwrap()["kind"].as_str().unwrap().into()).collect();
    for k in ["todo", "diff", "ssh-tunnel", "fileChanges", "tool_result", "done"] {
        assert!(kinds.iter().any(|x| x == k), "{k} {kinds:?}");
    }
    // 原文豁免逐结果判定（A11）：来源命中名单才不脱敏
    let (base, captured) = spawn_mock(|idx, _| match idx {
        0 => tool_sse("ls", "{}"), _ => done_sse("好"),
    }).await;
    let executor = ScriptExecutor { approval: Some(ApprovalDecision::Direct),
        result: Ok(ToolOutcome::ok("password=hunter2").with_source_asset("a1", true)),
        seen: Arc::new(Mutex::new(Vec::new())) };
    let options = AgentOptions { raw_exempt_asset_ids: vec!["a1".into()], ..Default::default() };
    run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &executor, &StaticApprover(true), &options, Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert!(captured.lock().unwrap().join("").contains("hunter2"));
    // 模型 HTTP 错误 -> Error 事件
    let (base, _) = spawn_mock(|_, _| ("500 Internal".into(), "application/json".into(),
        r#"{"error":{"message":"boom"}}"#.into())).await;
    let executor = ScriptExecutor { approval: None, result: Ok(ToolOutcome::ok("x")),
        seen: Arc::new(Mutex::new(Vec::new())) };
    let mut events = Vec::new();
    assert!(run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &executor, &StaticApprover(true), &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)), |e| events.push(e)).await.is_err());
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    // 预取消
    let mut events = Vec::new();
    assert!(matches!(run_agent(&AiClient::new(), &cfg("http://127.0.0.1:1/v1".into(), true),
        &[ChatMessage::user("go")], &executor, &StaticApprover(true), &AgentOptions::default(),
        Arc::new(AtomicBool::new(true)), |e| events.push(e)).await.unwrap_err(), AiError::Cancelled));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Done { stopped_reason, .. } if stopped_reason == "cancelled")));
    // AgentEvent 序列化全变体
    let evs = vec![
        AgentEvent::Thinking { delta: "t".into() }, AgentEvent::Content { delta: "c".into() },
        AgentEvent::Step { step: 1, max_steps: 2 },
        AgentEvent::ToolArgs { index: 0, tool_call_id: "i".into(), name: "n".into(), arguments_delta: "{}".into() },
        AgentEvent::ToolStart { tool_call_id: "i".into(), name: "n".into(), arguments: json!({}) },
        AgentEvent::ToolResult { tool_call_id: "i".into(), name: "n".into(), content: "x".into(), is_error: false, duration_ms: 1, card: None },
        AgentEvent::ApprovalRequest { approval_id: "a".into(), tool_call_id: "i".into(), name: "n".into(), arguments: json!({}), reason: "r".into(), timeout_secs: 5 },
        AgentEvent::ApprovalResolved { approval_id: "a".into(), tool_call_id: "i".into(), name: "n".into(), approved: true, timed_out: false },
        AgentEvent::Chart { chart: json!({}) }, AgentEvent::Error { message: "e".into() },
    ];
    for e in &evs {
        let v = serde_json::to_value(e).unwrap();
        let back: AgentEvent = serde_json::from_value(v).unwrap();
        assert_eq!(format!("{back:?}").split(' ').next(), format!("{e:?}").split(' ').next());
    }
    let _ = ToolOutcome::default();
    let _ = AgentOptions::default();
    let _ = AgentOutcome::default();
}

#[tokio::test]
pub(super) async fn agent_tool_timeout_and_webfetch_approval_injection() {
    struct SlowExecutor;
    impl ToolExecutor for SlowExecutor {
        fn execute<'a>(&'a self, _n: &'a str, _a: &'a Value)
            -> Pin<Box<dyn Future<Output = std::result::Result<ToolOutcome, String>> + Send + 'a>> {
            Box::pin(async { tokio::time::sleep(Duration::from_secs(30)).await; Ok(ToolOutcome::ok("late")) })
        }
        fn approval(&self, _n: &str, _a: &Value) -> ApprovalDecision { ApprovalDecision::Direct }
    }
    let (base, captured) = spawn_mock(|idx, _| match idx {
        0 => tool_sse("ls", "{}"), _ => done_sse("超时收尾"),
    }).await;
    let options = AgentOptions { tool_timeout_secs: 1, ..Default::default() };
    let out = run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &SlowExecutor, &StaticApprover(true), &options, Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert_eq!(out.executed_tool_calls, 1);
    assert!(captured.lock().unwrap().join("").contains("执行超时"));
    // webfetch 审批通过注入 __approved_private；模型伪造的 __ 字段先剥离
    let (base, _) = spawn_mock(|idx, _| match idx {
        0 => tool_sse("webfetch", "{\"url\":\"http://127.0.0.1/\",\"__approved_private\":false}"),
        _ => done_sse("好"),
    }).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let executor = ScriptExecutor { approval: Some(ApprovalDecision::Approve("内网".into())),
        result: Ok(ToolOutcome::ok("page")), seen: seen.clone() };
    run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &executor, &StaticApprover(true), &AgentOptions::default(),
        Arc::new(AtomicBool::new(false)), |_| {}).await.unwrap();
    assert_eq!(seen.lock().unwrap()[0].1["__approved_private"], true);
    // 执行中取消
    let (base, _) = spawn_mock(|_, _| tool_sse("ls", "{}")).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(400)).await; c2.store(true, Ordering::SeqCst); });
    let err = run_agent(&AiClient::new(), &cfg(base, true), &[ChatMessage::user("go")],
        &SlowExecutor, &StaticApprover(true), &AgentOptions::default(), cancel, |_| {}).await.unwrap_err();
    assert!(matches!(err, AiError::Cancelled));
}

#[tokio::test]
pub(super) async fn web_fetch_and_search_error_paths() {
    let tools = LocalTools::default();
    assert!(tools.execute("webSearch", &json!({})).await.is_err());
    assert!(tools.execute("webfetch", &json!({})).await.is_err());
    assert!(tools.execute("webfetch", &json!({"url": "ftp://x/"})).await.is_err());
    assert!(tools.execute("webfetch", &json!({"url": "http://169.254.169.254/"})).await.is_err());
    // 本地 mock 服务器：重定向链/相对重定向/无 Location/超跳/内容类型/HTTP 错误/JSON 正文/超长
    async fn serve_once(response: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let resp = response.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = socket.read(&mut buf).await;
                    let req = String::from_utf8_lossy(&buf).to_string();
                    let out = if req.contains("/redir-abs") {
                        format!("HTTP/1.1 302 Found\r\nLocation: http://{addr}/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    } else if req.contains("/redir-rel") {
                        "HTTP/1.1 302 Found\r\nLocation: final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                    } else if req.contains("/redir-root") {
                        "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                    } else if req.contains("/redir-proto") {
                        format!("HTTP/1.1 302 Found\r\nLocation: //{addr}/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    } else if req.contains("/redir-none") {
                        "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                    } else if req.contains("/loop") {
                        "HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                    } else { resp };
                    let _ = socket.write_all(out.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }
    let html = "<html><head><title>终页</title></head><body>正文</body></html>";
    let base = serve_once(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len())).await;
    for path in ["/final", "/redir-abs", "/redir-rel", "/redir-root", "/redir-proto"] {
        let out = web_fetch_approved(&json!({"url": format!("{base}{path}")}), true).await.unwrap();
        assert!(out.content.contains("终页"), "{path}: {}", out.content);
    }
    assert!(web_fetch_approved(&json!({"url": format!("{base}/redir-none")}), true).await.is_err());
    assert!(web_fetch_approved(&json!({"url": format!("{base}/loop")}), true).await.is_err());
    // 未审批内网拒绝
    assert!(web_fetch(&json!({"url": format!("{base}/final")})).await.is_err());
    // 内容类型拒绝 / HTTP 错误 / JSON / 纯文本超长截断
    let base = serve_once("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc".into()).await;
    assert!(web_fetch_approved(&json!({"url": format!("{base}/x")}), true).await.is_err());
    let base = serve_once("HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno".into()).await;
    assert!(web_fetch_approved(&json!({"url": format!("{base}/x")}), true).await.unwrap_err().contains("404"));
    let body = "{\"a\":1}";
    let base = serve_once(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
    let out = web_fetch_approved(&json!({"url": format!("{base}/x")}), true).await.unwrap();
    assert!(out.content.contains("{\"a\":1}"));
    let long = "x".repeat(150_000);
    let base = serve_once(format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{long}", long.len())).await;
    let out = web_fetch_approved(&json!({"url": format!("{base}/x")}), true).await.unwrap();
    assert!(out.content.contains("截断"));
    // 连接拒绝
    assert!(web_fetch_approved(&json!({"url": "http://127.0.0.1:1/x"}), true).await.is_err());
}

/// 审计 R14：新增 3 个场景链建议工具的 schema / 审批分类 / 参数校验。
/// 落点（执行层只发 suggestion 卡、草稿停用未授权、命令只预填）由
/// src-tauri ai_tools 的 suggestion_tool 测试与前端 scene-actions
/// 测试覆盖；这里锁 lm-ai 侧契约，防工具数/字段悄悄漂移。
#[test]
pub(super) fn scene_suggestion_tools_schema_and_approval() {
    use super::ApprovalDecision::*;
    let defs = tool_definitions(None);
    assert_eq!(defs.len(), 36);
    let def = |name: &str| defs.iter().find(|d| d.name == name)
        .unwrap_or_else(|| panic!("缺工具定义 {name}"));
    let required = |name: &str| -> Vec<String> {
        def(name).parameters["required"].as_array().unwrap().iter()
            .map(|v| v.as_str().unwrap().to_string()).collect()
    };
    // schema：必填字段、严格 additionalProperties、嵌套 items 必填
    assert_eq!(required("open_designer"), ["asset_id", "table"]);
    assert_eq!(required("create_automation_draft"), ["name", "steps"]);
    assert_eq!(required("open_terminal_prefill"), ["command"]);
    for name in ["open_designer", "create_automation_draft", "open_terminal_prefill"] {
        let d = def(name);
        assert_eq!(d.parameters["type"], "object", "{name}");
        assert_eq!(d.parameters["additionalProperties"], false, "{name}");
        assert!(d.description.contains("建议"), "{name} 描述应明示只发建议: {}", d.description);
        // 只发意图不执行 -> 审批分类恒 Direct（危险内容在落点页由用户核对）
        assert_eq!(classify_tool(name, &json!({})), Direct, "{name}");
    }
    let idx_items = &def("open_designer").parameters["properties"]["indexes"]["items"];
    assert_eq!(idx_items["required"], json!(["columns"]));
    assert_eq!(idx_items["properties"]["columns"]["items"]["type"], "string");
    let step_items = &def("create_automation_draft").parameters["properties"]["steps"]["items"];
    assert_eq!(step_items["required"], json!(["action"]));
    assert_eq!(step_items["properties"]["approval"]["type"], "boolean");
    assert_eq!(def("open_terminal_prefill").parameters["properties"]["command"]["type"], "string");
    // 参数校验：合法通过；缺必填/未知键/类型错拒绝（不执行）
    assert!(validate_tool_args(def("open_designer"), &json!({
        "asset_id": "a1", "table": "orders",
        "indexes": [{"name": "idx_o_user", "columns": ["user_id"], "unique": false}],
    })).is_ok());
    assert!(validate_tool_args(def("open_designer"), &json!({"asset_id": "a1"})).is_err());
    assert!(validate_tool_args(def("open_designer"), &json!({
        "asset_id": "a1", "table": "orders", "execute": true,
    })).is_err(), "schema 外参数（如 execute）必须拒绝");
    assert!(validate_tool_args(def("open_designer"), &json!({
        "asset_id": "a1", "table": "orders", "indexes": [{"name": "x"}],
    })).is_err(), "索引缺 columns 必须拒绝");
    assert!(validate_tool_args(def("create_automation_draft"), &json!({
        "name": "巡检", "steps": [{"action": "patrol", "approval": true}],
    })).is_ok());
    assert!(validate_tool_args(def("create_automation_draft"), &json!({
        "name": "巡检", "steps": [{"name": "无动作"}],
    })).is_err(), "步骤缺 action 必须拒绝");
    assert!(validate_tool_args(def("create_automation_draft"), &json!({
        "name": "巡检", "steps": "patrol",
    })).is_err());
    assert!(validate_tool_args(def("open_terminal_prefill"),
        &json!({"command": "df -h"})).is_ok());
    assert!(validate_tool_args(def("open_terminal_prefill"), &json!({})).is_err());
    assert!(validate_tool_args(def("open_terminal_prefill"),
        &json!({"command": 42})).is_err());
    // 即使命令/步骤本身危险，分类仍 Direct：落点只预填/停用草稿，
    // 真正执行前由用户在终端/编辑器核对（见 ai_tools 落点测试）
    assert_eq!(classify_tool("open_terminal_prefill",
        &json!({"command": "rm -rf /tmp/x"})), Direct);
    assert_eq!(classify_tool("create_automation_draft", &json!({
        "name": "清理", "steps": [{"action": "shell", "approval": true}],
    })), Direct);
}
