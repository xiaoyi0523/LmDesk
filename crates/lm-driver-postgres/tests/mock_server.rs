//! PostgreSQL 线协议 mock 服务器测试：真跑 sqlx 的启动/简单查询/
//! 扩展查询（Parse/Bind/Describe/Execute，binary 结果格式），覆盖
//! 连接、元数据、分页、类型解码、会话与错误路径。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_postgres::PostgresDriver;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// 类型 OID
const OID_BOOL: u32 = 16;
const OID_BYTEA: u32 = 17;
const OID_CHAR: u32 = 18;
const OID_NAME: u32 = 19;
const OID_INT8: u32 = 20;
const OID_INT2: u32 = 21;
const OID_INT4: u32 = 23;
const OID_TEXT: u32 = 25;
const OID_OID: u32 = 26;
const OID_JSON: u32 = 114;
const OID_FLOAT4: u32 = 700;
const OID_FLOAT8: u32 = 701;
const OID_MONEY: u32 = 790;
const OID_CIDR: u32 = 650;
const OID_INET: u32 = 869;
const OID_BPCHAR: u32 = 1042;
const OID_VARCHAR: u32 = 1043;
const OID_DATE: u32 = 1082;
const OID_TIME: u32 = 1083;
const OID_TIMESTAMP: u32 = 1114;
const OID_TIMESTAMPTZ: u32 = 1184;
const OID_INTERVAL: u32 = 1186;
const OID_TIMETZ: u32 = 1266;
const OID_NUMERIC: u32 = 1700;
const OID_UUID: u32 = 2950;
const OID_JSONB: u32 = 3802;
const OID_BOOL_ARRAY: u32 = 1000;
const OID_INT2_ARRAY: u32 = 1005;
const OID_INT4_ARRAY: u32 = 1007;
const OID_INT8_ARRAY: u32 = 1016;
const OID_TEXT_ARRAY: u32 = 1009;
const OID_FLOAT4_ARRAY: u32 = 1021;
const OID_FLOAT8_ARRAY: u32 = 1022;
const OID_VARCHAR_ARRAY: u32 = 1015;

#[derive(Clone, Debug)]
enum Val {
    Bool(bool),
    Int(i64),
    Oid(u32),
    Char(i8),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    Decimal(String),
    Uuid(String),
    Json(String),
    Date(String),
    Time(String),
    Timestamp(String),
    Inet(String, bool),
    Money(String),
    Interval,
    Array(Vec<Option<Val>>, u32),
}

#[derive(Clone)]
struct Col {
    name: String,
    oid: u32,
}

fn col(name: &str, oid: u32) -> Col {
    Col { name: name.into(), oid }
}
fn t(s: &str) -> Option<Val> {
    Some(Val::Text(s.into()))
}
fn i(v: i64) -> Option<Val> {
    Some(Val::Int(v))
}

