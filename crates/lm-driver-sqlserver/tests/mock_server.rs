//! SQL Server TDS 协议 mock 服务器测试（extra.encrypt=off 明文）：
//! Prelogin/Login7/SQL Batch/RPC(sp_executesql)，覆盖连接、元数据、
//! 分页、类型解码、会话与错误路径。

use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_sqlserver::SqlServerDriver;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---------------------------------------------------------------------------
// 列定义与值编码
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Col {
    name: String,
    type_info: Vec<u8>,
    null_bytes: Vec<u8>,
    /// TEXT/NTEXT/IMAGE 在 type_info 后跟表名部件
    table_parts: bool,
}

fn collation() -> Vec<u8> {
    // info + sort_id（ASCII 内容任意常见 collation 均可）
    let mut v = 13632521u32.to_le_bytes().to_vec();
    v.push(52);
    v
}

fn col(name: &str, type_info: Vec<u8>, null_bytes: Vec<u8>) -> Col {
    Col { name: name.into(), type_info, null_bytes, table_parts: false }
}
fn col_nvarchar(name: &str) -> Col {
    let mut ti = vec![0xe7];
    ti.extend_from_slice(&200u16.to_le_bytes());
    ti.extend_from_slice(&collation());
    col(name, ti, vec![0xff, 0xff])
}
fn col_varchar(name: &str) -> Col {
    let mut ti = vec![0xa7];
    ti.extend_from_slice(&200u16.to_le_bytes());
    ti.extend_from_slice(&collation());
    col(name, ti, vec![0xff, 0xff])
}
fn col_nchar(name: &str) -> Col {
    let mut ti = vec![0xef];
    ti.extend_from_slice(&20u16.to_le_bytes());
    ti.extend_from_slice(&collation());
    col(name, ti, vec![0xff, 0xff])
}
fn col_char(name: &str) -> Col {
    let mut ti = vec![0xaf];
    ti.extend_from_slice(&20u16.to_le_bytes());
    ti.extend_from_slice(&collation());
    col(name, ti, vec![0xff, 0xff])
}
fn col_intn(name: &str, len: u8) -> Col {
    col(name, vec![0x26, len], vec![0])
}
fn col_bitn(name: &str) -> Col {
    col(name, vec![0x68, 1], vec![0])
}
fn col_floatn(name: &str, len: u8) -> Col {
    col(name, vec![0x6d, len], vec![0])
}
fn col_guid(name: &str) -> Col {
    col(name, vec![0x24, 16], vec![0])
}
fn col_decimal(name: &str, precision: u8, scale: u8) -> Col {
    col(name, vec![0x6a, 9, precision, scale], vec![0])
}
fn col_numeric(name: &str, precision: u8, scale: u8) -> Col {
    col(name, vec![0x6c, 9, precision, scale], vec![0])
}
fn col_moneyn(name: &str, len: u8) -> Col {
    col(name, vec![0x6e, len], vec![0])
}
fn col_datetimen(name: &str, len: u8) -> Col {
    col(name, vec![0x6f, len], vec![0])
}
fn col_date(name: &str) -> Col {
    col(name, vec![0x28], vec![0])
}
fn col_time(name: &str, scale: u8) -> Col {
    col(name, vec![0x29, scale], vec![0])
}
fn col_datetime2(name: &str, scale: u8) -> Col {
    col(name, vec![0x2a, scale], vec![0])
}
fn col_dto(name: &str, scale: u8) -> Col {
    col(name, vec![0x2b, scale], vec![0])
}
fn col_varbinary(name: &str) -> Col {
    let mut ti = vec![0xa5];
    ti.extend_from_slice(&100u16.to_le_bytes());
    col(name, ti, vec![0xff, 0xff])
}
fn col_binary(name: &str) -> Col {
    let mut ti = vec![0xad];
    ti.extend_from_slice(&4u16.to_le_bytes());
    col(name, ti, vec![0xff, 0xff])
}
fn col_xml(name: &str) -> Col {
    col(name, vec![0xf1, 0], vec![])
}
fn col_text_like(name: &str, ty: u8) -> Col {
    let mut ti = vec![ty];
    ti.extend_from_slice(&2_147_483_647u32.to_le_bytes());
    if ty == 0x23 {
        ti.extend_from_slice(&collation());
    }
    let mut c = col(name, ti, vec![0]);
    c.table_parts = true;
    c
}
fn col_fixed(name: &str, ty: u8) -> Col {
    // 固定长度类型无 NULL 表示，null_bytes 仅占位不用
    col(name, vec![ty], vec![])
}

