//! 标识符引用、分页、只读守卫、危险语句判定与 SQL 拆分。

use super::*;

// ---------------------------------------------------------------------------
// 辅助工具
// ---------------------------------------------------------------------------

/// 标识符引用风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentQuote {
    /// MySQL / Doris / StarRocks 等：`反引号`
    Backtick,
    /// PostgreSQL / SQLite / DuckDB 等 ANSI 风格："双引号"
    DoubleQuote,
    /// SQL Server：[方括号]
    Bracket,
}

/// 引用一个标识符（表名/列名等），内部的引用符按各方言规则转义，
/// 防止标识符注入。注意：这只用于标识符，值参数仍应走绑定参数。
pub fn quote_ident(ident: &str, style: IdentQuote) -> String {
    match style {
        IdentQuote::Backtick => format!("`{}`", ident.replace('`', "``")),
        IdentQuote::DoubleQuote => format!("\"{}\"", ident.replace('"', "\"\"")),
        IdentQuote::Bracket => format!("[{}]", ident.replace(']', "]]")),
    }
}

/// MySQL 风格标识符引用（反引号）。
pub fn quote_mysql_ident(ident: &str) -> String {
    quote_ident(ident, IdentQuote::Backtick)
}

/// ANSI 风格标识符引用（双引号，PostgreSQL/SQLite 等）。
pub fn quote_ansi_ident(ident: &str) -> String {
    quote_ident(ident, IdentQuote::DoubleQuote)
}

/// SQL Server 风格标识符引用（方括号）。
pub fn quote_sqlserver_ident(ident: &str) -> String {
    quote_ident(ident, IdentQuote::Bracket)
}

/// 拼限定名：`schema.table`（schema 为空/None 时只有表名），两段都做引用。
pub fn qualified_name(schema: Option<&str>, table: &str, style: IdentQuote) -> String {
    match schema.map(str::trim).filter(|s| !s.is_empty()) {
        Some(schema) => format!(
            "{}.{}",
            quote_ident(schema, style),
            quote_ident(table, style)
        ),
        None => quote_ident(table, style),
    }
}

/// 默认每页行数。
pub const DEFAULT_PAGE_SIZE: u32 = 50;
/// 每页行数上限（防止一次拉爆内存）。
pub const MAX_PAGE_SIZE: u32 = 1000;

/// 归一化分页参数：`page` 至少为 1；`page_size` 为 0 时取默认值，
/// 超过上限时截断。返回 `(page, page_size)`。
pub fn normalize_page(page: u32, page_size: u32) -> (u32, u32) {
    let page = page.max(1);
    let page_size = if page_size == 0 {
        DEFAULT_PAGE_SIZE
    } else {
        page_size.min(MAX_PAGE_SIZE)
    };
    (page, page_size)
}

/// 分页偏移量（`page` 从 1 开始，传 0 按第 1 页算）。
pub fn page_offset(page: u32, page_size: u32) -> u64 {
    let (page, page_size) = normalize_page(page, page_size);
    u64::from(page - 1) * u64::from(page_size)
}

/// 总页数（`total <= 0` 时为 0）。
pub fn total_pages(total: i64, page_size: u32) -> u64 {
    if total <= 0 {
        return 0;
    }
    let (_, page_size) = normalize_page(1, page_size);
    (total as u64).div_ceil(u64::from(page_size))
}

/// 转义 LIKE 通配符（配合 `ESCAPE '\'` 使用），供元数据搜索拼 pattern。
pub fn escape_like(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for ch in term.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 判断一条 SQL 是否为只读查询（SELECT / SHOW / DESCRIBE / EXPLAIN /
/// WITH / PRAGMA 开头，忽略前导空白与注释）。
pub fn is_read_query(sql: &str) -> bool {
    let mut rest = sql.trim_start();
    loop {
        if let Some(stripped) = rest.strip_prefix("--") {
            match stripped.find('\n') {
                Some(idx) => rest = stripped[idx + 1..].trim_start(),
                None => return false,
            }
        } else if let Some(stripped) = rest.strip_prefix("/*") {
            match stripped.find("*/") {
                Some(idx) => rest = stripped[idx + 2..].trim_start(),
                None => return false,
            }
        } else {
            break;
        }
    }
    let keyword: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        keyword.as_str(),
        "select" | "show" | "describe" | "desc" | "explain" | "with" | "pragma" | "values"
    )
}

