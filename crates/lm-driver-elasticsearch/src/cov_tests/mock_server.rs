use super::*;

// ---------------------------------------------------------------------------
// HTTP mock 服务器
// ---------------------------------------------------------------------------

pub(super) const TOTAL_DOCS: u64 = 12_000;

#[derive(Default)]
pub(super) struct MockCfg {
    pub(super) non_es: bool,
    pub(super) opaque_id: Mutex<Option<String>>,
    pub(super) task_polls: Mutex<u32>,
    pub(super) requests: Mutex<Vec<String>>,
}

pub(super) struct MockServer {
    pub(super) port: u16,
    pub(super) cfg: Arc<MockCfg>,
}

pub(super) fn search_response(offset: u64, size: u64, with_sort: bool, pit_id: Option<&str>) -> Json {
    let end = (offset + size).min(TOTAL_DOCS);
    let hits: Vec<Json> = (offset..end)
        .map(|i| {
            let mut hit = json!({
                "_index": "logs",
                "_id": format!("doc{i}"),
                "_source": {"n": i, "title": format!("title{i}")},
            });
            if with_sort {
                hit["sort"] = json!([i]);
            }
            hit
        })
        .collect();
    let mut resp = json!({
        "took": 1,
        "hits": {
            "total": {"value": TOTAL_DOCS, "relation": "eq"},
            "hits": hits,
        }
    });
    if let Some(id) = pit_id {
        resp["pit_id"] = json!(id);
    }
    resp
}

pub(super) fn err_json(ty: &str, reason: &str) -> String {
    json!({"error": {"type": ty, "reason": reason}, "status": 400}).to_string()
}