// 值编码（已含长度前缀，None 时用 Col.null_bytes）
fn v_nvarchar(s: &str) -> Option<Vec<u8>> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = ((units.len() * 2) as u16).to_le_bytes().to_vec();
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    Some(out)
}
fn v_varchar(s: &str) -> Option<Vec<u8>> {
    let mut out = (s.len() as u16).to_le_bytes().to_vec();
    out.extend_from_slice(s.as_bytes());
    Some(out)
}
fn v_intn(v: i64, len: u8) -> Option<Vec<u8>> {
    let mut out = vec![len];
    out.extend_from_slice(&v.to_le_bytes()[..len as usize]);
    Some(out)
}
fn v_bitn(b: bool) -> Option<Vec<u8>> {
    Some(vec![1, if b { 1 } else { 0 }])
}
fn v_floatn(f: f64, len: u8) -> Option<Vec<u8>> {
    let mut out = vec![len];
    if len == 4 {
        out.extend_from_slice(&(f as f32).to_le_bytes());
    } else {
        out.extend_from_slice(&f.to_le_bytes());
    }
    Some(out)
}
fn v_guid(s: &str) -> Option<Vec<u8>> {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut bytes: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
        .collect();
    // GUID 小端重排（与 tiberius reorder_bytes 互逆，同一操作）
    bytes.swap(0, 3);
    bytes.swap(1, 2);
    bytes.swap(4, 5);
    bytes.swap(6, 7);
    let mut out = vec![16u8];
    out.extend_from_slice(&bytes);
    Some(out)
}
fn v_decimal(s: &str, scale: u8) -> Option<Vec<u8>> {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int_part, frac_part) = rest.split_once('.').unwrap_or((rest, ""));
    let frac = format!("{frac_part:0<width$}", width = scale as usize);
    let magnitude: u128 = format!("{int_part}{}", &frac[..scale as usize])
        .parse()
        .unwrap_or(0);
    let mut out = vec![9u8, if neg { 0 } else { 1 }];
    out.extend_from_slice(&magnitude.to_le_bytes()[..8]);
    Some(out)
}
fn v_moneyn(v: f64, len: u8) -> Option<Vec<u8>> {
    let scaled = (v * 10000.0).round() as i64;
    if len == 4 {
        let mut out = vec![4u8];
        out.extend_from_slice(&(scaled as i32).to_le_bytes());
        Some(out)
    } else {
        let mut out = vec![8u8];
        out.extend_from_slice(&((scaled >> 32) as i32).to_le_bytes());
        out.extend_from_slice(&(scaled as u32).to_le_bytes());
        Some(out)
    }
}
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn parse_date(s: &str) -> (i64, i64, i64) {
    let mut p = s.split('-');
    (
        p.next().unwrap_or("2000").parse().unwrap_or(2000),
        p.next().unwrap_or("1").parse().unwrap_or(1),
        p.next().unwrap_or("1").parse().unwrap_or(1),
    )
}
fn days_since_1900(s: &str) -> i64 {
    let (y, m, d) = parse_date(s);
    days_from_civil(y, m, d) - days_from_civil(1900, 1, 1)
}
fn days_since_year1(s: &str) -> u32 {
    let (y, m, d) = parse_date(s);
    (days_from_civil(y, m, d) - days_from_civil(1, 1, 1)) as u32
}
fn time_parts(s: &str) -> (i64, i64, i64, i64) {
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
    (h, m, sec, micros)
}
fn v_datetimen(date: &str, time: &str) -> Option<Vec<u8>> {
    let (h, m, sec, micros) = time_parts(time);
    let fragments = ((h * 3600 + m * 60 + sec) * 300) as u32
        + (micros as f64 / 1_000_000.0 * 300.0).round() as u32;
    let mut out = vec![8u8];
    out.extend_from_slice(&(days_since_1900(date) as i32).to_le_bytes());
    out.extend_from_slice(&fragments.to_le_bytes());
    Some(out)
}
fn v_smalldatetime(date: &str, time: &str) -> Option<Vec<u8>> {
    let (h, m, _, _) = time_parts(time);
    let mut out = vec![4u8];
    out.extend_from_slice(&(days_since_1900(date) as u16).to_le_bytes());
    out.extend_from_slice(&((h * 60 + m) as u16).to_le_bytes());
    Some(out)
}
fn v_date(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![3u8];
    out.extend_from_slice(&days_since_year1(s).to_le_bytes()[..3]);
    Some(out)
}
fn time_increments(s: &str, scale: u8) -> u64 {
    let (h, m, sec, micros) = time_parts(s);
    let nanos = ((h * 3600 + m * 60 + sec) as u64) * 1_000_000_000 + (micros as u64) * 1000;
    nanos / 10u64.pow(9 - scale as u32)
}
fn time_len(scale: u8) -> usize {
    match scale {
        0..=2 => 3,
        3..=4 => 4,
        _ => 5,
    }
}
fn v_time(s: &str, scale: u8) -> Option<Vec<u8>> {
    let len = time_len(scale);
    let mut out = vec![len as u8];
    out.extend_from_slice(&time_increments(s, scale).to_le_bytes()[..len]);
    Some(out)
}
fn v_datetime2(date: &str, time: &str, scale: u8) -> Option<Vec<u8>> {
    let tlen = time_len(scale);
    let mut out = vec![(tlen + 3) as u8];
    out.extend_from_slice(&time_increments(time, scale).to_le_bytes()[..tlen]);
    out.extend_from_slice(&days_since_year1(date).to_le_bytes()[..3]);
    Some(out)
}
fn v_dto(date: &str, time: &str, scale: u8, tz_minutes: i16) -> Option<Vec<u8>> {
    let tlen = time_len(scale);
    let mut out = vec![(tlen + 5) as u8];
    out.extend_from_slice(&time_increments(time, scale).to_le_bytes()[..tlen]);
    out.extend_from_slice(&days_since_year1(date).to_le_bytes()[..3]);
    out.extend_from_slice(&tz_minutes.to_le_bytes());
    Some(out)
}
fn v_varbinary(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = (b.len() as u16).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    Some(out)
}
fn v_xml(s: &str) -> Option<Vec<u8>> {
    // PLP：u64 总长 + chunk(u32+data) + 0 终止
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut data = Vec::new();
    for u in units {
        data.extend_from_slice(&u.to_le_bytes());
    }
    let mut out = (data.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out.extend_from_slice(&0u32.to_le_bytes());
    Some(out)
}
fn v_text(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![16u8];
    out.extend_from_slice(&[0u8; 16]); // textptr
    out.extend_from_slice(&0i32.to_le_bytes()); // timestamp days
    out.extend_from_slice(&0u32.to_le_bytes()); // timestamp frags
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Some(out)
}
fn v_ntext(s: &str) -> Option<Vec<u8>> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = vec![16u8];
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((units.len() * 2) as u32).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    Some(out)
}
fn v_image(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![16u8];
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
    Some(out)
}

