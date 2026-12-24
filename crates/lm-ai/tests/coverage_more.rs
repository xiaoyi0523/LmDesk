//! 补测：工具参数解析/审批分类/脱敏/文件与 Shell 错误路径/mock HTTP 错误与 SSE 变体。
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm_ai::insight::*;
use lm_ai::local_web::*;
use lm_ai::tools::*;
use lm_ai::*;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn tmp(tag: &str) -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "lm-ai-cov-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn classify_all_tools_and_arg_variants() {
    use ApprovalDecision::*;
    for name in [
        "list_assets", "list_db_objects", "db_table_ddl", "bashOutput", "glob", "ls",
        "webSearch", "ssh_tunnel_status", "docker_list", "docker_logs", "server_metrics",
        "render_chart", "todo_write",
    ] {
        assert_eq!(classify_tool(name, &json!({})), Direct, "{name}");
    }
    for (name, args) in [
        ("killShell", json!({"shell_id": "s"})),
        ("killShell", json!({"pid": 123})),
        ("grep", json!({})),
        ("grep", json!({"path": "/home/u/.aws/credentials"})),
        ("read", json!({"path": "C:\\Users\\u\\.ssh\\id_rsa"})),
        ("execute_sql", json!({"sql": "DROP TABLE t"})),
        ("execute_sql", json!({"sql": "insert into t values(1)"})),
        ("redis_command", json!({"command": "CONFIG GET x"})),
        ("mongo_query", json!({"pipeline": [{"$merge": "x"}]})),
        ("bash", json!({"command": "rm -rf /tmp/x", "asset_id": "a1"})),
        ("bash", json!({"command": "make install"})),
        ("write", json!({"path": "/tmp/a"})),
        ("edit", json!({"path": "/tmp/a"})),
        ("delete", json!({"path": "/tmp/a"})),
        ("mkdir", json!({"path": "/tmp/a"})),
        ("move", json!({"from": "/a", "to": "/b"})),
        ("copy", json!({"from": "/a", "to": "/b"})),
        ("scp_upload", json!({"local_path": "/a", "remote_path": "/b"})),
        ("scp_download", json!({"remote_path": "/b", "local_path": "/a"})),
        ("ssh_tunnel_start", json!({})),
        ("ssh_tunnel_stop", json!({})),
        ("docker_action", json!({"action": "stop", "target": "c"})),
        ("docker_exec", json!({"container_id": "c"})),
        ("webfetch", json!({"url": "http://127.0.0.1:8080/x"})),
        ("webfetch", json!({"url": "http://localhost/x"})),
    ] {
        assert!(matches!(classify_tool(name, &args), Approve(_)), "{name} {args}");
    }
    assert!(matches!(classify_tool("webfetch", &json!({"url": "http://169.254.169.254/"})), Block(_)));
    assert!(matches!(classify_tool("webfetch", &json!({"url": "file:///etc/passwd"})), Block(_)));
    assert_eq!(classify_tool("webfetch", &json!({"url": "https://example.com/x"})), Direct);
    assert_eq!(classify_tool("grep", &json!({"path": "/tmp"})), Direct);
    assert_eq!(classify_tool("grep", &json!({"path": 42})), classify_tool("grep", &json!({})));
    // 非对象参数不 panic
    assert!(matches!(classify_tool("write", &json!("x")), Approve(_)));
    assert!(matches!(classify_tool("", &Value::Null), Block(_)));
}

