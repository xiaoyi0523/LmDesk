use super::*;

// ---------------------------------------------------------------------------
// 协议编解码
// ---------------------------------------------------------------------------

pub(super) fn lenenc(out: &mut Vec<u8>, v: u64) {
    if v < 251 {
        out.push(v as u8);
    } else if v < 1 << 16 {
        out.push(0xfc);
        out.extend_from_slice(&(v as u16).to_le_bytes());
    } else if v < 1 << 24 {
        out.push(0xfd);
        out.extend_from_slice(&(v as u32).to_le_bytes()[..3]);
    } else {
        out.push(0xfe);
        out.extend_from_slice(&v.to_le_bytes());
    }
}

pub(super) fn lenenc_bytes(out: &mut Vec<u8>, b: &[u8]) {
    lenenc(out, b.len() as u64);
    out.extend_from_slice(b);
}

pub(super) fn read_lenenc(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let first = *buf.get(*pos)?;
    *pos += 1;
    match first {
        0xfb => None,
        0xfc => {
            let v = u16::from_le_bytes(buf.get(*pos..*pos + 2)?.try_into().ok()?);
            *pos += 2;
            Some(v as u64)
        }
        0xfd => {
            let b = buf.get(*pos..*pos + 3)?;
            *pos += 3;
            Some(b[0] as u64 | (b[1] as u64) << 8 | (b[2] as u64) << 16)
        }
        0xfe => {
            let v = u64::from_le_bytes(buf.get(*pos..*pos + 8)?.try_into().ok()?);
            *pos += 8;
            Some(v)
        }
        v => Some(v as u64),
    }
}

pub(super) struct Conn {
    pub(super) stream: TcpStream,
    pub(super) seq: u8,
    pub(super) stmts: HashMap<u32, (String, usize)>,
    pub(super) next_stmt: u32,
    pub(super) recorded: Arc<Mutex<Vec<String>>>,
}

impl Conn {
    pub(super) async fn read_packet(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut header = [0u8; 4];
        self.stream.read_exact(&mut header).await.ok()?;
        let len = header[0] as usize | (header[1] as usize) << 8 | (header[2] as usize) << 16;
        let mut payload = vec![0u8; len];
        self.stream.read_exact(&mut payload).await.ok()?;
        Some((header[3], payload))
    }

    pub(super) async fn write_packet(&mut self, payload: &[u8]) {
        let mut out = Vec::with_capacity(payload.len() + 4);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes()[..3]);
        out.push(self.seq);
        self.seq = self.seq.wrapping_add(1);
        out.extend_from_slice(payload);
        let _ = self.stream.write_all(&out).await;
    }

    pub(super) async fn write_ok(&mut self, affected: u64) {
        let mut p = vec![0x00];
        lenenc(&mut p, affected);
        lenenc(&mut p, 0); // last insert id
        p.extend_from_slice(&2u16.to_le_bytes()); // SERVER_STATUS_AUTOCOMMIT
        p.extend_from_slice(&0u16.to_le_bytes()); // warnings
        self.write_packet(&p).await;
    }

    pub(super) async fn write_err(&mut self, code: u16, msg: &str) {
        let mut p = vec![0xff];
        p.extend_from_slice(&code.to_le_bytes());
        p.push(b'#');
        p.extend_from_slice(b"HY000");
        p.extend_from_slice(msg.as_bytes());
        self.write_packet(&p).await;
    }

    pub(super) async fn write_eof(&mut self) {
        let mut p = vec![0xfe];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&2u16.to_le_bytes());
        self.write_packet(&p).await;
    }

    pub(super) async fn write_column_def(&mut self, col: &Col) {
        let mut p = Vec::new();
        lenenc_bytes(&mut p, b"def");
        lenenc_bytes(&mut p, b"app");
        lenenc_bytes(&mut p, b"t");
        lenenc_bytes(&mut p, b"t");
        lenenc_bytes(&mut p, col.name.as_bytes());
        lenenc_bytes(&mut p, col.name.as_bytes());
        lenenc(&mut p, 0x0c);
        p.extend_from_slice(&45u16.to_le_bytes()); // utf8mb4_general_ci
        p.extend_from_slice(&col.max_size.to_le_bytes());
        p.push(col.ty);
        p.extend_from_slice(&col.flags.to_le_bytes());
        p.push(0); // decimals
        p.extend_from_slice(&[0, 0]);
        self.write_packet(&p).await;
    }

    pub(super) async fn write_resultset(&mut self, cols: &[Col], rows: &[Vec<Cell>], binary: bool) {
        let mut p = Vec::new();
        lenenc(&mut p, cols.len() as u64);
        self.write_packet(&p).await;
        for col in cols {
            self.write_column_def(col).await;
        }
        self.write_eof().await;
        for row in rows {
            let packet = if binary {
                binary_row(cols, row)
            } else {
                text_row(row)
            };
            self.write_packet(&packet).await;
        }
        self.write_eof().await;
    }

    pub(super) async fn respond_resp(&mut self, resp: Resp, binary: bool) {
        match resp {
            Resp::Rows { cols, rows } => self.write_resultset(&cols, &rows, binary).await,
            Resp::Ok(affected) => self.write_ok(affected).await,
            Resp::Err(code, msg) => self.write_err(code, &msg).await,
        }
    }
}

