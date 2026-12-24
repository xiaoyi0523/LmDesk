use super::*;

#[test]
fn mcp_rpc_initialize_list_and_readonly_query() {
// 造一个 SQLite 连接（临时文件库）验证 db_query 只读执行与写拒绝
let dir = temp_dir("mcp");
let db_path = dir.join("mcp-test.db");
let mut asset = Asset::new("本地 SQLite", AssetKind::Sqlite);
asset.id = "asset-sqlite-1".into();
asset.database = Some(db_path.to_string_lossy().into_owned());
asset.password = Some("should-not-leak".into());
let ctx: McpContext = McpContext {
    state: app_state(None),
    allow_sql: true,
    allow_terminal: false,
    assets: Ok(vec![asset.clone()]),
    row_limit: 1000,
    ssh_mode: "allowlist".to_string(),
    command_allowlist: vec!["ls".to_string()],
    app: None,
    client: "test".to_string(),
};
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    // 用 SQLite 驱动建表灌数据
    let driver = driver_for(AssetKind::Sqlite).unwrap();
    let params = ConnectionParams::from(&asset);
    driver
        .execute(
            &params,
            "CREATE TABLE t(id INTEGER, name TEXT); INSERT INTO t VALUES(1,'甲'),(2,'乙')",
        )
        .await
        .unwrap();
    // initialize
    let (resp, is_init) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(is_init);
    let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(v["result"]["serverInfo"]["name"], "LmDesk");

    // 通知无响应
    assert!(mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        &ctx
    )
    .await
    .is_none());

    // ping / tools/list（allow_terminal 关时不暴露 ssh_exec）
    let (resp, _) =
        mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#, &ctx)
            .await
            .unwrap();
    assert!(resp.contains("\"result\":{}"), "{resp}");
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("list_assets") && resp.contains("db_query"), "{resp}");
    assert!(!resp.contains("ssh_exec"), "未允许终端不应暴露 ssh_exec");

    // list_assets 不含密码
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_assets","arguments":{}}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("本地 SQLite"), "{resp}");
    assert!(!resp.contains("should-not-leak"), "连接列表不能带密码");

    // db_query 只读成功
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"db_query","arguments":{"asset_id":"asset-sqlite-1","sql":"SELECT id, name FROM t ORDER BY id"}}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("甲") && resp.contains("\"isError\":false"), "{resp}");

    // db_query 写语句拒绝
    for sql in [
        "DELETE FROM t WHERE id = 1",
        "UPDATE t SET name = 'x'",
        "SELECT 1; DROP TABLE t",
        "WITH x AS (DELETE FROM t RETURNING id) SELECT * FROM x",
    ] {
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {"name": "db_query", "arguments": {"asset_id": "asset-sqlite-1", "sql": sql}}
        })
        .to_string();
        let (resp, _) = mcp_handle_rpc(&req, &ctx).await.unwrap();
        assert!(resp.contains("\"isError\":true"), "{sql} 应被拒绝: {resp}");
    }

    // 未知方法
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":7,"method":"nope"}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("-32601"), "{resp}");
});
let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn db_execute_row_limit_and_readonly() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("db-exec-guard");
let state = app.state::<AppState>();
let db_path = dir.join("guard.db");
let mut asset = Asset::new("守卫 SQLite", AssetKind::Sqlite);
asset.id = "guard-sqlite".into();
asset.database = Some(db_path.to_string_lossy().into_owned());
// 设置单次查询行数上限为 2（与设置页同一键）
setting_set(state.clone(), QUERY_ROW_LIMIT_KEY.into(), "2".into()).unwrap();
assert_eq!(query_row_limit(&state), 2);
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    db_execute(
        state.clone(),
        asset.clone(),
        "CREATE TABLE t(id INTEGER); INSERT INTO t VALUES(1),(2),(3),(4),(5)".into(),
        None,
    )
    .await
    .unwrap();
    // 查询结果截断到上限并打标记
    let results = db_execute(
        state.clone(),
        asset.clone(),
        "SELECT id FROM t ORDER BY id".into(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(results[0].rows.len(), 2);
    assert!(results[0].truncated);
    assert_eq!(results[0].row_limit, Some(2));
    // 只读连接：写语句被拦截、读放行
    let mut readonly = asset.clone();
    readonly.extra = serde_json::json!({"config": {"readonly": true}});
    let err = db_execute(state.clone(), readonly.clone(), "DELETE FROM t".into(), None)
        .await
        .unwrap_err();
    assert!(err.contains("只读模式"), "{err}");
    let results = db_execute(state.clone(), readonly, "SELECT COUNT(*) AS c FROM t".into(), None)
        .await
        .unwrap();
    assert_eq!(results[0].rows[0][0], serde_json::json!(5), "数据不应被删");
});
let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_auth_helpers_and_token_storage() {
use tauri::Manager as _;
// Host / Origin 本机判定
assert!(mcp_host_is_local("127.0.0.1:18765"));
assert!(mcp_host_is_local("localhost"));
assert!(mcp_host_is_local("[::1]:18765"));
assert!(!mcp_host_is_local("evil.example.com"));
assert!(!mcp_host_is_local("127.0.0.1.evil.com"));
assert!(mcp_origin_is_local("http://127.0.0.1:5173"));
assert!(mcp_origin_is_local("http://localhost"));
assert!(!mcp_origin_is_local("https://evil.example.com"));
assert!(!mcp_origin_is_local("http://127.0.0.1.evil.com"));
// token 常量时间比较
assert!(mcp_token_matches("abc123", "abc123"));
assert!(!mcp_token_matches("abc123", "abc124"));
assert!(!mcp_token_matches("abc123", "abc12"));
assert!(!mcp_token_matches("", ""));
// authorize：Bearer / X-Mcp-Token 两种带法
let headers = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:18765\r\nAuthorization: Bearer tok-1\r\n\r\n";
assert!(mcp_authorize(headers, "tok-1").is_ok());
assert_eq!(mcp_authorize(headers, "tok-2").unwrap_err().0, "401 Unauthorized");
let headers = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nX-Mcp-Token: tok-1\r\n\r\n";
assert!(mcp_authorize(headers, "tok-1").is_ok());
let headers = "POST /mcp HTTP/1.1\r\nAuthorization: Bearer tok-1\r\n\r\n";
assert_eq!(mcp_authorize(headers, "tok-1").unwrap_err().0, "403 Forbidden");

// token 生成/加密落盘/重置
let (app, dir) = unlocked_app("mcp-token");
let state = app.state::<AppState>();
let token = ai_mcp_token_get(state.clone()).unwrap();
assert_eq!(token.len(), 64, "32 字节 hex");
assert_eq!(ai_mcp_token_get(state.clone()).unwrap(), token, "重复取应一致");
{
    let guard = state.store.lock().unwrap();
    let store = guard.as_ref().unwrap();
    let raw = store.setting_get("mcp_token").unwrap().unwrap();
    assert!(raw.starts_with("enc:"), "token 必须加密落盘: {raw}");
    assert!(!raw.contains(&token));
}
let reset = ai_mcp_token_reset(state.clone()).unwrap();
assert_ne!(reset, token);
assert_eq!(ai_mcp_token_get(state.clone()).unwrap(), reset);
let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_http_roundtrip_like_curl() {
// 真起 TCP 监听 + 原始 HTTP 请求（等价 curl POST /mcp），验证鉴权全流程：
// 无 token 401、错 token 401、跨站 Origin 403、非本机 Host 403、
// 无会话 404、initialize 发会话后 tools/list 与通知正常。
let (app, dir) = unlocked_app("mcp-http");
let handle = app.handle().clone();
let token = "test-token-0123456789abcdef0123456789abcdef".to_string();
let auth = McpAuth {
token: Arc::new(Mutex::new(token.clone())),
    sessions: Arc::new(Mutex::new(std::collections::HashMap::new())),
    asset_allowlist: None,
    ssh_mode: "approval".to_string(),
    command_allowlist: vec![],
    rate: Arc::new(Mutex::new(std::collections::VecDeque::new())),
    semaphore: Arc::new(tokio::sync::Semaphore::new(MCP_CONCURRENCY)),
};
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_handle = handle.clone();
    let server_auth = auth.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let h = server_handle.clone();
            let a = server_auth.clone();
            tokio::spawn(async move {
                mcp_handle_connection(socket, h, true, false, a).await;
            });
        }
    });

    async fn post(addr: std::net::SocketAddr, extra_headers: &str, body: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nAccept: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        resp
    }
    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}"#;
    let bearer = format!("Authorization: Bearer {token}\r\n");

    // 无 token / 错 token 一律 401
    let resp = post(addr, "", init_body).await;
    assert!(resp.starts_with("HTTP/1.1 401"), "无 token 应 401: {resp}");
    let resp = post(addr, "Authorization: Bearer wrong-token\r\n", init_body).await;
    assert!(resp.starts_with("HTTP/1.1 401"), "错 token 应 401: {resp}");
    // 跨站 Origin（浏览器 no-cors POST 形态）403，即使带对 token
    let resp = post(
        addr,
        &format!("{bearer}Origin: https://evil.example.com\r\n"),
        init_body,
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 403"), "跨站 Origin 应 403: {resp}");
    // 非本机 Host（DNS rebinding 形态）403
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: evil.example.com\r\n{bearer}Content-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 403"), "非本机 Host 应 403: {resp}");
    }
    // 有 token 但未 initialize 直接调工具：会话无效 404
    let resp = post(
        addr,
        &bearer,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 404"), "无会话应 404: {resp}");

    // 正常 initialize：发随机 Mcp-Session-Id
    let resp = post(addr, &bearer, init_body).await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.contains("\"serverInfo\""), "{resp}");
    let session_id = resp
        .lines()
        .find_map(|line| line.strip_prefix("Mcp-Session-Id: "))
        .expect("initialize 应返回 Mcp-Session-Id")
        .trim()
        .to_string();
    assert_eq!(session_id.len(), 32, "会话 id 应为随机 16 字节 hex: {session_id}");
    let session_header = format!("{bearer}Mcp-Session-Id: {session_id}\r\n");

    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .await;
    assert!(resp.contains("list_assets") && resp.contains("db_query"), "{resp}");
    // 新工具随 allow_sql 暴露，终端组未开不暴露
    for tool in ["db_schema", "db_metadata", "redis_keys", "redis_get",
                 "docker_containers", "docker_images", "docker_container_logs"] {
        assert!(resp.contains(tool), "tools/list 应含 {tool}: {resp}");
    }
    assert!(!resp.contains("file_list"), "未允许终端不应暴露 file_list: {resp}");

    // tools/call 全流程（结果 + 调用记录落库）
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_assets","arguments":{}}}"#,
    )
    .await;
    assert!(resp.contains("\"isError\":false"), "{resp}");
    // resources/list + read
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":11,"method":"resources/list"}"#,
    )
    .await;
    assert!(resp.contains("lmdesk://assets"), "{resp}");
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":12,"method":"resources/read","params":{"uri":"lmdesk://assets"}}"#,
    )
    .await;
    assert!(resp.contains("contents"), "{resp}");
    // prompts/list + get
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":13,"method":"prompts/list"}"#,
    )
    .await;
    assert!(resp.contains("analyze_table"), "{resp}");
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":14,"method":"prompts/get","params":{"name":"analyze_table","arguments":{"asset_id":"a1","table":"orders"}}}"#,
    )
    .await;
    assert!(resp.contains("orders") && resp.contains("db_schema"), "{resp}");
    // 未知资源报错
    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","id":15,"method":"resources/read","params":{"uri":"lmdesk://nope"}}"#,
    )
    .await;
    assert!(resp.contains("-32002"), "{resp}");

    let resp = post(
        addr,
        &session_header,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 202"), "{resp}");

    // keep-alive 同连接两请求 + chunked 请求体 + DELETE 终止会话
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body1 = r#"{"jsonrpc":"2.0","id":20,"method":"ping"}"#;
        let req1 = format!("POST /mcp HTTP/1.1\r\nHost: {addr}\r\n{session_header}Content-Length: {}\r\n\r\n{body1}", body1.len());
        stream.write_all(req1.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = stream.read(&mut buf).await.unwrap();
        let resp1 = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(resp1.contains("keep-alive"), "{resp1}");
        // chunked 第二请求（同连接）
        let body2 = r#"{"jsonrpc":"2.0","id":21,"method":"ping"}"#;
        let req2 = format!("POST /mcp HTTP/1.1\r\nHost: {addr}\r\n{session_header}Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body2}\r\n0\r\n\r\n", body2.len());
        stream.write_all(req2.as_bytes()).await.unwrap();
        let mut resp2 = String::new();
        stream.read_to_string(&mut resp2).await.unwrap();
        assert!(resp2.starts_with("HTTP/1.1 200"), "chunked 应 200: {resp2}");
    }
    // GET 无 SSE 返回 405
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!("GET /mcp HTTP/1.1\r\nHost: {addr}\r\n{bearer}Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 405"), "{resp}");
    }
    // DELETE 终止会话后再用应 404
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!("DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\n{session_header}Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200"), "DELETE 应 200: {resp}");
    }
    let resp = post(addr, &session_header, r#"{"jsonrpc":"2.0","id":22,"method":"ping"}"#).await;
    assert!(resp.starts_with("HTTP/1.1 404"), "会话终止后应 404: {resp}");

    // 伪造会话 id 拒绝
    let resp = post(
        addr,
        &format!("{bearer}Mcp-Session-Id: deadbeefdeadbeefdeadbeefdeadbeef\r\n"),
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 404"), "伪造会话应 404: {resp}");
});
// 调用记录已落库：tools/call、resources/read、prompts/get 各一条，
// 未知资源那条 ok=false；initialize/tools/list 不记
{
    use tauri::Manager as _;
    let state = app.state::<AppState>();
    let logs = ai_mcp_log_list(state.clone(), None).unwrap();
    assert_eq!(logs.len(), 8, "{logs:?}");
    assert!(logs.iter().any(|l| l.tool.as_deref() == Some("list_assets") && l.ok));
    assert!(logs.iter().any(|l| l.method == "resources/read" && l.ok));
    assert!(logs.iter().any(|l| l.method == "resources/read" && !l.ok));
    assert!(logs.iter().any(|l| l.method == "prompts/get" && l.ok));
    assert_eq!(ai_mcp_log_clear(state.clone()).unwrap(), 8);
    assert!(ai_mcp_log_list(state, None).unwrap().is_empty());
}
let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn mcp_new_tools_resources_prompts_and_gates() {
let dir = temp_dir("mcp-tools");
let db_path = dir.join("tools.db");
std::fs::write(dir.join("note.txt"), "hello mcp").unwrap();
let mut asset = Asset::new("工具 SQLite", AssetKind::Sqlite);
asset.id = "asset-tools-1".into();
asset.database = Some(db_path.to_string_lossy().into_owned());
asset.password = Some("should-not-leak".into());
let ctx: McpContext = McpContext {
    state: app_state(None),
    allow_sql: true,
    allow_terminal: true,
    assets: Ok(vec![asset.clone()]),
    row_limit: 1000,
    ssh_mode: "allowlist".to_string(),
    command_allowlist: vec!["ls".to_string()],
    app: None,
    client: "test".to_string(),
};
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    let driver = driver_for(AssetKind::Sqlite).unwrap();
    let params = ConnectionParams::from(&asset);
    driver
        .execute(&params, "CREATE TABLE orders(id INTEGER PRIMARY KEY, total REAL)")
        .await
        .unwrap();
    let call = |name: &str, args: serde_json::Value| {
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args}
        })
        .to_string();
        let ctx_ref = &ctx;
        async move { mcp_handle_rpc(&req, ctx_ref).await.unwrap().0 }
    };
    // 表结构 / 元数据
    let resp = call("db_schema", serde_json::json!({"asset_id": "asset-tools-1"})).await;
    assert!(resp.contains("orders") && resp.contains("\"isError\":false"), "{resp}");
    let resp = call("db_metadata", serde_json::json!({"asset_id": "asset-tools-1"})).await;
    assert!(resp.contains("orders"), "{resp}");
    // 类型不匹配给出明确错误（不真连 Redis/Docker）
    let resp = call("redis_keys", serde_json::json!({"asset_id": "asset-tools-1"})).await;
    assert!(resp.contains("不是 Redis 连接"), "{resp}");
    let resp = call("docker_containers", serde_json::json!({"asset_id": "asset-tools-1"})).await;
    assert!(resp.contains("不是 Docker 连接"), "{resp}");
    let resp = call("file_list", serde_json::json!({"asset_id": "asset-tools-1"})).await;
    assert!(resp.contains("只支持 SSH/FTP"), "{resp}");
    // 本机文件列表 / 读取 / 敏感路径拦截
    let resp = call("file_list", serde_json::json!({"path": dir.to_string_lossy()})).await;
    assert!(resp.contains("note.txt"), "{resp}");
    let resp = call(
        "file_read",
        serde_json::json!({"path": dir.join("note.txt").to_string_lossy()}),
    )
    .await;
    assert!(resp.contains("hello mcp"), "{resp}");
    let resp = call("file_read", serde_json::json!({"path": "/home/x/.ssh/id_rsa"})).await;
    assert!(resp.contains("敏感路径"), "{resp}");
    let resp = call("file_read", serde_json::json!({"path": "/home/x/.env"})).await;
    assert!(resp.contains("敏感路径"), "{resp}");

    // resources：列表含详情与表结构，read 不含密码
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":2,"method":"resources/list"}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("lmdesk://assets/asset-tools-1/schema"), "{resp}");
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"lmdesk://assets/asset-tools-1"}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("工具 SQLite") && !resp.contains("should-not-leak"), "{resp}");
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"lmdesk://assets/asset-tools-1/schema"}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("orders"), "{resp}");

    // prompts：缺必填参数报错
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":5,"method":"prompts/get","params":{"name":"analyze_table","arguments":{"asset_id":"a1"}}}"#,
        &ctx,
    )
    .await
    .unwrap();
    assert!(resp.contains("-32602") && resp.contains("table"), "{resp}");

    // 门控关：工具不暴露、直调被拒、表结构资源不列出且读被拒
    let gated: McpContext = McpContext {
        state: app_state(None),
        allow_sql: false,
        allow_terminal: false,
        assets: Ok(vec![asset.clone()]),
        row_limit: 1000,
        ssh_mode: "allowlist".to_string(),
        command_allowlist: vec![],
        app: None,
        client: "test".to_string(),
    };
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/list"}"#,
        &gated,
    )
    .await
    .unwrap();
    for tool in ["db_schema", "redis_get", "docker_images", "file_list", "file_read", "ssh_exec"] {
        assert!(!resp.contains(tool), "门控关不应暴露 {tool}: {resp}");
    }
    let req = serde_json::json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "db_schema", "arguments": {"asset_id": "asset-tools-1"}}
    })
    .to_string();
    let (resp, _) = mcp_handle_rpc(&req, &gated).await.unwrap();
    assert!(resp.contains("未启用"), "{resp}");
    let (resp, _) = mcp_handle_rpc(
        r#"{"jsonrpc":"2.0","id":8,"method":"resources/read","params":{"uri":"lmdesk://assets/asset-tools-1/schema"}}"#,
        &gated,
    )
    .await
    .unwrap();
    assert!(resp.contains("未启用"), "{resp}");
});
let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_config_and_log_persistence() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("mcp-config");
let state = app.state::<AppState>();