// ---------------------------------------------------------------------------
// 只读模式守卫 / 危险语句判定 / 查询行数上限
//
// 只读标志由配置编辑器存入连接 extra.config.readonly（透传进
// ConnectionParams.extra）；各驱动 execute 执行前调用 ensure_readonly_sql，
// 命令层对非 SQL 写操作（Redis/Mongo 等）调用 ensure_writable。
// ---------------------------------------------------------------------------

impl ConnectionParams {
    /// 该连接是否开启只读模式（extra.config.readonly 或 extra.readonly 为 true）。
    pub fn is_readonly(&self) -> bool {
        let flag = |v: Option<&serde_json::Value>| {
            matches!(v, Some(serde_json::Value::Bool(true)))
                || matches!(v.and_then(serde_json::Value::as_str), Some("true") | Some("1"))
        };
        flag(self.extra.get("config").and_then(|c| c.get("readonly")))
            || flag(self.extra.get("readonly"))
    }
}

/// 去掉字符串字面量与注释后的 SQL（判定关键字时避免误伤字面量内容）。
pub(crate) fn strip_sql_literals(sql: &str) -> String {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        match ch {
            '\'' | '"' | '`' => {
                // 跳过引号内容（'' / \' 转义），保留一个空格防词粘连
                out.push(' ');
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                        continue;
                    }
                    if chars[i] == ch {
                        if chars.get(i + 1) == Some(&ch) {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '-' if next == Some('-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                out.push(' ');
            }
            '/' if next == Some('*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                out.push(' ');
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// SQL 词元（小写字母/数字/下划线词），供关键字判定。
pub(crate) fn sql_words(sql: &str) -> Vec<String> {
    strip_sql_literals(sql)
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// 一条语句的首关键字（小写，跳过前导括号/空白/注释）。
pub fn first_keyword(sql: &str) -> String {
    let stripped = strip_sql_literals(sql);
    stripped
        .trim_start_matches(|c: char| c.is_whitespace() || c == '(')
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// 判断一条语句是否为写语句（DML/DDL/权限/会话变更等）。
/// 只读放行：SELECT/SHOW/DESCRIBE/EXPLAIN（不含 ANALYZE 写）/VALUES/
/// TABLE/USE、只读 PRAGMA、纯 SELECT 的 WITH。
/// 拦截：INSERT/UPDATE/DELETE/MERGE/REPLACE/CREATE/ALTER/DROP/TRUNCATE/
/// GRANT/REVOKE/CALL/COPY/SET/VACUUM/ATTACH/DETACH/REINDEX/ANALYZE/
/// 数据修改 CTE、SELECT ... INTO、赋值型 PRAGMA、未知开头一律按写处理。
pub fn is_write_statement(sql: &str) -> bool {
    let keyword = first_keyword(sql);
    let words = sql_words(sql);
    match keyword.as_str() {
        "select" | "table" | "values" => {
            // SELECT ... INTO 建表/写文件/写变量，按写处理
            words.iter().any(|w| w == "into")
        }
        "show" | "describe" | "desc" | "use" => false,
        "explain" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "insert" | "update" | "delete" | "merge" | "replace" | "create" | "drop"
            )
        }),
        "with" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "insert" | "update" | "delete" | "merge" | "replace" | "into"
            )
        }),
        "pragma" => {
            // PRAGMA name / PRAGMA name(arg) 只读；PRAGMA name = value 为写
            strip_sql_literals(sql).contains('=')
        }
        "" => false,
        _ => true,
    }
}

/// 只读模式拦截文案（统一口径，前端直接展示）。
pub fn readonly_blocked_message(what: &str) -> String {
    format!(
        "该连接已开启只读模式，已拦截{what}。如需写入，请在连接配置中关闭「只读模式」后重试"
    )
}

/// 只读连接执行 SQL 前校验：任一语句为写语句即拒绝（整批不执行）。
pub fn ensure_readonly_sql(params: &ConnectionParams, sql: &str) -> Result<()> {
    if !params.is_readonly() {
        return Ok(());
    }
    for stmt in split_sql_statements(sql) {
        if is_write_statement(&stmt) {
            let keyword = first_keyword(&stmt).to_ascii_uppercase();
            return Err(DbError::Query(readonly_blocked_message(&format!(
                "写语句（{keyword}）"
            ))));
        }
    }
    Ok(())
}

/// 只读连接的非 SQL 写操作校验（Redis 写命令、Mongo 改校验器、导入等）。
pub fn ensure_writable(params: &ConnectionParams, what: &str) -> Result<()> {
    if params.is_readonly() {
        return Err(DbError::Query(readonly_blocked_message(what)));
    }
    Ok(())
}

/// Redis 只读命令白名单（只读模式下 execute 只放行这些）。
pub(crate) const REDIS_READONLY_COMMANDS: &[&str] = &[
    "GET", "MGET", "GETRANGE", "STRLEN", "TYPE", "TTL", "PTTL", "EXISTS", "KEYS", "SCAN",
    "HGET", "HMGET", "HGETALL", "HKEYS", "HVALS", "HLEN", "HEXISTS", "HSCAN", "HSTRLEN",
    "LRANGE", "LLEN", "LINDEX", "SMEMBERS", "SCARD", "SISMEMBER", "SSCAN", "SRANDMEMBER",
    "ZRANGE", "ZREVRANGE", "ZCARD", "ZSCORE", "ZSCAN", "ZCOUNT", "XRANGE", "XREVRANGE",
    "XLEN", "XINFO", "JSON.GET", "JSON.TYPE", "INFO", "PING", "ECHO", "TIME", "DBSIZE",
    "MEMORY", "OBJECT", "BITCOUNT", "GETBIT", "PFCOUNT", "GEOPOS", "GEODIST", "SORT_RO",
];

/// 只读连接执行 Redis 命令前校验（命令名大小写不敏感）。
pub fn ensure_readonly_redis_command(params: &ConnectionParams, command: &str) -> Result<()> {
    if !params.is_readonly() {
        return Ok(());
    }
    let upper = command.trim().to_ascii_uppercase();
    if REDIS_READONLY_COMMANDS.contains(&upper.as_str()) {
        Ok(())
    } else {
        Err(DbError::Query(readonly_blocked_message(&format!(
            "Redis 写命令（{upper}）"
        ))))
    }
}

/// 危险语句判定（执行前确认用）：DROP/TRUNCATE 一律危险；
/// DELETE/UPDATE 无 WHERE 危险。返回危险说明，None 为不危险。
pub fn dangerous_statement(sql: &str) -> Option<String> {
    for stmt in split_sql_statements(sql) {
        let keyword = first_keyword(&stmt);
        let words = sql_words(&stmt);
        let has_where = words.iter().any(|w| w == "where");
        match keyword.as_str() {
            "drop" => return Some("DROP 将删除表/库等对象且不可恢复".to_string()),
            "truncate" => return Some("TRUNCATE 将清空整张表且不可恢复".to_string()),
            "delete" if !has_where => {
                return Some("DELETE 没有 WHERE 条件，将删除全表数据".to_string())
            }
            "update" if !has_where => {
                return Some("UPDATE 没有 WHERE 条件，将更新全表数据".to_string())
            }
            _ => {}
        }
    }
    None
}

/// 语句是否回行（审计 R01）：只读查询，或 INSERT/UPDATE/DELETE ...
/// RETURNING（SQLite/PG/DuckDB 同语句返回真实主键，驱动必须 fetch
/// 取行而非 execute 丢弃）。字面量里的 returning 不误判；写判定仍按
/// is_write_statement，RETURNING 不改变写属性。
pub fn returns_rows(sql: &str) -> bool {
    if is_read_query(sql) {
        return true;
    }
    matches!(first_keyword(sql).as_str(), "insert" | "update" | "delete")
        && sql_words(sql).iter().any(|w| w == "returning")
}

/// 多语句批次执行后事务是否仍打开（审计 R02）：驱动在批次中途报错时
/// 据此在同一连接上先 ROLLBACK 再归还池连接，禁止未提交事务与锁残留
/// 到下一个借用者。BEGIN（含 IMMEDIATE/DEFERRED/EXCLUSIVE/TRANSACTION）
/// 与 START TRANSACTION 打开；COMMIT/ROLLBACK/END 关闭；其余保持原状。
/// 只看首关键字并剥字面量，字符串里的 BEGIN/COMMIT 不误判。
pub fn tx_open_after(open: bool, stmt: &str) -> bool {
    match first_keyword(stmt).as_str() {
        "begin" | "start" => true,
        "commit" | "rollback" | "end" => false,
        _ => open,
    }
}

/// 单次查询默认行数上限（设置未填/填错时用）。
pub const DEFAULT_QUERY_ROW_LIMIT: usize = 1000;
/// 单次查询行数上限的硬顶（防设置填天文数字打爆内存）。
pub const MAX_QUERY_ROW_LIMIT: usize = 100_000;

/// 解析设置里的查询行数上限（可能是 "1000" / "\"1000\"" / 数字 JSON）。
/// 空、0、负数、无法解析时回退默认值；超过硬顶截到硬顶。
pub fn parse_query_row_limit(raw: Option<&str>) -> usize {
    let parsed = raw.and_then(|v| {
        let v = v.trim().trim_matches('"').trim();
        v.parse::<i64>().ok()
    });
    match parsed {
        Some(n) if n > 0 => (n as usize).min(MAX_QUERY_ROW_LIMIT),
        _ => DEFAULT_QUERY_ROW_LIMIT,
    }
}

/// 把结果集行数截断到上限并打标记，返回被截断的结果集个数。
pub fn truncate_results(results: &mut [QueryResult], limit: usize) -> usize {
    let mut truncated = 0;
    for result in results.iter_mut() {
        if result.rows.len() > limit {
            result.rows.truncate(limit);
            result.truncated = true;
            result.row_limit = Some(limit);
            truncated += 1;
        }
    }
    truncated
}

/// 单次查询（全部语句共享）结果总字节预算（P03）：行数上限之外再
/// 封顶 IPC/前端内存，BLOB/TEXT/JSON 宽列不再轻易冲到几十 MB。
pub const MAX_RESULT_TOTAL_BYTES: usize = 16 * 1024 * 1024;
/// 单字段预览阈值（P03）：超过只回预览并标注 truncated_cells，
/// 预览值绝不能当原值回写更新（前端据此拦截，见 tauri.js 提示）。
pub const MAX_CELL_PREVIEW_BYTES: usize = 64 * 1024;
const CELL_TRUNCATED_MARKER: &str = "\n…[已截断：字段超过 64KiB，仅预览，不可当原值更新]";

/// JSON 字符串序列化字节数（含引号与转义），不实际序列化。
fn json_string_bytes(text: &str) -> usize {
    let mut total = 2usize;
    for ch in text.chars() {
        total = total.saturating_add(match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if (c as u32) < 0x20 => 6, // \u00XX
            c => c.len_utf8(),
        });
    }
    total
}

