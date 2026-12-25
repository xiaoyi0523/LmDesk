//! SQL INSERT 生成、流式导出写入器与表/查询导出引擎。

use super::*;

// ---------------------------------------------------------------------------
// SQL INSERT 生成
// ---------------------------------------------------------------------------

/// 按驱动种类选标识符引用风格：mysql/doris/starrocks 反引号，
/// sql_server 方括号，其余（含 clickhouse/cassandra）双引号。
pub fn ident_quote_style(kind: &str) -> IdentQuote {
    match canonical_kind(kind) {
        Some("mysql" | "doris" | "starrocks") => IdentQuote::Backtick,
        Some("sql_server") => IdentQuote::Bracket,
        _ => IdentQuote::DoubleQuote,
    }
}

/// 一个单元格值 → SQL 字面量（按种类选转义规则）：
/// NULL / 数字原样 / 布尔（SQLServer 无布尔字面量，用 1/0）/
/// 带 `$lm_blob` 类型标记的二进制还原为方言二进制字面量（D06）/
/// 字符串单引号转义（MySQL 系与 ClickHouse 另双写反斜杠）/
/// 对象与数组转 JSON 字符串。
/// 普通字符串即使形似 `base64:...` 也按 TEXT 写出，永不改类型；
/// 二进制须先经列类型确认打标记（见 `crate::tag_binary_value`）。
pub fn sql_value_literal(kind: &str, value: &Value) -> String {
    // DB-05：大整数标签写回为裸十进制字面量（不加引号、不丢位）
    if let Some(text) = crate::bigint_text(value) {
        return text.to_string();
    }
    // D06：只有带类型标记的二进制才解码
    if let Some(b64) = crate::blob_base64(value) {
        let canonical = canonical_kind(kind).unwrap_or_default();
        if let Some(bytes) = base64_decode(b64) {
            return binary_sql_literal(canonical, &bytes);
        }
    }
    let canonical = canonical_kind(kind).unwrap_or_default();
    match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(b) => {
            if canonical == "sql_server" {
                if *b { "1" } else { "0" }.to_string()
            } else {
                b.to_string()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => string_literal(canonical, s),
        Value::Array(_) | Value::Object(_) => string_literal(canonical, &value.to_string()),
    }
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Some(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
    for chunk in cleaned.chunks(4) {
        let mut vals = [0u32; 4];
        let mut pad = 0usize;
        for (i, &c) in chunk.iter().enumerate() {
            if c == b'=' {
                pad += 1;
                vals[i] = 0;
                continue;
            }
            let v = val(c)?;
            if pad > 0 {
                return None;
            }
            vals[i] = v;
        }
        if pad > 2 {
            return None;
        }
        let n = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((n >> 16) & 0xff) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if pad < 1 {
            out.push((n & 0xff) as u8);
        }
    }
    Some(out)
}

fn binary_sql_literal(canonical: &str, bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    match canonical {
        "postgres" => format!("'\\x{hex}'"),
        "sql_server" => format!("0x{hex}"),
        // MySQL / SQLite / DuckDB / 其余：X'hex'
        _ => format!("X'{hex}'"),
    }
}

pub(crate) fn string_literal(canonical: &str, value: &str) -> String {
    if matches!(canonical, "mysql" | "doris" | "starrocks" | "clickhouse") {
        // 这些方言反斜杠也是转义符，值尾部的 \ 会吞掉收尾引号，必须双写
        format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
    } else {
        quote_sql_literal(value)
    }
}

/// 拼一条多行 INSERT（以 `;` 结尾）。`rows` 为空返回空串；
/// `columns` 为空时省略列清单。行内值不足列数时以 NULL 补齐。
pub fn build_insert(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    columns: &[String],
    rows: &[Vec<Value>],
) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let style = ident_quote_style(kind);
    let mut sql = format!("INSERT INTO {}", qualified_name(schema, table, style));
    if !columns.is_empty() {
        let cols: Vec<String> = columns.iter().map(|c| quote_ident(c, style)).collect();
        sql.push_str(&format!(" ({})", cols.join(", ")));
    }
    sql.push_str(" VALUES ");
    let tuples: Vec<String> = rows
        .iter()
        .map(|row| {
            let width = if columns.is_empty() { row.len() } else { columns.len() };
            let values: Vec<String> = (0..width)
                .map(|i| sql_value_literal(kind, row.get(i).unwrap_or(&Value::Null)))
                .collect();
            format!("({})", values.join(", "))
        })
        .collect();
    sql.push_str(&tuples.join(", "));
    sql.push(';');
    sql
}

// ---------------------------------------------------------------------------
// 流式导出写入器（CSV / JSON / SQL 共用）
// ---------------------------------------------------------------------------

pub(crate) struct ExportWriter<'a, W: Write> {
    pub(crate) writer: &'a mut W,
    pub(crate) format: ExportFormat,
    pub(crate) kind: String,
    pub(crate) schema: Option<String>,
    pub(crate) table: String,
    pub(crate) columns: Vec<String>,
    /// D06：列类型（与 columns 对齐，空 = 未知）；SQL 导出时
    /// 二进制列的驱动展示串在此打类型标记后才解码。
    pub(crate) column_types: Vec<String>,
    /// column_types 对应的列名（begin 时按扫描列序重排）。
    pub(crate) column_type_names: Vec<String>,
    pub(crate) json_first: bool,
    pub(crate) sql_pending: Vec<Vec<Value>>,
}

