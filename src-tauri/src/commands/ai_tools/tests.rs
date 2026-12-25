use super::*;

fn executor_with(assets: Vec<Asset>) -> AiToolExecutor {
    AiToolExecutor::new(AppState::new(), assets, 1000)
}

fn asset(id: &str, kind: AssetKind, readonly: bool) -> Asset {
    let mut asset = Asset::new(format!("连接{id}"), kind);
    asset.id = id.to_string();
    if readonly {
        asset.extra = serde_json::json!({"config": {"readonly": true}});
    }
    asset
}

#[test]
fn approval_readonly_asset_blocks_writes() {
    let executor = executor_with(vec![
        asset("db1", AssetKind::Mysql, true),
        asset("db2", AssetKind::Mysql, false),
    ]);
    // 只读 SQL 直行（即使只读连接）
    assert_eq!(
        executor.approval("execute_sql", &serde_json::json!({"asset_id": "db1", "sql": "SELECT 1"})),
        ApprovalDecision::Direct
    );
    // 写 SQL + 只读连接拦截
    assert!(matches!(
        executor.approval("execute_sql", &serde_json::json!({"asset_id": "db1", "sql": "DELETE FROM t WHERE id=1"})),
        ApprovalDecision::Block(_)
    ));
    // 写 SQL + 普通连接审批
    assert!(matches!(
        executor.approval("execute_sql", &serde_json::json!({"asset_id": "db2", "sql": "DELETE FROM t WHERE id=1"})),
        ApprovalDecision::Approve(_)
    ));
    // 本机写文件审批（无 asset_id 不受只读影响）
    assert!(matches!(
        executor.approval("write", &serde_json::json!({"path": "/tmp/a", "content": "x"})),
        ApprovalDecision::Approve(_)
    ));
}

/// 审计 R14 落点：3 个场景链建议工具只发 suggestion 卡，不执行；
/// 自动化草稿强制停用未授权，终端命令剥换行只预填。
#[test]
fn suggestion_tools_only_prefill_never_execute() {
    let executor = executor_with(vec![asset("db1", AssetKind::Mysql, false)]);
    // open_designer -> designer 卡，带目标连接与建议索引
    let out = executor.suggestion_tool("open_designer", &serde_json::json!({
        "asset_id": "db1", "schema": "app", "table": "orders",
        "indexes": [{"name": "idx_o_user", "columns": ["user_id"]}],
        "reason": "慢查询",
    })).unwrap();
    assert!(!out.is_error);
    let sug = &out.card.as_ref().unwrap()["suggestion"];
    assert_eq!(sug["kind"], "designer");
    assert_eq!(sug["asset_id"], "db1");
    assert_eq!(sug["table"], "orders");
    assert_eq!(sug["indexes"][0]["name"], "idx_o_user");
    assert!(out.content.contains("未执行"), "{}", out.content);
    // create_automation_draft -> 草稿恒停用未授权，哪怕参数想启用
    let out = executor.suggestion_tool("create_automation_draft", &serde_json::json!({
        "name": "巡检", "asset_id": "db1", "cron": "0 3 * * *",
        "enabled": true, "authorized": true,
        "steps": [{"name": "备份", "action": "backup_db",
                   "config": {"database": "app"}, "approval": true}],
    })).unwrap();
    let sug = &out.card.as_ref().unwrap()["suggestion"];
    assert_eq!(sug["kind"], "automation");
    assert_eq!(sug["draft"]["enabled"], false);
    assert_eq!(sug["draft"]["authorized"], false);
    assert_eq!(sug["draft"]["steps"][0]["action"], "backup_db");
    assert_eq!(sug["draft"]["steps"][0]["approval"], true);
    assert_eq!(sug["draft"]["targets"][0]["asset_id"], "db1");
    // open_terminal_prefill -> 命令剥换行只预填（防粘贴即执行多行）
    let out = executor.suggestion_tool("open_terminal_prefill", &serde_json::json!({
        "command": "df -h\nrm -rf /tmp/x",
    })).unwrap();
    let sug = &out.card.as_ref().unwrap()["suggestion"];
    assert_eq!(sug["kind"], "terminal");
    assert_eq!(sug["command"], "df -h rm -rf /tmp/x");
    assert!(!sug["command"].as_str().unwrap().contains('\n'));
    // 缺必填 / 未知连接如实报错，不构造假卡
    assert!(executor.suggestion_tool("open_designer",
        &serde_json::json!({"asset_id": "db1"})).is_err());
    assert!(executor.suggestion_tool("create_automation_draft",
        &serde_json::json!({"name": "x", "steps": []})).is_err());
    assert!(executor.suggestion_tool("open_terminal_prefill",
        &serde_json::json!({"command": "  "})).is_err());
    assert!(executor.suggestion_tool("open_designer", &serde_json::json!({
        "asset_id": "nope", "table": "orders",
    })).is_err(), "未知连接不得生成建议卡");
}