pub(super) fn text_row(row: &[Cell]) -> Vec<u8> {
    let mut p = Vec::new();
    for cell in row {
        match cell {
            None => p.push(0xfb),
            Some(b) => lenenc_bytes(&mut p, b),
        }
    }
    p
}

pub(super) fn binary_row(cols: &[Col], row: &[Cell]) -> Vec<u8> {
    let mut p = vec![0x00];
    let bitmap_len = (cols.len() + 9) / 8;
    let mut bitmap = vec![0u8; bitmap_len];
    for (i, cell) in row.iter().enumerate() {
        if cell.is_none() {
            let bit = i + 2;
            bitmap[bit / 8] |= 1 << (bit % 8);
        }
    }
    p.extend_from_slice(&bitmap);
    for (col, cell) in cols.iter().zip(row.iter()) {
        if let Some(bytes) = cell {
            write_binary_value(&mut p, col.ty, bytes);
        }
    }
    p
}

pub(super) fn write_binary_value(out: &mut Vec<u8>, ty: u8, text: &[u8]) {
    let s = String::from_utf8_lossy(text);
    match ty {
        T_TINY => out.push(s.parse::<i64>().unwrap_or(0) as u8),
        T_SHORT | T_YEAR => out.extend_from_slice(&(s.parse::<i64>().unwrap_or(0) as u16).to_le_bytes()),
        T_LONG | T_INT24 => {
            out.extend_from_slice(&(s.parse::<i64>().unwrap_or(0) as u32).to_le_bytes())
        }
        T_LONGLONG => {
            let v = s
                .parse::<i64>()
                .map(|v| v as u64)
                .unwrap_or_else(|_| s.parse::<u64>().unwrap_or(0));
            out.extend_from_slice(&v.to_le_bytes());
        }
        T_FLOAT => out.extend_from_slice(&(s.parse::<f32>().unwrap_or(0.0)).to_le_bytes()),
        T_DOUBLE => out.extend_from_slice(&(s.parse::<f64>().unwrap_or(0.0)).to_le_bytes()),
        T_DATE | T_DATETIME | T_TIMESTAMP => {
            // YYYY-MM-DD[ HH:MM:SS[.ffffff]]
            let (date, time) = s.split_once(' ').unwrap_or((&s, ""));
            let mut d = date.split('-');
            let y: u16 = d.next().unwrap_or("0").parse().unwrap_or(0);
            let mo: u8 = d.next().unwrap_or("0").parse().unwrap_or(0);
            let da: u8 = d.next().unwrap_or("0").parse().unwrap_or(0);
            if time.is_empty() {
                out.push(4);
                out.extend_from_slice(&y.to_le_bytes());
                out.push(mo);
                out.push(da);
            } else {
                let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
                let mut t = hms.split(':');
                let h: u8 = t.next().unwrap_or("0").parse().unwrap_or(0);
                let mi: u8 = t.next().unwrap_or("0").parse().unwrap_or(0);
                let se: u8 = t.next().unwrap_or("0").parse().unwrap_or(0);
                if frac.is_empty() {
                    out.push(7);
                    out.extend_from_slice(&y.to_le_bytes());
                    out.extend_from_slice(&[mo, da, h, mi, se]);
                } else {
                    let micros: u32 = format!("{frac:0<6}")[..6].parse().unwrap_or(0);
                    out.push(11);
                    out.extend_from_slice(&y.to_le_bytes());
                    out.extend_from_slice(&[mo, da, h, mi, se]);
                    out.extend_from_slice(&micros.to_le_bytes());
                }
            }
        }
        T_TIME => {
            // [-]HHH:MM:SS[.ffffff]
            let (neg, rest) = match s.strip_prefix('-') {
                Some(r) => (1u8, r),
                None => (0u8, s.as_ref()),
            };
            let (hms, frac) = rest.split_once('.').unwrap_or((rest, ""));
            let mut t = hms.split(':');
            let hours: u32 = t.next().unwrap_or("0").parse().unwrap_or(0);
            let mi: u8 = t.next().unwrap_or("0").parse().unwrap_or(0);
            let se: u8 = t.next().unwrap_or("0").parse().unwrap_or(0);
            if frac.is_empty() {
                out.push(8);
                out.push(neg);
                out.extend_from_slice(&(hours / 24).to_le_bytes());
                out.push((hours % 24) as u8);
                out.push(mi);
                out.push(se);
            } else {
                let micros: u32 = format!("{frac:0<6}")[..6].parse().unwrap_or(0);
                out.push(12);
                out.push(neg);
                out.extend_from_slice(&(hours / 24).to_le_bytes());
                out.push((hours % 24) as u8);
                out.push(mi);
                out.push(se);
                out.extend_from_slice(&micros.to_le_bytes());
            }
        }
        _ => lenenc_bytes(out, text),
    }
}