impl<'a, W: Write> ExportWriter<'a, W> {
    pub(crate) fn new(
        writer: &'a mut W,
        format: ExportFormat,
        kind: &str,
        schema: Option<&str>,
        table: &str,
    ) -> Self {
        ExportWriter {
            writer,
            format,
            kind: kind.to_string(),
            schema: schema.map(str::to_string),
            table: table.to_string(),
            columns: Vec::new(),
            column_types: Vec::new(),
            column_type_names: Vec::new(),
            json_first: true,
            sql_pending: Vec::new(),
        }
    }

    pub(crate) fn io_err(e: std::io::Error) -> DbError {
        DbError::Other(format!("写入导出文件失败: {e}"))
    }

    /// 列名确定后调用一次：CSV 写表头，JSON 开数组，SQL 只记列名。
    pub(crate) fn begin(&mut self, columns: Vec<String>) -> Result<()> {
        if !self.column_type_names.is_empty() {
            self.column_types = columns.iter().map(|name| {
                self.column_type_names.iter()
                    .position(|n| n.eq_ignore_ascii_case(name))
                    .and_then(|i| self.column_types.get(i).cloned())
                    .unwrap_or_default()
            }).collect();
            self.column_type_names.clear();
        }
        self.columns = columns;
        match self.format {
            ExportFormat::Csv => write_csv_header(self.writer, &self.columns),
            ExportFormat::Json => self.writer.write_all(b"[").map_err(Self::io_err),
            ExportFormat::Sql => Ok(()),
        }
    }

    pub(crate) fn write_rows(&mut self, rows: &[Vec<Value>]) -> Result<()> {
        match self.format {
            ExportFormat::Csv => write_csv_rows(self.writer, rows),
            ExportFormat::Json => {
                // 对象数组流式写：逐行序列化，不拼全表字符串
                for row in rows {
                    let sep: &[u8] = if self.json_first { b"\n" } else { b",\n" };
                    self.json_first = false;
                    self.writer.write_all(sep).map_err(Self::io_err)?;
                    self.writer.write_all(b"{").map_err(Self::io_err)?;
                    for (i, column) in self.columns.iter().enumerate() {
                        if i > 0 {
                            self.writer.write_all(b", ").map_err(Self::io_err)?;
                        }
                        serde_json::to_writer(&mut *self.writer, column)
                            .map_err(|e| DbError::Other(format!("写入导出文件失败: {e}")))?;
                        self.writer.write_all(b": ").map_err(Self::io_err)?;
                        let value = row.get(i).unwrap_or(&Value::Null);
                        serde_json::to_writer(&mut *self.writer, value)
                            .map_err(|e| DbError::Other(format!("写入导出文件失败: {e}")))?;
                    }
                    self.writer.write_all(b"}").map_err(Self::io_err)?;
                }
                Ok(())
            }
            ExportFormat::Sql => {
                if self.column_types.is_empty() {
                    self.sql_pending.extend(rows.iter().cloned());
                } else {
                    // D06：按列类型打二进制标记，文本列原样
                    self.sql_pending.extend(rows.iter().map(|row| {
                        row.iter().enumerate().map(|(i, v)| {
                            match self.column_types.get(i) {
                                Some(ty) => crate::tag_binary_value(ty, v.clone()),
                                None => v.clone(),
                            }
                        }).collect::<Vec<Value>>()
                    }));
                }
                while self.sql_pending.len() >= SQL_INSERT_BATCH {
                    let batch: Vec<Vec<Value>> =
                        self.sql_pending.drain(..SQL_INSERT_BATCH).collect();
                    self.write_insert(&batch)?;
                }
                Ok(())
            }
        }
    }

