//! ClickHouse HTTP 路径补充覆盖：list_*、execute_limited(JSONEachRow)、
//! 会话、cancel、协议选择与 auto 回退、URL/参数表、压缩与错误分支。

use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_clickhouse::{ClickhouseDriver, Protocol};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
struct Recorded {
    path: String,
    authorization: Option<String>,
    accept_encoding: Option<String>,
    body: String,
}

async fn start_mock<F>(handler: F) -> (u16, Arc<Mutex<Vec<Recorded>>>)
where
    F: Fn(&Recorded) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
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
                    let mut accept_encoding = None;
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
                                "accept-encoding" => {
                                    accept_encoding = Some(v.trim().to_string())
                                }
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
                        accept_encoding,
                        body: String::from_utf8_lossy(&body).into_owned(),
                    };
                    recorded.lock().unwrap().push(req.clone());
                    let (status, headers, resp_body) = handler(&req);
                    let mut resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: keep-alive\r\n",
                        resp_body.len()
                    );
                    for (k, v) in headers {
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    resp.push_str("\r\n");
                    resp.push_str(&resp_body);
                    if write_half.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, recorded)
}

fn ch_json(meta: &[&str], data: serde_json::Value) -> String {
    let meta: Vec<_> = meta
        .iter()
        .map(|name| json!({"name": name, "type": "String"}))
        .collect();
    json!({"meta": meta, "data": data, "rows": data.as_array().map(|a| a.len()).unwrap_or(0)})
        .to_string()
}

fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("default".into()),
        password: Some("pw123".into()),
        database: Some("app".into()),
        extra: json!({"protocol": "http"}),
        ..Default::default()
    }
}

fn handler(req: &Recorded) -> (u16, Vec<(String, String)>, String) {
    let sql = req.body.as_str();
    if req.path.contains("JSONEachRow") {
        if sql.contains("bad_json") {
            return (200, vec![], "not json\n".into());
        }
        if sql.contains("empty_result") {
            return (200, vec![], "\n\n".into());
        }
        if sql.contains("server_error") {
            return (500, vec![], "Code: 81. DB::Exception: boom".into());
        }
        // nums：5 行，中间夹空行
        let mut body = String::new();
        for n in 1..=5 {
            body.push_str(&format!("{{\"n\":{n},\"label\":\"r{n}\"}}\n"));
            if n == 2 {
                body.push('\n');
            }
        }
        return (200, vec![], body);
    }
    if sql.contains("system.databases") {
        (
            200,
            vec![],
            ch_json(&["name"], json!([{"name": "app"}, {"name": "empty_db"}, {"name": null}])),
        )
    } else if sql.starts_with("SELECT name, engine FROM system.tables") {
        (
            200,
            vec![],
            ch_json(
                &["name", "engine"],
                json!([
                    {"name": "users", "engine": "MergeTree"},
                    {"name": "v_users", "engine": "MaterializedView"},
                    {"name": "no_cols", "engine": "Memory"},
                    {"name": null, "engine": "Memory"}
                ]),
            ),
        )
    } else if sql.contains("GROUP BY table") {
        (
            200,
            vec![],
            ch_json(
                &["table", "count()"],
                json!([
                    {"table": "users", "count()": "3"},
                    {"table": "v_users", "count()": 2}
                ]),
            ),
        )
    } else if sql.starts_with("SELECT name FROM system.columns") {
        (
            200,
            vec![],
            ch_json(&["name"], json!([{"name": "id"}, {"name": "txt"}, {"name": "big"}])),
        )
    } else if sql.contains("count() AS c") {
        (200, vec![], ch_json(&["c"], json!([{"c": "2"}])))
    } else if sql.starts_with("SELECT * FROM") {
        (
            200,
            vec![],
            ch_json(
                &["id", "txt"],
                json!([{"id": "1", "txt": "hello"}, {"id": "2"}]),
            ),
        )
    } else if sql.starts_with("INSERT") {
        let summary = if sql.contains("num_summary") {
            "{\"written_rows\":4}"
        } else if sql.contains("bad_summary") {
            "not json"
        } else {
            "{\"written_rows\":\"3\"}"
        };
        (
            200,
            vec![("X-ClickHouse-Summary".into(), summary.into())],
            String::new(),
        )
    } else if sql.starts_with("DELETE") || sql.starts_with("ALTER") {
        (200, vec![], String::new())
    } else if sql.contains("empty_body") {
        (200, vec![], String::new())
    } else if sql.contains("no_meta") {
        (200, vec![], json!({"data": [{"x": 1}]}).to_string())
    } else if sql.starts_with("EXISTS") {
        (200, vec![], ch_json(&["result"], json!([{"result": 1}])))
    } else {
        (200, vec![], ch_json(&["1"], json!([{"1": 1}])))
    }
}