/// 返回 (status, content_type, body)
pub(super) fn dispatch(
    cfg: &MockCfg,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, &'static str, String) {
    let (path_only, _query) = path.split_once('?').unwrap_or((path, ""));
    cfg.requests
        .lock()
        .unwrap()
        .push(format!("{method} {path}"));
    let json_body: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    match (method, path_only) {
        ("GET", "/") => {
            if cfg.non_es {
                (200, "application/json", json!({"hello": "world"}).to_string())
            } else {
                (
                    200,
                    "application/json",
                    json!({
                        "name": "mock-node",
                        "cluster_name": "mock-cluster",
                        "version": {"number": "8.11.0"},
                        "tagline": "You Know, for Search",
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "/_cat/indices") => (
            200,
            "application/json",
            json!([
                {"index": "logs"},
                {"index": "users"},
                {"index": ".system"},
            ])
            .to_string(),
        ),
        ("GET", "/_mapping") => (
            200,
            "application/json",
            json!({
                "logs": {"mappings": {"properties": {
                    "title": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                    "n": {"type": "long"},
                    "user": {"properties": {"name": {"type": "text"}}}
                }}},
                "users": {"mappings": {"properties": {"name": {"type": "keyword"}}}}
            })
            .to_string(),
        ),
        ("POST", "/_search") => {
            // PIT 内搜索
            let pit_id = json_body
                .get("pit")
                .and_then(|p| p.get("id"))
                .and_then(Json::as_str)
                .unwrap_or_default();
            if pit_id == "expired-pit" {
                return (
                    404,
                    "application/json",
                    err_json("search_context_missing_exception", "pit expired"),
                );
            }
            let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
            let offset = if let Some(after) = json_body.get("search_after") {
                after
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Json::as_u64)
                    .map(|v| v + 1)
                    .unwrap_or(0)
            } else {
                json_body.get("from").and_then(Json::as_u64).unwrap_or(0)
            };
            let with_sort = pit_id != "nosort-pit";
            (
                200,
                "application/json",
                search_response(offset, size, with_sort, Some(pit_id)).to_string(),
            )
        }
        ("POST", "/_sql") => {
            let query = json_body
                .get("query")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if query.contains("errmarker") {
                return (400, "application/json", err_json("parsing_exception", "bad sql"));
            }
            (
                200,
                "application/json",
                json!({
                    "columns": [{"name": "n", "type": "long"}, {"name": "title", "type": "text"}],
                    "rows": [[1, "a"], [2, "b"], [3, "c"], [4, "d"], [5, "e"]],
                })
                .to_string(),
            )
        }
        ("POST", "/_bulk") => (
            200,
            "application/json",
            json!({
                "took": 1, "errors": true,
                "items": [
                    {"index": {"_index": "logs", "_id": "1", "status": 201}},
                    {"index": {"_index": "logs", "_id": "2", "status": 409,
                               "error": {"type": "version_conflict", "reason": "dup"}}}
                ]
            })
            .to_string(),
        ),
        ("POST", "/_msearch") => (
            200,
            "application/json",
            json!({"responses": [{"hits": {"total": {"value": 0}, "hits": []}}]}).to_string(),
        ),
        ("POST", "/_reindex") => {
            let dest = json_body
                .pointer("/dest/index")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if path.contains("wait_for_completion=false") {
                return match dest {
                    "notask" => (200, "application/json", json!({}).to_string()),
                    "dstfail" => (
                        200,
                        "application/json",
                        json!({"task": "node1:fail"}).to_string(),
                    ),
                    _ => (
                        200,
                        "application/json",
                        json!({"task": "node1:123"}).to_string(),
                    ),
                };
            }
            match dest {
                "timeout-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": true, "total": 5, "created": 2}).to_string(),
                ),
                "fail-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 5, "created": 4,
                           "failures": [{"cause": {"reason": "boom"}}]})
                    .to_string(),
                ),
                "partial-idx" => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 10, "created": 3, "failures": []})
                        .to_string(),
                ),
                "err-idx" => (
                    500,
                    "application/json",
                    err_json("reindex_error", "reindex blew up"),
                ),
                _ => (
                    200,
                    "application/json",
                    json!({"timed_out": false, "total": 5, "created": 5, "failures": []})
                        .to_string(),
                ),
            }
        }
        ("POST", "/_aliases") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("GET", "/_tasks") => {
            let opaque = cfg.opaque_id.lock().unwrap().clone().unwrap_or_default();
            (
                200,
                "application/json",
                json!({
                    "nodes": {
                        "node1": {
                            "name": "mock-node",
                            "tasks": {
                                "node1:42": {
                                    "node": "node1", "id": 42,
                                    "headers": {"X-Opaque-Id": opaque},
                                },
                                "node1:43": {
                                    "node": "node1", "id": 43,
                                    "headers": {"X-Opaque-Id": "someone-else"},
                                }
                            }
                        }
                    },
                    "extra": [{"node": "node1", "id": 44,
                               "headers": {"X-Opaque-Id": opaque}}],
                })
                .to_string(),
            )
        }
        _ => dispatch_index(cfg, method, path, path_only, body, &json_body),
    }
}