enum Resp {
    Rows { cols: Vec<Col>, rows: Vec<Vec<Option<Val>>> },
    Ok(u64, &'static str),
    Err(String, String), // sqlstate, message
}

fn rows(cols: Vec<Col>, rows: Vec<Vec<Option<Val>>>) -> Resp {
    Resp::Rows { cols, rows }
}

fn respond(sql: &str, params: &[Option<String>]) -> Resp {
    let upper = sql.trim_start().to_ascii_uppercase();
    let param = |idx: usize| params.get(idx).cloned().flatten().unwrap_or_default();
    if sql.contains("bad_table") {
        return Resp::Err("42P01".into(), "relation \"bad_table\" does not exist".into());
    }
    if upper.starts_with("SELEC ") {
        return Resp::Err("42601".into(), "syntax error at or near \"SELEC\"".into());
    }
    if sql.contains("pg_backend_pid()") {
        return rows(vec![col("pg_backend_pid", OID_INT4)], vec![vec![i(4242)]]);
    }
    if sql.contains("pg_cancel_backend") {
        let accepted = param(0) != "9999";
        return rows(
            vec![col("pg_cancel_backend", OID_BOOL)],
            vec![vec![Some(Val::Bool(accepted))]],
        );
    }
    if sql.contains("information_schema.schemata") {
        return rows(
            vec![col("schema_name", OID_NAME)],
            vec![vec![t("public")], vec![t("analytics")], vec![t("empty_schema")]],
        );
    }
    if sql.contains("COUNT(c.column_name)") {
        return rows(
            vec![
                col("table_name", OID_NAME),
                col("table_type", OID_VARCHAR),
                col("count", OID_INT8),
            ],
            vec![
                vec![t("users"), t("BASE TABLE"), i(3)],
                vec![t("v_users"), t("VIEW"), i(2)],
                vec![t("empty_t"), t("BASE TABLE"), i(2)],
            ],
        );
    }
    if sql.contains("information_schema.tables") {
        return rows(
            vec![
                col("table_schema", OID_NAME),
                col("table_name", OID_NAME),
                col("table_type", OID_VARCHAR),
            ],
            vec![
                vec![t("public"), t("users"), t("BASE TABLE")],
                vec![t("public"), t("v_users"), t("VIEW")],
                vec![t("public"), t("empty_t"), t("BASE TABLE")],
                vec![t("ghost_schema"), t("orphan"), t("BASE TABLE")],
            ],
        );
    }
    if sql.contains("information_schema.columns") {
        if sql.contains("table_schema, table_name, column_name") {
            return rows(
                vec![
                    col("table_schema", OID_NAME),
                    col("table_name", OID_NAME),
                    col("column_name", OID_NAME),
                ],
                vec![
                    vec![t("public"), t("users"), t("id")],
                    vec![t("public"), t("users"), t("txt")],
                    vec![t("public"), t("v_users"), t("id")],
                    vec![t("public"), t("empty_t"), t("a")],
                    vec![t("public"), t("empty_t"), t("b")],
                    vec![t("public"), t("no_such"), t("x")],
                ],
            );
        }
        let table = param(1);
        let cols: Vec<&str> = match table.as_str() {
            "users" => vec!["id", "txt", "big"],
            "empty_t" => vec!["a", "b"],
            "ghost" => vec![],
            _ => vec!["id", "txt"],
        };
        return rows(
            vec![col("column_name", OID_NAME)],
            cols.into_iter().map(|n| vec![t(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT COUNT(*) FROM") {
        let total = if sql.contains("empty_t") {
            0
        } else if sql.contains("ghost") {
            1
        } else {
            2
        };
        return rows(vec![col("count", OID_INT8)], vec![vec![i(total)]]);
    }
    if sql.contains("all_types") {
        return all_types_rows();
    }
    if upper.starts_with("SELECT * FROM") {
        if sql.contains("ghost") {
            return rows(vec![col("x", OID_INT4)], vec![vec![i(9)]]);
        }
        if sql.contains("empty_t") {
            return rows(vec![col("a", OID_INT4), col("b", OID_TEXT)], vec![]);
        }
        let limit: usize = param(0).parse().unwrap_or(50);
        let offset: usize = param(1).parse().unwrap_or(0);
        let all = vec![
            vec![i(1), t("hello"), i(-9000000000)],
            vec![i(2), t("world"), i(3)],
        ];
        return rows(
            vec![col("id", OID_INT4), col("txt", OID_TEXT), col("big", OID_INT8)],
            all.into_iter().skip(offset).take(limit).collect(),
        );
    }
    if sql.contains("nums") && upper.starts_with("SELECT") {
        return rows(
            vec![col("n", OID_INT4)],
            (1..=5).map(|n| vec![i(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT 1") {
        return rows(vec![col("?column?", OID_INT4)], vec![vec![i(1)]]);
    }
    if upper.starts_with("SELECT") {
        return rows(
            vec![col("id", OID_INT4), col("txt", OID_TEXT)],
            vec![vec![i(1), t("hello")], vec![i(2), t("world")]],
        );
    }
    if upper.starts_with("INSERT") {
        return Resp::Ok(2, "INSERT");
    }
    if upper.starts_with("UPDATE") {
        return Resp::Ok(1, "UPDATE");
    }
    if upper.starts_with("DELETE") {
        return Resp::Ok(1, "DELETE");
    }
    Resp::Ok(0, "OK")
}

fn all_types_rows() -> Resp {
    let cols = vec![
        col("b", OID_BOOL),
        col("i2", OID_INT2),
        col("i4", OID_INT4),
        col("i8", OID_INT8),
        col("o", OID_OID),
        col("ch", OID_CHAR),
        col("f4", OID_FLOAT4),
        col("f8", OID_FLOAT8),
        col("num", OID_NUMERIC),
        col("money", OID_MONEY),
        col("txt", OID_TEXT),
        col("vc", OID_VARCHAR),
        col("bp", OID_BPCHAR),
        col("nm", OID_NAME),
        col("uid", OID_UUID),
        col("js", OID_JSON),
        col("jsb", OID_JSONB),
        col("dt", OID_DATE),
        col("tm", OID_TIME),
        col("tmtz", OID_TIMETZ),
        col("ts", OID_TIMESTAMP),
        col("tstz", OID_TIMESTAMPTZ),
        col("raw", OID_BYTEA),
        col("iarr", OID_INT4_ARRAY),
        col("i2arr", OID_INT2_ARRAY),
        col("i8arr", OID_INT8_ARRAY),
        col("tarr", OID_TEXT_ARRAY),
        col("vcarr", OID_VARCHAR_ARRAY),
        col("barr", OID_BOOL_ARRAY),
        col("f4arr", OID_FLOAT4_ARRAY),
        col("f8arr", OID_FLOAT8_ARRAY),
        col("ip", OID_INET),
        col("ip6", OID_INET),
        col("cidr", OID_CIDR),
        col("iv", OID_INTERVAL),
        col("nul", OID_INT4),
    ];
    let row = vec![
        Some(Val::Bool(true)),
        i(7),
        i(-70000),
        i(-9000000000),
        Some(Val::Oid(123)),
        Some(Val::Char(97)),
        Some(Val::Float(1.5)),
        Some(Val::Float(-2.25)),
        Some(Val::Decimal("123.45".into())),
        Some(Val::Money("12.34".into())),
        t("hello"),
        t("vc-text"),
        t("bp"),
        t("nm-text"),
        Some(Val::Uuid("123e4567-e89b-12d3-a456-426614174000".into())),
        Some(Val::Json("{\"k\": 1}".into())),
        Some(Val::Json("[1, 2]".into())),
        Some(Val::Date("2026-12-20".into())),
        Some(Val::Time("10:11:12.123456".into())),
        Some(Val::Time("10:11:12".into())),
        Some(Val::Timestamp("2026-12-20 10:11:12.123456".into())),
        Some(Val::Timestamp("2026-12-20 10:11:12".into())),
        Some(Val::Bytes(vec![0x00, 0xff, 0x10])),
        Some(Val::Array(vec![i(1), i(2), None], OID_INT4)),
        Some(Val::Array(vec![i(3), i(-4)], OID_INT2)),
        Some(Val::Array(vec![i(-9000000000)], OID_INT8)),
        Some(Val::Array(vec![t("a"), None, t("b")], OID_TEXT)),
        Some(Val::Array(vec![t("x")], OID_VARCHAR)),
        Some(Val::Array(
            vec![Some(Val::Bool(true)), Some(Val::Bool(false))],
            OID_BOOL,
        )),
        Some(Val::Array(vec![Some(Val::Float(1.5))], OID_FLOAT4)),
        Some(Val::Array(vec![Some(Val::Float(2.5)), None], OID_FLOAT8)),
        Some(Val::Inet("127.0.0.1".into(), false)),
        Some(Val::Inet("::1".into(), false)),
        Some(Val::Inet("10.0.0.0/8".into(), true)),
        Some(Val::Interval),
        None,
    ];
    rows(cols, vec![row])
}

// ---------------------------------------------------------------------------
// 值编解码
// ---------------------------------------------------------------------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn date_days_since_2000(s: &str) -> i32 {
    let mut p = s.split('-');
    let y: i64 = p.next().unwrap_or("2000").parse().unwrap_or(2000);
    let m: i64 = p.next().unwrap_or("1").parse().unwrap_or(1);
    let d: i64 = p.next().unwrap_or("1").parse().unwrap_or(1);
    (days_from_civil(y, m, d) - days_from_civil(2000, 1, 1)) as i32
}

fn time_micros(s: &str) -> i64 {
    let (hms, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut p = hms.split(':');
    let h: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let m: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let sec: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let micros: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<6}")[..6].parse().unwrap_or(0)
    };
    ((h * 3600 + m * 60 + sec) * 1_000_000) + micros
}

fn numeric_binary(s: &str) -> Vec<u8> {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int_part, frac_part) = rest.split_once('.').unwrap_or((rest, ""));
    let dscale = frac_part.len() as u16;
    // 按 base-10000 分组：整数部分从右每 4 位， 小数部分从左每 4 位补零
    let mut groups: Vec<(i32, u16)> = Vec::new(); // (weight, digit)
    let int_digits = int_part.trim_start_matches('0');
    if !int_digits.is_empty() {
        let bytes = int_digits.as_bytes();
        let mut end = bytes.len();
        let mut weight = 0i32;
        while end > 0 {
            let start = end.saturating_sub(4);
            let g: u16 = int_digits[start..end].parse().unwrap_or(0);
            groups.push((weight, g));
            weight += 1;
            end = start;
        }
    }
    if !frac_part.is_empty() {
        let mut weight = -1i32;
        let mut start = 0;
        while start < frac_part.len() {
            let end = (start + 4).min(frac_part.len());
            let chunk = format!("{:0<4}", &frac_part[start..end]);
            let g: u16 = chunk.parse().unwrap_or(0);
            groups.push((weight, g));
            weight -= 1;
            start = end;
        }
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0));
    // 去掉首尾零组
    while groups.first().is_some_and(|g| g.1 == 0) {
        groups.remove(0);
    }
    while groups.last().is_some_and(|g| g.1 == 0) {
        groups.pop();
    }
    let weight = groups.first().map(|g| g.0).unwrap_or(0) as i16;
    let mut out = Vec::new();
    out.extend_from_slice(&(groups.len() as u16).to_be_bytes());
    out.extend_from_slice(&weight.to_be_bytes());
    out.extend_from_slice(&(if neg { 0x4000u16 } else { 0 }).to_be_bytes());
    out.extend_from_slice(&dscale.to_be_bytes());
    for (_, g) in groups {
        out.extend_from_slice(&g.to_be_bytes());
    }
    out
}

fn encode_binary(val: &Val, oid: u32) -> Vec<u8> {
    match val {
        Val::Bool(b) => vec![if *b { 1 } else { 0 }],
        Val::Int(v) => match oid {
            OID_INT2 => (*v as i16).to_be_bytes().to_vec(),
            OID_INT4 => (*v as i32).to_be_bytes().to_vec(),
            _ => v.to_be_bytes().to_vec(),
        },
        Val::Oid(v) => v.to_be_bytes().to_vec(),
        Val::Char(v) => vec![*v as u8],
        Val::Float(f) => {
            if oid == OID_FLOAT4 {
                (*f as f32).to_be_bytes().to_vec()
            } else {
                f.to_be_bytes().to_vec()
            }
        }
        Val::Text(s) => s.as_bytes().to_vec(),
        Val::Bytes(b) => b.clone(),
        Val::Decimal(s) => numeric_binary(s),
        Val::Money(s) => {
            let cents = (s.parse::<f64>().unwrap_or(0.0) * 100.0).round() as i64;
            cents.to_be_bytes().to_vec()
        }
        Val::Uuid(s) => {
            let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            (0..16)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
                .collect()
        }
        Val::Json(s) => {
            if oid == OID_JSONB {
                let mut out = vec![1u8];
                out.extend_from_slice(s.as_bytes());
                out
            } else {
                s.as_bytes().to_vec()
            }
        }
        Val::Date(s) => date_days_since_2000(s).to_be_bytes().to_vec(),
        Val::Time(s) => {
            let mut out = time_micros(s).to_be_bytes().to_vec();
            if oid == OID_TIMETZ {
                out.extend_from_slice(&0i32.to_be_bytes());
            }
            out
        }
        Val::Timestamp(s) => {
            let (date, time) = s.split_once(' ').unwrap_or((s, "00:00:00"));
            let days = date_days_since_2000(date) as i64;
            (days * 86_400_000_000 + time_micros(time)).to_be_bytes().to_vec()
        }
        Val::Inet(s, is_cidr) => {
            let (addr, prefix) = match s.split_once('/') {
                Some((a, p)) => (a, p.parse::<u8>().unwrap_or(32)),
                None => (s.as_str(), if s.contains(':') { 128 } else { 32 }),
            };
            if addr.contains(':') {
                let ip: std::net::Ipv6Addr = addr.parse().unwrap_or(std::net::Ipv6Addr::UNSPECIFIED);
                let mut out = vec![3u8, prefix, if *is_cidr { 1 } else { 0 }, 16];
                out.extend_from_slice(&ip.octets());
                out
            } else {
                let ip: std::net::Ipv4Addr = addr.parse().unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
                let mut out = vec![2u8, prefix, if *is_cidr { 1 } else { 0 }, 4];
                out.extend_from_slice(&ip.octets());
                out
            }
        }
        Val::Interval => {
            let mut out = Vec::new();
            out.extend_from_slice(&3_600_000_000i64.to_be_bytes()); // 1h micros
            out.extend_from_slice(&2i32.to_be_bytes()); // days
            out.extend_from_slice(&1i32.to_be_bytes()); // months
            out
        }
        Val::Array(items, elem_oid) => {
            let mut out = Vec::new();
            out.extend_from_slice(&1i32.to_be_bytes()); // ndim
            out.extend_from_slice(&(if items.iter().any(|v| v.is_none()) { 1i32 } else { 0 }).to_be_bytes());
            out.extend_from_slice(&elem_oid.to_be_bytes());
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            out.extend_from_slice(&1i32.to_be_bytes()); // lower bound
            for item in items {
                match item {
                    None => out.extend_from_slice(&(-1i32).to_be_bytes()),
                    Some(v) => {
                        let bytes = encode_binary(v, *elem_oid);
                        out.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                        out.extend_from_slice(&bytes);
                    }
                }
            }
            out
        }
    }
}

fn encode_text(val: &Val, _oid: u32) -> Vec<u8> {
    match val {
        Val::Bool(b) => if *b { b"t".to_vec() } else { b"f".to_vec() },
        Val::Int(v) => v.to_string().into_bytes(),
        Val::Oid(v) => v.to_string().into_bytes(),
        Val::Char(v) => vec![*v as u8],
        Val::Float(f) => f.to_string().into_bytes(),
        Val::Text(s) | Val::Decimal(s) | Val::Uuid(s) | Val::Json(s) | Val::Date(s)
        | Val::Money(s) => s.as_bytes().to_vec(),
        Val::Time(s) => s.as_bytes().to_vec(),
        Val::Timestamp(s) => s.as_bytes().to_vec(),
        Val::Bytes(b) => {
            let mut out = b"\\x".to_vec();
            for byte in b {
                out.extend_from_slice(format!("{byte:02x}").as_bytes());
            }
            out
        }
        Val::Inet(s, _) => s.as_bytes().to_vec(),
        Val::Interval => b"1 mon 2 days 01:00:00".to_vec(),
        Val::Array(items, elem_oid) => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| match item {
                    None => "NULL".to_string(),
                    Some(v) => String::from_utf8_lossy(&encode_text(v, *elem_oid)).into_owned(),
                })
                .collect();
            format!("{{{}}}", parts.join(",")).into_bytes()
        }
    }
}

// ---------------------------------------------------------------------------
// 协议
// ---------------------------------------------------------------------------

struct Conn {
    stream: TcpStream,
    statements: HashMap<String, (String, Vec<u32>)>,
    portals: HashMap<String, (String, Vec<Option<String>>)>,
    in_tx: bool,
    skip_until_sync: bool,
    recorded: Arc<Mutex<Vec<String>>>,
}

fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn cstr(s: &str) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.push(0);
    out
}

impl Conn {
    async fn send(&mut self, bytes: &[u8]) {
        let _ = self.stream.write_all(bytes).await;
    }

    async fn send_ready(&mut self) {
        let status = if self.in_tx { b'T' } else { b'I' };
        self.send(&msg(b'Z', &[status])).await;
    }

    async fn send_error(&mut self, sqlstate: &str, message: &str) {
        let mut body = Vec::new();
        for (field, value) in [(b'S', "ERROR"), (b'V', "ERROR"), (b'C', sqlstate), (b'M', message)] {
            body.push(field);
            body.extend_from_slice(&cstr(value));
        }
        body.push(0);
        self.send(&msg(b'E', &body)).await;
    }

    fn row_description(&self, cols: &[Col]) -> Vec<u8> {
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

    fn data_row(&self, cols: &[Col], row: &[Option<Val>], binary: bool) -> Vec<u8> {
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

    fn command_complete(&self, resp: &Resp, sql: &str) -> Vec<u8> {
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

    fn track_tx(&mut self, sql: &str) {
        let upper = sql.trim_start().to_ascii_uppercase();
        if upper.starts_with("BEGIN") {
            self.in_tx = true;
        } else if upper.starts_with("COMMIT") || upper.starts_with("ROLLBACK") {
            self.in_tx = false;
        }
    }
}

fn read_cstr(buf: &[u8], pos: &mut usize) -> String {
    let start = *pos;
    while *pos < buf.len() && buf[*pos] != 0 {
        *pos += 1;
    }
    let s = String::from_utf8_lossy(&buf[start..*pos]).into_owned();
    *pos += 1; // nul
    s
}

fn decode_bind_params(body: &[u8], pos: &mut usize, param_oids: &[u32]) -> Vec<Option<String>> {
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

async fn handle_conn(mut stream: TcpStream, recorded: Arc<Mutex<Vec<String>>>) {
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

fn count_params(sql: &str) -> usize {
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

fn params(port: u16) -> ConnectionParams {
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

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock().await;
    let p = params(port);
    let d = PostgresDriver;

    d.test_connection(&p).await.unwrap();
    let stats = lm_driver_postgres::pool_stats(&p).expect("应有缓存池");
    assert!(stats.0 >= 1, "{stats:?}");
    d.test_connection(&p).await.unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    let public = tree.iter().find(|n| n.name == "public").expect("应含 public");
    assert_eq!(public.kind, "schema");
    let users = public.children.iter().find(|n| n.name == "users").unwrap();
    assert_eq!(users.kind, "table");
    assert_eq!(
        users.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "txt"]
    );
    assert_eq!(
        public.children.iter().find(|n| n.name == "v_users").unwrap().kind,
        "view"
    );
    assert!(tree.iter().any(|n| n.name == "empty_schema" && n.children.is_empty()));

    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(
        dbs.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["public", "analytics", "empty_schema"]
    );
    assert!(dbs.iter().all(|n| n.kind == "schema"));
    let tables = d.list_tables(&p, None, Some("public")).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(3));
    assert_eq!(tables[1].kind, "view");
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    let cols = d.list_columns(&p, None, Some("public"), "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert_eq!(d.list_columns(&p, None, None, "users").await.unwrap().len(), 3);

    let page = d.table_page(&p, Some("public"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());
    let ghost = d.table_page(&p, Some("public"), "ghost", 1, 10).await.unwrap();
    assert_eq!(ghost.columns, ["x"]);
    assert_eq!(ghost.rows[0][0], json!(9));

    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    assert_eq!(d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap()[0].affected, 2);

    // 全类型解码（简单查询文本格式）
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(7));
    assert_eq!(row[3], json!(-9000000000i64));
    assert_eq!(row[4], json!(123));
    assert_eq!(row[6], json!(1.5));
    assert_eq!(row[7], json!(-2.25));
    assert_eq!(row[8], json!("123.45"));
    assert_eq!(row[10], json!("hello"));
    assert_eq!(row[14], json!("123e4567-e89b-12d3-a456-426614174000"));
    assert_eq!(row[15], json!({"k": 1}));
    assert_eq!(row[16], json!([1, 2]));
    assert_eq!(row[17], json!("2026-12-20"));
    assert!(row[18].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
    assert!(row[20].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[21].as_str().unwrap().contains("2026-12-20"), "{row:?}");
    assert_eq!(row[22], json!("base64:AP8Q"));
    assert_eq!(row[23], json!([1, 2, null]));
    assert_eq!(row[24], json!([3, -4]));
    assert_eq!(row[25], json!([-9000000000i64]));
    assert_eq!(row[26], json!(["a", null, "b"]));
    assert_eq!(row[28], json!([true, false]));
    assert_eq!(row[29], json!([1.5]));
    assert_eq!(row[30], json!([2.5, null]));
    assert_eq!(row[31], json!("127.0.0.1"));
    assert_eq!(row[32], json!("::1"));
    assert_eq!(row[33], json!("10.0.0.0/8"));
    assert_eq!(row[35], serde_json::Value::Null);

    assert!(matches!(d.execute(&p, "SELECT * FROM bad_table").await, Err(DbError::Query(_))));
    assert!(matches!(d.execute(&p, "SELEC oops").await, Err(DbError::Query(_))));

    let limited = d.execute_limited(&p, "SELECT n FROM nums", 2).await.unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    assert_eq!(limited[0].row_limit, Some(2));
    let limited = d.execute_limited(&p, "SELECT n FROM nums", 10).await.unwrap();
    assert_eq!(limited[0].rows.len(), 5);
    assert!(!limited[0].truncated);
    let limited = d
        .execute_limited(&p, "DELETE FROM users WHERE id = 1; SELECT n FROM nums", 1)
        .await
        .unwrap();
    assert_eq!(limited[0].affected, 1);
    assert!(limited[1].truncated);
    assert!(matches!(d.execute_limited(&p, " ; ", 1).await, Err(DbError::Query(_))));

    // 固定会话
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    session.execute("BEGIN; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    session.execute("COMMIT").await.unwrap();
    assert!(matches!(session.execute(" ; ").await, Err(DbError::Query(_))));
    drop(session);

    // 服务端中止：接受 / 未接受 / 非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(!d.cancel_server_query(&p, "9999").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    assert!(lm_driver_postgres::evict_cached_connection(&p));
    assert!(!lm_driver_postgres::evict_cached_connection(&p));
    assert_eq!(lm_driver_postgres::pool_stats(&p), None);
    d.test_connection(&p).await.unwrap();
    lm_driver_postgres::clear_connection_cache();
    d.test_connection(&p).await.unwrap();

    // 认证失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-pg-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));

    // 启动参数：默认 Schema + 参数表 + 编码经 options 下发
    let mut with_opts = p.clone();
    with_opts.asset_id = Some(format!("lm-mock-pg-opts-{port}"));
    with_opts.extra = json!({"config": {
        "defaultSchema": "analytics",
        "encoding": "UTF-8",
        "params": [{"name": "statement_timeout", "value": "5000"}]
    }});
    d.test_connection(&with_opts).await.unwrap();
    let reqs = recorded.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|r| r.contains("search_path=analytics") && r.contains("statement_timeout=5000")),
        "{reqs:?}"
    );
}