/// 估算一个 JSON 值的序列化字节占用（D09）：对象键、冒号、逗号、
/// 字符串转义全部计入，计数饱和防溢出；超过 cap 即提前停，
/// 避免为估算再遍历/序列化整个大值。返回值不小于真实序列化长度。
pub fn value_approx_bytes(value: &serde_json::Value, cap: usize) -> usize {
    use serde_json::Value;
    let mut total = 0usize;
    let mut stack: Vec<&Value> = vec![value];
    while let Some(v) = stack.pop() {
        let charge = match v {
            Value::Null => 4,
            Value::Bool(b) => if *b { 4 } else { 5 },
            Value::Number(n) => n.to_string().len(),
            Value::String(s) => json_string_bytes(s),
            Value::Array(a) => {
                stack.extend(a.iter());
                // [] + 元素间逗号
                2usize.saturating_add(a.len().saturating_sub(1))
            }
            Value::Object(o) => {
                stack.extend(o.values());
                // {} + 键（引号/转义）+ 冒号 + 键值对间逗号；
                // 键长必须进返回值，不能被外层赋值覆盖（D09 原 bug）
                let mut charge = 2usize.saturating_add(o.len().saturating_sub(1));
                for key in o.keys() {
                    charge = charge
                        .saturating_add(json_string_bytes(key))
                        .saturating_add(1);
                    if charge > cap {
                        return total.saturating_add(charge);
                    }
                }
                charge
            }
        };
        total = total.saturating_add(charge);
        if total > cap { return total; }
    }
    total
}

