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

// ---------------------------------------------------------------------------
// TDS 协议
// ---------------------------------------------------------------------------

fn packet(ty: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![ty, 1u8]; // type, EndOfMessage
    out.extend_from_slice(&((payload.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // spid
    out.push(1); // packet id
    out.push(0); // window
    out.extend_from_slice(payload);
    out
}

fn b_varchar(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = vec![units.len() as u8];
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}
fn us_varchar(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = (units.len() as u16).to_le_bytes().to_vec();
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn done_token(status: u16, rows: u64) -> Vec<u8> {
    let mut out = vec![0xfdu8];
    out.extend_from_slice(&status.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // cur_cmd
    out.extend_from_slice(&rows.to_le_bytes());
    out
}

fn error_token(code: u32, message: &str) -> Vec<u8> {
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

fn login_ack_token() -> Vec<u8> {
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

fn env_change_db_token() -> Vec<u8> {
    let mut body = vec![1u8]; // Database
    body.extend_from_slice(&b_varchar("app"));
    body.extend_from_slice(&b_varchar("master"));
    let mut out = vec![0xe3u8];
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn col_metadata_token(cols: &[Col]) -> Vec<u8> {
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

fn row_token(cols: &[Col], row: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut out = vec![0xd1u8];
    for (col, cell) in cols.iter().zip(row.iter()) {
        match cell {
            Some(bytes) => out.extend_from_slice(bytes),
            None => out.extend_from_slice(&col.null_bytes),
        }
    }
    out
}

fn prelogin_response() -> Vec<u8> {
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

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn parse_batch(payload: &[u8]) -> String {
    if payload.len() < 4 {
        return String::new();
    }
    let all_headers_len = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    decode_utf16(&payload[all_headers_len.min(payload.len())..])
}

fn parse_rpc(payload: &[u8]) -> String {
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

async fn handle_conn(mut stream: TcpStream, mode: Mode, recorded: Arc<Mutex<Vec<String>>>) {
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

async fn start_mock(mode: Mode) -> (u16, Arc<Mutex<Vec<String>>>) {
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

fn params(port: u16) -> ConnectionParams {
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

#[tokio::test]
async fn mock_full_paths() {
    let (port, recorded) = start_mock(Mode::Normal).await;
    let p = params(port);
    let d = SqlServerDriver;

    d.test_connection(&p).await.unwrap();
    // 缓存连接探活复用
    d.test_connection(&p).await.unwrap();

    let tree = d.metadata_tree(&p).await.unwrap();
    let app = tree.iter().find(|n| n.name == "app").expect("应含 app 库");
    assert_eq!(app.kind, "database");
    let dbo = app.children.iter().find(|n| n.name == "dbo").unwrap();
    assert_eq!(dbo.children.iter().find(|n| n.name == "users").unwrap().kind, "table");
    assert_eq!(dbo.children.iter().find(|n| n.name == "v_users").unwrap().kind, "view");
    assert!(tree.iter().any(|n| n.name == "otherdb" && n.children.is_empty()));

    let dbs = d.list_databases(&p).await.unwrap();
    let app = dbs.iter().find(|n| n.name == "app").unwrap();
    assert_eq!(
        app.children.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["dbo", "analytics"]
    );
    assert!(dbs.iter().find(|n| n.name == "otherdb").unwrap().has_children);
    let tables = d.list_tables(&p, None, Some("dbo")).await.unwrap();
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[1].kind, "view");
    assert_eq!(d.list_tables(&p, None, None).await.unwrap().len(), 3);
    assert!(matches!(
        d.list_tables(&p, None, Some("bad;schema")).await,
        Err(DbError::Query(_))
    ));
    let cols = d.list_columns(&p, None, Some("dbo"), "users").await.unwrap();
    assert_eq!(cols.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["id", "txt", "big"]);
    assert!(matches!(
        d.list_columns(&p, None, None, "bad;table").await,
        Err(DbError::Query(_))
    ));

    let page = d.table_page(&p, Some("dbo"), "users", 1, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.columns, ["id", "txt", "big"]);
    assert_eq!(page.rows[0], vec![json!(1), json!("hello"), json!(-9000000000i64)]);
    let page2 = d.table_page(&p, None, "users", 2, 1).await.unwrap();
    assert_eq!(page2.rows[0][0], json!(2));
    let empty = d.table_page(&p, None, "empty_t", 1, 10).await.unwrap();
    assert_eq!(empty.total, 0);
    assert_eq!(empty.columns, ["a", "b"]);
    assert!(empty.rows.is_empty());

    let results = d
        .execute(&p, "UPDATE users SET txt = 'hello2' WHERE id = 1; SELECT id, txt FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(results[0].affected, 1);
    assert_eq!(results[1].rows[0], vec![json!(1), json!("hello")]);
    assert_eq!(d.execute(&p, "INSERT INTO users VALUES (3, 'x', 4)").await.unwrap()[0].affected, 2);
    assert_eq!(d.execute(&p, "DELETE FROM users WHERE id = 3").await.unwrap()[0].affected, 1);

    // 全类型解码
    let rows = d.execute(&p, "SELECT * FROM all_types").await.unwrap();
    let row = &rows[0].rows[0];
    assert_eq!(row[0], json!(true), "{row:?}");
    assert_eq!(row[1], json!(200));
    assert_eq!(row[2], json!(-300));
    assert_eq!(row[4], json!(-9000000000i64));
    assert_eq!(row[5], json!(1.5));
    assert_eq!(row[6], json!(-2.25));
    assert_eq!(row[7], json!("hello"));
    assert_eq!(row[8], json!("vc-text"));
    assert_eq!(row[11], json!("123e4567-e89b-12d3-a456-426614174000"));
    assert_eq!(row[12], json!("-123.45"));
    assert_eq!(row[13], json!("1.500"));
    assert_eq!(row[14], json!(12.34));
    assert_eq!(row[15], json!(5.5));
    assert_eq!(row[16], json!("00ff10"));
    assert_eq!(row[17], json!("01020304"));
    assert!(row[18].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[19].as_str().unwrap().starts_with("2026-12-20 10:11"), "{row:?}");
    assert_eq!(row[20], json!("2026-12-20"));
    assert!(row[21].as_str().unwrap().starts_with("10:11:12"), "{row:?}");
    assert!(row[22].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[23].as_str().unwrap().contains("2026-12-20"), "{row:?}");
    assert_eq!(row[24], json!("<a>1</a>"));
    assert_eq!(row[25], json!("text-body"));
    assert_eq!(row[26], json!("ntext-body"));
    assert_eq!(row[27], json!("dead"));
    assert_eq!(row[28], json!(-42));
    assert_eq!(row[29], json!(true));
    assert_eq!(row[30], json!(12.34));
    assert_eq!(row[31], json!(5.5));
    assert!(row[32].as_str().unwrap().starts_with("2026-12-20 10:11:12"), "{row:?}");
    assert!(row[33].as_str().unwrap().starts_with("2026-12-20 10:11"), "{row:?}");
    assert_eq!(row[34], serde_json::Value::Null);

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

    // 固定会话：事务状态回读 + close 时回滚
    let mut session = d.open_session(&p).await.unwrap();
    assert_eq!(session.server_id().as_deref(), Some("4242"));
    assert_eq!(session.kind(), "sql_server");
    session.execute("BEGIN TRANSACTION; INSERT INTO users VALUES (9, 's', 1)").await.unwrap();
    assert!(session.state().in_transaction);
    assert_eq!(session.state().database.as_deref(), Some("app"));
    let r = session.execute("SELECT id, txt FROM users").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    session.ping().await.unwrap();
    session.close().await.unwrap();
    assert!(!session.state().connected);
    assert!(recorded.lock().unwrap().iter().any(|s| s == "ROLLBACK"));
    drop(session);

    // KILL：成功 / 服务端拒绝 / 非法 id
    assert!(d.cancel_server_query(&p, "4242").await.unwrap());
    assert!(matches!(d.cancel_server_query(&p, "9999").await, Err(DbError::Query(_))));
    assert!(matches!(d.cancel_server_query(&p, "x; DROP").await, Err(DbError::Query(_))));

    assert!(lm_driver_sqlserver::evict_cached_connection(&p));
    assert!(!lm_driver_sqlserver::evict_cached_connection(&p));
    d.test_connection(&p).await.unwrap();
    lm_driver_sqlserver::clear_connection_cache();
    d.test_connection(&p).await.unwrap();

    // 登录失败 -> 连接错误
    let mut bad = p.clone();
    bad.asset_id = Some(format!("lm-mock-mssql-bad-{port}"));
    bad.username = Some("baduser".into());
    assert!(matches!(d.test_connection(&bad).await, Err(DbError::Connection(_))));
}

#[tokio::test]
async fn mock_empty_databases_fallback() {
    let (port, _recorded) = start_mock(Mode::EmptyDatabases).await;
    let p = params(port);
    let d = SqlServerDriver;
    // sys.databases 为空时回退到当前库节点
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "app");
    assert!(!tree[0].children.is_empty());
    let dbs = d.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0].name, "app");
    assert_eq!(dbs[0].children.len(), 2);
}
