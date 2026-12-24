use super::*;

// ---------------------------------------------------------------------------
// Cassandra 原生协议 mock 服务器（v4 帧）
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct MockCfg {
    pub(super) auth_required: bool,
    pub(super) queries: Mutex<Vec<String>>,
}

pub(super) struct MockServer {
    pub(super) port: u16,
    pub(super) cfg: Arc<MockCfg>,
}

pub(super) fn w_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
pub(super) fn w_long_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as i32).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
pub(super) fn w_bytes(out: &mut Vec<u8>, b: Option<&[u8]>) {
    match b {
        Some(b) => {
            out.extend_from_slice(&(b.len() as i32).to_be_bytes());
            out.extend_from_slice(b);
        }
        None => out.extend_from_slice(&(-1i32).to_be_bytes()),
    }
}
pub(super) fn w_short_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u16).to_be_bytes());
    out.extend_from_slice(b);
}

/// 列类型编码：(type_id, 附加参数字节)
pub(super) fn type_bytes(ty: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let id: u16 = match ty {
        "ascii" => 0x0001,
        "bigint" => 0x0002,
        "blob" => 0x0003,
        "boolean" => 0x0004,
        "counter" => 0x0005,
        "decimal" => 0x0006,
        "double" => 0x0007,
        "float" => 0x0008,
        "int" => 0x0009,
        "text" => 0x000d,
        "timestamp" => 0x000b,
        "uuid" => 0x000c,
        "varchar" => 0x000d,
        "varint" => 0x000e,
        "timeuuid" => 0x000f,
        "inet" => 0x0010,
        "date" => 0x0011,
        "time" => 0x0012,
        "smallint" => 0x0013,
        "tinyint" => 0x0014,
        "duration" => 0x0015,
        _ => panic!("unknown type {ty}"),
    };
    out.extend_from_slice(&id.to_be_bytes());
    out
}

#[derive(Clone)]
pub(super) enum ColType {
    Simple(&'static str),
    List(Box<ColType>),
    Set(Box<ColType>),
    Map(Box<ColType>, Box<ColType>),
    Tuple(Vec<ColType>),
    Udt(&'static str, &'static str, Vec<(&'static str, ColType)>),
}

pub(super) fn write_col_type(out: &mut Vec<u8>, ty: &ColType) {
    match ty {
        ColType::Simple(name) => out.extend_from_slice(&type_bytes(name)),
        ColType::List(inner) => {
            out.extend_from_slice(&0x0020u16.to_be_bytes());
            write_col_type(out, inner);
        }
        ColType::Map(k, v) => {
            out.extend_from_slice(&0x0021u16.to_be_bytes());
            write_col_type(out, k);
            write_col_type(out, v);
        }
        ColType::Set(inner) => {
            out.extend_from_slice(&0x0022u16.to_be_bytes());
            write_col_type(out, inner);
        }
        ColType::Udt(ks, name, fields) => {
            out.extend_from_slice(&0x0030u16.to_be_bytes());
            w_string(out, ks);
            w_string(out, name);
            out.extend_from_slice(&(fields.len() as u16).to_be_bytes());
            for (fname, fty) in fields {
                w_string(out, fname);
                write_col_type(out, fty);
            }
        }
        ColType::Tuple(items) => {
            out.extend_from_slice(&0x0031u16.to_be_bytes());
            out.extend_from_slice(&(items.len() as u16).to_be_bytes());
            for item in items {
                write_col_type(out, item);
            }
        }
    }
}

pub(super) type Cell = Option<Vec<u8>>;
pub(super) type RowData = Vec<Cell>;

pub(super) fn text_cell_bytes(s: &str) -> Cell {
    Some(s.as_bytes().to_vec())
}
pub(super) fn int_cell_bytes(v: i32) -> Cell {
    Some(v.to_be_bytes().to_vec())
}

/// RESULT Rows 帧体。paging_offset 为 Some 时带 has_more + paging state。
pub(super) fn rows_body(
    ks: &str,
    table: &str,
    cols: &[(&str, ColType)],
    rows: &[RowData],
    paging_offset: Option<i32>,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&2i32.to_be_bytes()); // kind Rows
    let flags: i32 = if paging_offset.is_some() { 0x0002 } else { 0 };
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&(cols.len() as i32).to_be_bytes());
    if let Some(offset) = paging_offset {
        w_bytes(&mut out, Some(&offset.to_be_bytes()));
    }
    for (name, ty) in cols {
        w_string(&mut out, ks);
        w_string(&mut out, table);
        w_string(&mut out, name);
        write_col_type(&mut out, ty);
    }
    out.extend_from_slice(&(rows.len() as i32).to_be_bytes());
    for row in rows {
        for cell in row {
            w_bytes(&mut out, cell.as_deref());
        }
    }
    out
}

pub(super) fn void_body() -> Vec<u8> {
    1i32.to_be_bytes().to_vec()
}

pub(super) fn error_body(code: i32, msg: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&code.to_be_bytes());
    w_string(&mut out, msg);
    out
}