pub(super) fn dispatch_index(
    cfg: &MockCfg,
    method: &str,
    path: &str,
    path_only: &str,
    body: &str,
    json_body: &Json,
) -> (u16, &'static str, String) {
    let segments: Vec<&str> = path_only.trim_start_matches('/').split('/').collect();
    let index = segments.first().copied().unwrap_or_default();
    let action = segments.get(1).copied().unwrap_or_default();
    // _cat/indices[/过滤]：format=json 回 JSON，否则文本表格
    if method == "GET" && path_only.starts_with("/_cat/indices") {
        if path.contains("format=json") {
            return (
                200,
                "application/json",
                json!([
                    {"index": "logs"},
                    {"index": "users"},
                    {"index": ".system"},
                ])
                .to_string(),
            );
        }
        return (
            200,
            "text/plain",
            "health status index\ngreen open logs\nyellow open users\n".to_string(),
        );
    }
    // _tasks/{node:id} 轮询与 _tasks/{node:id}/_cancel
    if index == "_tasks" && segments.len() >= 2 {
        if segments.last() == Some(&"_cancel") {
            return (
                200,
                "application/json",
                json!({"node_failures": []}).to_string(),
            );
        }
        let task_id = segments[1];
        if task_id.ends_with(":fail") {
            return (
                200,
                "application/json",
                json!({"completed": true,
                       "response": {"failures": [{"cause": {"reason": "x"}}]}})
                .to_string(),
            );
        }
        let mut polls = cfg.task_polls.lock().unwrap();
        *polls += 1;
        if *polls < 2 {
            return (
                200,
                "application/json",
                json!({"completed": false}).to_string(),
            );
        }
        return (
            200,
            "application/json",
            json!({"completed": true, "response": {"failures": []}}).to_string(),
        );
    }
    match (method, action) {
        ("GET", "_cat") => (
            200,
            "text/plain",
            "health status index\ngreen open logs\nyellow open users\n".to_string(),
        ),
        ("POST", "_pit") => match index {
            "nopit" | "nopitfail" | "nosortnopit" => (
                404,
                "application/json",
                err_json("illegal_argument_exception", "pit not supported"),
            ),
            "pitnoid" => (200, "application/json", json!({}).to_string()),
            "nosort" => (
                200,
                "application/json",
                json!({"id": "nosort-pit"}).to_string(),
            ),
            _ => (
                200,
                "application/json",
                json!({"id": "pit-1"}).to_string(),
            ),
        },
        ("POST", "_search") => {
            if body.contains("errmarker") {
                return (400, "application/json", err_json("parsing_exception", "bad dsl"));
            }
            match index {
                "erridx" => {
                    return (500, "application/json", err_json("search_error", "boom"));
                }
                "badjson" => return (200, "application/json", "not json at all".to_string()),
                "emptybody" => return (200, "application/json", String::new()),
                "emptyidx" => {
                    return (
                        200,
                        "application/json",
                        json!({"hits": {"total": {"value": 0}, "hits": []}}).to_string(),
                    );
                }
                _ => {}
            }
            let has_sort = json_body.get("sort").is_some();
            if (index == "nopitfail" || index == "nosortnopit") && has_sort {
                if index == "nosortnopit" {
                    // 无 PIT + 无 sort 游标
                    let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
                    let offset = json_body
                        .get("search_after")
                        .and_then(|a| a.as_array())
                        .and_then(|a| a.first())
                        .and_then(Json::as_u64)
                        .map(|v| v + 1)
                        .unwrap_or(0);
                    return (
                        200,
                        "application/json",
                        search_response(offset, size, false, None).to_string(),
                    );
                }
                return (
                    400,
                    "application/json",
                    err_json("illegal_argument_exception", "_shard_doc requires pit"),
                );
            }
            let size = json_body.get("size").and_then(Json::as_u64).unwrap_or(10);
            let offset = if let Some(after) = json_body.get("search_after") {
                after
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Json::as_u64)
                    .map(|v| v + 1)
                    .unwrap_or(0)
            } else {
                json_body.get("from").and_then(Json::as_u64).unwrap_or(0)
            };
            (
                200,
                "application/json",
                search_response(offset, size, true, None).to_string(),
            )
        }
        ("GET", "_mapping") => (
            200,
            "application/json",
            json!({
                index: {"mappings": {"properties": {
                    "title": {"type": "text"},
                    "n": {"type": "long"}
                }}}
            })
            .to_string(),
        ),
        ("GET", "_settings") => {
            if index == "nosettings" {
                (404, "application/json", err_json("index_not_found", "no settings"))
            } else {
                (
                    200,
                    "application/json",
                    json!({
                        index: {"settings": {"index": {
                            "number_of_shards": "1",
                            "number_of_replicas": "0",
                            "uuid": "abc-uuid",
                            "creation_date": "1700000000000"
                        }}}
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "_count") => {
            let count = if index.contains("mismatch") || index == "dstcount" {
                3
            } else {
                5
            };
            (200, "application/json", json!({"count": count}).to_string())
        }
        ("POST", "_doc") => (
            201,
            "application/json",
            json!({"_index": index, "_id": "1", "result": "created"}).to_string(),
        ),
        ("PUT", "_mapping") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("DELETE", "_doc") => (
            200,
            "application/json",
            json!({"result": "deleted"}).to_string(),
        ),
        ("HEAD", "") => match index {
            "taken" | "logs" | "users" => (200, "application/json", String::new()),
            "headerr" => (500, "application/json", String::new()),
            _ => (404, "application/json", String::new()),
        },
        ("PUT", "") => {
            if index == "existing" {
                (
                    400,
                    "application/json",
                    err_json("resource_already_exists_exception", "already exists"),
                )
            } else {
                (
                    200,
                    "application/json",
                    json!({"acknowledged": true, "index": index}).to_string(),
                )
            }
        }
        ("DELETE", "") => (
            200,
            "application/json",
            json!({"acknowledged": true}).to_string(),
        ),
        ("GET", "") => {
            // 索引定义（rename via alias）/ _tasks/{id} / 错误端点
            if index == "_tasks" {
                let task_id = segments.get(1).copied().unwrap_or_default();
                if task_id == "fail" {
                    return (
                        200,
                        "application/json",
                        json!({"completed": true,
                               "response": {"failures": [{"cause": {"reason": "x"}}]}})
                        .to_string(),
                    );
                }
                let mut polls = cfg.task_polls.lock().unwrap();
                *polls += 1;
                if *polls < 2 {
                    return (
                        200,
                        "application/json",
                        json!({"completed": false}).to_string(),
                    );
                }
                return (
                    200,
                    "application/json",
                    json!({"completed": true, "response": {"failures": []}}).to_string(),
                );
            }
            match index {
                "missing-src" => (200, "application/json", json!({}).to_string()),
                "err401" => (
                    401,
                    "application/json",
                    err_json("security_exception", "missing authentication"),
                ),
                "err403" => (
                    403,
                    "application/json",
                    err_json("security_exception", "forbidden"),
                ),
                "err500" => (500, "text/plain", "internal boom".to_string()),
                _ => (
                    200,
                    "application/json",
                    json!({
                        index: {
                            "mappings": {"properties": {"title": {"type": "text"}}},
                            "settings": {"index": {
                                "uuid": "u1", "creation_date": "1",
                                "provided_name": index, "version": {"created": "8110000"},
                                "number_of_shards": "1", "number_of_replicas": "0"
                            }}
                        }
                    })
                    .to_string(),
                ),
            }
        }
        ("POST", "_cancel") => (
            200,
            "application/json",
            json!({"node_failures": []}).to_string(),
        ),
        _ => {
            let _ = path;
            (
                404,
                "application/json",
                err_json("not_found", &format!("no route {method} {path_only}")),
            )
        }
    }
}

pub(super) fn handle_conn(stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    loop {
        let mut request_line = String::new();
        match reader.read_line(&mut request_line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if request_line.trim().is_empty() {
            continue;
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }
        let body_text = String::from_utf8_lossy(&body).into_owned();
        let (status, content_type, resp_body) = dispatch(&cfg, &method, &path, &body_text);
        let reason = match status {
            200 => "OK",
            201 => "Created",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            _ => "Internal Server Error",
        };
        let resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
            resp_body.len(),
            resp_body
        );
        if writer.write_all(resp.as_bytes()).is_err() {
            return;
        }
    }
}

pub(super) fn spawn_mock(non_es: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        non_es,
        ..Default::default()
    });
    let cfg2 = cfg.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(s) => {
                    let cfg = cfg2.clone();
                    std::thread::spawn(move || handle_conn(s, cfg));
                }
                Err(_) => break,
            }
        }
    });
    MockServer { port, cfg }
}

pub(super) fn mock_params(server: &MockServer, asset: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(asset.into()),
        host: Some("127.0.0.1".into()),
        port: Some(server.port),
        ..Default::default()
    }
}