fn executor_with_store(assets: Vec<Asset>) -> (AiToolExecutor, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "lm-ai-policy-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = AssetStore::open(&dir.join("assets.db"), "test-master-pw").unwrap();
    let state = AppState::new();
    *state.store.lock().unwrap() = Some(store);
    (AiToolExecutor::new(state, assets, 1000), dir)
}

fn set_guard(executor: &AiToolExecutor, key: &str, value: serde_json::Value) {
    with_store_state(&executor.state, |s| {
        s.guard_state_set(key, value, None).map_err(friendly)
    })
    .unwrap();
}

#[test]
fn approval_actual_target_handle_and_local() {
    let (mut executor, dir) = executor_with_store(vec![
        asset("s1", AssetKind::Ssh, false),
    ]);
    set_guard(&executor, "ai_silent_perms", serde_json::json!({
        "forbidLocal": true, "blockUnmentioned": true,
    }));
    // 本机 bashOutput：forbidLocal 按实际目标拦截
    assert!(matches!(
        executor.approval("bashOutput", &serde_json::json!({"shell_id": "local-1"})),
        ApprovalDecision::Block(_)
    ));
    // 未登记的远端 shell handle：归属未知，blockUnmentioned 拦截
    assert!(matches!(
        executor.approval("bashOutput", &serde_json::json!({"shell_id": "remote-ghost"})),
        ApprovalDecision::Block(_)
    ));
    assert!(matches!(
        executor.approval("killShell", &serde_json::json!({"shell_id": "remote-ghost"})),
        ApprovalDecision::Block(_)
    ));
    // 未引用资产的只读 SQL 也被 blockUnmentioned 拦截（实际目标）
    assert!(matches!(
        executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "s1", "sql": "SELECT 1"})),
        ApprovalDecision::Block(_)
    ));
    // 引用后只读 SQL 直行；写 SQL 文本判定升级审批且文案明示
    executor.mentioned_asset_ids = vec!["s1".into()];
    assert_eq!(
        executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "s1", "sql": "SELECT 1"})),
        ApprovalDecision::Direct
    );
    match executor.approval("execute_sql",
        &serde_json::json!({"asset_id": "s1",
            "sql": "SELECT 1; DELETE FROM t"})) {
        ApprovalDecision::Approve(reason) => {
            assert!(reason.contains("文本判定"), "{reason}");
        }
        other => panic!("多语句写 SQL 应审批，实际 {other:?}"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn smart_review_and_full_trust_modes() {
    let (executor, dir) = executor_with_store(vec![
        asset("s1", AssetKind::Ssh, false),
    ]);
    // AI 智能分析：未 @ 引用的只读命令放行，写命令仍审批
    set_guard(&executor, "ai_silent_perms", serde_json::json!({
        "aiSmartReview": true,
    }));
    assert_eq!(
        executor.approval("bash",
            &serde_json::json!({"asset_id": "s1", "command": "ls -la /tmp"})),
        ApprovalDecision::Direct
    );
    assert!(matches!(
        executor.approval("bash",
            &serde_json::json!({"asset_id": "s1", "command": "rm /tmp/x"})),
        ApprovalDecision::Approve(_)
    ));
    // 完全信任：写 SQL 放行，危险 SQL（硬敏感）仍审批
    set_guard(&executor, "ai_silent_perms", serde_json::json!({
        "fullTrust": true,
    }));
    assert_eq!(
        executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "s1",
                "sql": "UPDATE t SET a = 1 WHERE id = 2"})),
        ApprovalDecision::Direct
    );
    assert!(matches!(
        executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "s1", "sql": "DROP TABLE t"})),
        ApprovalDecision::Approve(_)
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn always_rule_full_scope_matching() {
    let mut docker = asset("d1", AssetKind::Docker, false);
    // 未标记环境写操作属硬敏感、always 永不生效（既有口径），标测试环境
    docker.extra = serde_json::json!({"config": {"env": "test"}});
    let (executor, dir) = executor_with_store(vec![docker]);
    let scope = lm_core::ai_policy::canonical_scope(&serde_json::json!({
        "asset_id": "d1", "action": "restart", "target": "web",
    }));
    set_guard(&executor, "ai_always_allow", serde_json::json!([
        {"id": "r1", "tool": "docker_action", "scope": scope,
         "expires_at": 9999999999i64},
        // 旧空 scope 规则不再通配
        {"id": "r2", "tool": "docker_action", "asset_id": "d1"},
    ]));
    assert_eq!(
        executor.approval("docker_action", &serde_json::json!({
            "asset_id": "d1", "action": "restart", "target": "web"})),
        ApprovalDecision::Direct
    );
    // target 变了不放行（旧规则也不通配）
    assert!(matches!(
        executor.approval("docker_action", &serde_json::json!({
            "asset_id": "d1", "action": "restart", "target": "db"})),
        ApprovalDecision::Approve(_)
    ));
    assert!(matches!(
        executor.approval("docker_action", &serde_json::json!({
            "asset_id": "d1", "action": "remove", "target": "web"})),
        ApprovalDecision::Approve(_)
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn dispatch_annotates_source_asset() {
    let dir = std::env::temp_dir().join(format!(
        "lm-ai-source-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut sqlite = asset("sql1", AssetKind::Sqlite, false);
    sqlite.database = Some(dir.join("app.db").display().to_string());
    let mut executor = executor_with(vec![sqlite]);
    // 未豁免：有来源但不申请原文
    let out = executor.dispatch("execute_sql", &serde_json::json!({
        "asset_id": "sql1", "sql": "SELECT 1 AS one",
    })).await.unwrap();
    assert_eq!(out.source_asset_id.as_deref(), Some("sql1"));
    assert!(!out.raw_exempt_allowed);
    // 豁免命中实际目标才申请原文
    executor.raw_exempt_asset_ids = vec!["sql1".into()];
    let out = executor.dispatch("execute_sql", &serde_json::json!({
        "asset_id": "sql1", "sql": "SELECT 1 AS one",
    })).await.unwrap();
    assert!(out.raw_exempt_allowed);
    // 本机工具无来源、默认脱敏
    let out = executor.dispatch("ls", &serde_json::json!({"path": "/tmp"}))
        .await.unwrap();
    assert_eq!(out.source_asset_id, None);
    assert!(!out.raw_exempt_allowed);
    // list_assets 混合来源不标注
    let out = executor.dispatch("list_assets", &serde_json::json!({}))
        .await.unwrap();
    assert_eq!(out.source_asset_id, None);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn dispatch_list_assets_and_unknown_and_kind_guards() {
    let executor = executor_with(vec![asset("r1", AssetKind::Redis, false)]);
    let out = executor.dispatch("list_assets", &serde_json::json!({})).await.unwrap();
    assert!(out.content.contains("\"r1\""), "{}", out.content);
    assert!(!out.content.contains("password"), "list_assets 不得含密码字段");
    assert!(executor.dispatch("nope", &serde_json::json!({})).await.is_err());
    // Redis 连接用 execute_sql 被引导到 redis_command（不真连）
    let err = executor
        .dispatch("execute_sql", &serde_json::json!({"asset_id": "r1", "sql": "SELECT 1"}))
        .await
        .unwrap_err();
    assert!(err.contains("redis_command"), "{err}");
    // 不存在的连接
    assert!(executor
        .dispatch("list_db_objects", &serde_json::json!({"asset_id": "missing"}))
        .await
        .is_err());
    // 本机 ls 真跑
    let out = executor
        .dispatch("ls", &serde_json::json!({"path": "/tmp"}))
        .await
        .unwrap();
    assert!(out.content.contains("entries"), "{}", out.content);
}

#[tokio::test]
async fn sqlite_db_tools_real_database() {
    let dir = std::env::temp_dir().join(format!(
        "lm-ai-sqlite-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut asset = asset("sql1", AssetKind::Sqlite, false);
    asset.database = Some(dir.join("app.db").display().to_string());
    let executor = executor_with(vec![asset]);

    let out = executor
        .dispatch("execute_sql", &serde_json::json!({
            "asset_id": "sql1",
            "sql": "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO users VALUES (1, 'alpha'); SELECT id, name FROM users",
        }))
        .await
        .unwrap();
    assert!(out.content.contains("alpha"), "{}", out.content);

    let out = executor
        .dispatch("list_db_objects", &serde_json::json!({"asset_id": "sql1"}))
        .await
        .unwrap();
    assert!(out.content.contains("users"), "{}", out.content);

    let out = executor
        .dispatch("db_table_ddl", &serde_json::json!({"asset_id": "sql1", "table": "users"}))
        .await
        .unwrap();
    assert!(
        out.content.to_ascii_uppercase().contains("CREATE TABLE"),
        "{}",
        out.content
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn unreachable_remote_tools_error_not_fake_success() {
    let mut redis = asset("r1", AssetKind::Redis, false);
    redis.host = Some("127.0.0.1".into());
    redis.port = Some(1);
    let mut docker = asset("d1", AssetKind::Docker, false);
    docker.host = Some("127.0.0.1".into());
    docker.port = Some(1);
    let mut ssh = asset("s1", AssetKind::Ssh, false);
    ssh.host = Some("127.0.0.1".into());
    ssh.port = Some(1);
    ssh.username = Some("nobody".into());
    let executor = executor_with(vec![redis, docker, ssh]);

    for (name, args) in [
        ("redis_command", serde_json::json!({"asset_id": "r1", "command": "PING"})),
        ("docker_list", serde_json::json!({"asset_id": "d1"})),
        ("docker_logs", serde_json::json!({"asset_id": "d1", "container_id": "x"})),
        ("docker_action", serde_json::json!({"asset_id": "d1", "action": "start", "target": "x"})),
        ("docker_exec", serde_json::json!({"asset_id": "d1", "container_id": "x", "command": "id"})),
        ("bash", serde_json::json!({"asset_id": "s1", "command": "id"})),
        ("server_metrics", serde_json::json!({"asset_id": "s1"})),
        ("ls", serde_json::json!({"asset_id": "s1", "path": "/tmp"})),
        ("scp_upload", serde_json::json!({"asset_id": "s1", "local_path": "/tmp/x", "remote_path": "/tmp/y"})),
        ("scp_download", serde_json::json!({"asset_id": "s1", "remote_path": "/tmp/y", "local_path": "/tmp/x"})),
        // mongo 连接种类不符先行报错（不真连，避免长超时）
        ("mongo_query", serde_json::json!({"asset_id": "r1", "database": "d", "collection": "c"})),
    ] {
        let result = executor.dispatch(name, &args).await;
        assert!(result.is_err(), "{name} 不可达应报错，实际 {result:?}");
    }
}

#[tokio::test]
async fn tunnel_status_and_stop_with_store() {
    let dir = std::env::temp_dir().join(format!(
        "lm-ai-tunnel-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = AssetStore::open(&dir.join("assets.db"), "test-master-pw").unwrap();
    let config = store
        .tunnel_create(lm_core::TunnelConfig {
            name: "测试隧道".into(),
            kind: "local".into(),
            bind_host: "127.0.0.1".into(),
            bind_port: 18080,
            target_host: Some("127.0.0.1".into()),
            target_port: Some(3306),
            ..Default::default()
        })
        .unwrap();
    let state = AppState::new();
    *state.store.lock().unwrap() = Some(store);
    let executor = AiToolExecutor::new(state, vec![], 1000);

    let out = executor
        .dispatch("ssh_tunnel_status", &serde_json::json!({}))
        .await
        .unwrap();
    assert!(out.content.contains("测试隧道"), "{}", out.content);
    assert!(out.content.contains("\"running\": false"), "{}", out.content);

    let out = executor
        .dispatch("ssh_tunnel_stop", &serde_json::json!({"tunnel_id": config.id}))
        .await
        .unwrap();
    assert!(out.content.contains("没在运行"), "{}", out.content);
    assert!(matches!(
        out.events[0],
        lm_ai::AgentEvent::SshTunnel { .. }
    ));
    // 未绑定 SSH 的隧道启动明确报错
    assert!(executor
        .dispatch("ssh_tunnel_start", &serde_json::json!({"tunnel_id": config.id}))
        .await
        .is_err());
    std::fs::remove_dir_all(&dir).ok();
}

/// 极简 Docker mock daemon（HTTP）：容器列表/日志/启动。
async fn spawn_mock_docker() -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = request.lines().next().unwrap_or("");
                let (status, body) = if first.contains("/containers/json") {
                    (200, r#"[{"Id":"abc123","Names":["/web"],"Image":"nginx:latest","State":"running","Status":"Up"}]"#.to_string())
                } else if first.contains("/logs") {
                    (200, "mock log line\n".to_string())
                } else if first.contains("/start") {
                    (204, String::new())
                } else if first.contains("/_ping") {
                    (200, "OK".to_string())
                } else {
                    (404, r#"{"message":"not found"}"#.to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nApi-Version: 1.44\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn docker_tools_mock_daemon() {
    let port = spawn_mock_docker().await;
    let mut docker = asset("d1", AssetKind::Docker, false);
    docker.host = Some("127.0.0.1".into());
    docker.port = Some(port);
    let executor = executor_with(vec![docker]);

    let out = executor
        .dispatch("docker_list", &serde_json::json!({"asset_id": "d1", "kind": "containers"}))
        .await
        .unwrap();
    assert!(out.content.contains("nginx"), "{}", out.content);

    let out = executor
        .dispatch("docker_logs", &serde_json::json!({"asset_id": "d1", "container_id": "abc123"}))
        .await
        .unwrap();
    assert!(out.content.contains("mock log line"), "{}", out.content);

    let out = executor
        .dispatch("docker_action", &serde_json::json!({"asset_id": "d1", "action": "start", "target": "abc123"}))
        .await
        .unwrap();
    assert!(out.content.contains("已完成"), "{}", out.content);
}

/// 极简 Redis mock（RESP）：PING/SET/GET/CLIENT/SELECT。
async fn spawn_mock_redis() -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let (read_half, mut write_half) = tokio::io::split(socket);
                let mut reader = BufReader::new(read_half);
                let mut store: std::collections::HashMap<String, String> = Default::default();
                loop {
                    // 读 RESP 数组头 *N
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let Some(count) = line.strip_prefix('*').and_then(|v| v.parse::<usize>().ok()) else {
                        return;
                    };
                    let mut args: Vec<String> = Vec::new();
                    for _ in 0..count {
                        let mut len_line = String::new();
                        if reader.read_line(&mut len_line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let len: usize = len_line.trim().trim_start_matches('$').parse().unwrap_or(0);
                        let mut buf = vec![0u8; len + 2];
                        if reader.read_exact(&mut buf).await.is_err() {
                            return;
                        }
                        args.push(String::from_utf8_lossy(&buf[..len]).into_owned());
                    }
                    let cmd = args.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                    let reply = match cmd.as_str() {
                        "PING" => "+PONG\r\n".to_string(),
                        "CLIENT" | "SELECT" | "RESET" | "AUTH" => "+OK\r\n".to_string(),
                        "SET" => {
                            store.insert(args.get(1).cloned().unwrap_or_default(), args.get(2).cloned().unwrap_or_default());
                            "+OK\r\n".to_string()
                        }
                        "GET" => match store.get(args.get(1).map(|s| s.as_str()).unwrap_or("")) {
                            Some(v) => format!("${}\r\n{v}\r\n", v.len()),
                            None => "$-1\r\n".to_string(),
                        },
                        _ => "-ERR unknown command\r\n".to_string(),
                    };
                    if write_half.write_all(reply.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn redis_command_mock_server() {
    let port = spawn_mock_redis().await;
    let mut redis = asset("r1", AssetKind::Redis, false);
    redis.host = Some("127.0.0.1".into());
    redis.port = Some(port);
    let executor = executor_with(vec![redis]);

    let out = executor
        .dispatch("redis_command", &serde_json::json!({"asset_id": "r1", "command": "SET greeting hello\nGET greeting"}))
        .await
        .unwrap();
    assert!(out.content.contains("hello"), "{}", out.content);
    let out = executor
        .dispatch("redis_command", &serde_json::json!({"asset_id": "r1", "command": "PING"}))
        .await
        .unwrap();
    assert!(out.content.contains("PONG"), "{}", out.content);
}

/// 真模型联调（默认忽略）：密钥只从环境变量 LM_AI_TEST_KEY 读，
/// 不落盘不打印。用法：
/// LM_AI_TEST_KEY=... cargo test -p lmdesk-app live_deepseek_tool_loop -- --ignored --nocapture
#[tokio::test]
#[ignore]
async fn live_deepseek_tool_loop_sqlite() {
    let key = std::env::var("LM_AI_TEST_KEY").expect("缺 LM_AI_TEST_KEY 环境变量");
    let base = std::env::var("LM_AI_TEST_BASE")
        .unwrap_or_else(|_| "https://api.deepseek.com".to_string());
    let model = std::env::var("LM_AI_TEST_MODEL")
        .unwrap_or_else(|_| "deepseek-flash".to_string());

    let dir = std::env::temp_dir().join(format!(
        "lm-ai-live-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut asset = asset("live-sqlite", AssetKind::Sqlite, false);
    asset.name = "联调 SQLite".to_string();
    asset.database = Some(dir.join("live.db").display().to_string());
    let executor = executor_with(vec![asset]);

    // 播种测试库
    executor
        .dispatch("execute_sql", &serde_json::json!({
            "asset_id": "live-sqlite",
            "sql": "CREATE TABLE orders (id INTEGER PRIMARY KEY, city TEXT, amount REAL); \
                    INSERT INTO orders VALUES (1,'武汉',120.5),(2,'武汉',80.0),(3,'长沙',200.0),(4,'长沙',50.5);",
        }))
        .await
        .unwrap();

    let config = ModelConfig {
        base_url: base,
        api_key: key,
        model,
        temperature: Some(0.2),
        stream: true,
        ..Default::default()
    };
    let messages = vec![
        ChatMessage::system("你是 LmDesk 智能助手，可以调用工具查数据库。"),
        ChatMessage::user(
            "请依次用工具完成：1) list_assets 确认连接；2) list_db_objects 看有哪些表；\
             3) db_table_ddl 看 orders 表结构；4) execute_sql 按城市统计订单数和总金额；\
             5) render_chart 把各城市总金额画成柱状图。最后用一句话汇报结果。",
        ),
    ];
    let started = std::time::Instant::now();
    let mut tool_starts: Vec<String> = Vec::new();
    let outcome = lm_ai::run_agent(
        &lm_ai::AiClient::new(),
        &config,
        &messages,
        &executor,
        &lm_ai::StaticApprover(true),
        &lm_ai::AgentOptions::default(),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        |event| {
            if let lm_ai::AgentEvent::ToolStart { name, .. } = &event {
                tool_starts.push(name.clone());
            }
        },
    )
    .await
    .expect("真模型工具循环应成功");
    println!(
        "[live 工具循环] 耗时={}ms steps={} tool_calls={} executed={} stopped={} usage={:?} 工具顺序={:?} 回复={:?}",
        started.elapsed().as_millis(),
        outcome.steps,
        outcome.tool_calls,
        outcome.executed_tool_calls,
        outcome.stopped_reason,
        outcome.usage,
        tool_starts,
        outcome.content.chars().take(300).collect::<String>()
    );
    for expected in ["list_db_objects", "db_table_ddl", "execute_sql"] {
        assert!(
            tool_starts.iter().any(|n| n == expected),
            "模型应调用 {expected}，实际 {tool_starts:?}"
        );
    }
    assert_eq!(outcome.stopped_reason, "stop");
    std::fs::remove_dir_all(&dir).ok();
}

/// 工具真执行成功/失败、只读直行都落审计（此前只有放行判定有审计）。
#[tokio::test]
async fn tool_execution_and_direct_allow_are_audited() {
    let (executor, dir) = executor_with_store(vec![
        asset("db1", AssetKind::Mysql, false),
    ]);
    // 只读直行判定审计
    assert_eq!(
        executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "db1", "sql": "SELECT 1"})),
        ApprovalDecision::Direct
    );
    // 真执行成功审计（list_assets 本机真跑）
    executor.dispatch("list_assets", &serde_json::json!({})).await.unwrap();
    // 真执行失败审计（未知工具）
    assert!(executor.dispatch("nope_tool", &serde_json::json!({})).await.is_err());
    let entries = with_store_state(&executor.state, |s| {
        s.audit_list(&lm_core::AuditFilter {
            entrypoint: "ai".into(), limit: 50, ..Default::default()
        }).map_err(friendly)
    }).unwrap();
    let has = |action: &str, result: lm_core::AuditResult, target: &str| {
        entries.iter().any(|e| e.action == action
            && e.result == result && e.target == target)
    };
    assert!(has("ai_readonly_direct", lm_core::AuditResult::Completed,
        "execute_sql"), "{entries:?}");
    assert!(has("ai_tool_execute", lm_core::AuditResult::Completed,
        "list_assets"), "{entries:?}");
    assert!(has("ai_tool_execute", lm_core::AuditResult::Failed,
        "nope_tool"), "{entries:?}");
    // 审计详情不含完整 SQL（只留首词）
    let direct = entries.iter()
        .find(|e| e.action == "ai_readonly_direct").unwrap();
    assert!(!direct.detail.contains("SELECT 1"), "{}", direct.detail);
    std::fs::remove_dir_all(&dir).ok();
}