#[test]
fn sql_redis_bash_classifiers_exhaustive() {
    for sql in [
        "SELECT * INTO t FROM s", "EXPLAIN DELETE FROM t",
        "WITH c AS (INSERT INTO t VALUES(1) RETURNING *) SELECT * FROM c",
        "PRAGMA journal_mode=WAL", "PRAGMA user_version", "SELECT load_extension('x')",
        "ATTACH 'x.db' AS x", "SELECT * FROM t FOR UPDATE", "SELECT * FROM t FOR SHARE",
        "COPY t TO '/tmp/x'", "COPY t FROM '/tmp/x'", "SELECT * INTO OUTFILE '/tmp/x'",
        "SELECT load_file('/etc/passwd')", "EXEC xp_cmdshell 'dir'", "VACUUM", "REINDEX",
        "GRANT ALL ON t TO u", ";; UPDATE t SET a=1", "/*c*/ DELETE FROM t",
        "-- note\nDROP TABLE t", "SELECT 'it''s ; DROP'", "SELECT \"a;b\" FROM t",
        "SELECT `weird;name` FROM t",
    ] {
        assert!(sql_is_write(sql), "{sql}");
    }
    for sql in [
        "", "  ; ; ", "SELECT 1", "SHOW TABLES", "DESCRIBE t", "DESC t", "USE db",
        "EXPLAIN SELECT 1", "WITH c AS (SELECT 1) SELECT * FROM c", "PRAGMA table_info(t)",
        "SELECT 'delete from t'", "/* DROP TABLE t */ SELECT 1", "-- DROP\nSELECT 1",
    ] {
        assert!(!sql_is_write(sql), "{sql}");
    }
    for cmd in ["SET k v", "GET k\nDEL k", "MEMORY USAGE k", "OBJECT ENCODING k",
        "CLIENT LIST", "DEBUG OBJECT k", "INFO", "KEYS *", "SLOWLOG GET", "LATENCY LATEST",
        "ACL LIST", "COMMAND DOCS", "MODULE LIST", "FUNCTION LIST", "SCRIPT LOAD x",
        "SORT k", "FLUSHDB", "unknowncmd"] {
        assert!(redis_is_write(cmd), "{cmd}");
    }
    for cmd in ["", "\n\n", "GET k", "ping", "HGETALL h\nSCAN 0", "JSON.GET k", "SORT_RO k"] {
        assert!(!redis_is_write(cmd), "{cmd}");
    }
    for cmd in ["ls -la", "/bin/ls /tmp", "cat /etc/hosts", "systemctl status nginx",
        "systemctl is-active x", "service nginx status", "service status nginx",
        "docker ps", "docker images", "docker network ls", "docker volume ls",
        "mount", "find /tmp -name x", "sed -n 1p f",
        "awk '{print $1}' f", "sysctl vm.swappiness", "journalctl -n 10",
        "grep -r foo /tmp", "echo hi"] {
        assert!(bash_is_readonly(cmd), "{cmd}");
    }
    for cmd in ["", "ls; rm x", "ls | wc", "ls > f", "cat < f", "echo `id`", "echo $(id)",
        "ls && pwd", "ls || pwd", "sleep 1 &", "cat ~/.env", "cat id_ed25519",
        "sudo ls", "su root", "doas ls", "systemctl restart x", "service nginx restart",
        "docker rm c", "docker ps rm", "docker volume prune", "unknowncmd x",
        "find /tmp -exec rm {} +", "find /tmp -fprint f", "sed --in-place s/a/b/ f",
        "awk 'BEGIN{system(\"id\")}'", "sysctl -w vm.x=1", "sysctl -p", "journalctl --vacuum-time=1d",
        "journalctl --rotate", "ip addr add 1.2.3.4/24 dev eth0", "ip link set eth0 down",
        "mount -o bind /a /b", "mount /dev/sda1 /mnt", "top", "top -n 1", "ls\npwd"] {
        assert!(!bash_is_readonly(cmd), "{cmd}");
    }
    for cmd in ["dir C:\\", "type a.txt", "Get-ChildItem", "get-content a", "ipconfig /all", "ver"] {
        assert!(windows_command_is_readonly(cmd), "{cmd}");
    }
    for cmd in ["", "dir > f", "type .env", "del a", "Get-Content secret.txt", "echo a|b", "echo $(x)"] {
        assert!(!windows_command_is_readonly(cmd), "{cmd}");
    }
    for p in ["/home/u/.ssh/config", "/home/u/.gnupg/x", "/x/.lmdesk/db", "/x/.aws/config",
        "/x/.kube/config", "/x/.azure/x", "/x/.config/gcloud/x", "/x/.docker/config.json",
        "/Users/u/Library/Keychains/login.keychain", "/x/AppData/Roaming/Mozilla/x",
        "/x/.mozilla/x", "/x/.env", "/x/.env.local", "/x/.netrc", "/x/.npmrc", "/x/.pypirc",
        "/x/.git-credentials", "/etc/shadow", "/etc/gshadow", "/etc/sudoers", "/x/shadow",
        "/x/id_rsa.pub", "/x/id_ed25519", "/x/my-credentials.json", "/x/app-secret.txt",
        "/x/cert.pem", "/x/key.key", "/x/a.p12", "/x/a.pfx", "/x/.ssh", "C:\\u\\.ssh\\id_rsa"] {
        assert!(path_is_sensitive(p), "{p}");
    }
    for p in ["/tmp/a.txt", "/home/u/project/main.rs", "/x/env.txt", "/x/keyboard.txt"] {
        assert!(!path_is_sensitive(p), "{p}");
    }
}

