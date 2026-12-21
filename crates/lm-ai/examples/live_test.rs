//! 真模型联调工具：密钥只从环境变量 LM_AI_TEST_KEY 读，绝不落盘。
//! 用法：LM_AI_TEST_KEY=... LM_AI_TEST_BASE=https://api.deepseek.com \
//!       LM_AI_TEST_MODEL=deepseek-flash cargo run -p lm-ai --example live_test
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use lm_ai::{
    build_messages, run_agent, scene, AgentEvent, AgentOptions, AiClient, ChatMessage,
    LocalTools, ModelConfig, StaticApprover, ToolExecutor, ToolOutcome,
};
use std::future::Future;
use std::pin::Pin;

/// 联调执行器：本机工具真跑，list_assets 返回空（无连接库）。
struct LiveExecutor(LocalTools);
impl ToolExecutor for LiveExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: &'a serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<ToolOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            if name == "list_assets" {
                return Ok(ToolOutcome::ok("[]"));
            }
            self.0.execute(name, args).await
        })
    }
}

fn usage_str(u: &Option<lm_ai::Usage>) -> String {
    match u {
        Some(u) => format!(
            "prompt={} completion={} total={}",
            u.prompt_tokens, u.completion_tokens, u.total_tokens
        ),
        None => "usage=None".to_string(),
    }
}

#[tokio::main]
async fn main() {
    let key = std::env::var("LM_AI_TEST_KEY").expect("缺 LM_AI_TEST_KEY 环境变量");
    let base = std::env::var("LM_AI_TEST_BASE")
        .unwrap_or_else(|_| "https://api.deepseek.com".to_string());
    let model =
        std::env::var("LM_AI_TEST_MODEL").unwrap_or_else(|_| "deepseek-flash".to_string());
    let client = AiClient::new();
    let mut config = ModelConfig {
        base_url: base,
        api_key: key,
        model: model.clone(),
        temperature: Some(0.2),
        max_tokens: Some(512),
        stream: false,
        ..Default::default()
    };
    let cancel = || Arc::new(AtomicBool::new(false));

    // 1. 连接测试
    let t = Instant::now();
    match client.test_connection(&config).await {
        Ok(o) => println!(
            "[1 连接测试] OK 耗时={}ms latency_ms={} 模型数={} 含目标模型={}",
            t.elapsed().as_millis(),
            o.latency_ms,
            o.model_count,
            o.models.iter().any(|m| m == &model)
        ),
        Err(e) => println!("[1 连接测试] FAIL 耗时={}ms 错误={e}", t.elapsed().as_millis()),
    }

    // 2. 非流式对话
    config.stream = false;
    let msgs = build_messages(scene::GENERAL, None, &[], "用一句话介绍你自己", None);
    let t = Instant::now();
    match client.chat_stream(&config, &msgs, cancel(), |_| {}).await {
        Ok(o) => println!(
            "[2 非流式] OK 耗时={}ms {} 回复={:?}",
            t.elapsed().as_millis(),
            usage_str(&o.usage),
            o.content.chars().take(120).collect::<String>()
        ),
        Err(e) => println!("[2 非流式] FAIL 耗时={}ms 错误={e}", t.elapsed().as_millis()),
    }

    // 3. 流式对话（数增量段数与首字延迟）
    config.stream = true;
    let msgs = build_messages(
        scene::GENERAL,
        None,
        &[],
        "从 1 数到 5，每个数字一行",
        None,
    );
    let t = Instant::now();
    let mut chunks = 0usize;
    let mut first_ms: Option<u128> = None;
    let started = Instant::now();
    let result = client
        .chat_stream(&config, &msgs, cancel(), |_| {
            chunks += 1;
            if first_ms.is_none() {
                first_ms = Some(started.elapsed().as_millis());
            }
        })
        .await;
    match result {
        Ok(o) => println!(
            "[3 流式] OK 总耗时={}ms 首字={:?}ms 增量段数={} {} 回复={:?}",
            t.elapsed().as_millis(),
            first_ms,
            chunks,
            usage_str(&o.usage),
            o.content.chars().take(120).collect::<String>()
        ),
        Err(e) => println!("[3 流式] FAIL 耗时={}ms 错误={e}", t.elapsed().as_millis()),
    }

    // 4. SQL 生成场景（带表结构上下文）
    config.stream = false;
    let schema = "数据库类型：MySQL 8.0\n表 orders(id BIGINT 主键, user_id BIGINT, amount DECIMAL(10,2), status VARCHAR(32), created_at DATETIME)\n表 users(id BIGINT 主键, name VARCHAR(64), city VARCHAR(64))";
    let msgs = build_messages(
        scene::SQL_GENERATE,
        None,
        &[],
        "统计每个城市上个月已支付订单的总金额，按金额从高到低排序",
        Some(schema),
    );
    let t = Instant::now();
    match client.chat_stream(&config, &msgs, cancel(), |_| {}).await {
        Ok(o) => println!(
            "[4 SQL生成] OK 耗时={}ms {} 回复=\n{}",
            t.elapsed().as_millis(),
            usage_str(&o.usage),
            o.content.chars().take(800).collect::<String>()
        ),
        Err(e) => println!("[4 SQL生成] FAIL 耗时={}ms 错误={e}", t.elapsed().as_millis()),
    }

    // 5. Agent 工具循环（真模型 function calling）
    config.stream = true;
    let msgs = vec![
        ChatMessage::system("你是 LmDesk 智能助手，可以调用工具。"),
        ChatMessage::user(
            "请用 bash 工具执行 echo lmdesk-tool-ok，然后用 render_chart 画一个柱状图：标签 [甲,乙]，系列「数量」数据 [3,5]，最后用一句话汇报。",
        ),
    ];
    let t = Instant::now();
    let mut event_kinds: Vec<String> = Vec::new();
    let result = run_agent(
        &client,
        &config,
        &msgs,
        &LiveExecutor(LocalTools::default()),
        &StaticApprover(true),
        &AgentOptions::default(),
        cancel(),
        |event| {
            let kind = match &event {
                AgentEvent::Thinking { .. } => "thinking",
                AgentEvent::Content { .. } => "content",
                AgentEvent::Step { .. } => "step",
                AgentEvent::ToolArgs { .. } => "tool_args",
                AgentEvent::ToolStart { .. } => "tool_start",
                AgentEvent::ToolResult { .. } => "tool_result",
                AgentEvent::ApprovalRequest { .. } => "approval_request",
                AgentEvent::ApprovalResolved { .. } => "approval_resolved",
                AgentEvent::Chart { .. } => "chart",
                AgentEvent::FileChanges { .. } => "fileChanges",
                AgentEvent::Diff { .. } => "diff",
                AgentEvent::SshTunnel { .. } => "ssh-tunnel",
                AgentEvent::Todo { .. } => "todo",
                AgentEvent::Done { .. } => "done",
                AgentEvent::Error { .. } => "error",
            };
            event_kinds.push(kind.to_string());
        },
    )
    .await;
    match result {
        Ok(o) => println!(
            "[5 工具循环] OK 耗时={}ms steps={} tool_calls={} executed={} stopped={} {} 事件={:?} 回复={:?}",
            t.elapsed().as_millis(),
            o.steps,
            o.tool_calls,
            o.executed_tool_calls,
            o.stopped_reason,
            usage_str(&o.usage),
            event_kinds,
            o.content.chars().take(200).collect::<String>()
        ),
        Err(e) => println!("[5 工具循环] FAIL 耗时={}ms 错误={e}", t.elapsed().as_millis()),
    }
}