pub(super) fn frame(stream: i16, opcode: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x84, 0];
    out.extend_from_slice(&stream.to_be_bytes());
    out.push(opcode);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

pub(super) struct Reader<'a> {
    pub(super) buf: &'a [u8],
    pub(super) pos: usize,
}
impl<'a> Reader<'a> {
    pub(super) fn u8(&mut self) -> u8 {
        let v = self.buf.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        v
    }
    pub(super) fn u16(&mut self) -> u16 {
        let v = u16::from_be_bytes([
            self.buf.get(self.pos).copied().unwrap_or(0),
            self.buf.get(self.pos + 1).copied().unwrap_or(0),
        ]);
        self.pos += 2;
        v
    }
    pub(super) fn i32(&mut self) -> i32 {
        let mut b = [0u8; 4];
        for (i, byte) in b.iter_mut().enumerate() {
            *byte = self.buf.get(self.pos + i).copied().unwrap_or(0);
        }
        self.pos += 4;
        i32::from_be_bytes(b)
    }
    pub(super) fn bytes(&mut self) -> Option<Vec<u8>> {
        let len = self.i32();
        if len < 0 {
            return None;
        }
        let start = self.pos;
        self.pos += len as usize;
        Some(self.buf.get(start..self.pos).unwrap_or(&[]).to_vec())
    }
    pub(super) fn short_bytes(&mut self) -> Vec<u8> {
        let len = self.u16() as usize;
        let start = self.pos;
        self.pos += len;
        self.buf.get(start..self.pos).unwrap_or(&[]).to_vec()
    }
    pub(super) fn string(&mut self) -> String {
        String::from_utf8_lossy(&self.short_bytes()).into_owned()
    }
    pub(super) fn long_string(&mut self) -> String {
        String::from_utf8_lossy(&self.bytes().unwrap_or_default()).into_owned()
    }
}

/// 解析 QUERY/EXECUTE 的 query params，返回 (page_size, paging_offset)。
pub(super) fn parse_query_params(r: &mut Reader) -> (Option<i32>, Option<i32>) {
    let _consistency = r.u16();
    let flags = r.u8();
    if flags & 0x01 != 0 {
        let count = r.u16();
        for _ in 0..count {
            if flags & 0x40 != 0 {
                let _name = r.string();
            }
            let _value = r.bytes();
        }
    }
    let page_size = if flags & 0x04 != 0 { Some(r.i32()) } else { None };
    let paging = if flags & 0x08 != 0 {
        r.bytes()
            .filter(|b| b.len() == 4)
            .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    } else {
        None
    };
    (page_size, paging)
}

pub(super) fn paged(
    ks: &str,
    table: &str,
    cols: &[(&str, ColType)],
    all_rows: Vec<RowData>,
    page_size: Option<i32>,
    paging_offset: Option<i32>,
) -> Vec<u8> {
    let offset = paging_offset.unwrap_or(0).max(0) as usize;
    let size = page_size.filter(|s| *s > 0).map(|s| s as usize);
    match size {
        Some(size) if offset + size < all_rows.len() => {
            let slice = &all_rows[offset..offset + size];
            rows_body(ks, table, cols, slice, Some((offset + size) as i32))
        }
        Some(size) => {
            let end = (offset + size).min(all_rows.len());
            let slice = if offset <= all_rows.len() {
                &all_rows[offset..end]
            } else {
                &[]
            };
            rows_body(ks, table, cols, slice, None)
        }
        None => rows_body(ks, table, cols, &all_rows, None),
    }
}

pub(super) fn uuid_bytes() -> Vec<u8> {
    vec![
        0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x42, 0x34, 0x92, 0x34, 0x12, 0x34, 0x56, 0x78, 0x9a,
        0xbc,
    ]
}

pub(super) fn collection_bytes(items: &[Cell]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as i32).to_be_bytes());
    for item in items {
        w_bytes(&mut out, item.as_deref());
    }
    out
}

