use super::*;

// ---------------------------------------------------------------------------
// MongoDB OP_MSG mock 服务器
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct MockCfg {
    pub(super) sessions_supported: bool,
    pub(super) commands: Mutex<Vec<String>>,
}

pub(super) struct MockServer {
    pub(super) port: u16,
    pub(super) cfg: Arc<MockCfg>,
}

pub(super) fn bson_bytes(doc: &Document) -> Vec<u8> {
    let mut out = Vec::new();
    doc.to_writer(&mut out).unwrap();
    out
}

pub(super) fn read_bson(buf: &[u8], pos: &mut usize) -> Option<Document> {
    if buf.len() < *pos + 4 {
        return None;
    }
    let len = i32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
    if len < 5 || buf.len() < *pos + len as usize {
        return None;
    }
    let slice = &buf[*pos..*pos + len as usize];
    *pos += len as usize;
    Document::from_reader(&mut &slice[..]).ok()
}

pub(super) fn users_docs() -> Vec<Document> {
    (1..=5)
        .map(|i| {
            doc! {
                "_id": i,
                "name": format!("user{i}"),
                "age": 20 + i,
                "score": 1.5f64,
                "active": i % 2 == 0,
            }
        })
        .collect()
}

pub(super) fn sample_docs() -> Vec<Document> {
    vec![
        doc! {
            "_id": mongodb::bson::oid::ObjectId::new(),
            "name": "alice",
            "age": 30i32,
            "big": 9_000_000_000i64,
            "score": 2.5f64,
            "active": true,
            "created": mongodb::bson::DateTime::now(),
            "tags": ["a", "b"],
            "profile": {"city": "武汉"},
            "misc": Bson::Null,
            "blob": Bson::Binary(mongodb::bson::Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![1, 2] }),
        },
        doc! { "_id": 2, "name": "bob", "age": "thirty" },
    ]
}

pub(super) fn cursor_reply(ns: &str, batch: Vec<Document>, id: i64, first: bool) -> Document {
    let batch_key = if first { "firstBatch" } else { "nextBatch" };
    doc! {
        "cursor": {
            "id": id,
            "ns": ns,
            batch_key: batch.into_iter().map(Bson::Document).collect::<Vec<_>>(),
        },
        "ok": 1.0,
    }
}

pub(super) fn error_reply(code: i32, msg: &str) -> Document {
    doc! { "ok": 0.0, "errmsg": msg, "code": code, "codeName": "MockError" }
}