// 默认配置
let status = ai_mcp_status(state.clone()).unwrap();
assert!(!status.running && !status.enabled);
assert_eq!(status.config_port, MCP_DEFAULT_PORT);
assert!(!status.allow_sql && !status.allow_terminal);

// 保存端口/开关后状态即反映（未启动 port 仍为空）
let status = ai_mcp_config_save(state.clone(), 19001, true, false, None, None, None).unwrap();
assert_eq!(status.config_port, 19001);
assert!(status.allow_sql && !status.allow_terminal && status.port.is_none());
assert!(ai_mcp_config_save(state.clone(), 0, false, false, None, None, None).is_err());

// 启动（自动选口）-> enabled 持久化为 true、实际端口落盘
let rt = tokio::runtime::Runtime::new().unwrap();
let started = rt
    .block_on(mcp_start_inner(app.handle().clone(), state.inner(), 0, true, true, None, "approval".to_string(), vec![]))
    .unwrap();
assert!(started.running && started.enabled);
let actual_port = started.port.unwrap();
assert_eq!(started.config_port, actual_port);
// 运行中不允许改配置
assert!(ai_mcp_config_save(state.clone(), 19002, false, false, None, None, None).is_err());

// 停止 -> enabled 落盘为 false，端口/权限保留
let stopped = ai_mcp_stop(state.clone()).unwrap();
assert!(!stopped.running && !stopped.enabled);
assert_eq!(stopped.config_port, actual_port);
assert!(stopped.allow_sql && stopped.allow_terminal);
// 落盘内容核对（模拟重启后读到的就是这份）
let saved = mcp_config_load_state(state.inner());
assert_eq!(
    saved,
    McpConfig { port: actual_port, allow_sql: true, allow_terminal: true, enabled: false, asset_allowlist: None, ssh_mode: "approval".to_string(), command_allowlist: vec![] }
);