pub(super) fn alltypes_row() -> (Vec<(&'static str, ColType)>, RowData) {
    use ColType::*;
    let cols: Vec<(&str, ColType)> = vec![
        ("c_ascii", Simple("ascii")),
        ("c_bigint", Simple("bigint")),
        ("c_blob", Simple("blob")),
        ("c_bool", Simple("boolean")),
        ("c_counter", Simple("counter")),
        ("c_decimal", Simple("decimal")),
        ("c_double", Simple("double")),
        ("c_float", Simple("float")),
        ("c_inet", Simple("inet")),
        ("c_int", Simple("int")),
        ("c_list", List(Box::new(Simple("int")))),
        (
            "c_map",
            Map(Box::new(Simple("varchar")), Box::new(Simple("int"))),
        ),
        ("c_set", Set(Box::new(Simple("varchar")))),
        ("c_text", Simple("text")),
        ("c_ts", Simple("timestamp")),
        ("c_timeuuid", Simple("timeuuid")),
        ("c_uuid", Simple("uuid")),
        ("c_varchar", Simple("varchar")),
        ("c_varint", Simple("varint")),
        ("c_date", Simple("date")),
        ("c_time", Simple("time")),
        ("c_smallint", Simple("smallint")),
        ("c_tinyint", Simple("tinyint")),
        ("c_duration", Simple("duration")),
        (
            "c_tuple",
            Tuple(vec![Simple("int"), Simple("varchar")]),
        ),
        (
            "c_map_dup",
            Map(Box::new(Simple("int")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_uuid",
            Map(Box::new(Simple("uuid")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_timeuuid",
            Map(Box::new(Simple("timeuuid")), Box::new(Simple("varchar"))),
        ),
        (
            "c_map_inet",
            Map(Box::new(Simple("inet")), Box::new(Simple("varchar"))),
        ),
        (
            "c_udt",
            Udt(
                "app_ks",
                "addr",
                vec![("city", Simple("varchar")), ("zip", Simple("int"))],
            ),
        ),
        ("c_null", Simple("varchar")),
    ];
    // decimal: scale i32 + varint bytes(12345)
    let mut decimal = Vec::new();
    decimal.extend_from_slice(&2i32.to_be_bytes());
    decimal.extend_from_slice(&[0x30, 0x39]);
    // duration: vint(zigzag) months=1 days=2 nanos=3
    let duration = vec![0x02, 0x04, 0x06];
    // tuple: 逐元素 bytes
    let mut tuple = Vec::new();
    w_bytes(&mut tuple, Some(&7i32.to_be_bytes()));
    w_bytes(&mut tuple, Some(b"seven"));
    // map dup keys
    let mut map_dup = Vec::new();
    map_dup.extend_from_slice(&2i32.to_be_bytes());
    for v in ["a", "b"] {
        w_bytes(&mut map_dup, Some(&1i32.to_be_bytes()));
        w_bytes(&mut map_dup, Some(v.as_bytes()));
    }
    let mut map_uuid = Vec::new();
    map_uuid.extend_from_slice(&1i32.to_be_bytes());
    w_bytes(&mut map_uuid, Some(&uuid_bytes()));
    w_bytes(&mut map_uuid, Some(b"u"));
    let mut map_inet = Vec::new();
    map_inet.extend_from_slice(&1i32.to_be_bytes());
    w_bytes(&mut map_inet, Some(&[10, 0, 0, 1]));
    w_bytes(&mut map_inet, Some(b"ip"));
    let mut udt = Vec::new();
    w_bytes(&mut udt, Some("武汉".as_bytes()));
    w_bytes(&mut udt, None);
    let row: RowData = vec![
        text_cell_bytes("ascii-val"),
        Some(9_000_000_000i64.to_be_bytes().to_vec()),
        Some(vec![1, 2, 3]),
        Some(vec![1]),
        Some(42i64.to_be_bytes().to_vec()),
        Some(decimal),
        Some(2.5f64.to_be_bytes().to_vec()),
        Some(0.5f32.to_be_bytes().to_vec()),
        Some(vec![192, 168, 1, 1]),
        int_cell_bytes(-7),
        Some(collection_bytes(&[int_cell_bytes(1), int_cell_bytes(2)])),
        Some({
            let mut m = Vec::new();
            m.extend_from_slice(&1i32.to_be_bytes());
            w_bytes(&mut m, Some(b"k"));
            w_bytes(&mut m, Some(&1i32.to_be_bytes()));
            m
        }),
        Some(collection_bytes(&[text_cell_bytes("s1")])),
        text_cell_bytes("text-val"),
        Some(0i64.to_be_bytes().to_vec()),
        Some(uuid_bytes()),
        Some(uuid_bytes()),
        text_cell_bytes("varchar-val"),
        Some(vec![0x01, 0x00]),
        Some((1u32 << 31).to_be_bytes().to_vec()),
        Some(3_723_500_000_000i64.to_be_bytes().to_vec()),
        Some(3i16.to_be_bytes().to_vec()),
        Some(vec![0xfc]),
        Some(duration),
        Some(tuple),
        Some(map_dup),
        Some(map_uuid.clone()),
        Some(map_uuid),
        Some(map_inet),
        Some(udt),
        None,
    ];
    (cols, row)
}