pub(super) fn dispatch(cfg: &MockCfg, cmd: &Document, sections: &[(String, Vec<Document>)]) -> Document {
    let name = cmd.keys().next().cloned().unwrap_or_default();
    let db = cmd.get_str("$db").unwrap_or("admin").to_string();
    cfg.commands
        .lock()
        .unwrap()
        .push(format!("{db}.{name}"));
    let section_docs = |ident: &str| -> Vec<Document> {
        sections
            .iter()
            .find(|(id, _)| id == ident)
            .map(|(_, docs)| docs.clone())
            .unwrap_or_default()
    };
    match name.as_str() {
        "hello" | "isMaster" | "ismaster" => {
            let mut reply = doc! {
                "isWritablePrimary": true,
                "helloOk": true,
                "maxBsonObjectSize": 16777216i32,
                "maxMessageSizeBytes": 48000000i32,
                "maxWriteBatchSize": 100000i32,
                "localTime": mongodb::bson::DateTime::now(),
                "connectionId": 1i32,
                "minWireVersion": 0i32,
                "maxWireVersion": 21i32,
                "readOnly": false,
                "ok": 1.0,
            };
            if cfg.sessions_supported {
                reply.insert("logicalSessionTimeoutMinutes", 30i32);
            }
            reply
        }
        "ping" | "endSessions" | "killCursors" | "commitTransaction"
        | "abortTransaction" | "dropIndexes" | "collMod" => doc! { "ok": 1.0 },
        "listDatabases" => doc! {
            "databases": [
                {"name": "app", "sizeOnDisk": 1024i64, "empty": false},
                {"name": "admin", "sizeOnDisk": 1024i64, "empty": false},
                {"name": "errdb", "sizeOnDisk": 0i64, "empty": true},
            ],
            "totalSize": 2048i64,
            "ok": 1.0,
        },
        "listCollections" => {
            if db == "errdb" {
                return error_reply(13, "not authorized on errdb");
            }
            let filter_name = cmd
                .get_document("filter")
                .ok()
                .and_then(|f| f.get_str("name").ok())
                .map(str::to_string);
            let batch: Vec<Document> = match filter_name.as_deref() {
                Some("users") => vec![doc! {
                    "name": "users", "type": "collection",
                    "options": {
                        "validator": {"$jsonSchema": {"bsonType": "object"}},
                        "validationLevel": "moderate",
                        "validationAction": "warn",
                    },
                }],
                Some("orders") => vec![doc! { "name": "orders", "type": "collection" }],
                Some(_) => vec![],
                None => vec![
                    doc! { "name": "users", "type": "collection" },
                    doc! { "name": "orders", "type": "collection" },
                    doc! { "name": "view1", "type": "view" },
                ],
            };
            cursor_reply(&format!("{db}.$cmd.listCollections"), batch, 0, true)
        }
        "listIndexes" => {
            let coll = cmd.get_str("listIndexes").unwrap_or_default();
            match coll {
                "missingcoll" => error_reply(26, "ns does not exist"),
                "errcoll" => error_reply(13, "not authorized"),
                "cursorerr" => cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![doc! { "v": 2, "key": {"_id": 1}, "name": "_id_" }],
                    999,
                    true,
                ),
                _ => cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![
                        doc! { "v": 2, "key": {"_id": 1}, "name": "_id_" },
                        doc! {
                            "v": 2, "key": {"name": 1}, "name": "name_1",
                            "unique": true, "sparse": true, "expireAfterSeconds": 3600i64,
                        },
                    ],
                    0,
                    true,
                ),
            }
        }
        "find" => {
            let coll = cmd.get_str("find").unwrap_or_default().to_string();
            let filter = cmd.get_document("filter").cloned().unwrap_or_default();
            if filter.contains_key("__error") {
                return error_reply(2, "bad filter __error");
            }
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let skip = cmd.get_i64("skip").unwrap_or(0).max(0) as usize;
            let limit = cmd.get_i64("limit").unwrap_or(0);
            let all = users_docs();
            if coll == "bigcoll" {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    all[..2].to_vec(),
                    777,
                    true,
                );
            }
            if coll == "cursorerr" {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    all[..1].to_vec(),
                    888,
                    true,
                );
            }
            let sliced: Vec<Document> = all
                .into_iter()
                .skip(skip)
                .take(if limit > 0 {
                    limit as usize
                } else if limit < 0 {
                    1
                } else {
                    usize::MAX
                })
                .collect();
            cursor_reply(&format!("{db}.{coll}"), sliced, 0, true)
        }
        "getMore" => {
            let id = cmd.get_i64("getMore").unwrap_or(0);
            let coll = cmd.get_str("collection").unwrap_or_default();
            match id {
                777 => cursor_reply(
                    &format!("{db}.{coll}"),
                    users_docs()[2..4].to_vec(),
                    0,
                    false,
                ),
                888 => error_reply(13, "cursor died"),
                999 => error_reply(26, "ns does not exist"),
                _ => cursor_reply(&format!("{db}.{coll}"), vec![], 0, false),
            }
        }
        "aggregate" => {
            let coll = cmd.get_str("aggregate").unwrap_or_default().to_string();
            let pipeline: Vec<Document> = cmd
                .get_array("pipeline")
                .map(|arr| {
                    arr.iter()
                        .filter_map(|b| b.as_document().cloned())
                        .collect()
                })
                .unwrap_or_default();
            let has = |key: &str| pipeline.iter().any(|stage| stage.contains_key(key));
            if pipeline
                .iter()
                .any(|s| s.to_string().contains("__error"))
            {
                return error_reply(2, "bad pipeline __error");
            }
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            if has("$sample") {
                return cursor_reply(&format!("{db}.{coll}"), sample_docs(), 0, true);
            }
            if has("$group") || has("$count") {
                return cursor_reply(
                    &format!("{db}.{coll}"),
                    vec![doc! { "_id": 1, "n": 5i64 }],
                    0,
                    true,
                );
            }
            if pipeline.iter().any(|s| s.to_string().contains("__many")) {
                let docs: Vec<Document> = (0..1005).map(|i| doc! { "_id": i }).collect();
                return cursor_reply(&format!("{db}.{coll}"), docs, 0, true);
            }
            cursor_reply(
                &format!("{db}.{coll}"),
                vec![
                    doc! { "_id": "a", "total": 3 },
                    doc! { "_id": "b", "total": 4 },
                ],
                0,
                true,
            )
        }
        "count" => doc! { "n": 5, "ok": 1.0 },
        "distinct" => {
            if cmd.get_str("key").unwrap_or_default() == "__error" {
                error_reply(2, "bad distinct")
            } else {
                doc! { "values": ["a", "b", 1], "ok": 1.0 }
            }
        }
        "insert" => {
            let coll = cmd.get_str("insert").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let docs = section_docs("documents");
            let mut write_errors = Vec::new();
            for (i, d) in docs.iter().enumerate() {
                if d.get_str("_id").unwrap_or_default() == "dup" {
                    write_errors.push(doc! {
                        "index": i as i32, "code": 11000,
                        "errmsg": "E11000 duplicate key",
                    });
                }
            }
            let n = docs.len() - write_errors.len();
            let mut reply = doc! { "n": n as i32, "ok": 1.0 };
            if !write_errors.is_empty() {
                reply.insert(
                    "writeErrors",
                    write_errors.into_iter().map(Bson::Document).collect::<Vec<_>>(),
                );
            }
            reply
        }
        "update" => {
            let coll = cmd.get_str("update").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            let updates = section_docs("updates");
            let upsert = updates
                .first()
                .and_then(|u| u.get_bool("upsert").ok())
                .unwrap_or(false);
            let mut reply = doc! { "n": 2, "nModified": 1, "ok": 1.0 };
            if upsert {
                reply.insert(
                    "upserted",
                    vec![Bson::Document(doc! { "index": 0, "_id": "up1" })],
                );
            }
            reply
        }
        "delete" => {
            let coll = cmd.get_str("delete").unwrap_or_default();
            if coll == "errcoll" {
                return error_reply(13, "not authorized");
            }
            doc! { "n": 2, "ok": 1.0 }
        }
        "create" => {
            if cmd.get_str("create").unwrap_or_default() == "existing" {
                error_reply(48, "collection already exists")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "drop" => {
            if cmd.get_str("drop").unwrap_or_default() == "missingcoll" {
                error_reply(26, "ns not found")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "renameCollection" => {
            if cmd.get_str("to").unwrap_or_default().contains("existing") {
                error_reply(48, "target exists")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "createIndexes" => doc! {
            "createdCollectionAutomatically": false,
            "numIndexesBefore": 1,
            "numIndexesAfter": 2,
            "ok": 1.0,
        },
        "serverStatus" => doc! {
            "host": "mock-host", "version": "7.0.0", "uptime": 123i64, "ok": 1.0,
        },
        "usersInfo" => doc! {
            "users": [{"user": "alice", "db": "admin", "roles": []}],
            "ok": 1.0,
        },
        "collStats" => {
            let coll = cmd.get_str("collStats").unwrap_or_default();
            match coll {
                "view1" => error_reply(166, "view has no collStats"),
                "users" => doc! {
                    "count": 5i64, "size": 100i32, "storageSize": 4096i64,
                    "nindexes": 2i32, "ok": 1.0,
                },
                _ => doc! {
                    "count": 3i64, "size": 50i64, "storageSize": 2048i64,
                    "totalIndexSize": 1024i64, "nindexes": 1i64, "ok": 1.0,
                },
            }
        }
        "currentOp" => {
            let comment = cmd
                .get_str("command.comment")
                .unwrap_or_default()
                .to_string();
            if comment.contains("badreply") {
                doc! { "ok": 1.0 }
            } else if comment.contains("empty") {
                doc! { "inprog": [], "ok": 1.0 }
            } else if comment.contains("killfail") {
                doc! { "inprog": [{"opid": 999}], "ok": 1.0 }
            } else {
                doc! {
                    "inprog": [{"opid": 42}, {"no_opid": true}, {"opid": "str"}],
                    "ok": 1.0,
                }
            }
        }
        "killOp" => {
            if cmd.get_i32("op").unwrap_or(0) == 999 {
                error_reply(2, "killOp failed")
            } else {
                doc! { "ok": 1.0 }
            }
        }
        "explain" => doc! {
            "queryPlanner": {"winningPlan": {"stage": "COLLSCAN"}},
            "ok": 1.0,
        },
        _ => error_reply(59, &format!("no such command: {name}")),
    }
}

pub(super) fn handle_conn(mut stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    let mut next_id = 1000i32;
    loop {
        let mut header = [0u8; 16];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let request_id = i32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let op_code = i32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if len < 16 || len > 48_000_000 {
            return;
        }
        let mut body = vec![0u8; len - 16];
        if !body.is_empty() && stream.read_exact(&mut body).is_err() {
            return;
        }
        next_id += 1;
        let response: Vec<u8> = match op_code {
            2013 => {
                // OP_MSG
                let mut pos = 4usize; // flagBits
                let mut cmd = Document::new();
                let mut sections: Vec<(String, Vec<Document>)> = Vec::new();
                while pos < body.len() {
                    let kind = body[pos];
                    pos += 1;
                    match kind {
                        0 => {
                            if let Some(doc) = read_bson(&body, &mut pos) {
                                cmd = doc;
                            } else {
                                break;
                            }
                        }
                        1 => {
                            if body.len() < pos + 4 {
                                break;
                            }
                            let size = i32::from_le_bytes([
                                body[pos],
                                body[pos + 1],
                                body[pos + 2],
                                body[pos + 3],
                            ]) as usize;
                            let end = (pos + size).min(body.len());
                            let mut p = pos + 4;
                            let mut ident = String::new();
                            while p < end && body[p] != 0 {
                                ident.push(body[p] as char);
                                p += 1;
                            }
                            p += 1;
                            let mut docs = Vec::new();
                            while p < end {
                                match read_bson(&body, &mut p) {
                                    Some(doc) => docs.push(doc),
                                    None => break,
                                }
                            }
                            sections.push((ident, docs));
                            pos = end;
                        }
                        _ => break,
                    }
                }
                let reply = dispatch(&cfg, &cmd, &sections);
                let mut payload = Vec::new();
                payload.extend_from_slice(&0u32.to_le_bytes()); // flagBits
                payload.push(0u8); // section kind 0
                payload.extend_from_slice(&bson_bytes(&reply));
                let mut out = Vec::new();
                out.extend_from_slice(&((16 + payload.len()) as i32).to_le_bytes());
                out.extend_from_slice(&next_id.to_le_bytes());
                out.extend_from_slice(&request_id.to_le_bytes());
                out.extend_from_slice(&2013i32.to_le_bytes());
                out.extend_from_slice(&payload);
                out
            }
            2004 => {
                // OP_QUERY（旧式握手兜底）
                let mut pos = 4usize; // flags
                while pos < body.len() && body[pos] != 0 {
                    pos += 1;
                }
                pos += 1 + 8; // cstring + skip/return
                let cmd = read_bson(&body, &mut pos).unwrap_or_default();
                let reply = dispatch(&cfg, &cmd, &[]);
                let reply_bytes = bson_bytes(&reply);
                let mut payload = Vec::new();
                payload.extend_from_slice(&0i32.to_le_bytes()); // responseFlags
                payload.extend_from_slice(&0i64.to_le_bytes()); // cursorId
                payload.extend_from_slice(&0i32.to_le_bytes()); // startingFrom
                payload.extend_from_slice(&1i32.to_le_bytes()); // numberReturned
                payload.extend_from_slice(&reply_bytes);
                let mut out = Vec::new();
                out.extend_from_slice(&((16 + payload.len()) as i32).to_le_bytes());
                out.extend_from_slice(&next_id.to_le_bytes());
                out.extend_from_slice(&request_id.to_le_bytes());
                out.extend_from_slice(&1i32.to_le_bytes()); // OP_REPLY
                out.extend_from_slice(&payload);
                out
            }
            _ => return,
        };
        if stream.write_all(&response).is_err() {
            return;
        }
    }
}

pub(super) fn spawn_mock(sessions_supported: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        sessions_supported,
        commands: Mutex::new(Vec::new()),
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
        database: Some("app".into()),
        extra: json!({"config": {"directConnection": true}}),
        ..Default::default()
    }
}