fn truncate_cell(value: &mut serde_json::Value, limit: usize) -> bool {
    use serde_json::Value;
    if value_approx_bytes(value, limit) <= limit { return false; }
    match value {
        Value::String(s) => {
            let keep = limit.saturating_sub(CELL_TRUNCATED_MARKER.len());
            let mut end = keep.min(s.len());
            while end > 0 && !s.is_char_boundary(end) { end -= 1; }
            s.truncate(end);
            s.push_str(CELL_TRUNCATED_MARKER);
        }
        other => {
            // 非字符串大值不做全量序列化预览，只给占位说明（原值未回传）。
            *other = Value::String(format!(
                "[已截断：字段超过 {}KiB，仅预览不可用，不可当原值更新]",
                limit / 1024
            ));
        }
    }
    true
}

/// 跨语句共享的结果字节预算（P03）。驱动流式逐行 admit_row 停拉；
/// 非流式驱动在命令层 apply_all 兜底封顶。两种路径标记口径一致。
#[derive(Debug, Clone)]
pub struct ResultBudget {
    total: usize,
    cell_limit: usize,
    used: usize,
}

impl Default for ResultBudget {
    fn default() -> Self { Self::new(MAX_RESULT_TOTAL_BYTES, MAX_CELL_PREVIEW_BYTES) }
}