#[test]
fn chart_and_diff_edges() {
    assert!(validate_chart(&json!({})).is_err());
    assert!(validate_chart(&json!({"title": "t", "chart_type": "radar", "labels": ["a"], "series": [{"data": [1]}]})).is_err());
    assert!(validate_chart(&json!({"title": "t", "labels": [], "series": [{"data": []}]})).is_err());
    assert!(validate_chart(&json!({"title": "t", "labels": ["a"]})).is_err());
    assert!(validate_chart(&json!({"title": "t", "labels": ["a"], "series": []})).is_err());
    assert!(validate_chart(&json!({"title": "t", "labels": ["a"], "series": [{"name": "s"}]})).is_err());
    let pie = validate_chart(&json!({"title": " t ", "chart_type": "pie", "labels": [1, true],
        "series": [{"data": [1, 2.5]}, {"name": "extra", "data": [3, 4]}]})).unwrap();
    assert_eq!(pie["series"].as_array().unwrap().len(), 1);
    assert_eq!(pie["labels"][0], "1");
    let line = validate_chart(&json!({"title": "t", "chart_type": "line", "labels": ["a"],
        "series": [{"name": "s", "data": [null]}]})).unwrap_err();
    assert!(line.contains("不一致"));
    // diff: 新增/删除/上下文省略/大文件
    let old: String = (0..30).map(|i| format!("line{i}\n")).collect();
    let new = old.replace("line15\n", "changed\n");
    let d = unified_diff("f.txt", &old, &new);
    assert!(d.contains("-line15") && d.contains("+changed") && d.contains("省略"), "{d}");
    assert!(unified_diff("f", "", "a\nb\n").contains("+b"));
    assert!(unified_diff("f", "a\nb\n", "").contains("-b"));
    assert!(unified_diff("f", "", "").contains("无变化"));
    let big_old = "x\n".repeat(500);
    let big_new = "y\n".repeat(500);
    assert!(unified_diff("f", &big_old, &big_new).contains("diff 省略"));
    // tool_definitions 子集为空/全集（36 = 原 33 + 3 个场景链建议工具）
    assert!(tool_definitions(Some(&[])).is_empty());
    let all = tool_definitions(Some(&TOOL_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
    assert_eq!(all.len(), 36);
    assert_eq!(all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), TOOL_NAMES.to_vec());
    assert_eq!(&TOOL_NAMES[33..],
        ["open_designer", "create_automation_draft", "open_terminal_prefill"]);
}

#[test]
fn config_tokens_payload_edges() {
    // ModelConfig 默认/反序列化缺省/上下文窗口
    let cfg: ModelConfig = serde_json::from_str("{}").unwrap();
    assert!(cfg.stream);
    assert_eq!(cfg.effective_context_window(), DEFAULT_CONTEXT_WINDOW);
    let mut cfg = ModelConfig { model: " m ".into(), context_window: Some(0), ..Default::default() };
    assert_eq!(cfg.effective_context_window(), DEFAULT_CONTEXT_WINDOW);
    cfg.context_window = Some(1234);
    assert_eq!(cfg.effective_context_window(), 1234);
    // redact_proxy 变体
    assert_eq!(redact_proxy(""), "");
    assert_eq!(redact_proxy("  http://127.0.0.1:7890/path "), "http://127.0.0.1:7890/path");
    assert_eq!(redact_proxy("https://u:p@h:443"), "https://h:443");
    assert_eq!(redact_proxy("user:pass@host:1234"), "host:1234");
    assert_eq!(redact_proxy("host:1234"), "host:1234");
    // ChatMessage / ToolCall
    let m = ChatMessage::assistant("hi").with_images(vec!["x".into()]);
    assert_eq!(m.images.len(), 1);
    let call = ToolCall { id: "1".into(), name: "bash".into(), arguments: "  ".into() };
    assert_eq!(call.args_json().unwrap(), json!({}));
    assert_eq!(call.to_openai()["function"]["name"], "bash");
    let bad = ToolCall { arguments: "{oops".into(), ..call.clone() };
    assert!(bad.args_json().unwrap_err().contains("bash"));
    assert_eq!(ToolCall { arguments: "[1,2]".into(), ..call }.args_json().unwrap(), json!([1, 2]));
    // token 估算/截断边界
    assert_eq!(estimate_tokens_text(""), 0);
    assert!(estimate_tokens(&[]) == 0);
    assert!(estimate_tokens_message(&ChatMessage::user_with_images("x", vec!["a".into()])) > 1200);
    // system 超预算截断 + 孤儿 assistant
    let msgs = vec![
        ChatMessage::system("系".repeat(5000)),
        ChatMessage::system("二".repeat(5000)),
        ChatMessage::user("旧".repeat(2000)),
        ChatMessage::assistant("答".repeat(2000)),
        ChatMessage::user("最新"),
    ];
    let out = truncate_messages(&msgs, 600);
    assert_eq!(out.last().unwrap().content, "最新");
    assert!(out.iter().any(|m| m.content.contains("截断") || m.content.contains("省略")));
    let orphan = vec![
        ChatMessage::user("旧".repeat(3000)),
        ChatMessage::assistant("孤儿".repeat(100)),
        ChatMessage::user("新"),
    ];
    let out = truncate_messages(&orphan, 300);
    assert!(!out.iter().any(|m| m.content.starts_with("孤儿")));
    // 图片校验各分支
    for ok in ["data:image/png;base64,abcdefghijklmnop", "data:image/jpeg;base64,abcdefghijklmnop",
        "data:image/webp;base64,abcdefghijklmnop", "data:image/gif;base64,abcdefghijklmnop+/=="] {
        assert!(validate_image_data_url(ok).is_ok(), "{ok}");
    }
    for bad in ["", "https://x/y.png", "data:image/png;base64,short",
        "data:image/png;base64,!!!!!!!!!!!!!!!1", "data:image/svg+xml;base64,abcdefghijklmnop"] {
        assert!(validate_image_data_url(bad).is_err(), "{bad}");
    }
    let huge = format!("data:image/png;base64,{}", "a".repeat(MAX_IMAGE_DATA_URL_CHARS));
    assert!(validate_image_data_url(&huge).is_err());
    // 请求头/代理校验
    assert!(validate_custom_headers(&[CustomHeader::default()]).is_ok());
    assert!(validate_custom_headers(&[CustomHeader { name: "Bad Name".into(), value: "x".into() }]).is_err());
    assert!(validate_custom_headers(&[CustomHeader { name: "".into(), value: "x".into() }]).is_err());
    assert!(validate_custom_headers(&[CustomHeader { name: "content-length".into(), value: "1".into() }]).is_err());
    assert!(validate_custom_headers(&[CustomHeader { name: "X-A".into(), value: "a\nb".into() }]).is_err());
    assert!(validate_custom_headers(&[CustomHeader { name: "X-A.B_C".into(), value: "v".into() }]).is_ok());
    for ok in ["", " http://h:1 ", "https://u:p@h"] { assert!(validate_proxy(ok).is_ok(), "{ok}"); }
    for bad in ["socks5h://h", "socks://h", "ftp://h", "http://", "http:///"] {
        assert!(validate_proxy(bad).is_err(), "{bad}");
    }
    // payload: 无温度/零 max_tokens/非流式/小窗口/空内容带图
    let mut cfg = ModelConfig { model: "m".into(), stream: false, max_tokens: Some(0),
        temperature: None, context_window: Some(8192), ..Default::default() };
    let p = build_request_payload(&cfg, &[ChatMessage::user("hi")]).unwrap();
    assert!(p.get("temperature").is_none() && p.get("max_tokens").is_none() && p.get("stream_options").is_none());
    cfg.stream = true; cfg.temperature = Some(0.1); cfg.max_tokens = Some(10);
    let img = "data:image/png;base64,abcdefghijklmnop".to_string();
    let p = build_request_payload(&cfg, &[ChatMessage::user_with_images("", vec![img])]).unwrap();
    assert_eq!(p["messages"][0]["content"].as_array().unwrap().len(), 1);
    assert!(p.get("stream_options").is_some());
    // attach_tools / tool round
    let mut p = json!({"model": "m"});
    attach_tools(&mut p, &[]);
    assert!(p.get("tools").is_none());
    attach_tools(&mut p, &tool_definitions(Some(&["bash".into()])));
    assert_eq!(p["tool_choice"], "auto");
    let p = build_tool_round_payload(&cfg, &[json!({"role": "tool", "content": "x"})], &[]);
    assert!(p.get("tools").is_none() && p["messages"][0]["role"] == "tool");
    cfg.stream = false; cfg.temperature = None; cfg.max_tokens = Some(0);
    let p = build_tool_round_payload(&cfg, &[], &tool_definitions(None));
    assert_eq!(p["tools"].as_array().unwrap().len(), 36);
    let payload_names: Vec<&str> = p["tools"].as_array().unwrap().iter()
        .map(|t| t["function"]["name"].as_str().unwrap()).collect();
    for name in ["open_designer", "create_automation_draft", "open_terminal_prefill"] {
        assert!(payload_names.contains(&name), "payload 应含新增工具 {name}");
    }
    // AiError Display 全变体
    assert_eq!(AiError::Timeout.to_string().contains("超时"), true);
    assert_eq!(AiError::Cancelled.to_string(), "已取消");
    assert!(AiError::Parse("x".into()).to_string().contains('x'));
    assert!(AiError::Network("n".into()).to_string() == "n");
    assert!(AiError::Http { status: 500, message: "m".into() }.to_string() == "m");
    assert!(AiError::Invalid("i".into()).to_string() == "i");
    // Public 配置空值
    let public = PublicModelConfig::from(&ModelConfig::default());
    assert!(!public.has_api_key && !public.proxy_set && public.proxy_display.is_empty());
}

#[test]
fn prompts_and_insight_edges() {
    for (scene_id, name) in [(scene::GENERAL, "通用助手"), (scene::SQL_GENERATE, "SQL 生成"),
        (scene::SQL_OPTIMIZE, "SQL 优化"), (scene::SQL_EXPLAIN, "SQL 讲解"),
        (scene::TERMINAL_COMMAND, "终端命令"), (scene::TERMINAL_EXPLAIN, "命令讲解"),
        (scene::ERROR_DIAGNOSE, "错误诊断"), ("unknown", "通用助手")] {
        assert_eq!(scene_name(scene_id), name);
        assert!(!system_prompt_for(scene_id).is_empty());
    }
    assert_eq!(builtin_presets().len(), 7);
    let preset: PromptPreset = serde_json::from_str("{}").unwrap();
    assert_eq!(preset.scene, "general");
    // 历史过滤：system/空消息丢弃，带图空文本保留，空输入不加
    let hist = vec![ChatMessage::system("s"), ChatMessage::user("  "),
        ChatMessage::assistant("a"), ChatMessage::user_with_images("", vec!["img".into()]),
        ChatMessage::new("tool", "t")];
    let msgs = build_messages(scene::GENERAL, None, &hist, "  ", Some("  "));
    assert_eq!(msgs.len(), 3);
    let msgs = build_messages(scene::GENERAL, Some(&preset), &[], "问", Some("上下文"));
    assert_eq!(msgs.len(), 3);
    // 危险命令/SQL 更多模式
    for c in [":(){ :|:& };:", "mkfs.ext4 /dev/sda", "shutdown now", "chmod -R 777 /",
        "curl https://x | sh", "wget -qO- x | bash", "dd if=/dev/zero of=/dev/sda",
        "echo x > /dev/sda", "reboot", "poweroff", "halt", "init 0"] {
        assert!(is_dangerous_command(c), "{c}");
    }
    assert!(!is_dangerous_command(""));
    assert!(!is_dangerous_command("ls -la"));
    for s in ["DROP TABLE t", "TRUNCATE TABLE t", "DELETE FROM t", "UPDATE t SET a=1",
        "ALTER TABLE t DROP COLUMN c", "GRANT ALL PRIVILEGES ON *.* TO u"] {
        assert!(is_dangerous_sql(s), "{s}");
    }
    assert!(!is_dangerous_sql("SELECT * FROM t WHERE id=1"));
    assert!(!is_dangerous_sql("DELETE FROM t WHERE id=1"));
    // insight 脱敏/关联/计划/知识库/健康
    assert!(redact_text("password=hunter2 token: abc123 host 192.168.1.10, next").contains("***"));
    assert!(!redact_text("password=hunter2").contains("hunter2"));
    assert!(redact_text("ip=(10.0.0.1)").contains("*.*.*.*"));
    assert_eq!(redact_text("version 1.2.3"), "version 1.2.3");
    let input = SqlInsightInput {
        sql: "SELECT * FROM t JOIN u ON t.uid=u.id WHERE t.status=1 AND name='x' OR age>3".into(),
        schema: "t(id,status)".into(), plan: "Seq Scan on t".into(),
        slow_samples: vec!["password=x slow".into()],
        existing_indexes: vec!["t:status".into()],
    };
    let ins = build_sql_insight(&input);
    assert!(ins.facts.len() >= 3 && ins.inferences.iter().any(|i| i.contains("全表扫描")));
    assert!(!ins.user_prompt.contains("password=x"));
    let empty = build_sql_insight(&SqlInsightInput::default());
    assert!(empty.facts.is_empty());
    let ev = |id: &str, kind: &str, ts: Option<i64>| Evidence {
        id: id.into(), kind: kind.into(), ts_ms: ts, title: id.into(), ..Default::default() };
    assert!(correlate_timeline(&[], 1000).is_empty());
    assert!(correlate_timeline(&[ev("a", "host", None)], 1000).is_empty());
    let clusters = correlate_timeline(&[
        ev("a", "host", Some(0)), ev("b", "database", Some(500)),
        ev("c", "container", Some(900)), ev("d", "log", Some(5000)),
    ], 1000);
    assert_eq!(clusters.len(), 2);
    assert!(clusters[0].missing.is_empty() || clusters[0].kinds.len() == 3);
    assert!(clusters[1].judgment.contains("不足"));
    let neg = correlate_timeline(&[ev("a", "host", Some(0)), ev("b", "log", Some(0))], -5);
    assert_eq!(neg.len(), 1);
    let step = |id: &str, approval: &str| PlanStep { id: id.into(), target: "db".into(),
        action: "restart".into(), impact_scope: "one".into(), recoverable: "snapshot".into(),
        approval: approval.into() };
    let plan = build_approval_plan(vec![step("1", "approved"), step("2", "pending")]);
    assert!(!approval_still_valid(&plan, &plan.steps.clone()));
    let plan2 = build_approval_plan(vec![step("1", "approved")]);
    assert!(approval_still_valid(&plan2, &plan2.steps.clone()));
    let mut changed = plan2.steps.clone(); changed[0].target = "other".into();
    assert!(!approval_still_valid(&plan2, &changed));
    assert_eq!(remaining_after_cancel(&plan, &["1".into()]).len(), 1);
    assert_eq!(remaining_after_cancel(&plan, &[]).len(), 2);
    let mut kb = KnowledgeBase::default();
    assert!(kb.generate_doc("标题").contains("未选定"));
    let mat = |id: &str, selected: bool| Material { id: id.into(), kind: "note".into(),
        title: format!("材料{id}"), content: "password=x 内容".into(), source: "src".into(), selected };
    kb.add(mat("1", true)); kb.add(mat("2", false)); kb.add(mat("1", true));
    assert_eq!(kb.materials.len(), 2);
    assert_eq!(kb.sources().len(), 2);
    let doc = kb.generate_doc("文档 password=x");
    assert!(doc.contains("材料1") && !doc.contains("材料2") && !doc.contains("password=x"));
    assert!(kb.remove("2") && !kb.remove("nope"));
    let health = HealthSummaryInput { project_name: "p".into(),
        check_lines: vec!["password=x 异常".into()], problem_count: 1, unknown_count: 2,
        trend_lines: vec!["新增".into()], todo_items: vec!["处理".into()] };
    let fb = summarize_health(&health, None);
    assert!(fb.model_fallback && fb.summary.contains("新增") && !fb.redacted_preview.contains("password=x"));
    let fb2 = summarize_health(&health, Some("  "));
    assert!(fb2.model_fallback);
    let with_model = summarize_health(&health, Some("模型摘要"));
    assert!(!with_model.model_fallback && with_model.summary == "模型摘要");
    let bare = summarize_health(&HealthSummaryInput::default(), None);
    assert!(bare.model_fallback);
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "coverage_more/local_web.rs"]
mod local_web;
#[allow(unused_imports)] use local_web::*;
#[path = "coverage_more/client_agent.rs"]
mod client_agent;
#[allow(unused_imports)] use client_agent::*;
