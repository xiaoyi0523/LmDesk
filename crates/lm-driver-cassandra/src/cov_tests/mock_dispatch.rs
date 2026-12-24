use super::*;

/// 按 CQL 内容分派响应帧体 + opcode。
pub(super) fn dispatch_query(cql: &str, page_size: Option<i32>, paging: Option<i32>) -> (u8, Vec<u8>) {
    use super::ColType::*;
    let upper = cql.to_ascii_uppercase();
    if cql.contains("errmarker") {
        return (0x00, error_body(0x2200, "mock invalid query errmarker"));
    }
    if upper.trim_start().starts_with("USE ") {
        let ks = cql
            .trim()
            .trim_start_matches(|c: char| c.is_alphabetic())
            .trim()
            .trim_matches('"')
            .trim_end_matches(';');
        let mut body = Vec::new();
        body.extend_from_slice(&3i32.to_be_bytes());
        w_string(&mut body, ks);
        return (0x08, body);
    }
    if cql.contains("system.local") && cql.contains("release_version") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("release_version", Simple("varchar"))],
                &[vec![text_cell_bytes("4.1.0")]],
                None,
            ),
        );
    }
    if cql.contains("schema_version") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("schema_version", Simple("uuid"))],
                &[vec![Some(uuid_bytes())]],
                None,
            ),
        );
    }
    if cql.contains("FROM system.local") && cql.contains("rpc_address") {
        let cols: Vec<(&str, ColType)> = vec![
            ("host_id", Simple("uuid")),
            ("rpc_address", Simple("inet")),
            ("data_center", Simple("varchar")),
            ("rack", Simple("varchar")),
            ("tokens", Set(Box::new(Simple("varchar")))),
            ("cluster_name", Simple("varchar")),
        ];
        let row = vec![
            Some(uuid_bytes()),
            Some(vec![127, 0, 0, 1]),
            text_cell_bytes("dc1"),
            text_cell_bytes("rack1"),
            Some(collection_bytes(&[text_cell_bytes("12345")])),
            text_cell_bytes("mock-cluster"),
        ];
        return (0x08, paged("system", "local", &cols, vec![row], page_size, paging));
    }
    if cql.contains("FROM system.peers") {
        let cols: Vec<(&str, ColType)> = vec![
            ("host_id", Simple("uuid")),
            ("rpc_address", Simple("inet")),
            ("data_center", Simple("varchar")),
            ("rack", Simple("varchar")),
            ("tokens", Set(Box::new(Simple("varchar")))),
        ];
        return (0x08, rows_body("system", "peers", &cols, &[], None));
    }
    if cql.contains("host_id") && cql.contains("system.local") {
        return (
            0x08,
            rows_body(
                "system",
                "local",
                &[("host_id", Simple("uuid"))],
                &[vec![Some(uuid_bytes())]],
                None,
            ),
        );
    }
    if cql.contains("system_schema.keyspaces") {
        let rows: Vec<RowData> = ["app_ks", "system", "empty_ks", "zeta_ks"]
            .iter()
            .map(|ks| vec![text_cell_bytes(ks)])
            .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "keyspaces",
                &[("keyspace_name", Simple("varchar"))],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.tables") {
        if cql.contains("comment") && !cql.contains("WHERE") {
            // metadata_tree 全量表（带 comment）
            let rows: Vec<RowData> = [
                ("app_ks", "users", ""),
                ("app_ks", "orders", "订单表"),
                ("zeta_ks", "logs", ""),
                ("system", "local", ""),
            ]
            .iter()
            .map(|(ks, t, c)| vec![text_cell_bytes(ks), text_cell_bytes(t), text_cell_bytes(c)])
            .collect();
            return (
                0x08,
                paged(
                    "system_schema",
                    "tables",
                    &[
                        ("keyspace_name", Simple("varchar")),
                        ("table_name", Simple("varchar")),
                        ("comment", Simple("varchar")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("comment") {
            let rows: Vec<RowData> = if cql.contains("'zeta_ks'") {
                vec![vec![text_cell_bytes("logs"), None]]
            } else if cql.contains("'empty_ks'") {
                vec![]
            } else {
                vec![
                    vec![text_cell_bytes("users"), text_cell_bytes("")],
                    vec![text_cell_bytes("orders"), text_cell_bytes("订单表")],
                ]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "tables",
                    &[
                        ("table_name", Simple("varchar")),
                        ("comment", Simple("varchar")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        let rows: Vec<RowData> = [
            ("app_ks", "users"),
            ("app_ks", "orders"),
            ("zeta_ks", "logs"),
            ("system", "local"),
        ]
        .iter()
        .map(|(ks, t)| vec![text_cell_bytes(ks), text_cell_bytes(t)])
        .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "tables",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("table_name", Simple("varchar")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.views") {
        if cql.contains("WHERE") {
            let rows: Vec<RowData> = if cql.contains("'app_ks'") {
                vec![vec![text_cell_bytes("users_view")]]
            } else {
                vec![]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "views",
                    &[("view_name", Simple("varchar"))],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        let rows: Vec<RowData> = [("app_ks", "users_view"), ("system", "x_view")]
            .iter()
            .map(|(ks, v)| vec![text_cell_bytes(ks), text_cell_bytes(v)])
            .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "views",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("view_name", Simple("varchar")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("system_schema.columns") {
        if cql.contains("keyspace_name = ") {
            // table_page 列查询
            let rows: Vec<RowData> = if cql.contains("'emptytbl'") || cql.contains("'ghost'") {
                vec![]
            } else {
                vec![
                    vec![text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                    vec![text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                    vec![text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                ]
            };
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("table_name=") {
            // list_columns
            let rows: Vec<RowData> = vec![
                vec![text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                vec![text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                vec![text_cell_bytes("note"), text_cell_bytes("static"), int_cell_bytes(-1)],
            ];
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        if cql.contains("WHERE") {
            // list_tables 列聚合
            let rows: Vec<RowData> = vec![
                vec![text_cell_bytes("users"), text_cell_bytes("created"), text_cell_bytes("clustering"), int_cell_bytes(0)],
                vec![text_cell_bytes("users"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("users"), text_cell_bytes("name"), text_cell_bytes("regular"), int_cell_bytes(-1)],
                vec![text_cell_bytes("orders"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
                vec![text_cell_bytes("users_view"), text_cell_bytes("id"), text_cell_bytes("partition_key"), int_cell_bytes(0)],
            ];
            return (
                0x08,
                paged(
                    "system_schema",
                    "columns",
                    &[
                        ("table_name", Simple("varchar")),
                        ("column_name", Simple("varchar")),
                        ("kind", Simple("varchar")),
                        ("position", Simple("int")),
                    ],
                    rows,
                    page_size,
                    paging,
                ),
            );
        }
        // metadata_tree 全量列
        let rows: Vec<RowData> = [
            ("app_ks", "users", "name", "regular", -1),
            ("app_ks", "users", "id", "partition_key", 0),
            ("app_ks", "users", "created", "clustering", 0),
            ("app_ks", "users", "note", "static", -1),
            ("app_ks", "orders", "id", "partition_key", 0),
            ("app_ks", "users_view", "id", "partition_key", 0),
            ("zeta_ks", "logs", "ts", "partition_key", 0),
            ("app_ks", "ghost_table", "x", "regular", -1),
            ("system", "local", "key", "partition_key", 0),
        ]
        .iter()
        .map(|(ks, t, c, kind, pos)| {
            vec![
                text_cell_bytes(ks),
                text_cell_bytes(t),
                text_cell_bytes(c),
                text_cell_bytes(kind),
                int_cell_bytes(*pos),
            ]
        })
        .collect();
        return (
            0x08,
            paged(
                "system_schema",
                "columns",
                &[
                    ("keyspace_name", Simple("varchar")),
                    ("table_name", Simple("varchar")),
                    ("column_name", Simple("varchar")),
                    ("kind", Simple("varchar")),
                    ("position", Simple("int")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("\"users\"") || cql.contains("FROM users") {
        let rows: Vec<RowData> = (1..=5)
            .map(|i| {
                vec![
                    int_cell_bytes(i),
                    text_cell_bytes(&format!("user{i}")),
                    Some(1_700_000_000_000i64.to_be_bytes().to_vec()),
                ]
            })
            .collect();
        return (
            0x08,
            paged(
                "app_ks",
                "users",
                &[
                    ("id", Simple("int")),
                    ("name", Simple("varchar")),
                    ("created", Simple("timestamp")),
                ],
                rows,
                page_size,
                paging,
            ),
        );
    }
    if cql.contains("emptytbl") {
        return (
            0x08,
            rows_body(
                "app_ks",
                "emptytbl",
                &[("id", Simple("int")), ("name", Simple("varchar"))],
                &[],
                None,
            ),
        );
    }
    if cql.contains("alltypes") {
        let (cols, row) = alltypes_row();
        return (0x08, rows_body("app_ks", "alltypes", &cols, &[row], None));
    }
    if cql.contains("manyrows") {
        let rows: Vec<RowData> = (1..=10).map(|i| vec![int_cell_bytes(i)]).collect();
        return (
            0x08,
            paged("app_ks", "manyrows", &[("id", Simple("int"))], rows, page_size, paging),
        );
    }
    if upper.trim_start().starts_with("SELECT") {
        let rows: Vec<RowData> = vec![
            vec![int_cell_bytes(1), text_cell_bytes("one")],
            vec![int_cell_bytes(2), None],
        ];
        return (
            0x08,
            paged(
                "app_ks",
                "t",
                &[("id", Simple("int")), ("name", Simple("varchar"))],
                rows,
                page_size,
                paging,
            ),
        );
    }
    // 写语句 / BATCH / DDL → Void
    (0x08, void_body())
}

pub(super) fn handle_conn(mut stream: TcpStream, cfg: Arc<MockCfg>) {
    let _ = stream.set_nodelay(true);
    loop {
        let mut header = [0u8; 9];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let stream_id = i16::from_be_bytes([header[2], header[3]]);
        let opcode = header[4];
        let len = u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as usize;
        let mut body = vec![0u8; len];
        if len > 0 && stream.read_exact(&mut body).is_err() {
            return;
        }
        let (resp_opcode, resp_body): (u8, Vec<u8>) = match opcode {
            0x05 => {
                // OPTIONS → SUPPORTED multimap
                let mut out = Vec::new();
                out.extend_from_slice(&2u16.to_be_bytes());
                w_string(&mut out, "CQL_VERSION");
                out.extend_from_slice(&1u16.to_be_bytes());
                w_string(&mut out, "3.0.0");
                w_string(&mut out, "COMPRESSION");
                out.extend_from_slice(&0u16.to_be_bytes());
                (0x06, out)
            }
            0x01 => {
                if cfg.auth_required {
                    let mut out = Vec::new();
                    w_string(&mut out, "org.apache.cassandra.auth.PasswordAuthenticator");
                    (0x03, out)
                } else {
                    (0x02, Vec::new())
                }
            }
            0x0f => {
                // AUTH_RESPONSE: bytes \0user\0pass
                let mut r = Reader { buf: &body, pos: 0 };
                let token = r.bytes().unwrap_or_default();
                if token.windows(9).any(|w| w == b"wrongpass") {
                    (0x00, error_body(0x0100, "bad credentials"))
                } else {
                    let mut out = Vec::new();
                    w_bytes(&mut out, Some(&[]));
                    (0x10, out)
                }
            }
            0x0b => (0x02, Vec::new()), // REGISTER → READY
            0x07 => {
                let mut r = Reader { buf: &body, pos: 0 };
                let cql = r.long_string();
                let (page_size, paging) = parse_query_params(&mut r);
                cfg.queries.lock().unwrap().push(cql.clone());
                dispatch_query(&cql, page_size, paging)
            }
            0x09 => {
                // PREPARE → Prepared
                let mut r = Reader { buf: &body, pos: 0 };
                let cql = r.long_string();
                cfg.queries.lock().unwrap().push(format!("PREPARE {cql}"));
                if cql.contains("errmarker") {
                    (0x00, error_body(0x2200, "prepare failed errmarker"))
                } else {
                    let bind_ty = if cql.contains("prep_bigint") {
                        "bigint"
                    } else if cql.contains("prep_bool") {
                        "boolean"
                    } else if cql.contains("prep_double") {
                        "double"
                    } else {
                        "varchar"
                    };
                    let bind_count = cql.matches('?').count().max(1);
                    let mut out = Vec::new();
                    out.extend_from_slice(&4i32.to_be_bytes()); // kind Prepared
                    w_short_bytes(&mut out, b"prep-id-1");
                    // prepared metadata
                    out.extend_from_slice(&0i32.to_be_bytes()); // flags
                    out.extend_from_slice(&(bind_count as i32).to_be_bytes());
                    out.extend_from_slice(&0i32.to_be_bytes()); // pk count
                    for i in 0..bind_count {
                        w_string(&mut out, "app_ks");
                        w_string(&mut out, "t");
                        w_string(&mut out, &format!("bind{i}"));
                        write_col_type(&mut out, &ColType::Simple(bind_ty));
                    }
                    // result metadata: 0 列
                    out.extend_from_slice(&0i32.to_be_bytes());
                    out.extend_from_slice(&0i32.to_be_bytes());
                    (0x08, out)
                }
            }
            0x0a => {
                // EXECUTE
                let mut r = Reader { buf: &body, pos: 0 };
                let _id = r.short_bytes();
                let _ = parse_query_params(&mut r);
                cfg.queries.lock().unwrap().push("EXECUTE".into());
                (0x08, void_body())
            }
            0x0d => {
                cfg.queries.lock().unwrap().push("BATCH".into());
                (0x08, void_body())
            }
            _ => (0x00, error_body(0x000a, "unknown opcode")),
        };
        if stream
            .write_all(&frame(stream_id, resp_opcode, &resp_body))
            .is_err()
        {
            return;
        }
    }
}

pub(super) fn spawn_mock(auth_required: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = Arc::new(MockCfg {
        auth_required,
        queries: Mutex::new(Vec::new()),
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
        database: Some("app_ks".into()),
        ..Default::default()
    }
}