impl ResultBudget {
    pub fn new(total: usize, cell_limit: usize) -> Self {
        Self { total, cell_limit, used: 0 }
    }
    pub fn remaining(&self) -> usize { self.total.saturating_sub(self.used) }
    pub fn used(&self) -> usize { self.used }

    /// 计入列名占用（每结果集一次）。
    pub fn charge_columns(&mut self, columns: &[String]) {
        self.used = columns.iter().fold(self.used, |acc, c| {
            acc.saturating_add(json_string_bytes(c)).saturating_add(1)
        });
    }

    /// 逐行准入：先截单字段，再看整行是否装得进剩余预算。
    /// 装不进返回 false（调用方停拉并标 byte_truncated）；
    /// 首行装不进时把字符串字段继续缩到装得下，避免整行丢失。
    pub fn admit_row(&mut self, row: &mut Vec<serde_json::Value>,
                     truncated_cells: &mut usize, is_first_row: bool) -> bool {
        for cell in row.iter_mut() {
            if truncate_cell(cell, self.cell_limit) { *truncated_cells += 1; }
        }
        let mut row_bytes: usize = row.iter().fold(0usize, |acc, c| {
            acc.saturating_add(value_approx_bytes(c, self.total))
        });
        if row_bytes > self.remaining() {
            if !is_first_row || self.remaining() == 0 { return false; }
            // 首行超宽：逐个把最长字符串字段对半缩，直到装得下或只剩标记。
            loop {
                let Some((idx, _)) = row.iter().enumerate()
                    .filter_map(|(i, c)| c.as_str().map(|s| (i, s.len())))
                    .max_by_key(|(_, len)| *len) else { break };
                let cur = row[idx].as_str().unwrap_or_default().len();
                if cur <= CELL_TRUNCATED_MARKER.len() + 8 { break; }
                let target = (cur / 2).max(CELL_TRUNCATED_MARKER.len() + 8);
                if truncate_cell(&mut row[idx], target) {
                    // 已计过截断的不重复计
                }
                row_bytes = row.iter().fold(0usize, |acc, c| {
                    acc.saturating_add(value_approx_bytes(c, self.total))
                });
                if row_bytes <= self.remaining() { break; }
            }
            if row_bytes > self.remaining() { return false; }
        }
        self.used = self.used.saturating_add(row_bytes);
        true
    }

