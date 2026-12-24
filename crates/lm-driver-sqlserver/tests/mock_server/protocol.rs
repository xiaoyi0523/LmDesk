use super::*;

// ---------------------------------------------------------------------------
// TDS 协议
// ---------------------------------------------------------------------------

pub(super) fn packet(ty: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![ty, 1u8]; // type, EndOfMessage
    out.extend_from_slice(&((payload.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // spid
    out.push(1); // packet id
    out.push(0); // window
    out.extend_from_slice(payload);
    out
}

pub(super) fn b_varchar(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = vec![units.len() as u8];
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}
pub(super) fn us_varchar(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = (units.len() as u16).to_le_bytes().to_vec();
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub(super) fn done_token(status: u16, rows: u64) -> Vec<u8> {
    let mut out = vec![0xfdu8];
    out.extend_from_slice(&status.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // cur_cmd
    out.extend_from_slice(&rows.to_le_bytes());
    out
}

pub(super) fn error_token(code: u32, message: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&code.to_le_bytes());
    body.push(1); // state
    body.push(16); // class
    body.extend_from_slice(&us_varchar(message));
    body.extend_from_slice(&b_varchar("mock"));
    body.extend_from_slice(&b_varchar(""));
    body.extend_from_slice(&1u32.to_le_bytes()); // line
    let mut out = vec![0xaau8];
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub(super) fn login_ack_token() -> Vec<u8> {
    let mut body = Vec::new();
    body.push(1u8); // interface
    body.extend_from_slice(&0x74000004u32.to_be_bytes()); // TDS version
    body.extend_from_slice(&b_varchar("Microsoft SQL Server"));
    body.extend_from_slice(&0x10000000u32.to_le_bytes()); // prog version
    let mut out = vec![0xadu8];
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub(super) fn env_change_db_token() -> Vec<u8> {
    let mut body = vec![1u8]; // Database
    body.extend_from_slice(&b_varchar("app"));
    body.extend_from_slice(&b_varchar("master"));
    let mut out = vec![0xe3u8];
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub(super) fn col_metadata_token(cols: &[Col]) -> Vec<u8> {
    let mut out = vec![0x81u8];
    out.extend_from_slice(&(cols.len() as u16).to_le_bytes());
    for col in cols {
        out.extend_from_slice(&0u32.to_le_bytes()); // user type
        out.extend_from_slice(&0x0001u16.to_le_bytes()); // flags: nullable
        out.extend_from_slice(&col.type_info);
        if col.table_parts {
            out.push(1); // num of parts
            out.extend_from_slice(&us_varchar("users"));
        }
        out.extend_from_slice(&b_varchar(&col.name));
    }
    out
}

pub(super) fn row_token(cols: &[Col], row: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut out = vec![0xd1u8];
    for (col, cell) in cols.iter().zip(row.iter()) {
        match cell {
            Some(bytes) => out.extend_from_slice(bytes),
            None => out.extend_from_slice(&col.null_bytes),
        }
    }
    out
}

pub(super) fn prelogin_response() -> Vec<u8> {
    // options: version(6) encryption(1)=Off(0) instopt(1) threadid(4) mars(1)
    let fields: [(u8, Vec<u8>); 5] = [
        (0, {
            let mut v = 0x10000000u32.to_be_bytes().to_vec();
            v.extend_from_slice(&0u16.to_be_bytes());
            v
        }),
        (1, vec![0u8]), // ENCRYPT_OFF
        (2, vec![0u8]),
        (3, 0u32.to_be_bytes().to_vec()),
        (4, vec![0u8]),
    ];
    let mut out = Vec::new();
    let mut offset = (fields.len() * 5 + 1) as u16;
    for (token, data) in &fields {
        out.push(*token);
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        offset += data.len() as u16;
    }
    out.push(0xff);
    for (_, data) in &fields {
        out.extend_from_slice(data);
    }
    packet(4, &out)
}

pub(super) fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

pub(super) fn parse_batch(payload: &[u8]) -> String {
    if payload.len() < 4 {
        return String::new();
    }
    let all_headers_len = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    decode_utf16(&payload[all_headers_len.min(payload.len())..])
}

pub(super) fn parse_rpc(payload: &[u8]) -> String {
    // ALL_HEADERS + proc_id(u32) + flags(u16) + params(name, flags, typeinfo+value)
    if payload.len() < 4 {
        return String::new();
    }
    let mut pos = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    pos += 4 + 2; // proc id + flags
    while pos < payload.len() {
        let name_len = payload[pos] as usize;
        pos += 1;
        let name = decode_utf16(&payload[pos..pos + name_len * 2]);
        pos += name_len * 2 + 1; // name + status flags
        if pos >= payload.len() {
            break;
        }
        let ty = payload[pos];
        pos += 1;
        match ty {
            0xe7 | 0xef | 0xa7 | 0xaf => {
                // maxlen u16 + collation 5 + value len u16 + data
                pos += 2 + 5;
                let vlen = u16::from_le_bytes(payload[pos..pos + 2].try_into().unwrap()) as usize;
                pos += 2;
                let value = decode_utf16(&payload[pos..pos + vlen]);
                pos += vlen;
                if name == "stmt" {
                    return value;
                }
            }
            0xa5 | 0xad => {
                pos += 2;
                let vlen = u16::from_le_bytes(payload[pos..pos + 2].try_into().unwrap()) as usize;
                pos += 2 + vlen;
            }
            0x26 | 0x68 | 0x6d | 0x24 | 0x6e | 0x6f => {
                pos += 1; // type len
                let vlen = payload[pos] as usize;
                pos += 1 + vlen;
            }
            0x38 => pos += 4,
            0x34 => pos += 2,
            0x7f => pos += 8,
            0x30 | 0x32 => pos += 1,
            _ => break,
        }
    }
    String::new()
}

pub(super) async fn handle_conn(mut stream: TcpStream, mode: Mode, recorded: Arc<Mutex<Vec<String>>>) {
    let mut in_tx = false;
    loop {
        // 读一个完整消息（可能多包）
        let mut ty = 0u8;
        let mut payload = Vec::new();
        loop {
            let mut header = [0u8; 8];
            if stream.read_exact(&mut header).await.is_err() {
                return;
            }
            ty = header[0];
            let status = header[1];
            let len = u16::from_be_bytes([header[2], header[3]]) as usize;
            if !(8..=65535).contains(&len) {
                return;
            }
            let mut body = vec![0u8; len - 8];
            if stream.read_exact(&mut body).await.is_err() {
                return;
            }
            payload.extend_from_slice(&body);
            if status & 1 == 1 {
                break;
            }
        }
        match ty {
            18 => {
                // Prelogin
                if stream.write_all(&prelogin_response()).await.is_err() {
                    return;
                }
            }
            16 => {
                // Login7：扫描 UTF-16 用户名
                let text = decode_utf16(&payload);
                recorded.lock().unwrap().push("LOGIN".into());
                if text.contains("baduser") {
                    let mut out = error_token(18456, "Login failed for user 'baduser'.");
                    out.extend_from_slice(&done_token(0x0102, 0));
                    let _ = stream.write_all(&packet(4, &out)).await;
                    return;
                }
                let mut out = env_change_db_token();
                out.extend_from_slice(&login_ack_token());
                out.extend_from_slice(&done_token(0, 0));
                if stream.write_all(&packet(4, &out)).await.is_err() {
                    return;
                }
            }
            1 | 3 => {
                let sql = if ty == 1 { parse_batch(&payload) } else { parse_rpc(&payload) };
                recorded.lock().unwrap().push(sql.clone());
                let upper = sql.trim_start().to_ascii_uppercase();
                let resp = respond(&sql, mode, in_tx);
                if upper.starts_with("BEGIN") {
                    in_tx = true;
                } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
                    in_tx = false;
                }
                let mut out = Vec::new();
                match &resp {
                    Resp::Rows { cols, rows } => {
                        out.extend_from_slice(&col_metadata_token(cols));
                        for row in rows {
                            out.extend_from_slice(&row_token(cols, row));
                        }
                        out.extend_from_slice(&done_token(0x0010, rows.len() as u64));
                    }
                    Resp::Ok(affected) => {
                        if ty == 3 {
                            // RPC: DONEINPROC(affected) + RETURNSTATUS + DONEPROC(final)
                            let mut done_in_proc = vec![0xffu8];
                            done_in_proc.extend_from_slice(&0x0010u16.to_le_bytes());
                            done_in_proc.extend_from_slice(&0u16.to_le_bytes());
                            done_in_proc.extend_from_slice(&affected.to_le_bytes());
                            out.extend_from_slice(&done_in_proc);
                            out.push(0x79);
                            out.extend_from_slice(&0u32.to_le_bytes());
                            let mut done_proc = vec![0xfeu8];
                            done_proc.extend_from_slice(&0u16.to_le_bytes());
                            done_proc.extend_from_slice(&0u16.to_le_bytes());
                            done_proc.extend_from_slice(&0u64.to_le_bytes());
                            out.extend_from_slice(&done_proc);
                        } else {
                            out.extend_from_slice(&done_token(0x0010, *affected));
                        }
                    }
                    Resp::Err(code, message) => {
                        out.extend_from_slice(&error_token(*code, message));
                        out.extend_from_slice(&done_token(0x0102, 0));
                    }
                }
                if stream.write_all(&packet(4, &out)).await.is_err() {
                    return;
                }
            }
            _ => return,
        }
    }
}

pub(super) async fn start_mock(mode: Mode) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded2 = recorded.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let recorded = recorded2.clone();
            tokio::spawn(handle_conn(stream, mode, recorded));
        }
    });
    (port, recorded)
}

pub(super) fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(format!("lm-mock-mssql-{port}")),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("sa".into()),
        password: Some("secret".into()),
        database: Some("app".into()),
        extra: json!({"encrypt": "off"}),
        ..Default::default()
    }
}