/// 解码 COM_STMT_EXECUTE 的绑定参数为文本（供 respond 匹配）。
pub(super) fn decode_params(payload: &[u8], num_params: usize) -> Vec<Option<String>> {
    // payload: cmd(1) stmt_id(4) flags(1) iteration(4) [null_bitmap new_bound types values]
    let mut pos = 10usize;
    if num_params == 0 {
        return Vec::new();
    }
    let bitmap_len = (num_params + 7) / 8;
    let bitmap = payload.get(pos..pos + bitmap_len).unwrap_or(&[]).to_vec();
    pos += bitmap_len;
    let new_bound = payload.get(pos).copied().unwrap_or(0);
    pos += 1;
    let mut types = Vec::new();
    if new_bound == 1 {
        for _ in 0..num_params {
            let ty = payload.get(pos).copied().unwrap_or(T_VAR_STRING);
            let unsigned = payload.get(pos + 1).copied().unwrap_or(0) & 0x80 != 0;
            types.push((ty, unsigned));
            pos += 2;
        }
    } else {
        types = vec![(T_VAR_STRING, false); num_params];
    }
    let mut out = Vec::new();
    for (i, (ty, unsigned)) in types.iter().enumerate() {
        if bitmap.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0) {
            out.push(None);
            continue;
        }
        let value = match *ty {
            T_TINY => {
                let v = payload.get(pos).copied().unwrap_or(0);
                pos += 1;
                if *unsigned { (v as u64).to_string() } else { (v as i8 as i64).to_string() }
            }
            T_SHORT | T_YEAR => {
                let v = u16::from_le_bytes(payload[pos..pos + 2].try_into().unwrap_or([0; 2]));
                pos += 2;
                if *unsigned { (v as u64).to_string() } else { (v as i16 as i64).to_string() }
            }
            T_LONG | T_INT24 => {
                let v = u32::from_le_bytes(payload[pos..pos + 4].try_into().unwrap_or([0; 4]));
                pos += 4;
                if *unsigned { (v as u64).to_string() } else { (v as i32 as i64).to_string() }
            }
            T_LONGLONG => {
                let v = u64::from_le_bytes(payload[pos..pos + 8].try_into().unwrap_or([0; 8]));
                pos += 8;
                if *unsigned { v.to_string() } else { (v as i64).to_string() }
            }
            T_FLOAT => {
                let v = f32::from_le_bytes(payload[pos..pos + 4].try_into().unwrap_or([0; 4]));
                pos += 4;
                v.to_string()
            }
            T_DOUBLE => {
                let v = f64::from_le_bytes(payload[pos..pos + 8].try_into().unwrap_or([0; 8]));
                pos += 8;
                v.to_string()
            }
            T_DATE | T_DATETIME | T_TIMESTAMP | T_TIME => {
                let len = payload.get(pos).copied().unwrap_or(0) as usize;
                pos += 1 + len;
                String::new()
            }
            T_NULL => String::new(),
            _ => {
                let len = read_lenenc(payload, &mut pos).unwrap_or(0) as usize;
                let bytes = payload.get(pos..pos + len).unwrap_or(&[]);
                pos += len;
                String::from_utf8_lossy(bytes).into_owned()
            }
        };
        out.push(Some(value));
    }
    out
}