enum Resp {
    Rows { cols: Vec<Col>, rows: Vec<Vec<Option<Vec<u8>>>> },
    Ok(u64),
    Err(u32, String),
}

fn rows(cols: Vec<Col>, rows: Vec<Vec<Option<Vec<u8>>>>) -> Resp {
    Resp::Rows { cols, rows }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    EmptyDatabases,
}

fn respond(sql: &str, mode: Mode, in_tx: bool) -> Resp {
    let upper = sql.trim_start().to_ascii_uppercase();
    if sql.contains("bad_table") {
        return Resp::Err(208, "Invalid object name 'bad_table'.".into());
    }
    if upper.starts_with("SELEC ") {
        return Resp::Err(156, "Incorrect syntax near the keyword 'SELEC'.".into());
    }
    if upper.starts_with("KILL") {
        if upper.contains("9999") {
            return Resp::Err(6101, "Process ID 9999 is not an active process ID.".into());
        }
        return Resp::Ok(0);
    }
    if sql.contains("@@TRANCOUNT") {
        return rows(
            vec![col_intn("tc", 4), col_nvarchar("db")],
            vec![vec![v_intn(if in_tx { 1 } else { 0 }, 4), v_nvarchar("app")]],
        );
    }
    if sql.contains("@@SPID") {
        return rows(
            vec![col_intn("spid", 2), col_nvarchar("db")],
            vec![vec![v_intn(4242, 2), v_nvarchar("app")]],
        );
    }
    if sql.contains("COUNT(c.name)") {
        return rows(
            vec![col_nvarchar("name"), col_nchar("type"), col_intn("", 4)],
            vec![
                vec![v_nvarchar("users"), v_nvarchar("U"), v_intn(3, 4)],
                vec![v_nvarchar("v_users"), v_nvarchar("V"), v_intn(2, 4)],
                vec![v_nvarchar("empty_t"), v_nvarchar("U"), v_intn(2, 4)],
            ],
        );
    }
    if sql.contains("sys.objects") && sql.contains("schema_name") {
        return rows(
            vec![
                col_nvarchar("schema_name"),
                col_nvarchar("obj_name"),
                col_nchar("obj_type"),
            ],
            vec![
                vec![v_nvarchar("dbo"), v_nvarchar("users"), v_nvarchar("U")],
                vec![v_nvarchar("dbo"), v_nvarchar("v_users"), v_nvarchar("V ")],
                vec![v_nvarchar("analytics"), v_nvarchar("events"), v_nvarchar("U")],
            ],
        );
    }
    if sql.contains("sys.schemas") {
        return rows(
            vec![col_nvarchar("name")],
            vec![vec![v_nvarchar("dbo")], vec![v_nvarchar("analytics")]],
        );
    }
    if sql.contains("sys.databases") {
        if mode == Mode::EmptyDatabases {
            return rows(vec![col_nvarchar("name")], vec![]);
        }
        return rows(
            vec![col_nvarchar("name")],
            vec![vec![v_nvarchar("app")], vec![v_nvarchar("otherdb")]],
        );
    }
    if sql.contains("sys.columns") {
        let cols: Vec<&str> = if sql.contains("'users'") {
            vec!["id", "txt", "big"]
        } else if sql.contains("'empty_t'") {
            vec!["a", "b"]
        } else {
            vec![]
        };
        return rows(
            vec![col_nvarchar("name")],
            cols.into_iter().map(|n| vec![v_nvarchar(n)]).collect(),
        );
    }
    if sql.contains("DB_NAME()") {
        return rows(vec![col_nvarchar("db")], vec![vec![v_nvarchar("app")]]);
    }
    if upper.starts_with("SELECT COUNT_BIG") {
        let total = if sql.contains("empty_t") { 0 } else { 2 };
        return rows(vec![col_intn("total", 8)], vec![vec![v_intn(total, 8)]]);
    }
    if sql.contains("all_types") {
        return all_types_rows();
    }
    if upper.starts_with("SELECT * FROM") {
        let offset = parse_after(sql, "OFFSET ").unwrap_or(0);
        let fetch = parse_after(sql, "FETCH NEXT ").unwrap_or(50);
        if sql.contains("empty_t") {
            return rows(vec![col_intn("a", 4), col_nvarchar("b")], vec![]);
        }
        let all = vec![
            vec![v_intn(1, 4), v_nvarchar("hello"), v_intn(-9000000000, 8)],
            vec![v_intn(2, 4), v_nvarchar("world"), v_intn(3, 8)],
        ];
        return rows(
            vec![col_intn("id", 4), col_nvarchar("txt"), col_intn("big", 8)],
            all.into_iter().skip(offset).take(fetch).collect(),
        );
    }
    if sql.contains("nums") && upper.starts_with("SELECT") {
        return rows(
            vec![col_intn("n", 4)],
            (1..=5).map(|n| vec![v_intn(n, 4)]).collect(),
        );
    }
    if upper.starts_with("SELECT 1") {
        return rows(vec![col_intn("", 4)], vec![vec![v_intn(1, 4)]]);
    }
    if upper.starts_with("SELECT") {
        return rows(
            vec![col_intn("id", 4), col_nvarchar("txt")],
            vec![
                vec![v_intn(1, 4), v_nvarchar("hello")],
                vec![v_intn(2, 4), v_nvarchar("world")],
            ],
        );
    }
    if upper.starts_with("INSERT") {
        return Resp::Ok(2);
    }
    if upper.starts_with("UPDATE") || upper.starts_with("DELETE") {
        return Resp::Ok(1);
    }
    Resp::Ok(0)
}

