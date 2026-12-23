//! Doris/StarRocks 共享驱动的 MySQL 协议 mock 服务器测试：文本协议
//! raw_sql 全路径（连接、元数据、分页、类型解码、会话与错误路径）。
//! 无真 FE 时以此覆盖；真机语义仍以 live 测试为准。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_mysql_compat::{MysqlCompatConfig, MysqlCompatDriver};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// 列类型码（MYSQL_TYPE_*）
const T_DECIMAL: u8 = 0;
const T_TINY: u8 = 1;
const T_SHORT: u8 = 2;
const T_LONG: u8 = 3;
const T_FLOAT: u8 = 4;
const T_DOUBLE: u8 = 5;
const T_NULL: u8 = 6;
const T_TIMESTAMP: u8 = 7;
const T_LONGLONG: u8 = 8;
const T_INT24: u8 = 9;
const T_DATE: u8 = 10;
const T_TIME: u8 = 11;
const T_DATETIME: u8 = 12;
const T_YEAR: u8 = 13;
const T_VARCHAR: u8 = 15;
const T_BIT: u8 = 16;
const T_JSON: u8 = 245;
const T_NEWDECIMAL: u8 = 246;
const T_ENUM: u8 = 247;
const T_SET: u8 = 248;
const T_TINY_BLOB: u8 = 249;
const T_BLOB: u8 = 252;
const T_VAR_STRING: u8 = 253;
const T_STRING: u8 = 254;
const T_GEOMETRY: u8 = 255;

const F_UNSIGNED: u16 = 32;
const F_BINARY: u16 = 128;

#[derive(Clone)]
struct Col {
    name: String,
    ty: u8,
    flags: u16,
    max_size: u32,
}

fn col(name: &str, ty: u8) -> Col {
    Col { name: name.into(), ty, flags: 0, max_size: 255 }
}
fn colf(name: &str, ty: u8, flags: u16) -> Col {
    Col { name: name.into(), ty, flags, max_size: 255 }
}
fn colb(name: &str) -> Col {
    // TINYINT(1) -> BOOLEAN
    Col { name: name.into(), ty: T_TINY, flags: 0, max_size: 1 }
}

type Cell = Option<Vec<u8>>;
fn c(s: &str) -> Cell {
    Some(s.as_bytes().to_vec())
}
fn cb(b: &[u8]) -> Cell {
    Some(b.to_vec())
}

enum Resp {
    Rows { cols: Vec<Col>, rows: Vec<Vec<Cell>> },
    Ok(u64),
    Err(u16, String),
}

fn rows(cols: Vec<Col>, rows: Vec<Vec<Cell>>) -> Resp {
    Resp::Rows { cols, rows }
}