    pub(crate) fn write_insert(&mut self, rows: &[Vec<Value>]) -> Result<()> {
        let sql = build_insert(
            &self.kind,
            self.schema.as_deref(),
            &self.table,
            &self.columns,
            rows,
        );
        if sql.is_empty() {
            return Ok(());
        }
        self.writer
            .write_all(sql.as_bytes())
            .and_then(|_| self.writer.write_all(b"\n"))
            .map_err(Self::io_err)
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        match self.format {
            ExportFormat::Csv => Ok(()),
            ExportFormat::Json => {
                let tail: &[u8] = if self.json_first { b"]\n" } else { b"\n]\n" };
                self.writer.write_all(tail).map_err(Self::io_err)
            }
            ExportFormat::Sql => {
                let pending = std::mem::take(&mut self.sql_pending);
                self.write_insert(&pending)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 导出引擎
// ---------------------------------------------------------------------------

/// 导出整张表：经 [`DbDriver::table_scan`] 每批 1000 行顺序扫描
/// （P02：无 COUNT、无重复 metadata，keyset 续读优先）、流式写入，
/// 返回实际导出行数（进度口径=已写行，不预查总数）。
/// SQL 格式的 INSERT 目标为该表（带 schema 限定）。
pub async fn export_table<W: Write + Send>(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    format: ExportFormat,
    writer: &mut W,
) -> Result<u64> {
    export_table_with_progress(driver, params, schema, table, format, writer, |_| {}).await
}

/// 同 [`export_table`]，每写完一批回调累计已写行数（进度上报用，
/// 不依赖预查总数）。
pub async fn export_table_with_progress<W: Write + Send>(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    format: ExportFormat,
    writer: &mut W,
    mut on_progress: impl FnMut(u64) + Send,
) -> Result<u64> {
    let mut sink = ExportWriter::new(writer, format, driver.kind(), schema, table);
    // D06：SQL 导出先取列类型确认二进制列；取不到（不支持结构
    // 拉取的种类）则不打标记，值按文本写出而不是猜测改类型。
    if matches!(format, ExportFormat::Sql) {
        if let Ok(info) = crate::sync::fetch_schema(driver, params, driver.kind(), schema).await {
            if let Some(t) = info.tables.iter()
                .find(|t| t.name.eq_ignore_ascii_case(table)) {
                sink.column_types = t.columns.iter().map(|c| c.data_type.clone()).collect();
                // 类型与扫描列序可能不同：begin 时按列名重排（见下）
                sink.column_type_names =
                    t.columns.iter().map(|c| c.name.clone()).collect();
            }
        }
    }
    let mut exported: u64 = 0;
    let mut cursor: Option<String> = None;
    let mut batch_no: u64 = 0;
    loop {
        let result = driver
            .table_scan(params, schema, table, cursor.as_deref(), EXPORT_PAGE_SIZE)
            .await?;
        batch_no += 1;
        if batch_no == 1 {
            // schema 只在首批确定，后续批按首批列序对齐
            sink.begin(result.columns.clone())?;
            sink.write_rows(&result.rows)?;
        } else {
            // B07: 后续批按列名对齐到首批列序；出现新列则终止，避免错位
            for col in &result.columns {
                if !sink.columns.iter().any(|c| c == col) {
                    return Err(DbError::Query(format!(
                        "导出第 {batch_no} 批出现新列 {col}，首批列无法容纳；请缩小范围或改用文档级导出"
                    )));
                }
            }
            if result.columns == sink.columns {
                sink.write_rows(&result.rows)?;
            } else {
                let aligned = align_export_rows(&sink.columns, &result.columns, &result.rows);
                sink.write_rows(&aligned)?;
            }
        }
        exported += result.rows.len() as u64;
        on_progress(exported);
        match result.next_cursor {
            Some(next) if !result.rows.is_empty() => cursor = Some(next),
            _ => break,
        }
    }
    sink.finish()?;
    Ok(exported)
}

/// 按目标列名从源列序映射行（缺失填 Null）。
fn align_export_rows(
    target_cols: &[String],
    source_cols: &[String],
    rows: &[Vec<Value>],
) -> Vec<Vec<Value>> {
    let indices: Vec<Option<usize>> = target_cols
        .iter()
        .map(|name| {
            source_cols
                .iter()
                .position(|c| c.eq_ignore_ascii_case(name))
        })
        .collect();
    rows.iter()
        .map(|row| {
            indices
                .iter()
                .map(|idx| {
                    idx.and_then(|i| row.get(i).cloned())
                        .unwrap_or(Value::Null)
                })
                .collect()
        })
        .collect()
}

/// 导出一条查询的结果：执行后取第一个有列的结果集写入，返回行数。
/// 没有任何有列的结果集（如只执行了写语句）时写格式骨架、返回 0。
/// SQL 格式的 INSERT 目标为占位表名 `query_result`。
pub async fn export_query<W: Write + Send>(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    sql: &str,
    format: ExportFormat,
    writer: &mut W,
) -> Result<u64> {
    let results = driver.execute(params, sql).await?;
    let mut sink = ExportWriter::new(writer, format, driver.kind(), None, "query_result");
    match results.into_iter().find(|r| !r.columns.is_empty()) {
        Some(result) => {
            let rows = result.rows.len() as u64;
            sink.begin(result.columns)?;
            sink.write_rows(&result.rows)?;
            sink.finish()?;
            Ok(rows)
        }
        None => {
            sink.begin(Vec::new())?;
            sink.finish()?;
            Ok(0)
        }
    }
}