    /// 对已物化的多语句结果整体封顶（共享同一预算）：逐集逐行保留
    /// 前缀，超预算丢后续行并标 byte_truncated/truncated。
    pub fn apply_all(&mut self, results: &mut [QueryResult]) {
        for result in results.iter_mut() {
            self.charge_columns(&result.columns);
            let mut kept = 0usize;
            let mut cells = result.truncated_cells;
            let rows = std::mem::take(&mut result.rows);
            let mut out = Vec::with_capacity(rows.len());
            for mut row in rows {
                if self.admit_row(&mut row, &mut cells, kept == 0) {
                    out.push(row);
                    kept += 1;
                } else {
                    result.byte_truncated = true;
                    result.truncated = true;
                    result.byte_limit = Some(self.total);
                    break;
                }
            }
            result.rows = out;
            if cells > result.truncated_cells {
                result.truncated = true;
            }
            result.truncated_cells = cells;
        }
    }
}

/// 命令层兜底：行数截断后按默认字节预算封顶（多语句共享）。
pub fn apply_result_budget(results: &mut [QueryResult]) {
    ResultBudget::default().apply_all(results);
}

/// 历史落盘用的有界结果摘要（P04）：在锁外生成，产出恒为合法 JSON
/// 且不超过 max_bytes。逐行按估算字节保留前缀、单字段预览再压到
/// 4KiB，不先把全结果序列化成大字符串再截断。
pub fn bounded_history_json(results: &[QueryResult], max_bytes: usize) -> String {
    bounded_history_json_refs(&results.iter().collect::<Vec<_>>(), max_bytes)
}

/// 同上，引用版（调用方结果嵌在其它结构里时免克隆）。
pub fn bounded_history_json_refs(results: &[&QueryResult], max_bytes: usize) -> String {
    // 预留结构开销；预算太小时直接给空数组。
    if max_bytes < 64 { return "[]".to_string(); }
    let mut budget = ResultBudget::new(max_bytes.saturating_sub(64), 4 * 1024);
    let mut trimmed: Vec<QueryResult> = Vec::with_capacity(results.len());
    for result in results {
        let result = *result;
        let mut copy = QueryResult {
            columns: result.columns.clone(),
            rows: Vec::new(),
            affected: result.affected,
            truncated: result.truncated,
            row_limit: result.row_limit,
            byte_truncated: result.byte_truncated,
            truncated_cells: result.truncated_cells,
            byte_limit: result.byte_limit,
        };
        budget.charge_columns(&copy.columns);
        for row in &result.rows {
            let mut row = row.clone();
            let mut cells = copy.truncated_cells;
            if budget.admit_row(&mut row, &mut cells, copy.rows.is_empty()) {
                copy.truncated_cells = cells;
                copy.rows.push(row);
            } else {
                copy.truncated = true;
                copy.byte_truncated = true;
                break;
            }
        }
        trimmed.push(copy);
    }
    let mut out = serde_json::to_string(&trimmed).unwrap_or_else(|_| "[]".to_string());
    // 估算与实际序列化有出入（转义等）时逐行回退，保证硬上限。
    while out.len() > max_bytes {
        let Some(copy) = trimmed.iter_mut().rev().find(|r| !r.rows.is_empty()) else {
            return "[]".to_string();
        };
        copy.rows.pop();
        copy.truncated = true;
        out = serde_json::to_string(&trimmed).unwrap_or_else(|_| "[]".to_string());
    }
    out
}

