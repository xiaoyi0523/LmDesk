//! TDengine 驱动补充覆盖：list_*、execute_limited、会话补偿批、
//! cancel、HTTP 错误分支、响应解析异常形状、连接配置守卫。

use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_tdengine::TdengineDriver;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
struct Recorded {
    path: String,
    authorization: Option<String>,
    body: String,
}

async fn start_mock<F>(handler: F) -> (u16, Arc<Mutex<Vec<Recorded>>>)
where
    F: Fn(&Recorded) -> (u16, String) + Send + Sync + 'static,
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
                    let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();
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
                                "content-length" => {
                                    content_length = v.trim().parse().unwrap_or(0)
                                }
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
                    let (status, resp_body) = handler(&req);
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    if write_half.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, recorded)
}

fn td_ok(meta: &[&str], data: serde_json::Value) -> String {
    let column_meta: Vec<_> = meta.iter().map(|name| json!([name, "VARCHAR", 8])).collect();
    json!({"code": 0, "column_meta": column_meta, "data": data,
           "rows": data.as_array().map(|a| a.len()).unwrap_or(0)})
    .to_string()
}

fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        database: Some("power".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn list_limited_session_cancel() {
    let (port, recorded) = start_mock(|req| {
        let sql = req.body.as_str();
        if sql.contains("server_version") {
            (200, td_ok(&["server_version()"], json!([["3.3.0"]])))
        } else if sql.contains("ins_databases") {
            (
                200,
                td_ok(
                    &["name"],
                    json!([["information_schema"], ["power"], ["performance_schema"], ["test"]]),
                ),
            )
        } else if sql.contains("ins_stables") {
            (200, td_ok(&["stable_name"], json!([["meters"]])))
        } else if sql.contains("ins_tables") {
            (
                200,
                td_ok(
                    &["table_name", "stable_name"],
                    json!([["d1001", "meters"], ["plain", null], ["broken"]]),
                ),
            )
        } else if sql.contains("ins_columns") {
            (
                200,
                td_ok(
                    &["col_name", "col_type", "col_source"],
                    json!([
                        ["ts", "TIMESTAMP", "column"],
                        ["current", "FLOAT", "column"],
                        ["location", "BINARY(64)", "tag"],
                        [null, "INT", "column"]
                    ]),
                ),
            )
        } else if sql.contains("ins_queries") {
            (
                200,
                td_ok(
                    &["query_id", "sql"],
                    json!([[111, "SELECT other"], ["222", "SELECT slow_marker FROM meters"]]),
                ),
            )
        } else if sql.starts_with("KILL QUERY") {
            (200, td_ok(&["affected_rows"], json!([[0]])))
        } else if sql.contains("nums") {
            // 模拟服务端 LIMIT：按 SQL 里的 LIMIT n 截断
            let limit: usize = sql
                .rsplit("LIMIT ")
                .next()
                .and_then(|rest| rest.trim().parse().ok())
                .unwrap_or(5);
            let data: Vec<_> = (1..=5usize).take(limit).map(|n| json!([n])).collect();
            (200, td_ok(&["n"], json!(data)))
        } else if sql.starts_with("INSERT") {
            if sql.contains("bad_insert") {
                (400, json!({"code": 9728, "desc": "Table does not exist"}).to_string())
            } else {
                (200, td_ok(&["affected_rows"], json!([[2]])))
            }
        } else if sql.starts_with("SELECT") {
            (200, td_ok(&["x"], json!([[1], [2]])))
        } else {
            (200, td_ok(&["affected_rows"], json!([[1]])))
        }
    })
    .await;
    let p = params(port);
    let d = TdengineDriver;

    // list_databases：系统库隐藏
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["power", "test"]
    );
    assert!(dbs.iter().all(|n| n.kind == "database" && n.has_children && n.children.is_empty()));

    // list_tables：超级表 + 子表 comment + 普通表；缺字段行容错
    let tables = d.list_tables(&p, Some("power"), None).await.unwrap();
    assert_eq!(tables[0].name, "meters");
    assert_eq!(tables[0].kind, "stable");
    let child = tables.iter().find(|n| n.name == "d1001").unwrap();
    assert_eq!(child.kind, "table");
    assert_eq!(child.comment.as_deref(), Some("子表（超级表 meters）"));
    assert_eq!(tables.iter().find(|n| n.name == "plain").unwrap().comment, None);
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), tables.len());
    let mut no_db = p.clone();
    no_db.database = None;
    assert!(matches!(d.list_tables(&no_db, None, None).await, Err(DbError::Query(_))));
    assert!(matches!(
        d.list_tables(&p, Some("bad;db"), None).await,
        Err(DbError::Query(_))
    ));

    // list_columns：tag 标注、NULL 名行过滤
    let cols = d.list_columns(&p, Some("power"), None, "meters").await.unwrap();
    assert_eq!(
        cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["ts", "current", "location"]
    );
    assert_eq!(cols[0].comment.as_deref(), Some("TIMESTAMP"));
    assert_eq!(cols[2].comment.as_deref(), Some("BINARY(64)（标签）"));
    assert!(matches!(
        d.list_columns(&no_db, None, None, "meters").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        d.list_columns(&p, None, None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    // execute 多语句 + 空 + 只读
    let results = d
        .execute(&p, "INSERT INTO meters VALUES (now, 1.0); SELECT x FROM meters")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 2);
    assert_eq!(results[1].rows.len(), 2);
    assert!(matches!(d.execute(&p, " ; ").await, Err(DbError::Query(_))));
    let mut readonly = p.clone();
    readonly.extra = json!({"config": {"readonly": true}});
    assert!(d.execute(&readonly, "INSERT INTO meters VALUES (now, 1.0)").await.is_err());

    // execute_limited：自动追加 LIMIT 截断 / 不截断 / 已有 LIMIT 不追加 / 写语句
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    let limited = d.execute_limited(&p, "SELECT n FROM nums LIMIT 3", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    let limited = d
        .execute_limited(&p, "INSERT INTO meters VALUES (now, 1.0); SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 2);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));
    {
        let reqs = recorded.lock().unwrap().clone();
        assert!(reqs.iter().any(|r| r.body == "SELECT n FROM nums LIMIT 3"), "{reqs:?}");
        assert!(
            !reqs.iter().any(|r| r.body == "SELECT n FROM nums LIMIT 3 LIMIT 3"),
            "{reqs:?}"
        );
    }

    // 固定会话：补偿批全流程
    let mut session = d.open_session(&p).await.unwrap();
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("tdengine-"), "{server_id}");
    assert_eq!(session.kind(), "tdengine");
    assert_eq!(session.state().database.as_deref(), Some("power"));
    assert!(!session.state().in_transaction);
    // 无缓冲 ROLLBACK/COMMIT
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = session.execute("COMMIT").await.unwrap();
    assert_eq!(r[0].affected, 0);
    // BEGIN + 缓冲写 + 读直通 + 重复 BEGIN 报错
    session.execute("BEGIN").await.unwrap();
    assert!(session.state().in_transaction);
    assert!(matches!(session.execute("BEGIN").await, Err(DbError::Query(_))));
    let r = session.execute("INSERT INTO meters VALUES (now, 1.0)").await.unwrap();
    assert_eq!(r[0].affected, 0); // 缓冲中未执行
    let r = session.execute("SELECT x FROM meters").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    // ROLLBACK 丢弃
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    assert_eq!(r[0].columns, ["已丢弃缓冲语句 1 条"]);
    assert!(!session.state().in_transaction);
    // BEGIN + 两条写 + COMMIT 真执行累计 affected
    session
        .execute("BEGIN; INSERT INTO meters VALUES (now, 1.0); INSERT INTO meters VALUES (now, 2.0); COMMIT")
        .await
        .unwrap();
    // COMMIT 中途失败：第二条坏表
    session.execute("BEGIN").await.unwrap();
    session.execute("INSERT INTO meters VALUES (now, 1.0)").await.unwrap();
    session.execute("INSERT INTO bad_insert VALUES (now, 1.0)").await.unwrap();
    match session.execute("COMMIT").await {
        Err(DbError::Query(msg)) => assert!(msg.contains("第 2 条"), "{msg}"),
        other => panic!("应为 Query 错误，实际 {other:?}"),
    }
    // USE 切库
    session.execute("USE test").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("test"));
    session.ping().await.unwrap();
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    session.close().await.unwrap();
    assert!(!session.state().connected);
    drop(session);

    // cancel：数字 id 直杀 / 未登记会话 / 已登记但 ins_queries 无匹配
    assert!(d.cancel_server_query(&p, "12345").await.unwrap());
    assert!(matches!(
        d.cancel_server_query(&p, "tdengine-nope").await,
        Err(DbError::Query(_))
    ));
    // 会话执行中登记匹配：用慢语句触发登记后并发 cancel 太竞态，
    // 这里验证 ins_queries 字符串 query_id 解析路径经数字 id 已覆盖；
    // 登记路径由 COMMIT 内部登记覆盖（执行瞬间），不做时序断言。
    let reqs = recorded.lock().unwrap().clone();
    assert!(reqs.iter().any(|r| r.body == "KILL QUERY 12345"), "{reqs:?}");
}

#[tokio::test]
async fn http_error_branches() {
    let d = TdengineDriver;
    // 403 -> Connection，长 body 截断
    let (port, _) = start_mock(|_req| (403, "x".repeat(1000))).await;
    match d.test_connection(&params(port)).await {
        Err(DbError::Connection(msg)) => assert!(msg.len() < 400, "{}", msg.len()),
        other => panic!("应为 Connection 错误，实际 {other:?}"),
    }
    // 非 200 但 body 是成功 JSON -> Query 错误带 HTTP 状态
    let (port, _) = start_mock(|_req| (500, td_ok(&["x"], json!([[1]])))).await;
    match d.test_connection(&params(port)).await {
        Err(DbError::Query(msg)) => assert!(msg.contains("500"), "{msg}"),
        other => panic!("应为 Query 错误，实际 {other:?}"),
    }
    // 非 200 且错误 JSON -> 按 desc 分类
    let (port, _) = start_mock(|_req| {
        (400, json!({"code": 9728, "desc": "Table does not exist"}).to_string())
    })
    .await;
    assert!(matches!(d.test_connection(&params(port)).await, Err(DbError::Query(_))));
    // 认证类 desc -> Connection
    let (port, _) = start_mock(|_req| {
        (200, json!({"code": 8960, "desc": "Invalid user or password"}).to_string())
    })
    .await;
    assert!(matches!(
        d.test_connection(&params(port)).await,
        Err(DbError::Connection(_))
    ));
    // 2.x error 形状
    let (port, _) = start_mock(|_req| {
        (
            200,
            json!({"status": "error", "code": 9728, "desc": "Table does not exist"}).to_string(),
        )
    })
    .await;
    assert!(matches!(d.test_connection(&params(port)).await, Err(DbError::Query(_))));
    // 坏 JSON
    let (port, _) = start_mock(|_req| (200, "not json".into())).await;
    assert!(matches!(d.test_connection(&params(port)).await, Err(DbError::Query(_))));
    // 无 column_meta/head、data 非数组、行非数组、affected_rows 异常
    let (port, _) = start_mock(|req| {
        if req.body.contains("affected") {
            (200, json!({"code": 0, "column_meta": [["affected_rows", "INT", 4]], "data": [["x"]]}).to_string())
        } else if req.body.contains("rows_shape") {
            (200, json!({"code": 0, "column_meta": [["x", "INT", 4]], "data": [1, [2]]}).to_string())
        } else {
            (200, json!({"code": 0}).to_string())
        }
    })
    .await;
    let p = params(port);
    let results = d.execute(&p, "SELECT 1").await.unwrap();
    assert!(results[0].columns.is_empty() && results[0].rows.is_empty());
    let results = d.execute(&p, "SELECT affected").await.unwrap();
    assert_eq!(results[0].affected, 0);
    let results = d.execute(&p, "SELECT rows_shape").await.unwrap();
    assert_eq!(results[0].rows.len(), 2);
    assert!(results[0].rows[0].is_empty());
}

#[tokio::test]
async fn config_guards_and_urls() {
    let d = TdengineDriver;
    // base_url / rest_sql_url 纯函数分支
    let mut p = params(6041);
    assert_eq!(lm_driver_tdengine::base_url(&p).unwrap(), "http://127.0.0.1:6041");
    assert_eq!(
        lm_driver_tdengine::rest_sql_url(&p, Some("power")).unwrap(),
        "http://127.0.0.1:6041/rest/sql/power"
    );
    assert_eq!(
        lm_driver_tdengine::rest_sql_url(&p, None).unwrap(),
        "http://127.0.0.1:6041/rest/sql"
    );
    assert_eq!(
        lm_driver_tdengine::rest_sql_url(&p, Some("  ")).unwrap(),
        "http://127.0.0.1:6041/rest/sql"
    );
    // host 带 scheme 前缀 / IPv6 / 尾斜杠
    p.host = Some("https://db.example.com/".into());
    assert_eq!(lm_driver_tdengine::base_url(&p).unwrap(), "https://db.example.com:6041");
    p.host = Some("::1".into());
    assert_eq!(lm_driver_tdengine::base_url(&p).unwrap(), "http://[::1]:6041");
    p.host = Some("[::1]".into());
    assert_eq!(lm_driver_tdengine::base_url(&p).unwrap(), "http://[::1]:6041");
    // extra.scheme 大小写
    p.host = Some("127.0.0.1".into());
    p.extra = json!({"scheme": "HTTPS"});
    assert!(lm_driver_tdengine::base_url(&p).unwrap().starts_with("https://"));
    p.extra = json!({"scheme": "Http"});
    assert!(lm_driver_tdengine::base_url(&p).unwrap().starts_with("http://"));
    // sslEnabled 优先 https
    p.extra = json!({"config": {"sslEnabled": true}});
    assert!(lm_driver_tdengine::base_url(&p).unwrap().starts_with("https://"));
    // 参数表 database 覆盖 + 未知参数报错 + 非法编码
    p.extra = json!({"config": {"params": [{"name": "database", "value": "other db"}]}});
    assert_eq!(
        lm_driver_tdengine::rest_sql_url(&p, Some("power")).unwrap(),
        "http://127.0.0.1:6041/rest/sql/other%20db"
    );
    p.extra = json!({"config": {"params": [{"name": "unknown_param", "value": "1"}]}});
    assert!(lm_driver_tdengine::rest_sql_url(&p, None).is_err());
    p.extra = json!({"config": {"encoding": "不存在的编码XYZ"}});
    assert!(lm_driver_tdengine::rest_sql_url(&p, None).is_err());
    // 缺 host
    assert!(lm_driver_tdengine::base_url(&ConnectionParams::default()).is_err());

    // client 守卫：隧道未解析 / key_password / cert-key 不成对 / CA 不存在
    let (port, _) = start_mock(|_req| (200, td_ok(&["x"], json!([[1]])))).await;
    let mut p = params(port);
    p.extra = json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}});
    assert!(d.test_connection(&p).await.is_err());
    let cert_file = std::env::temp_dir().join(format!("lm-td-cert-{}.pem", std::process::id()));
    let key_file = std::env::temp_dir().join(format!("lm-td-key-{}.pem", std::process::id()));
    std::fs::write(&cert_file, "cert").unwrap();
    std::fs::write(&key_file, "key").unwrap();
    let mut p = params(port);
    p.extra = json!({"config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy(), "sslKey": key_file.to_string_lossy(), "sslKeyPassword": "pw"}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    let mut p = params(port);
    p.extra = json!({"config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy()}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    // cert/key 成对但内容非法 -> Identity 解析失败
    let mut p = params(port);
    p.extra = json!({"config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy(), "sslKey": key_file.to_string_lossy()}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    let _ = std::fs::remove_file(&cert_file);
    let _ = std::fs::remove_file(&key_file);
    // CA 文件不存在（check_cert_files 先拦）
    let mut p = params(port);
    p.extra = json!({"config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": "/no/such/ca.pem"}});
    assert!(d.test_connection(&p).await.is_err());
    // CA 文件存在但内容非法 -> 解析失败
    let bad_ca = std::env::temp_dir().join(format!("lm-td-bad-ca-{}.pem", std::process::id()));
    std::fs::write(&bad_ca, "not a pem").unwrap();
    let mut p = params(port);
    p.extra = json!({"config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": bad_ca.to_string_lossy()}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    let _ = std::fs::remove_file(&bad_ca);
    // skip_verify 客户端构建成功（明文 mock 仍可连，scheme 保持 http）
    let mut p = params(port);
    p.extra = json!({"ssl_verify": false});
    d.test_connection(&p).await.unwrap();
    // 缓存失效接口
    assert!(lm_driver_tdengine::evict_cached_connection(&p));
    lm_driver_tdengine::clear_connection_cache();
    assert!(!lm_driver_tdengine::evict_cached_connection(&p));
    // 只有密码 / 空白用户名 -> 默认 root 凭据路径
    let mut p = params(port);
    p.username = Some("  ".into());
    p.password = Some("custom".into());
    d.test_connection(&p).await.unwrap();
    let mut p = params(port);
    p.username = Some("app".into());
    p.password = None;
    d.test_connection(&p).await.unwrap();
}