pub(super) fn count_params(sql: &str) -> usize {
    // 足够本测试的 SQL：引号外 ? 计数
    let mut count = 0;
    let mut in_quote = false;
    for ch in sql.chars() {
        match ch {
            '\'' => in_quote = !in_quote,
            '?' if !in_quote => count += 1,
            _ => {}
        }
    }
    count
}

pub(super) async fn handle_conn(stream: TcpStream, recorded: Arc<Mutex<Vec<String>>>) {
    let mut conn = Conn {
        stream,
        seq: 0,
        stmts: HashMap::new(),
        next_stmt: 1,
        recorded,
    };
    // 握手包（seq 0）：不广告 SSL / DEPRECATE_EOF / SESSION_TRACK，
    // sqlx 便走经典 EOF 与明文认证。
    let caps: u32 = 1 | 2 | 4 | 8 | 512 | 8192 | 32768 | 65536 | 131072 | 262144 | 524288 | 2097152;
    let mut hs = vec![10u8];
    hs.extend_from_slice(b"8.0.36-mock\0");
    hs.extend_from_slice(&1234u32.to_le_bytes());
    hs.extend_from_slice(b"12345678");
    hs.push(0);
    hs.extend_from_slice(&(caps as u16).to_le_bytes());
    hs.push(45);
    hs.extend_from_slice(&2u16.to_le_bytes());
    hs.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
    hs.push(21);
    hs.extend_from_slice(&[0u8; 10]);
    hs.extend_from_slice(b"abcdefghijkl\0");
    hs.extend_from_slice(b"mysql_native_password\0");
    conn.write_packet(&hs).await;
    // 握手响应（seq 1）
    let Some((_seq, payload)) = conn.read_packet().await else { return };
    conn.seq = 2;
    let username = parse_username(&payload);
    conn.recorded.lock().unwrap().push(format!("AUTH {username}"));
    if username == "baduser" {
        conn.write_err(1045, "Access denied for user 'baduser'").await;
        return;
    }
    conn.write_ok(0).await;

    loop {
        let Some((seq, payload)) = conn.read_packet().await else { return };
        conn.seq = seq.wrapping_add(1);
        if payload.is_empty() {
            continue;
        }
        match payload[0] {
            0x01 => return, // COM_QUIT
            0x03 => {
                // COM_QUERY 文本协议
                let sql = String::from_utf8_lossy(&payload[1..]).into_owned();
                conn.recorded.lock().unwrap().push(sql.clone());
                let resp = respond(&sql, &[]);
                conn.respond_resp(resp, false).await;
            }
            0x16 => {
                // COM_STMT_PREPARE
                let sql = String::from_utf8_lossy(&payload[1..]).into_owned();
                conn.recorded.lock().unwrap().push(format!("PREPARE {sql}"));
                let num_params = count_params(&sql);
                match respond(&sql, &[]) {
                    Resp::Err(code, msg) => conn.write_err(code, &msg).await,
                    resp => {
                        let cols = match &resp {
                            Resp::Rows { cols, .. } => cols.clone(),
                            _ => Vec::new(),
                        };
                        let id = conn.next_stmt;
                        conn.next_stmt += 1;
                        conn.stmts.insert(id, (sql, num_params));
                        let mut p = vec![0x00];
                        p.extend_from_slice(&id.to_le_bytes());
                        p.extend_from_slice(&(cols.len() as u16).to_le_bytes());
                        p.extend_from_slice(&(num_params as u16).to_le_bytes());
                        p.push(0);
                        p.extend_from_slice(&0u16.to_le_bytes());
                        conn.write_packet(&p).await;
                        if num_params > 0 {
                            for _ in 0..num_params {
                                conn.write_column_def(&col("?", T_VAR_STRING)).await;
                            }
                            conn.write_eof().await;
                        }
                        if !cols.is_empty() {
                            for col in &cols {
                                conn.write_column_def(col).await;
                            }
                            conn.write_eof().await;
                        }
                    }
                }
            }
            0x17 => {
                // COM_STMT_EXECUTE
                let id = u32::from_le_bytes(payload[1..5].try_into().unwrap_or([0; 4]));
                let Some((sql, num_params)) = conn.stmts.get(&id).cloned() else {
                    conn.write_err(1243, "Unknown prepared statement handler").await;
                    continue;
                };
                let params = decode_params(&payload, num_params);
                conn.recorded
                    .lock()
                    .unwrap()
                    .push(format!("EXECUTE {sql} {params:?}"));
                let resp = respond(&sql, &params);
                conn.respond_resp(resp, true).await;
            }
            0x19 => {
                // COM_STMT_CLOSE：无响应
                let id = u32::from_le_bytes(payload[1..5].try_into().unwrap_or([0; 4]));
                conn.stmts.remove(&id);
            }
            0x1a => conn.write_ok(0).await, // COM_STMT_RESET
            0x0e => conn.write_ok(0).await, // COM_PING
            0x02 => conn.write_ok(0).await, // COM_INIT_DB
            _ => conn.write_ok(0).await,
        }
    }
}

pub(super) fn parse_username(payload: &[u8]) -> String {
    // caps(4) max_packet(4) charset(1) reserved(23) username\0 ...
    if payload.len() < 32 {
        return String::new();
    }
    let rest = &payload[32..];
    let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    String::from_utf8_lossy(&rest[..end]).into_owned()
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

pub(super) struct TestConfig;
impl MysqlCompatConfig for TestConfig {
    const NAME: &'static str = "Doris";
    const KIND: &'static str = "doris";
    const SYSTEM_SCHEMAS: &'static str = "('information_schema', 'mysql', '__internal_schema')";
    fn pool_cache() -> &'static lm_db::ConnCache<sqlx::Pool<sqlx::MySql>> {
        static CACHE: std::sync::LazyLock<lm_db::ConnCache<sqlx::Pool<sqlx::MySql>>> =
            std::sync::LazyLock::new(|| lm_db::ConnCache::new(16));
        &CACHE
    }
}

pub(super) fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(format!("lm-mock-compat-{port}")),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("app".into()),
        password: Some("secret".into()),
        database: Some("app".into()),
        ..Default::default()
    }
}