/// 把一段 SQL 按分号切成多条语句（尊重单/双/反引号字符串、SQLServer
/// 方括号标识符、PostgreSQL dollar-quoting（`$$...$$` / `$tag$...$tag$`，
/// 触发器/函数体）与 `--` 行注释、`/* */` 块注释里的分号；引号内
/// `''` 与 `\'` 视为转义，`$1` 这类占位符不误判为 dollar-quoting）。
/// 返回的语句已 trim、去掉结尾分号，空语句被丢弃。
pub fn split_sql_statements(sql: &str) -> Vec<String> {
    #[derive(PartialEq)]
    enum State {
        Normal,
        SingleQuote,
        DoubleQuote,
        Backtick,
        Bracket,
        DollarQuote,
        LineComment,
        BlockComment,
    }

    /// 从 `chars[i] == '$'` 处尝试匹配 dollar-quote 起始标签
    /// （`$$` 或 `$tag$`，tag 不以数字开头），返回标签全文。
    fn dollar_tag(chars: &[char], i: usize) -> Option<String> {
        let mut j = i + 1;
        if chars.get(j) == Some(&'$') {
            return Some("$$".to_string());
        }
        match chars.get(j) {
            Some(c) if c.is_ascii_alphabetic() || *c == '_' => j += 1,
            _ => return None,
        }
        while matches!(chars.get(j), Some(c) if c.is_ascii_alphanumeric() || *c == '_') {
            j += 1;
        }
        if chars.get(j) == Some(&'$') {
            Some(chars[i..=j].iter().collect())
        } else {
            None
        }
    }

    let chars: Vec<char> = sql.chars().collect();
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut state = State::Normal;
    let mut dollar: String = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        match state {
            State::Normal => match ch {
                '\'' => {
                    state = State::SingleQuote;
                    current.push(ch);
                }
                '"' => {
                    state = State::DoubleQuote;
                    current.push(ch);
                }
                '`' => {
                    state = State::Backtick;
                    current.push(ch);
                }
                '[' => {
                    state = State::Bracket;
                    current.push(ch);
                }
                '$' if dollar_tag(&chars, i).is_some() => {
                    dollar = dollar_tag(&chars, i).unwrap_or_default();
                    current.push_str(&dollar);
                    i += dollar.chars().count() - 1;
                    state = State::DollarQuote;
                }
                '-' if next == Some('-') => {
                    state = State::LineComment;
                    current.push(ch);
                }
                '/' if next == Some('*') => {
                    state = State::BlockComment;
                    current.push(ch);
                }
                ';' => {
                    let stmt = current.trim().to_string();
                    if !stmt.is_empty() {
                        statements.push(stmt);
                    }
                    current.clear();
                }
                _ => current.push(ch),
            },
            State::SingleQuote => {
                current.push(ch);
                if ch == '\\' {
                    if let Some(n) = next {
                        current.push(n);
                        i += 1;
                    }
                } else if ch == '\'' {
                    if next == Some('\'') {
                        // '' 转义，仍在字符串内
                        current.push('\'');
                        i += 1;
                    } else {
                        state = State::Normal;
                    }
                }
            }
            State::DoubleQuote => {
                current.push(ch);
                if ch == '"' {
                    if next == Some('"') {
                        current.push('"');
                        i += 1;
                    } else {
                        state = State::Normal;
                    }
                }
            }
            State::Backtick => {
                current.push(ch);
                if ch == '`' {
                    if next == Some('`') {
                        current.push('`');
                        i += 1;
                    } else {
                        state = State::Normal;
                    }
                }
            }
            State::Bracket => {
                current.push(ch);
                if ch == ']' {
                    if next == Some(']') {
                        current.push(']');
                        i += 1;
                    } else {
                        state = State::Normal;
                    }
                }
            }
            State::DollarQuote => {
                // 匹配到与起始相同的标签才结束（体内其他 $tag$ 不误判）
                let tag: Vec<char> = dollar.chars().collect();
                if ch == '$' && chars[i..].starts_with(&tag) {
                    current.push_str(&dollar);
                    i += tag.len() - 1;
                    state = State::Normal;
                } else {
                    current.push(ch);
                }
            }
            State::LineComment => {
                current.push(ch);
                if ch == '\n' {
                    state = State::Normal;
                }
            }
            State::BlockComment => {
                current.push(ch);
                if ch == '*' && next == Some('/') {
                    current.push('/');
                    i += 1;
                    state = State::Normal;
                }
            }
        }
        i += 1;
    }
    let stmt = current.trim().to_string();
    if !stmt.is_empty() {
        statements.push(stmt);
    }
    statements
}

