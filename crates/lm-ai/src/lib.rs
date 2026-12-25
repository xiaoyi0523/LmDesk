//! AI 层：OpenAI 兼容客户端 + 自写场景提示词（见 [`prompts`]）。
//!
//! - 客户端只认 OpenAI 兼容协议：`POST {base_url}/chat/completions`
//!   （stream 时解析 SSE）、`GET {base_url}/models` 测连接；
//! - reqwest 关默认特性 + rustls；默认 `no_proxy()` 直连、不读代理环境
//!   变量，模型配置里显式填了 HTTP/HTTPS 代理才走代理；自定义请求头
//!   随每请求发送（Authorization/Host/Content-Length 不许覆盖）；
//! - 多模态：user 消息可带 base64 data URL 图片，组装为 OpenAI 兼容
//!   `content:[{type:text},{type:image_url}]`；历史按 token 估算截断，
//!   预算 = 上下文窗口 - 预留输出；`reasoning_content` 独立通道回传；
//! - 密钥只进 Authorization 头：错误信息、日志里绝不出现 api_key
//!   （服务端响应体里若回显密钥也会被打码）；
//! - 普通对话里 AI 生成的 SQL/命令只填入不自动执行；Agent 模式
//!   （[`agent::run_agent`]）走 OpenAI tools/function calling 循环：
//!   36 个工具（[`tools`]）逐个判定审批——只读直接执行、危险操作
//!   （终端命令/写删文件/写 SQL 等）等用户确认、超时拒绝；事件流
//!   （thinking/tool_start/tool_args/tool_result/chart/fileChanges/
//!   diff/ssh-tunnel 等）推给前端卡片。本地文件/Shell/网络执行器在
//!   [`local`]，数据库/SSH/Docker 等执行器由应用层实现
//!   [`agent::ToolExecutor`]。

pub mod prompts;
/// 路线图任务D：AI 辅助诊断 AI01-05（证据组装/关联/审批/知识库/健康摘要）
pub mod insight;
/// AI 全域融合 Orchestrator（路线第 5 节）：上下文/证据/计划合同、
/// 事故去重、模型路由与预算、出站脱敏、领域工具目录、RunJournal。
pub mod orchestrator;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use prompts::{
    build_messages, build_messages_with_images, builtin_presets, is_dangerous_command,
    is_dangerous_sql, scene, scene_name, system_prompt_for, PromptPreset,
};

/// 未配置上下文窗口时的默认窗口（token），仅用于历史截断预算与用量圈分母。
pub const DEFAULT_CONTEXT_WINDOW: u32 = 128_000;
/// 单条消息最多携带的图片数。
pub const MAX_IMAGES_PER_MESSAGE: usize = 4;
/// 单张图片 data URL 的最大字符数（约 7.5MB 二进制），防请求体爆掉。
pub const MAX_IMAGE_DATA_URL_CHARS: usize = 10_000_000;

