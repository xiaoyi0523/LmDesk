use super::*;

// ---------------------------------------------------------------------------
// 协议
// ---------------------------------------------------------------------------

pub(super) struct Conn {
    pub(super) stream: TcpStream,
    pub(super) statements: HashMap<String, (String, Vec<u32>)>,
    pub(super) portals: HashMap<String, (String, Vec<Option<String>>)>,
    pub(super) in_tx: bool,
    pub(super) skip_until_sync: bool,
    pub(super) recorded: Arc<Mutex<Vec<String>>>,
}

pub(super) fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

pub(super) fn cstr(s: &str) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.push(0);
    out
}

impl Conn {
    pub(super) async fn send(&mut self, bytes: &[u8]) {
        let _ = self.stream.write_all(bytes).await;
    }

    pub(super) async fn send_ready(&mut self) {
        let status = if self.in_tx { b'T' } else { b'I' };
        self.send(&msg(b'Z', &[status])).await;
    }

    pub(super) async fn send_error(&mut self, sqlstate: &str, message: &str) {
        let mut body = Vec::new();
        for (field, value) in [(b'S', "ERROR"), (b'V', "ERROR"), (b'C', sqlstate), (b'M', message)] {
            body.push(field);
            body.extend_from_slice(&cstr(value));
        }
        body.push(0);
        self.send(&msg(b'E', &body)).await;
    }

    pub(super) fn row_description(&self, cols: &[Col]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&(cols.len() as u16).to_be_bytes());
        for col in cols {
            body.extend_from_slice(&cstr(&col.name));
            body.extend_from_slice(&0u32.to_be_bytes()); // table oid
            body.extend_from_slice(&0u16.to_be_bytes()); // attr num
            body.extend_from_slice(&col.oid.to_be_bytes());
            body.extend_from_slice(&(-1i16).to_be_bytes()); // typlen
            body.extend_from_slice(&(-1i32).to_be_bytes()); // typmod
            body.extend_from_slice(&0u16.to_be_bytes()); // format text (describe)
        }
        msg(b'T', &body)
    }

    pub(super) fn data_row(&self, cols: &[Col], row: &[Option<Val>], binary: bool) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&(cols.len() as u16).to_be_bytes());
        for (col, cell) in cols.iter().zip(row.iter()) {
            match cell {
                None => body.extend_from_slice(&(-1i32).to_be_bytes()),
                Some(val) => {
                    let bytes = if binary {
                        encode_binary(val, col.oid)
                    } else {
                        encode_text(val, col.oid)
                    };
                    body.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                    body.extend_from_slice(&bytes);
                }
            }
        }
        msg(b'D', &body)
    }

    pub(super) fn command_complete(&self, resp: &Resp, sql: &str) -> Vec<u8> {
        let upper = sql.trim_start().to_ascii_uppercase();
        let tag = match resp {
            Resp::Rows { rows, .. } => format!("SELECT {}", rows.len()),
            Resp::Ok(affected, kind) => match *kind {
                "INSERT" => format!("INSERT 0 {affected}"),
                "UPDATE" => format!("UPDATE {affected}"),
                "DELETE" => format!("DELETE {affected}"),
                _ => {
                    if upper.starts_with("BEGIN") {
                        "BEGIN".to_string()
                    } else if upper.starts_with("COMMIT") {
                        "COMMIT".to_string()
                    } else if upper.starts_with("ROLLBACK") {
                        "ROLLBACK".to_string()
                    } else if upper.starts_with("CREATE") {
                        "CREATE TABLE".to_string()
                    } else if upper.starts_with("DROP") {
                        "DROP TABLE".to_string()
                    } else {
                        "OK".to_string()
                    }
                }
            },
            Resp::Err(..) => "OK".to_string(),
        };
        msg(b'C', &cstr(&tag))
    }

    pub(super) fn track_tx(&mut self, sql: &str) {
        let upper = sql.trim_start().to_ascii_uppercase();
        if upper.starts_with("BEGIN") {
            self.in_tx = true;
        } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
            self.in_tx = false;
        }
    }
}