#[cfg(test)]
mod tx_state_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn returning_dml_returns_rows() {
        assert!(returns_rows("INSERT INTO t(name) VALUES('x') RETURNING id"));
        assert!(returns_rows("UPDATE t SET a=1 RETURNING id"));
        assert!(returns_rows("SELECT 1"));
        assert!(!returns_rows("INSERT INTO t(name) VALUES('returning')"));
        assert!(!returns_rows("DELETE FROM t WHERE id=1"));
    }

    #[test]
    fn result_budget_shared_across_statements_and_cell_preview() {
        // 单字段 >64KiB 截预览并标注
        let big = "x".repeat(MAX_CELL_PREVIEW_BYTES + 1000);
        let mut results = vec![
            QueryResult::new(vec!["a".into()], vec![vec![json!(big)]]),
            QueryResult::new(vec!["b".into()],
                (0..100).map(|_| vec![json!("y".repeat(1024))]).collect()),
        ];
        let mut budget = ResultBudget::new(70 * 1024, MAX_CELL_PREVIEW_BYTES);
        budget.apply_all(&mut results);
        assert_eq!(results[0].truncated_cells, 1);
        assert!(results[0].truncated);
        let preview = results[0].rows[0][0].as_str().unwrap();
        assert!(preview.len() <= MAX_CELL_PREVIEW_BYTES);
        assert!(preview.contains("不可当原值更新"));
        // 第二语句共享剩余预算被截
        assert!(results[1].byte_truncated);
        assert!(results[1].rows.len() < 100);
        assert_eq!(results[1].byte_limit, Some(70 * 1024));
    }

    #[test]
    fn bounded_history_json_is_valid_and_capped() {
        let results = vec![QueryResult::new(vec!["a".into()],
            (0..500).map(|i| vec![json!(format!("{i}-{}", "z".repeat(2000)))]).collect())];
        let out = bounded_history_json(&results, 256 * 1024);
        assert!(out.len() <= 256 * 1024);
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(parsed[0]["rows"].as_array().unwrap().len() < 500);
        assert_eq!(parsed[0]["truncated"], json!(true));
    }

    #[test]
    fn d09_budget_counts_json_keys_escapes_and_containers() {
        // 长键对象：计费不得小于真实序列化长度（原 bug 计费为 3）
        let long_key = "k".repeat(100_000);
        let value = json!({ long_key: 1 });
        let serialized = serde_json::to_string(&value).unwrap().len();
        assert!(value_approx_bytes(&value, usize::MAX) >= serialized);
        // 16KiB 预算 / 8KiB 单元格：长键单元格必须截断标注，
        // 不能像原 bug 那样计费 3、无截断全量准入
        let mut budget = ResultBudget::new(16 * 1024, 8 * 1024);
        let mut row = vec![value];
        let mut truncated = 0usize;
        assert!(budget.admit_row(&mut row, &mut truncated, true));
        assert_eq!(truncated, 1);
        assert!(budget.used() <= 16 * 1024);
        // 嵌套数组/对象、中英文混排、转义：计费 >= 序列化
        for v in [
            json!({"a": [1, 2, {"b": "中文\"x\\y\n"}]}),
            json!([{"键": "值"}, [true, false, null], 1.5]),
            json!("tab\tctrl\u{1}"),
            json!({"": {}}),
        ] {
            let real = serde_json::to_string(&v).unwrap().len();
            assert!(value_approx_bytes(&v, usize::MAX) >= real, "{v}");
        }
        // 跨语句累计：第二语句因键长超预算被截
        let key = "k".repeat(6000);
        let mut results = vec![
            QueryResult::new(vec!["a".into()], vec![vec![json!({key.clone(): 1})]]),
            QueryResult::new(vec!["b".into()], vec![vec![json!({key: 2})]]),
        ];
        let mut budget = ResultBudget::new(10 * 1024, 64 * 1024);
        budget.apply_all(&mut results);
        assert_eq!(results[0].rows.len(), 1);
        assert!(results[1].byte_truncated && results[1].rows.is_empty());
    }

    #[test]
    fn tracks_open_and_close() {
        assert!(tx_open_after(false, "BEGIN IMMEDIATE"));
        assert!(tx_open_after(false, "BEGIN TRANSACTION"));
        assert!(tx_open_after(false, "START TRANSACTION"));
        assert!(tx_open_after(true, "UPDATE t SET a = 'COMMIT'"));
        assert!(!tx_open_after(true, "COMMIT"));
        assert!(!tx_open_after(true, "ROLLBACK"));
        assert!(!tx_open_after(false, "SELECT 1"));
    }
}