// 调用记录：追加、封顶、列表、清空
{
    let guard = state.store.lock().unwrap();
    let store = guard.as_ref().unwrap();
    for i in 0..(MCP_LOG_CAP + 5) {
        mcp_log_append_store(
            store,
            McpCallLog::new(
                "tools/call",
                Some("list_assets".into()),
                None,
                None,
                format!("第 {i} 条"),
                true,
                1,
                10,
            ),
        )
        .unwrap();
    }
}
let logs = ai_mcp_log_list(state.clone(), None).unwrap();
assert_eq!(logs.len(), 100, "缺省 limit 100");
assert_eq!(logs[0].summary, format!("第 {} 条", MCP_LOG_CAP + 4), "最新在前");
assert_eq!(ai_mcp_log_list(state.clone(), Some(1000)).unwrap().len(), MCP_LOG_CAP);
assert_eq!(ai_mcp_log_clear(state.clone()).unwrap(), MCP_LOG_CAP);
assert!(ai_mcp_log_list(state, None).unwrap().is_empty());
let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn mcp_protocol_batch_version_pagination_and_guards() {
let ctx: McpContext = McpContext {
    state: app_state(None),
    allow_sql: true,
    allow_terminal: true,
    assets: Ok(vec![]),
    row_limit: 1000,
    ssh_mode: "allowlist".to_string(),
    command_allowlist: vec!["ls".to_string(), "df -h".to_string()],
    app: None,
    client: "test".to_string(),
};
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    // 版本协商：未知版本回最新支持版
    let (resp, _) = mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#, &ctx).await.unwrap();
    assert!(resp.contains("2025-06-18"), "{resp}");
    // id:null 是请求不是通知，必须回响应
    let (resp, _) = mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, &ctx).await.unwrap();
    assert!(resp.contains("\"id\":null"), "{resp}");
    // batch：通知不回、请求逐条回
    let (resp, _) = mcp_handle_rpc(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":2,"method":"tools/list"}]"#, &ctx).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 2, "{resp}");
    // tools/list 含 annotations/outputSchema 与 mongo/es 工具
    assert!(resp.contains("readOnlyHint") && resp.contains("outputSchema"), "{resp}");
    assert!(resp.contains("mongo_query") && resp.contains("es_search"), "{resp}");
    // structuredContent
    let (resp, _) = mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_assets","arguments":{}}}"#, &ctx).await.unwrap();
    assert!(resp.contains("structuredContent"), "{resp}");
    // 分页 cursor 无效报错
    let (resp, _) = mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":4,"method":"tools/list","params":{"cursor":"abc"}}"#, &ctx).await.unwrap();
    assert!(resp.contains("-32602"), "{resp}");
    // file_list 敏感目录拒绝
    let (resp, _) = mcp_handle_rpc(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"file_list","arguments":{"path":"/home/x/.ssh"}}}"#, &ctx).await.unwrap();
    assert!(resp.contains("敏感目录"), "{resp}");
});
// 命令白名单判定
assert!(mcp_command_allowlisted("ls -la /tmp", &ctx.command_allowlist));
assert!(mcp_command_allowlisted("df -h", &ctx.command_allowlist));
assert!(!mcp_command_allowlisted("ls; rm -rf /", &ctx.command_allowlist));
assert!(!mcp_command_allowlisted("lsof", &ctx.command_allowlist));
assert!(!mcp_command_allowlisted("cat /etc/passwd", &ctx.command_allowlist));
// chunked 解码
let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
let (body, consumed) = mcp_decode_chunked(raw).unwrap();
assert_eq!(body, b"hello world");
assert_eq!(consumed, raw.len());
assert!(mcp_decode_chunked(b"5\r\nhel").is_none());
}

#[test]
#[ignore]
fn mcp_serve_for_client_test() {
let (app, _dir) = unlocked_app("mcp-serve");
let handle = app.handle().clone();
let auth = McpAuth {
    token: Arc::new(Mutex::new("test-token-0123456789abcdef0123456789abcdef".to_string())),
    sessions: Arc::new(Mutex::new(std::collections::HashMap::new())),
    asset_allowlist: None,
    ssh_mode: "approval".to_string(),
    command_allowlist: vec![],
    rate: Arc::new(Mutex::new(std::collections::VecDeque::new())),
    semaphore: Arc::new(tokio::sync::Semaphore::new(MCP_CONCURRENCY)),
};
let rt = tokio::runtime::Runtime::new().unwrap();
rt.block_on(async {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:18799").await.unwrap();
    let serve = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let h = handle.clone();
            let a = auth.clone();
            tokio::spawn(async move { mcp_handle_connection(socket, h, true, true, a).await; });
        }
    });
    tokio::time::sleep(std::time::Duration::from_secs(110)).await;
    serve.abort();
});
}