pub(super) fn read_cstr(buf: &[u8], pos: &mut usize) -> String {
    let start = *pos;
    while *pos < buf.len() && buf[*pos] != 0 {
        *pos += 1;
    }
    let s = String::from_utf8_lossy(&buf[start..*pos]).into_owned();
    *pos += 1; // nul
    s
}

pub(super) fn decode_bind_params(body: &[u8], pos: &mut usize, param_oids: &[u32]) -> Vec<Option<String>> {
    // param format codes
    let n_formats = u16::from_be_bytes(body[*pos..*pos + 2].try_into().unwrap_or([0; 2])) as usize;
    *pos += 2;
    let mut formats = Vec::new();
    for _ in 0..n_formats {
        formats.push(u16::from_be_bytes(body[*pos..*pos + 2].try_into().unwrap_or([0; 2])));
        *pos += 2;
    }
    let n_params = u16::from_be_bytes(body[*pos..*pos + 2].try_into().unwrap_or([0; 2])) as usize;
    *pos += 2;
    let mut out = Vec::new();
    for idx in 0..n_params {
        let len = i32::from_be_bytes(body[*pos..*pos + 4].try_into().unwrap_or([0; 4]));
        *pos += 4;
        if len < 0 {
            out.push(None);
            continue;
        }
        let bytes = body[*pos..*pos + len as usize].to_vec();
        *pos += len as usize;
        let format = if formats.len() == 1 {
            formats[0]
        } else {
            formats.get(idx).copied().unwrap_or(0)
        };
        let oid = param_oids.get(idx).copied().unwrap_or(OID_TEXT);
        let value = if format == 1 {
            match oid {
                OID_INT2 => i16::from_be_bytes(bytes[..2].try_into().unwrap_or([0; 2])).to_string(),
                OID_INT4 => i32::from_be_bytes(bytes[..4].try_into().unwrap_or([0; 4])).to_string(),
                OID_INT8 => i64::from_be_bytes(bytes[..8].try_into().unwrap_or([0; 8])).to_string(),
                OID_BOOL => if bytes.first() == Some(&1) { "true".into() } else { "false".into() },
                _ => String::from_utf8_lossy(&bytes).into_owned(),
            }
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        out.push(Some(value));
    }
    out
}

pub(super) async fn handle_conn(mut stream: TcpStream, recorded: Arc<Mutex<Vec<String>>>) {
    // 启动阶段：SSLRequest / GSSENCRequest -> 'N'，然后 StartupMessage
    let startup_params: HashMap<String, String>;
    loop {
        let mut len_buf = [0u8; 4];
        if stream.read_exact(&mut len_buf).await.is_err() {
            return;
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        if !(8..=10240).contains(&len) {
            return;
        }
        let mut body = vec![0u8; len - 4];
        if stream.read_exact(&mut body).await.is_err() {
            return;
        }
        let code = u32::from_be_bytes(body[..4].try_into().unwrap());
        if code == 80877103 || code == 80877104 {
            if stream.write_all(b"N").await.is_err() {
                return;
            }
            continue;
        }
        // StartupMessage: protocol + key\0value\0... \0
        let mut params = HashMap::new();
        let mut pos = 4usize;
        loop {
            let key = read_cstr(&body, &mut pos);
            if key.is_empty() {
                break;
            }
            let value = read_cstr(&body, &mut pos);
            params.insert(key, value);
        }
        startup_params = params;
        break;
    }
    recorded
        .lock()
        .unwrap()
        .push(format!("STARTUP {startup_params:?}"));
    let mut conn = Conn {
        stream,
        statements: HashMap::new(),
        portals: HashMap::new(),
        in_tx: false,
        skip_until_sync: false,
        recorded,
    };
    if startup_params.get("user").map(|s| s.as_str()) == Some("baduser") {
        let mut body = Vec::new();
        for (field, value) in [
            (b'S', "FATAL"),
            (b'V', "FATAL"),
            (b'C', "28P01"),
            (b'M', "password authentication failed for user \"baduser\""),
        ] {
            body.push(field);
            body.extend_from_slice(&cstr(value));
        }
        body.push(0);
        conn.send(&msg(b'E', &body)).await;
        return;
    }
    // AuthenticationOk + ParameterStatus + BackendKeyData + ReadyForQuery
    let mut out = Vec::new();
    out.extend_from_slice(&msg(b'R', &0u32.to_be_bytes()));
    for (k, v) in [
        ("server_version", "16.0"),
        ("server_encoding", "UTF8"),
        ("client_encoding", "UTF8"),
        ("standard_conforming_strings", "on"),
        ("DateStyle", "ISO, MDY"),
        ("TimeZone", "UTC"),
        ("integer_datetimes", "on"),
        ("default_transaction_read_only", "off"),
        ("in_hot_standby", "off"),
        ("session_authorization", "app"),
    ] {
        let mut body = cstr(k);
        body.extend_from_slice(&cstr(v));
        out.extend_from_slice(&msg(b'S', &body));
    }
    let mut key = Vec::new();
    key.extend_from_slice(&4242u32.to_be_bytes());
    key.extend_from_slice(&987654u32.to_be_bytes());
    out.extend_from_slice(&msg(b'K', &key));
    conn.send(&out).await;
    conn.send_ready().await;

    loop {
        let mut header = [0u8; 5];
        if conn.stream.read_exact(&mut header).await.is_err() {
            return;
        }
        let kind = header[0];
        let len = u32::from_be_bytes(header[1..5].try_into().unwrap()) as usize;
        if !(4..=16 * 1024 * 1024).contains(&len) {
            return;
        }
        let mut body = vec![0u8; len - 4];
        if conn.stream.read_exact(&mut body).await.is_err() {
            return;
        }
        if conn.skip_until_sync && kind != b'S' && kind != b'X' {
            continue;
        }
        match kind {
            b'X' => return,
            b'S' => {
                conn.skip_until_sync = false;
                conn.send_ready().await;
            }
            b'H' => {}
            b'Q' => {
                // 简单查询（文本格式）
                let mut pos = 0;
                let sql = read_cstr(&body, &mut pos);
                conn.recorded.lock().unwrap().push(sql.clone());
                match respond(&sql, &[]) {
                    Resp::Err(state, message) => {
                        conn.send_error(&state, &message).await;
                    }
                    resp => {
                        if let Resp::Rows { cols, rows } = &resp {
                            let mut out = conn.row_description(cols);
                            for row in rows {
                                out.extend_from_slice(&conn.data_row(cols, row, false));
                            }
                            conn.send(&out).await;
                        }
                        let complete = conn.command_complete(&resp, &sql);
                        conn.send(&complete).await;
                        conn.track_tx(&sql);
                    }
                }
                conn.send_ready().await;
            }
            b'P' => {
                let mut pos = 0;
                let name = read_cstr(&body, &mut pos);
                let sql = read_cstr(&body, &mut pos);
                let n_types =
                    u16::from_be_bytes(body[pos..pos + 2].try_into().unwrap_or([0; 2])) as usize;
                pos += 2;
                let mut oids = Vec::new();
                for _ in 0..n_types {
                    oids.push(u32::from_be_bytes(
                        body[pos..pos + 4].try_into().unwrap_or([0; 4]),
                    ));
                    pos += 4;
                }
                conn.recorded.lock().unwrap().push(format!("PARSE {sql}"));
                if let Resp::Err(state, message) = respond(&sql, &[]) {
                    conn.send_error(&state, &message).await;
                    conn.skip_until_sync = true;
                } else {
                    conn.statements.insert(name, (sql, oids));
                    conn.send(&msg(b'1', &[])).await; // ParseComplete
                }
            }
            b'D' => {
                let what = body[0];
                let mut pos = 1;
                let name = read_cstr(&body, &mut pos);
                let sql = if what == b'S' {
                    conn.statements.get(&name).map(|(s, _)| s.clone())
                } else {
                    conn.portals.get(&name).map(|(s, _)| s.clone())
                };
                let Some(sql) = sql else {
                    conn.send_error("26000", "prepared statement does not exist").await;
                    conn.skip_until_sync = true;
                    continue;
                };
                if what == b'S' {
                    // ParameterDescription
                    let (_, oids) = conn.statements.get(&name).cloned().unwrap_or_default();
                    let n_params = count_params(&sql).max(oids.len());
                    let mut out_body = Vec::new();
                    out_body.extend_from_slice(&(n_params as u16).to_be_bytes());
                    for idx in 0..n_params {
                        let oid = oids.get(idx).copied().filter(|o| *o != 0).unwrap_or(OID_TEXT);
                        out_body.extend_from_slice(&oid.to_be_bytes());
                    }
                    conn.send(&msg(b't', &out_body)).await;
                }
                match respond(&sql, &[]) {
                    Resp::Rows { cols, .. } => {
                        let desc = conn.row_description(&cols);
                        conn.send(&desc).await;
                    }
                    _ => conn.send(&msg(b'n', &[])).await, // NoData
                }
            }
            b'B' => {
                let mut pos = 0;
                let portal = read_cstr(&body, &mut pos);
                let statement = read_cstr(&body, &mut pos);
                let Some((sql, oids)) = conn.statements.get(&statement).cloned() else {
                    conn.send_error("26000", "prepared statement does not exist").await;
                    conn.skip_until_sync = true;
                    continue;
                };
                let params = decode_bind_params(&body, &mut pos, &oids);
                conn.portals.insert(portal, (sql, params));
                conn.send(&msg(b'2', &[])).await; // BindComplete
            }
            b'E' => {
                let mut pos = 0;
                let portal = read_cstr(&body, &mut pos);
                let Some((sql, params)) = conn.portals.get(&portal).cloned() else {
                    conn.send_error("34000", "portal does not exist").await;
                    conn.skip_until_sync = true;
                    continue;
                };
                conn.recorded
                    .lock()
                    .unwrap()
                    .push(format!("EXECUTE {sql} {params:?}"));
                match respond(&sql, &params) {
                    Resp::Err(state, message) => {
                        conn.send_error(&state, &message).await;
                        conn.skip_until_sync = true;
                    }
                    resp => {
                        if let Resp::Rows { cols, rows } = &resp {
                            let mut out = Vec::new();
                            for row in rows {
                                out.extend_from_slice(&conn.data_row(cols, row, true));
                            }
                            conn.send(&out).await;
                        }
                        let complete = conn.command_complete(&resp, &sql);
                        conn.send(&complete).await;
                        conn.track_tx(&sql);
                    }
                }
            }
            b'C' => {
                let what = body[0];
                let mut pos = 1;
                let name = read_cstr(&body, &mut pos);
                if what == b'S' {
                    conn.statements.remove(&name);
                } else {
                    conn.portals.remove(&name);
                }
                conn.send(&msg(b'3', &[])).await; // CloseComplete
            }
            _ => {}
        }
    }
}

pub(super) fn count_params(sql: &str) -> usize {
    // $1..$n 最大下标
    let bytes = sql.as_bytes();
    let mut max = 0usize;
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'$' {
            let mut end = idx + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > idx + 1 {
                if let Ok(n) = sql[idx + 1..end].parse::<usize>() {
                    max = max.max(n);
                }
            }
            idx = end;
        } else {
            idx += 1;
        }
    }
    max
}

pub(super) async fn start_mock() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded2 = recorded.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let recorded = recorded2.clone();
            tokio::spawn(handle_conn(stream, recorded));
        }
    });
    (port, recorded)
}

pub(super) fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(format!("lm-mock-pg-{port}")),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("app".into()),
        password: Some("secret".into()),
        database: Some("app".into()),
        ..Default::default()
    }
}