#[tokio::test]
async fn list_limited_session_cancel() {
    let (port, recorded) = start_mock(handler).await;
    let p = params(port);
    let d = ClickhouseDriver;

    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["app", "empty_db"]
    );
    assert!(dbs.iter().all(|n| n.kind == "database" && n.has_children && n.children.is_empty()));

    let tables = d.list_tables(&p, Some("app"), None).await.unwrap();
    assert_eq!(tables.len(), 3);
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].kind, "table");
    assert_eq!(tables[0].column_count, Some(3));
    assert_eq!(tables[1].kind, "view");
    assert_eq!(tables[1].column_count, Some(2));
    assert_eq!(tables[2].column_count, Some(0));
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    assert!(matches!(
        d.list_tables(&p, Some("bad;db"), None).await,
        Err(DbError::Query(_))
    ));
    let cols = d.list_columns(&p, Some("app"), None, "users").await.unwrap();
    assert_eq!(
        cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt", "big"]
    );
    assert!(matches!(
        d.list_columns(&p, None, None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    // table_page：行缺列补 NULL
    let page = d.table_page(&p, None, "users", 1, 50).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.rows[1], vec![json!("2"), serde_json::Value::Null]);

    // execute：summary 数字/坏值/缺失、空 body、no_meta、EXISTS
    let r = d.execute(&p, "INSERT INTO users num_summary VALUES (1)").await.unwrap();
    assert_eq!(r[0].affected, 4);
    let r = d.execute(&p, "INSERT INTO users bad_summary VALUES (1)").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = d.execute(&p, "DELETE FROM users WHERE id = 1").await.unwrap();
    assert_eq!(r[0].affected, 0);
    let r = d.execute(&p, "SELECT empty_body").await.unwrap();
    assert!(r[0].columns.is_empty() && r[0].rows.is_empty());
    let r = d.execute(&p, "SELECT no_meta").await.unwrap();
    assert!(r[0].columns.is_empty());
    let r = d.execute(&p, "EXISTS TABLE users").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!(1));
    assert!(matches!(d.execute(&p, " ; ").await, Err(DbError::Query(_))));
    let mut readonly = p.clone();
    readonly.extra = json!({"protocol": "http", "config": {"readonly": true}});
    assert!(d.execute(&readonly, "INSERT INTO users VALUES (1)").await.is_err());

    // execute_limited JSONEachRow
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    let mut cols = limited[0].columns.clone();
    cols.sort();
    assert_eq!(cols, ["label", "n"]);
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    let limited = d.execute_limited(&p, "SELECT empty_result", 2).await.unwrap();
    assert!(limited[0].rows.is_empty() && limited[0].columns.is_empty());
    assert!(matches!(
        d.execute_limited(&p, "SELECT bad_json", 2).await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(
        d.execute_limited(&p, "SELECT server_error", 2).await,
        Err(DbError::Query(_))
    ));
    let limited = d
        .execute_limited(&p, "INSERT INTO users VALUES (1); SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 3);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));

    // 会话：BEGIN 先 SET 实验事务、USE、COMMIT/ROLLBACK、ping、close
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "clickhouse");
    assert_eq!(session.state().database.as_deref(), Some("app"));
    session.execute("BEGIN TRANSACTION").await.unwrap();
    assert!(session.state().in_transaction);
    session.execute("INSERT INTO users VALUES (9)").await.unwrap();
    session.execute("COMMIT").await.unwrap();
    assert!(!session.state().in_transaction);
    session.execute("USE analytics").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("analytics"));
    session.execute("BEGIN TRANSACTION").await.unwrap();
    session.ping().await.unwrap();
    let server_id = session.server_id().unwrap();
    assert!(server_id.contains("lmdesk-"), "{server_id}");
    session.close().await.unwrap(); // 事务中 close 自动 ROLLBACK
    assert!(!session.state().connected);
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    drop(session);
    {
        let reqs = recorded.lock().unwrap().clone();
        assert!(
            reqs.iter().any(|r| r.body == "SET allow_experimental_transactions = 1"),
            "{reqs:?}"
        );
        assert!(reqs.iter().any(|r| r.path.contains("session_id=lmdesk-")), "{reqs:?}");
        assert!(reqs.iter().any(|r| r.path.contains("query_id=lmdesk-")), "{reqs:?}");
        assert!(reqs.iter().any(|r| r.body == "ROLLBACK"), "{reqs:?}");
    }

    // cancel：合法 query_id / 非法字符 / 空
    assert!(d.cancel_server_query(&p, "lmdesk-1-2").await.unwrap());
    assert!(matches!(
        d.cancel_server_query(&p, "bad;id").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(d.cancel_server_query(&p, "  ").await, Err(DbError::Query(_))));
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|r| r.body == "KILL QUERY WHERE query_id = 'lmdesk-1-2'"),
        "{reqs:?}"
    );
}