/// 按 SQL（+ 绑定参数文本）决定响应。prepare 与 execute 共用：
/// prepare 时 params 为空，只取列定义；execute 时按 params 选行。
fn respond(sql: &str, params: &[Option<String>]) -> Resp {
    let upper = sql.trim_start().to_ascii_uppercase();
    let param = |i: usize| params.get(i).cloned().flatten().unwrap_or_default();
    if upper.starts_with("KILL") && sql.contains("9999") {
        return Resp::Err(1094, "Unknown thread id: 9999".into());
    }
    if upper.starts_with("SET ") || upper.starts_with("KILL") {
        return Resp::Ok(0);
    }
    if sql.contains("@@autocommit") {
        return rows(vec![col("@@autocommit", T_LONGLONG)], vec![vec![c("1")]]);
    }
    if sql.contains("DATABASE()") {
        return rows(vec![col("DATABASE()", T_VAR_STRING)], vec![vec![c("app")]]);
    }
    if sql.contains("bad_table") {
        return Resp::Err(1146, "Table 'app.bad_table' doesn't exist".into());
    }
    if upper.starts_with("SELEC ") || upper == "SELEC" {
        return Resp::Err(1064, "You have an error in your SQL syntax".into());
    }
    if sql.contains("CONNECTION_ID()") {
        return rows(vec![colf("CONNECTION_ID()", T_LONGLONG, F_UNSIGNED)], vec![vec![c("4242")]]);
    }
    if sql.contains("information_schema.SCHEMATA") {
        return rows(
            vec![col("SCHEMA_NAME", T_VAR_STRING)],
            vec![vec![c("app")], vec![c("empty_db")]],
        );
    }
    if sql.contains("COUNT(c.COLUMN_NAME)") {
        // list_tables
        return rows(
            vec![
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("COUNT(c.COLUMN_NAME)", T_LONGLONG),
                col("TABLE_COMMENT", T_VAR_STRING),
            ],
            vec![
                vec![c("users"), c("BASE TABLE"), c("3"), c("用户表")],
                vec![c("v_users"), c("VIEW"), c("2"), None],
                vec![c("empty_t"), c("BASE TABLE"), c("2"), c("")],
            ],
        );
    }
    if sql.contains("CAST(t.TABLE_NAME") {
        // compat list_tables：带统计列优先；nostats_db 模拟缺列版本报错走回退
        if sql.contains("TABLE_ROWS") && sql.contains("nostats_db") {
            return Resp::Err(1054, "Unknown column 'TABLE_ROWS'".into());
        }
        if sql.contains("TABLE_ROWS") {
            return rows(
                vec![
                    col("TABLE_NAME", T_VAR_STRING),
                    col("TABLE_TYPE", T_VAR_STRING),
                    col("COUNT(*)", T_LONGLONG),
                    col("TABLE_COMMENT", T_VAR_STRING),
                    col("TABLE_ROWS", T_VAR_STRING),
                    col("DATA_LENGTH", T_VAR_STRING),
                    col("INDEX_LENGTH", T_VAR_STRING),
                    col("AUTO_INCREMENT", T_VAR_STRING),
                    col("ENGINE", T_VAR_STRING),
                    col("TABLE_COLLATION", T_VAR_STRING),
                    col("UPDATE_TIME", T_VAR_STRING),
                    col("CREATE_TIME", T_VAR_STRING),
                ],
                vec![
                    vec![c("users"), c("BASE TABLE"), c("3"), c("用户表"), c("128450"), c("50528256"), c("132120576"), None, c("OLAP"), None, c("2026-12-20 09:12:00"), c("2025-08-14 10:20:00")],
                    vec![c("v_users"), c("VIEW"), c("2"), None, None, None, None, None, None, None, None, None],
                    vec![c("empty_t"), c("BASE TABLE"), c("2"), c(""), c("0"), c("0"), c("0"), None, c("OLAP"), None, None, c("2025-08-14 10:18:00")],
                ],
            );
        }
        return rows(
            vec![
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("COUNT(*)", T_LONGLONG),
            ],
            vec![
                vec![c("users"), c("BASE TABLE"), c("3")],
                vec![c("v_users"), c("VIEW"), c("2")],
                vec![c("empty_t"), c("BASE TABLE"), c("2")],
            ],
        );
    }
    if sql.contains("information_schema.TABLES") {
        // metadata_tree（含统计列；视图全 NULL）
        let row = |schema: &str, name: &str, ty: &str, r: Option<&str>| {
            let mut v = vec![c(schema), c(name), c(ty)];
            match r {
                Some(x) => v.extend([c(x), c("50528256"), c("132120576"), None, c("OLAP"), None, c("2026-12-20 09:12:00"), c("2025-08-14 10:20:00")]),
                None => v.extend([None, None, None, None, None, None, None, None]),
            }
            v
        };
        return rows(
            vec![
                col("TABLE_SCHEMA", T_VAR_STRING),
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("TABLE_ROWS", T_VAR_STRING),
                col("DATA_LENGTH", T_VAR_STRING),
                col("INDEX_LENGTH", T_VAR_STRING),
                col("AUTO_INCREMENT", T_VAR_STRING),
                col("ENGINE", T_VAR_STRING),
                col("TABLE_COLLATION", T_VAR_STRING),
                col("UPDATE_TIME", T_VAR_STRING),
                col("CREATE_TIME", T_VAR_STRING),
            ],
            vec![
                row("app", "users", "BASE TABLE", Some("128450")),
                row("app", "v_users", "VIEW", None),
                row("app", "empty_t", "BASE TABLE", Some("0")),
                row("ghost_db", "orphan", "BASE TABLE", Some("1")),
            ],
        );
    }
    if sql.contains("information_schema.COLUMNS") {
        if sql.contains("CAST(TABLE_SCHEMA") {
            // metadata_tree 三列
            return rows(
                vec![
                    col("TABLE_SCHEMA", T_VAR_STRING),
                    col("TABLE_NAME", T_VAR_STRING),
                    col("COLUMN_NAME", T_VAR_STRING),
                ],
                vec![
                    vec![c("app"), c("users"), c("id")],
                    vec![c("app"), c("users"), c("txt")],
                    vec![c("app"), c("v_users"), c("id")],
                    vec![c("app"), c("empty_t"), c("a")],
                    vec![c("app"), c("empty_t"), c("b")],
                    vec![c("app"), c("no_such"), c("x")],
                ],
            );
        }
        // list_columns / table_page 列名（compat 内联字面量，mysql 绑定参数）
        let table = if param(1).is_empty() {
            sql.split("TABLE_NAME = '")
                .nth(1)
                .and_then(|rest| rest.split('\'').next())
                .unwrap_or_default()
                .to_string()
        } else {
            param(1)
        };
        let cols: Vec<&str> = match table.as_str() {
            "users" => vec!["id", "txt", "big"],
            "empty_t" => vec!["a", "b"],
            "ghost" => vec![],
            _ => vec!["id", "txt"],
        };
        if sql.contains("COLUMN_TYPE") {
            // compat list_columns：列名 + 类型（comment）
            return rows(
                vec![col("COLUMN_NAME", T_VAR_STRING), col("COLUMN_TYPE", T_VAR_STRING)],
                cols.into_iter()
                    .map(|n| vec![c(n), c("bigint")])
                    .collect(),
            );
        }
        return rows(
            vec![col("COLUMN_NAME", T_VAR_STRING)],
            cols.into_iter().map(|n| vec![c(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT COUNT(*) FROM") {
        let total = if sql.contains("empty_t") {
            "0"
        } else if sql.contains("ghost") {
            "1"
        } else {
            "2"
        };
        return rows(vec![col("COUNT(*)", T_LONGLONG)], vec![vec![c(total)]]);
    }
    if sql.contains("all_types") {
        return all_types_rows();
    }
    if upper.starts_with("SELECT * FROM") {
        if sql.contains("ghost") {
            return rows(vec![col("x", T_LONG)], vec![vec![c("9")]]);
        }
        if sql.contains("empty_t") {
            return rows(
                vec![col("a", T_LONG), col("b", T_VAR_STRING)],
                vec![],
            );
        }
        // users 分页：绑定参数或内联 LIMIT/OFFSET 决定切片
        let inline = |marker: &str| -> Option<usize> {
            let start = sql.find(marker)? + marker.len();
            sql[start..]
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        };
        let limit: usize = param(0).parse().ok().or_else(|| inline("LIMIT ")).unwrap_or(50);
        let offset: usize = param(1).parse().ok().or_else(|| inline("OFFSET ")).unwrap_or(0);
        let all = vec![
            vec![c("1"), c("hello"), c("-9000000000")],
            vec![c("2"), c("world"), c("3")],
        ];
        let page: Vec<_> = all.into_iter().skip(offset).take(limit).collect();
        return rows(
            vec![col("id", T_LONG), col("txt", T_VAR_STRING), col("big", T_LONGLONG)],
            page,
        );
    }
    if sql.contains("FROM nums") || sql.contains("nums") && upper.starts_with("SELECT") {
        return rows(
            vec![col("n", T_LONG)],
            (1..=5).map(|n| vec![c(&n.to_string())]).collect(),
        );
    }
    if upper.starts_with("SELECT 1") {
        return rows(vec![col("1", T_LONG)], vec![vec![c("1")]]);
    }
    if upper.starts_with("SELECT") {
        return rows(
            vec![col("id", T_LONG), col("txt", T_VAR_STRING)],
            vec![vec![c("1"), c("hello")], vec![c("2"), c("world")]],
        );
    }
    if upper.starts_with("INSERT") {
        return Resp::Ok(2);
    }
    if upper.starts_with("UPDATE") || upper.starts_with("DELETE") {
        return Resp::Ok(1);
    }
    // CREATE/DROP/BEGIN/COMMIT/ROLLBACK/USE 等
    Resp::Ok(0)
}

fn all_types_rows() -> Resp {
    let cols = vec![
        colb("b"),
        col("tiny", T_TINY),
        colf("utiny", T_TINY, F_UNSIGNED),
        col("small", T_SHORT),
        colf("usmall", T_SHORT, F_UNSIGNED),
        col("i", T_LONG),
        colf("ui", T_LONG, F_UNSIGNED),
        col("med", T_INT24),
        col("big", T_LONGLONG),
        colf("ubig", T_LONGLONG, F_UNSIGNED),
        col("huge", T_LONGLONG),
        colf("uhuge", T_LONGLONG, F_UNSIGNED),
        col("f", T_FLOAT),
        col("d", T_DOUBLE),
        col("nan_d", T_DOUBLE),
        col("decv", T_NEWDECIMAL),
        col("dec_old", T_DECIMAL),
        col("txt", T_VAR_STRING),
        col("ch", T_STRING),
        colf("bin", T_VAR_STRING, F_BINARY),
        col("vc", T_VARCHAR),
        col("js", T_JSON),
        col("dt", T_DATETIME),
        col("ts", T_TIMESTAMP),
        col("dte", T_DATE),
        col("tm", T_TIME),
        col("tm2", T_TIME),
        colf("bl", T_BLOB, F_BINARY),
        colf("bl2", T_BLOB, F_BINARY),
        col("longtxt", T_BLOB),
        colf("tinybl", T_TINY_BLOB, F_BINARY),
        col("yr", T_YEAR),
        col("en", T_ENUM),
        col("st", T_SET),
        col("bitv", T_BIT),
        col("geo", T_GEOMETRY),
        col("nul", T_LONG),
        col("nullty", T_NULL),
    ];
    let row = vec![
        c("1"),
        c("-7"),
        c("250"),
        c("-300"),
        c("60000"),
        c("-70000"),
        c("4000000000"),
        c("8388607"),
        c("-9000000000"),
        c("18000000000000000000"),
        c("9007199254740993"),
        c("9007199254740993"),
        c("1.5"),
        c("-2.25"),
        c("NaN"),
        c("123.45"),
        c("-0.50"),
        c("hello"),
        c("abc"),
        cb(&[0x00, 0xff, 0x10]),
        c("vc-text"),
        c("{\"k\": 1}"),
        c("2026-12-20 10:11:12.123456"),
        c("2026-12-20 10:11:12"),
        c("2026-12-20"),
        c("25:00:00"),
        c("-01:02:03.500000"),
        c("blob-text"),
        cb(&[0x00, 0xff]),
        c("long text"),
        cb(&[0x61, 0x62]),
        c("2026"),
        c("b"),
        c("x,y"),
        cb(&[0x05]),
        cb(&[0xff, 0x00]),
        None,
        None,
    ];
    rows(cols, vec![row])
}

// ---------------------------------------------------------------------------
// 协议编解码
// ---------------------------------------------------------------------------

fn lenenc(out: &mut Vec<u8>, v: u64) {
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

fn lenenc_bytes(out: &mut Vec<u8>, b: &[u8]) {
    lenenc(out, b.len() as u64);
    out.extend_from_slice(b);
}

fn read_lenenc(buf: &[u8], pos: &mut usize) -> Option<u64> {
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

struct Conn {
    stream: TcpStream,
    seq: u8,
    stmts: HashMap<u32, (String, usize)>,
    next_stmt: u32,
    recorded: Arc<Mutex<Vec<String>>>,
}

impl Conn {
    async fn read_packet(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut header = [0u8; 4];
        self.stream.read_exact(&mut header).await.ok()?;
        let len = header[0] as usize | (header[1] as usize) << 8 | (header[2] as usize) << 16;
        let mut payload = vec![0u8; len];
        self.stream.read_exact(&mut payload).await.ok()?;
        Some((header[3], payload))
    }

    async fn write_packet(&mut self, payload: &[u8]) {
        let mut out = Vec::with_capacity(payload.len() + 4);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes()[..3]);
        out.push(self.seq);
        self.seq = self.seq.wrapping_add(1);
        out.extend_from_slice(payload);
        let _ = self.stream.write_all(&out).await;
    }

    async fn write_ok(&mut self, affected: u64) {
        let mut p = vec![0x00];
        lenenc(&mut p, affected);
        lenenc(&mut p, 0); // last insert id
        p.extend_from_slice(&2u16.to_le_bytes()); // SERVER_STATUS_AUTOCOMMIT
        p.extend_from_slice(&0u16.to_le_bytes()); // warnings
        self.write_packet(&p).await;
    }

    async fn write_err(&mut self, code: u16, msg: &str) {
        let mut p = vec![0xff];
        p.extend_from_slice(&code.to_le_bytes());
        p.push(b'#');
        p.extend_from_slice(b"HY000");
        p.extend_from_slice(msg.as_bytes());
        self.write_packet(&p).await;
    }

    async fn write_eof(&mut self) {
        let mut p = vec![0xfe];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&2u16.to_le_bytes());
        self.write_packet(&p).await;
    }

    async fn write_column_def(&mut self, col: &Col) {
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

    async fn write_resultset(&mut self, cols: &[Col], rows: &[Vec<Cell>], binary: bool) {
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

    async fn respond_resp(&mut self, resp: Resp, binary: bool) {
        match resp {
            Resp::Rows { cols, rows } => self.write_resultset(&cols, &rows, binary).await,
            Resp::Ok(affected) => self.write_ok(affected).await,
            Resp::Err(code, msg) => self.write_err(code, &msg).await,
        }
    }
}

fn text_row(row: &[Cell]) -> Vec<u8> {
    let mut p = Vec::new();
    for cell in row {
        match cell {
            None => p.push(0xfb),
            Some(b) => lenenc_bytes(&mut p, b),
        }
    }
    p
}

fn binary_row(cols: &[Col], row: &[Cell]) -> Vec<u8> {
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

fn write_binary_value(out: &mut Vec<u8>, ty: u8, text: &[u8]) {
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
fn decode_params(payload: &[u8], num_params: usize) -> Vec<Option<String>> {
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

fn count_params(sql: &str) -> usize {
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

async fn handle_conn(stream: TcpStream, recorded: Arc<Mutex<Vec<String>>>) {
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

fn parse_username(payload: &[u8]) -> String {
    // caps(4) max_packet(4) charset(1) reserved(23) username\0 ...
    if payload.len() < 32 {
        return String::new();
    }
    let rest = &payload[32..];
    let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    String::from_utf8_lossy(&rest[..end]).into_owned()
}

async fn start_mock() -> (u16, Arc<Mutex<Vec<String>>>) {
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

struct TestConfig;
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

fn params(port: u16) -> ConnectionParams {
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

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock().await;
    let p = params(port);
    let d = MysqlCompatDriver::<TestConfig>::default();
    assert_eq!(d.kind(), "doris");

    d.test_connection(&p).await.unwrap();
    d.test_connection(&p).await.unwrap();

    // 元数据树：库 -> 表/视图 -> 列
    let tree = d.metadata_tree(&p).await.unwrap();
    let app = tree.iter().find(|n| n.name == "app").expect("应含 app 库");
    let users = app.children.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(
        users.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt"]
    );
    let view = app.children.iter().find(|n| n.name == "v_users").unwrap();
    assert_eq!(view.kind, "view");
    assert!(tree.iter().any(|n| n.name == "empty_db" && n.children.is_empty()));

    // 懒加载列表
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["app", "empty_db"]);
    let tables = d.list_tables(&p, Some("app"), None).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(3));
    assert_eq!(tables[1].kind, "view");
    // 表统计：能查的带回（自增/编码查不到如实为空），视图全空
    let st = tables[0].stats.as_ref().expect("users 应有统计");
    assert_eq!(st.table_rows, Some(128450));
    assert_eq!(st.data_length, Some(50528256));
    assert_eq!(st.engine.as_deref(), Some("OLAP"));
    assert_eq!(st.auto_increment, None);
    assert_eq!(st.collation, None);
    assert_eq!(tables[0].comment.as_deref(), Some("用户表"));
    assert_eq!(tables[1].stats, None);
    assert_eq!(users.stats.as_ref().unwrap().table_rows, Some(128450));
    // 缺统计列的版本回退基础查询，表清单不整页失败、统计留空
    let fallback = d.list_tables(&p, Some("nostats_db"), None).await.unwrap();
    assert_eq!(fallback.len(), 3);
    assert!(fallback.iter().all(|t| t.stats.is_none()));
    // database 回退 p.database；无库报错
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_db = p.clone();
    no_db.database = None;
    no_db.asset_id = Some(format!("lm-mock-compat-nodb-{port}"));
    assert!(matches!(d.list_tables(&no_db, None, None).await, Err(DbError::Query(_))));
    assert!(matches!(d.list_columns(&no_db, None, None, "users").await, Err(DbError::Query(_))));
    let cols = d.list_columns(&p, Some("app"), None, "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert_eq!(cols[0].comment.as_deref(), Some("bigint"));
    assert_eq!(d.list_columns(&p, None, None, "users").await.unwrap().len(), 3);

    // 分页：显式 schema / 回退 / 第二页 / 空表 / 列名回退
    let page = d.table_page(&p, Some("app"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());
    let ghost = d.table_page(&p, Some("app"), "ghost", 1, 10).await.unwrap();
    assert_eq!(ghost.columns, ["x"]);
    assert_eq!(ghost.rows[0][0], json!(9));

    // 多语句：写 + 读
    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    let inserted = d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap();
    assert_eq!(inserted[0].affected, 2);

    // 全类型解码（文本协议）
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(-7));
    assert_eq!(row[2], json!(250));
    assert_eq!(row[5], json!(-70000));
    assert_eq!(row[6], json!(4000000000u64));
    assert_eq!(row[8], json!(-9000000000i64));
    assert_eq!(row[9], json!(18000000000000000000u64));
    assert_eq!(row[10], json!(9007199254740993i64));
    assert_eq!(row[11], json!(9007199254740993u64));
    assert_eq!(row[12], json!(1.5));
    assert_eq!(row[13], json!(-2.25));
    assert_eq!(row[14], json!("NaN"));
    assert_eq!(row[15], json!("123.45"));
    assert_eq!(row[16], json!("-0.50"));
    assert_eq!(row[17], json!("hello"));
    assert_eq!(row[19], json!("base64:AP8Q"));
    assert_eq!(row[21], json!({"k": 1}));
    assert!(row[22].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert_eq!(row[24], json!("2026-12-20"));
    assert_eq!(row[25], json!("25:00:00"));
    assert!(row[26].as_str().unwrap().starts_with("-01:02:03"), "{row:?}");
    assert_eq!(row[27], json!("base64:YmxvYi10ZXh0"));
    assert_eq!(row[28], json!("base64:AP8="));
    assert_eq!(row[29], json!("long text"));
    assert_eq!(row[30], json!("ab"));
    assert_eq!(row[31], json!(2026));
    assert_eq!(row[32], json!("b"));
    assert_eq!(row[33], json!("x,y"));
    assert_eq!(row[36], serde_json::Value::Null);
    assert_eq!(row[37], serde_json::Value::Null);

    // 错误路径
    assert!(matches!(d.execute(&p, "SELECT * FROM bad_table").await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

    // 限行：截断与不截断、写语句
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    assert_eq!(limited[0].row_limit, None);
    let limited = d
        .execute_limited(&p, "DELETE FROM users WHERE id = 1; SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 1);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));

    // 固定会话：server_id、事务内多语句、空 SQL
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    let r = session.execute("BEGIN; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    assert_eq!(r.len(), 2);
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(session.state().in_transaction);
    assert_eq!(session.state().database.as_deref(), Some("app"));
    assert_eq!(session.kind(), "doris");
    session.execute("USE analytics").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("analytics"));
    session.ping().await.unwrap();
    session.close().await.unwrap();
    assert!(!session.state().connected);
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    drop(session);

    // 服务端中止：合法 id 与非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "9999").await, Err(DbError::Query(_))));
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    // 缓存失效后重连、清空后重连
    assert!(TestConfig::pool_cache().evict(&p));
    assert!(!TestConfig::pool_cache().evict(&p));
    d.test_connection(&p).await.unwrap();
    TestConfig::pool_cache().clear();
    d.test_connection(&p).await.unwrap();

    // 认证失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-compat-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));

    // 会话变量参数表经 after_connect 真下发（SET SESSION 预处理）
    let mut with_vars = p.clone();
    with_vars.asset_id = Some(format!("lm-mock-compat-vars-{port}"));
    with_vars.extra = json!({"config": {"params": [
        {"name": "sql_mode", "value": "STRICT_ALL_TABLES"},
        {"name": "charset", "value": "utf8mb4"},
        {"name": "collation", "value": "utf8mb4_bin"},
        {"name": "time_zone", "value": "+08:00"}
    ]}});
    d.test_connection(&with_vars).await.unwrap();
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|r| r.contains("SET SESSION `sql_mode`")),
        "{reqs:?}"
    );
    assert!(reqs.iter().any(|r| r == "AUTH app"), "{reqs:?}");
}