mod config;
pub use config::*;
mod tokens;
pub use tokens::*;
mod client;
pub use client::*;
pub mod tools;
pub use tools::{
    classify_tool, tool_definitions, validate_chart, validate_tool_args, ApprovalDecision,
    ToolDef, TOOL_NAMES,
};
pub mod agent;
/// 省 token 三招：工具输出压缩、重复去重、结构索引。
pub mod tool_compact;
/// 连接结构索引（省 token 第三招）。
pub mod schema_index;
pub use agent::{
    run_agent, AgentEvent, AgentOptions, AgentOutcome, Approver, ApprovalRequest,
    StaticApprover, ToolExecutor, ToolOutcome,
};
pub mod file_ledger;
mod local_files;
mod local_shell;
pub mod local_web;
pub mod local;
pub use local::LocalTools;
pub use local_files::glob_match;
pub use local_shell::ShellRegistry;
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const SECRET: &str = "sk-test-secret-key-123456";

    fn config(base_url: String, stream: bool) -> ModelConfig {
        ModelConfig {
            id: "m1".into(),
            name: "测试模型".into(),
            base_url,
            api_key: SECRET.into(),
            model: "mock-model".into(),
            temperature: Some(0.7),
            max_tokens: Some(1024),
            stream,
            ..Default::default()
        }
    }

    /// 本地假 OpenAI 服务：按请求路径/内容返回 SSE、整包、401 或挂起。
    /// 返回 base_url。每个连接处理一个请求后关闭。
    async fn spawn_mock() -> String {
        spawn_mock_captured().await.0
    }

    /// 同 spawn_mock，并捕获每个请求的原文（断言请求体/请求头用）。
    async fn spawn_mock_captured() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured2 = captured.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let captured = captured2.clone();
                tokio::spawn(async move {
                    // 读请求头 + body（按 Content-Length）
                    let mut buf: Vec<u8> = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        match socket.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                if let Some(pos) = buf
                                    .windows(4)
                                    .position(|w| w == b"\r\n\r\n")
                                {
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
                    captured.lock().unwrap().push(request.clone());
                    let first_line = request.lines().next().unwrap_or("").to_string();

                    let respond = |status: &str, content_type: &str, body: &str| {
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };

                    if request.contains("Bearer bad-key") {
                        // 故意在错误体里回显请求带的那把密钥，验证客户端打码
                        let body = r#"{"error":{"message":"invalid api key: bad-key","type":"invalid_request_error"}}"#;
                        let _ = socket
                            .write_all(respond("401 Unauthorized", "application/json", &body).as_bytes())
                            .await;
                        return;
                    }
                    if first_line.starts_with("GET /v1/models") {
                        let body = r#"{"object":"list","data":[{"id":"mock-model"},{"id":"other-model"}]}"#;
                        let _ = socket
                            .write_all(respond("200 OK", "application/json", body).as_bytes())
                            .await;
                        return;
                    }
                    if request.contains("hang-please") {
                        // 发一个 SSE chunk 后挂起，测取消
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(head.as_bytes()).await;
                        let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"开头\"}}]}\n\n";
                        let framed = format!("{:x}\r\n{chunk}\r\n", chunk.len());
                        let _ = socket.write_all(framed.as_bytes()).await;
                        let _ = socket.flush().await;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        return;
                    }
                    if request.contains("\"stream\":true") {
                        // 分两段写、且切在行中间，测缓冲拼行
                        let part1 = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"想一想\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"con";
                        let part2 = "tent\":\"，世界\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\ndata: [DONE]\n\n";
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(head.as_bytes()).await;
                        for part in [part1, part2] {
                            let framed = format!("{:x}\r\n{part}\r\n", part.len());
                            let _ = socket.write_all(framed.as_bytes()).await;
                            let _ = socket.flush().await;
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        let _ = socket.write_all(b"0\r\n\r\n").await;
                        return;
                    }
                    // 非流式整包
                    let body = r#"{"choices":[{"message":{"role":"assistant","content":"整包回复","reasoning_content":"整包推理"}}],"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,"completion_tokens_details":{"reasoning_tokens":2}}}"#;
                    let _ = socket
                        .write_all(respond("200 OK", "application/json", body).as_bytes())
                        .await;
                });
            }
        });
        (format!("http://{addr}/v1"), captured)
    }

    #[tokio::test]
    async fn stream_sse_parsing() {
        let base = spawn_mock().await;
        let client = AiClient::new();
        let mut deltas: Vec<String> = Vec::new();
        let outcome = client
            .chat_stream(
                &config(base, true),
                &[ChatMessage::user("hi")],
                Arc::new(AtomicBool::new(false)),
                |d| deltas.push(d.to_string()),
            )
            .await
            .unwrap();
        assert_eq!(outcome.content, "你好，世界");
        assert_eq!(outcome.reasoning_content, "想一想");
        assert_eq!(deltas, vec!["你好", "，世界"]);
        let usage = outcome.usage.expect("应解析到 usage");
        assert_eq!(usage.total_tokens, 15);
    }

    #[tokio::test]
    async fn non_stream_parsing() {
        let base = spawn_mock().await;
        let client = AiClient::new();
        let mut deltas = String::new();
        let outcome = client
            .chat_stream(
                &config(base, false),
                &[ChatMessage::user("hi")],
                Arc::new(AtomicBool::new(false)),
                |d| deltas.push_str(d),
            )
            .await
            .unwrap();
        assert_eq!(outcome.content, "整包回复");
        assert_eq!(outcome.reasoning_content, "整包推理");
        assert_eq!(deltas, "整包回复");
        let usage = outcome.usage.unwrap();
        assert_eq!(usage.prompt_tokens, 3);
        assert_eq!(usage.reasoning_tokens, Some(2));
    }

    #[tokio::test]
    async fn unauthorized_error_is_friendly_and_scrubbed() {
        let base = spawn_mock().await;
        let client = AiClient::new();
        let mut cfg = config(base, true);
        cfg.api_key = "bad-key".into();
        let err = client
            .chat_stream(
                &cfg,
                &[ChatMessage::user("hi")],
                Arc::new(AtomicBool::new(false)),
                |_| {},
            )
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("密钥无效"), "{msg}");
        assert!(msg.contains("401"), "{msg}");
        assert!(!msg.contains(SECRET), "错误里不能带密钥: {msg}");
        assert!(!msg.contains("bad-key"), "错误里不能带密钥: {msg}");
    }

    #[tokio::test]
    async fn test_connection_lists_models() {
        let base = spawn_mock().await;
        let client = AiClient::new();
        let outcome = client.test_connection(&config(base, true)).await.unwrap();
        assert_eq!(outcome.model_count, 2);
        assert!(outcome.models.contains(&"mock-model".to_string()));
    }

    #[tokio::test]
    async fn cancel_interrupts_stream() {
        let base = spawn_mock().await;
        let client = AiClient::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel2.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let err = client
            .chat_stream(
                &config(base, true),
                &[ChatMessage::user("hang-please")],
                cancel,
                |_| {},
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AiError::Cancelled), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5), "取消应尽快返回");
    }

    #[test]
    fn base_url_normalization() {
        assert_eq!(
            normalize_base_url("https://api.example.com/v1/").unwrap(),
            "https://api.example.com/v1"
        );
        assert_eq!(
            normalize_base_url("https://api.example.com/v1/chat/completions").unwrap(),
            "https://api.example.com/v1"
        );
        assert_eq!(
            normalize_base_url("localhost:11434/v1").unwrap(),
            "http://localhost:11434/v1"
        );
        assert!(normalize_base_url("  ").is_err());
    }

    #[test]
    fn public_config_hides_key() {
        let cfg = config("https://api.example.com/v1".into(), true);
        let public = PublicModelConfig::from(&cfg);
        assert!(public.has_api_key);
        let json = serde_json::to_string(&public).unwrap();
        assert!(!json.contains(SECRET), "{json}");
    }
    const PNG_1PX: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=";

    #[test]
    fn payload_contains_image_and_schema_context() {
        let cfg = config("https://api.example.com/v1".into(), true);
        let msgs = build_messages_with_images(
            scene::SQL_GENERATE,
            None,
            &[],
            "看图写 SQL",
            &[PNG_1PX.to_string()],
            Some("引用连接：订单库\n表 orders(id bigint PK, amount decimal)"),
        );
        let payload = build_request_payload(&cfg, &msgs).unwrap();
        let text = payload.to_string();
        assert!(text.contains("orders(id bigint PK"), "请求体应含表结构: {text}");
        let last = payload["messages"].as_array().unwrap().last().unwrap();
        let parts = last["content"].as_array().expect("带图消息 content 应为数组");
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["image_url"]["url"], PNG_1PX);
        // 非法图片被拒
        let bad = vec![ChatMessage::user_with_images(
            "x",
            vec!["data:text/html;base64,PHNjcmlwdD4=".into()],
        )];
        assert!(build_request_payload(&cfg, &bad).is_err());
        let too_many = vec![ChatMessage::user_with_images(
            "x",
            vec![PNG_1PX.to_string(); MAX_IMAGES_PER_MESSAGE + 1],
        )];
        assert!(build_request_payload(&cfg, &too_many).is_err());
    }

    #[tokio::test]
    async fn request_body_and_custom_header_reach_server() {
        let (base, captured) = spawn_mock_captured().await;
        let mut cfg = config(base, false);
        cfg.custom_headers = vec![CustomHeader {
            name: "X-Route-Tag".into(),
            value: "lmdesk-test".into(),
        }];
        let msgs = build_messages_with_images(
            scene::GENERAL,
            None,
            &[],
            "这张图里有什么",
            &[PNG_1PX.to_string()],
            Some("表 users(id bigint PK, name varchar)"),
        );
        let outcome = AiClient::new()
            .chat_stream(&cfg, &msgs, Arc::new(AtomicBool::new(false)), |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.content, "整包回复");
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        let req = &reqs[0];
        assert!(req.to_lowercase().contains("x-route-tag: lmdesk-test"), "{req}");
        assert!(req.contains("\"image_url\""), "请求体应含 image_url");
        assert!(req.contains(PNG_1PX), "请求体应含图片 base64 本体");
        assert!(req.contains("users(id bigint PK"), "请求体应含表结构");
    }

    #[test]
    fn history_truncation_keeps_system_and_recent() {
        let mut msgs = vec![ChatMessage::system("系统提示词")];
        for i in 0..20 {
            msgs.push(ChatMessage::user(format!("问题{i} {}", "旧".repeat(200))));
            msgs.push(ChatMessage::assistant(format!("回答{i} {}", "旧".repeat(200))));
        }
        msgs.push(ChatMessage::user("最新问题"));
        let budget = 800;
        let out = truncate_messages(&msgs, budget);
        assert_eq!(out[0].content, "系统提示词");
        assert_eq!(out.last().unwrap().content, "最新问题");
        assert!(
            out.iter().any(|m| m.content.contains("已省略较早的")),
            "应有省略说明: {:?}",
            out.iter().map(|m| &m.content).collect::<Vec<_>>()
        );
        assert!(!out.iter().any(|m| m.content.starts_with("问题0 ")));
        // 预算内不截断、原样返回
        let small = vec![ChatMessage::user("你好")];
        assert_eq!(truncate_messages(&small, 10_000).len(), 1);
        // 估算量级：中文约 1 字 1 token，ASCII 更省
        assert!(estimate_tokens_text(&"中".repeat(100)) >= 100);
        assert!(estimate_tokens_text(&"a".repeat(100)) <= 35);
        // payload 层按窗口截断：小窗口时旧消息不进请求体
        let mut cfg = config("https://api.example.com/v1".into(), true);
        cfg.context_window = Some(2_000);
        cfg.max_tokens = Some(500);
        let payload = build_request_payload(&cfg, &msgs).unwrap();
        let text = payload.to_string();
        assert!(!text.contains("问题0 "), "旧历史不应进请求体");
        assert!(text.contains("最新问题"));
    }

    #[test]
    fn headers_and_proxy_validation_and_redaction() {
        assert!(validate_custom_headers(&[CustomHeader {
            name: "X-Api-Version".into(),
            value: "2024-01".into(),
        }])
        .is_ok());
        for bad in ["Authorization", "Host", "Content-Type"] {
            assert!(validate_custom_headers(&[CustomHeader {
                name: bad.into(),
                value: "x".into(),
            }])
            .is_err());
        }
        assert!(validate_proxy("http://127.0.0.1:7890").is_ok());
        assert!(validate_proxy("").is_ok());
        assert!(validate_proxy("socks5://127.0.0.1:1080").is_err());
        assert!(validate_proxy("127.0.0.1:7890").is_err());
        assert_eq!(
            redact_proxy("http://user:secretpw@127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        // 公开配置不泄露请求头值与代理密码
        let mut cfg = config("https://api.example.com/v1".into(), true);
        cfg.custom_headers = vec![CustomHeader {
            name: "X-Token".into(),
            value: "header-secret-value".into(),
        }];
        cfg.proxy = "http://user:proxy-secret@127.0.0.1:7890".into();
        let public = PublicModelConfig::from(&cfg);
        assert_eq!(public.custom_header_names, vec!["X-Token"]);
        assert!(public.proxy_set);
        assert_eq!(public.proxy_display, "http://127.0.0.1:7890");
        let json = serde_json::to_string(&public).unwrap();
        assert!(!json.contains("header-secret-value"), "{json}");
        assert!(!json.contains("proxy-secret"), "{json}");
        assert!(!json.contains(SECRET), "{json}");
        // 带代理能构建客户端，坏代理明确报错
        assert!(AiClient::build_http(Some("http://127.0.0.1:7890")).is_ok());
        assert!(AiClient::build_http(Some("socks5://127.0.0.1:1080")).is_err());
    }

}