#[tokio::test]
async fn protocol_url_and_config_branches() {
    let d = ClickhouseDriver;
    // protocol_of 全部分支
    for (extra, want) in [
        (json!({"protocol": "native"}), Protocol::Native),
        (json!({"protocol": "tcp"}), Protocol::Native),
        (json!({"protocol": "原生"}), Protocol::Native),
        (json!({"protocol": "原生协议"}), Protocol::Native),
        (json!({"protocol": "http"}), Protocol::Http),
        (json!({"protocol": "https"}), Protocol::Http),
        (json!({"protocol": "HTTP"}), Protocol::Http),
        (json!({"protocol": "auto"}), Protocol::Auto),
        (json!({"protocol": "bogus"}), Protocol::Auto),
        (json!({"config": {"protocol": "native"}}), Protocol::Native),
        (json!({"native": true}), Protocol::Native),
        (json!({"native": false}), Protocol::Http),
        (json!({}), Protocol::Auto),
    ] {
        let mut p = params(8123);
        p.extra = extra;
        assert_eq!(lm_driver_clickhouse::protocol_of(&p), want, "{p:?}");
    }

    // base_url / query_url
    let mut p = params(8123);
    p.extra = json!({});
    assert_eq!(lm_driver_clickhouse::base_url(&p).unwrap(), "http://127.0.0.1:8123");
    assert_eq!(
        lm_driver_clickhouse::query_url(&p, true).unwrap(),
        "http://127.0.0.1:8123/?database=app&default_format=JSON"
    );
    assert_eq!(
        lm_driver_clickhouse::query_url(&p, false).unwrap(),
        "http://127.0.0.1:8123/?database=app"
    );
    p.database = None;
    assert_eq!(
        lm_driver_clickhouse::query_url(&p, false).unwrap(),
        "http://127.0.0.1:8123/"
    );
    // 参数表设置下发 + 保留名/非法名/非法编码
    p.extra = json!({"config": {"params": [{"name": "max_execution_time", "value": "60"}]}});
    assert!(lm_driver_clickhouse::query_url(&p, true)
        .unwrap()
        .contains("max_execution_time=60"));
    for bad in ["database", "default_format", "user", "password", "query", "bad-name", "1abc"] {
        p.extra = json!({"config": {"params": [{"name": bad, "value": "1"}]}});
        assert!(
            matches!(lm_driver_clickhouse::query_url(&p, true), Err(DbError::Connection(_))),
            "{bad}"
        );
    }
    p.extra = json!({"config": {"encoding": "不存在的编码XYZ"}});
    assert!(lm_driver_clickhouse::query_url(&p, true).is_err());
    // host scheme / IPv6 / sslEnabled
    p.extra = json!({});
    p.host = Some("https://db.example.com/".into());
    assert_eq!(lm_driver_clickhouse::base_url(&p).unwrap(), "https://db.example.com:8123");
    p.host = Some("::1".into());
    assert_eq!(lm_driver_clickhouse::base_url(&p).unwrap(), "http://[::1]:8123");
    p.host = Some("127.0.0.1".into());
    p.extra = json!({"config": {"sslEnabled": true}});
    assert!(lm_driver_clickhouse::base_url(&p).unwrap().starts_with("https://"));
    assert!(lm_driver_clickhouse::base_url(&ConnectionParams::default()).is_err());

    // HTTP 压缩 opt-in：请求头 + enable_http_compression
    let (port, recorded) = start_mock(handler).await;
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "compression": "gzip"});
    d.test_connection(&p).await.unwrap();
    {
        let reqs = recorded.lock().unwrap().clone();
        assert!(reqs.iter().any(|r| r.path.contains("enable_http_compression=1")), "{reqs:?}");
        assert!(
            reqs.iter().any(|r| r.accept_encoding.as_deref() == Some("gzip")),
            "{reqs:?}"
        );
    }
    // 不支持的压缩值不下发
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "compression": "brotli"});
    d.test_connection(&p).await.unwrap();

    // client 守卫：隧道未解析 / key_password / cert-key 不成对 / CA 非法
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}});
    assert!(d.test_connection(&p).await.is_err());
    let cert_file = std::env::temp_dir().join(format!("lm-ch-cert-{}.pem", std::process::id()));
    let key_file = std::env::temp_dir().join(format!("lm-ch-key-{}.pem", std::process::id()));
    std::fs::write(&cert_file, "cert").unwrap();
    std::fs::write(&key_file, "key").unwrap();
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy(), "sslKey": key_file.to_string_lossy(), "sslKeyPassword": "pw"}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy()}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": cert_file.to_string_lossy()}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    let _ = std::fs::remove_file(&cert_file);
    let _ = std::fs::remove_file(&key_file);
    // skip_verify 构建成功
    let mut p = params(port);
    p.extra = json!({"protocol": "http", "ssl_verify": false});
    d.test_connection(&p).await.unwrap();
    assert!(lm_driver_clickhouse::evict_cached_connection(&p));
    lm_driver_clickhouse::clear_connection_cache();
    assert!(!lm_driver_clickhouse::evict_cached_connection(&p));

    // 原生参数守卫（显式 native，不真连）：参数名非法 / key_password / 压缩非法
    let mut p = params(port);
    p.extra = json!({"protocol": "native", "config": {"params": [{"name": "bad-name", "value": "1"}]}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Connection(_))));
    let mut p = params(port);
    p.extra = json!({"protocol": "native", "compression": "brotli"});
    assert!(d.test_connection(&p).await.is_err());
    let cert_file = std::env::temp_dir().join(format!("lm-ch-cert2-{}.pem", std::process::id()));
    let key_file = std::env::temp_dir().join(format!("lm-ch-key2-{}.pem", std::process::id()));
    std::fs::write(&cert_file, "cert").unwrap();
    std::fs::write(&key_file, "key").unwrap();
    let mut p = params(port);
    p.extra = json!({"protocol": "native", "config": {"sslEnabled": true, "sslCert": cert_file.to_string_lossy(), "sslKey": key_file.to_string_lossy(), "sslKeyPassword": "pw"}});
    assert!(matches!(d.test_connection(&p).await, Err(DbError::Unsupported(_))));
    let _ = std::fs::remove_file(&cert_file);
    let _ = std::fs::remove_file(&key_file);
}

#[tokio::test]
async fn auto_native_failure_falls_back_to_http() {
    // auto + 9000 端口无原生服务 -> 回退 extra.http_port 的 HTTP mock
    let (port, _recorded) = start_mock(handler).await;
    let mut p = params(9000);
    p.extra = json!({"http_port": port});
    ClickhouseDriver.test_connection(&p).await.unwrap();
    // 显式 native 不回退
    let mut p = params(9000);
    p.extra = json!({"protocol": "native", "http_port": port});
    assert!(ClickhouseDriver.test_connection(&p).await.is_err());
}