fn parse_after(sql: &str, marker: &str) -> Option<usize> {
    let start = sql.find(marker)? + marker.len();
    let digits: String = sql[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn all_types_rows() -> Resp {
    let cols = vec![
        col_bitn("b"),
        col_intn("tiny", 1),
        col_intn("small", 2),
        col_intn("i", 4),
        col_intn("big", 8),
        col_floatn("real", 4),
        col_floatn("flt", 8),
        col_nvarchar("nvc"),
        col_varchar("vc"),
        col_nchar("nc"),
        col_char("ch"),
        col_guid("uid"),
        col_decimal("dec", 10, 2),
        col_numeric("num", 10, 3),
        col_moneyn("money", 8),
        col_moneyn("smoney", 4),
        col_varbinary("bin"),
        col_binary("bin4"),
        col_datetimen("dt", 8),
        col_datetimen("sdt", 4),
        col_date("d"),
        col_time("tm", 7),
        col_datetime2("dt2", 7),
        col_dto("dto", 7),
        col_xml("x"),
        col_text_like("txt", 0x23),
        col_text_like("ntxt", 0x63),
        col_text_like("img", 0x22),
        col_fixed("fi", 0x38),
        col_fixed("fb", 0x32),
        col_fixed("fmoney", 0x3c),
        col_fixed("fsmoney", 0x7a),
        col_fixed("fdt", 0x3d),
        col_fixed("fsdt", 0x3a),
        col_intn("nul", 4),
    ];
    let row = vec![
        v_bitn(true),
        v_intn(200, 1),
        v_intn(-300, 2),
        v_intn(-70000, 4),
        v_intn(-9000000000, 8),
        v_floatn(1.5, 4),
        v_floatn(-2.25, 8),
        v_nvarchar("hello"),
        v_varchar("vc-text"),
        v_nvarchar("nc"),
        v_varchar("ch"),
        v_guid("123e4567-e89b-12d3-a456-426614174000"),
        v_decimal("-123.45", 2),
        v_decimal("1.500", 3),
        v_moneyn(12.34, 8),
        v_moneyn(5.5, 4),
        v_varbinary(&[0x00, 0xff, 0x10]),
        v_varbinary(&[1, 2, 3, 4]),
        v_datetimen("2026-12-20", "10:11:12"),
        v_smalldatetime("2026-12-20", "10:11:00"),
        v_date("2026-12-20"),
        v_time("10:11:12.1234567", 7),
        v_datetime2("2026-12-20", "10:11:12.1234567", 7),
        v_dto("2026-12-20", "10:11:12", 7, 480),
        v_xml("<a>1</a>"),
        v_text("text-body"),
        v_ntext("ntext-body"),
        v_image(&[0xde, 0xad]),
        Some((-42i32).to_le_bytes().to_vec()),
        Some(vec![1u8]),
        // fixed money: high i32 + low u32（无长度前缀）
        {
            let scaled = 123400i64;
            let mut out = ((scaled >> 32) as i32).to_le_bytes().to_vec();
            out.extend_from_slice(&(scaled as u32).to_le_bytes());
            Some(out)
        },
        Some((55000i32).to_le_bytes().to_vec()),
        {
            let mut out = (days_since_1900("2026-12-20") as i32).to_le_bytes().to_vec();
            out.extend_from_slice(&((10 * 3600 + 11 * 60 + 12) * 300u32).to_le_bytes());
            Some(out)
        },
        {
            let mut out = (days_since_1900("2026-12-20") as u16).to_le_bytes().to_vec();
            out.extend_from_slice(&((10 * 60 + 11) as u16).to_le_bytes());
            Some(out)
        },
        None,
    ];
    rows(cols, vec![row])
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "mock_server/protocol.rs"]
mod protocol;
#[allow(unused_imports)] use protocol::*;
#[path = "mock_server/cases.rs"]
mod cases;
#[allow(unused_imports)] use cases::*;
