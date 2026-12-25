//! P01/P02 分页与全表扫描基础：列元信息/总数缓存、稳定排序、keyset 游标。
//!
//! 背景（性能审计 P01/P02）：交互分页每翻页重复 `COUNT(*)` + 查列 +
//! 无序 `LIMIT/OFFSET`；导出借用交互分页导致每批重复计数与元数据查询。
//! 本模块提供三件套，驱动（MySQL/PG/SQLite/DuckDB）接入，其余驱动
//! 走 [`crate::DbDriver::table_scan`] 的默认 OFFSET 回退：
//!
//! 1. **列元信息缓存**：按 连接（asset_id 优先，否则参数指纹）+ 种类 +
//!    schema + 表 缓存列名与主键/唯一键列，TTL [`TABLE_META_TTL`]；
//!    DDL/写语句执行后命令层调 [`invalidate_page_cache`] 失效，
//!    用户显式刷新调 [`invalidate_table_page_cache`] 只失效该表。
//! 2. **总数缓存**：`COUNT(*)` 结果缓存 [`TABLE_TOTAL_TTL`]，同一表
//!    翻页不重复计数；命中时 `TablePage.total_cached=true` 明确标注
//!    总数可能滞后（TTL 内外部写入不反映），刷新/DML 后失效。
//!    数据行本身永不缓存，每页都真查。
//! 3. **稳定排序 + keyset 游标**：有主键/非空唯一键时分页与扫描都
//!    `ORDER BY 键列`；全表扫描（导出/同步/迁移）用游标谓词
//!    `(k1,k2) > (v1,v2)` 续读，不再深 OFFSET 重扫。无键、键值含
//!    NULL/非标量、游标损坏时明确回退 OFFSET（游标里同时保存已读
//!    行数偏移，回退位置不丢）。交互分页保留 OFFSET 精确跳页。

use super::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 列元信息（列名 + 键列）缓存时长。DDL 后由命令层主动失效，
/// TTL 只是外部工具改结构时的兜底上限。
pub const TABLE_META_TTL: Duration = Duration::from_secs(120);
/// 总数缓存时长：翻页窗口内不重复 COUNT；标注见 `total_cached`。
pub const TABLE_TOTAL_TTL: Duration = Duration::from_secs(30);
/// 缓存条目上限（连接 × 表），超限先清过期、仍超则整表清空重建，
/// 避免常驻进程无界增长。
const PAGE_CACHE_CAPACITY: usize = 512;

/// 一张表的列元信息：列名（序）+ 稳定排序键列（主键优先，其次
/// 全部列非空的唯一键；无可用键为空 Vec，分页回退无序 OFFSET）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableMeta {
    pub columns: Vec<String>,
    #[serde(default)]
    pub key_columns: Vec<String>,
    /// 键列能否安全 keyset 续读（全部非空唯一）。SQLite 历史表
    /// 主键可含 NULL：只做稳定排序、扫描回退 OFFSET，置 false。
    #[serde(default = "default_keyset_safe")]
    pub keyset_safe: bool,
}

fn default_keyset_safe() -> bool {
    true
}

impl TableMeta {
    pub fn new(columns: Vec<String>, key_columns: Vec<String>) -> Self {
        TableMeta {
            columns,
            key_columns,
            keyset_safe: true,
        }
    }

    /// 扫描可用的键列（keyset 不安全时为空，调用方回退 OFFSET）。
    pub fn scan_key_columns(&self) -> &[String] {
        if self.keyset_safe {
            &self.key_columns
        } else {
            &[]
        }
    }
}

#[derive(Default)]
struct PageCacheEntry {
    meta: Option<(TableMeta, Instant)>,
    total: Option<(i64, Instant)>,
}

fn page_cache() -> &'static Mutex<HashMap<String, PageCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, PageCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 连接标识：asset_id 优先（连接编辑后命令层失效），否则参数指纹
/// （与连接缓存同口径，密码只进哈希）。
fn conn_key(params: &ConnectionParams) -> String {
    match params
        .asset_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => format!("asset:{id}"),
        None => format!("params:{}", params_fingerprint(params)),
    }
}

fn cache_key(kind: &str, params: &ConnectionParams, schema: Option<&str>, table: &str) -> String {
    // \u{1} 分隔避免名称拼接歧义；表名大小写敏感（MySQL Linux 区分）
    format!(
        "{}\u{1}{}\u{1}{}\u{1}{}",
        conn_key(params),
        kind,
        schema.unwrap_or_default(),
        table
    )
}

/// 取缓存的列元信息（TTL 内）；未命中/过期返回 None，调用方查库后
/// 用 [`store_table_meta`] 回填。
pub fn cached_table_meta(
    kind: &str,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Option<TableMeta> {
    let guard = page_cache().lock().ok()?;
    let entry = guard.get(&cache_key(kind, params, schema, table))?;
    let (meta, at) = entry.meta.as_ref()?;
    (at.elapsed() < TABLE_META_TTL).then(|| meta.clone())
}

pub fn store_table_meta(
    kind: &str,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    meta: TableMeta,
) {
    if let Ok(mut guard) = page_cache().lock() {
        trim_cache(&mut guard);
        guard
            .entry(cache_key(kind, params, schema, table))
            .or_default()
            .meta = Some((meta, Instant::now()));
    }
}

/// 取缓存的总数（TTL 内）。命中意味着总数可能滞后于外部写入，
/// 调用方必须把 `TablePage.total_cached` 置 true 标注。
pub fn cached_table_total(
    kind: &str,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Option<i64> {
    let guard = page_cache().lock().ok()?;
    let entry = guard.get(&cache_key(kind, params, schema, table))?;
    let (total, at) = entry.total.as_ref()?;
    (at.elapsed() < TABLE_TOTAL_TTL).then_some(*total)
}

pub fn store_table_total(
    kind: &str,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    total: i64,
) {
    if let Ok(mut guard) = page_cache().lock() {
        trim_cache(&mut guard);
        guard
            .entry(cache_key(kind, params, schema, table))
            .or_default()
            .total = Some((total, Instant::now()));
    }
}

fn trim_cache(guard: &mut HashMap<String, PageCacheEntry>) {
    if guard.len() < PAGE_CACHE_CAPACITY {
        return;
    }
    guard.retain(|_, e| {
        e.meta
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() < TABLE_META_TTL)
            || e.total
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < TABLE_TOTAL_TTL)
    });
    if guard.len() >= PAGE_CACHE_CAPACITY {
        guard.clear();
    }
}

/// 失效某连接下全部表的元信息与总数（DDL/DML 执行后、连接删改时）。
pub fn invalidate_page_cache(params: &ConnectionParams) {
    let prefix = format!("{}\u{1}", conn_key(params));
    if let Ok(mut guard) = page_cache().lock() {
        guard.retain(|key, _| !key.starts_with(&prefix));
    }
}

/// 按 asset_id 失效（连接删除/编辑时命令层只有 id 的场景）。
pub fn invalidate_page_cache_asset(asset_id: &str) {
    let id = asset_id.trim();
    if id.is_empty() {
        return;
    }
    let prefix = format!("asset:{id}\u{1}");
    if let Ok(mut guard) = page_cache().lock() {
        guard.retain(|key, _| !key.starts_with(&prefix));
    }
}

/// 只失效一张表（用户显式刷新：总数与列都重查，其余表缓存保留）。
pub fn invalidate_table_page_cache(
    kind: &str,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) {
    if let Ok(mut guard) = page_cache().lock() {
        guard.remove(&cache_key(kind, params, schema, table));
    }
}

// ---------------------------------------------------------------------------
// 稳定排序与 keyset 游标
// ---------------------------------------------------------------------------

/// 有键列时的稳定排序子句（` ORDER BY k1 ASC, k2 ASC`），无键为空串
/// （调用方回退无序 OFFSET，界面口径与改造前一致）。
pub fn stable_order_sql(key_columns: &[String], style: IdentQuote) -> String {
    if key_columns.is_empty() {
        return String::new();
    }
    let cols: Vec<String> = key_columns
        .iter()
        .map(|c| format!("{} ASC", quote_ident(c, style)))
        .collect();
    format!(" ORDER BY {}", cols.join(", "))
}

/// 键值能否安全进 keyset 谓词：非 NULL 标量（数字/字符串/布尔/
/// 大整数标签）。NULL 参与元组比较恒为 UNKNOWN 会漏行，必须回退；
/// 对象/数组（JSON 列做主键）同样回退 OFFSET。
fn key_value_usable(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => true,
        Value::Array(_) | Value::Object(_) => crate::bigint_text(value).is_some(),
    }
}

/// keyset 续读谓词（不含 WHERE 关键字）：升序 `(k1,k2) > (v1,v2)`，
/// 降序 `<`；单列退化为 `k > v`。键列与值个数不一致、任一值不可用
/// 时返回 None，调用方回退 OFFSET。值经方言字面量转义（同导出层）。
pub fn keyset_where_sql(
    kind: &str,
    key_columns: &[String],
    values: &[Value],
    style: IdentQuote,
    descending: bool,
) -> Option<String> {
    if key_columns.is_empty() || key_columns.len() != values.len() {
        return None;
    }
    if !values.iter().all(key_value_usable) {
        return None;
    }
    let op = if descending { "<" } else { ">" };
    let cols: Vec<String> = key_columns.iter().map(|c| quote_ident(c, style)).collect();
    let lits: Vec<String> = values
        .iter()
        .map(|v| crate::transfer::sql_value_literal(kind, v))
        .collect();
    if cols.len() == 1 {
        Some(format!("{} {op} {}", cols[0], lits[0]))
    } else {
        Some(format!("({}) {op} ({})", cols.join(", "), lits.join(", ")))
    }
}

/// 全表扫描游标（不透明字符串，驱动间不互通）：同时保存已读偏移与
/// 最后一行键值。keyset 可用时按谓词续读；键值不可用/驱动不支持时
/// 按偏移 OFFSET 续读，位置不丢。并发写入语义：游标之后插入的行
/// 会被读到、之前插入的不会（与 OFFSET 扫描同属非快照读，导出
/// 一致性要求高时应走备份/事务路径，见审计 P02 权衡说明）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanCursor {
    /// 已读行数（OFFSET 回退位置）。
    pub offset: u64,
    /// 最后一行键值（无键/不可用为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_values: Option<Vec<Value>>,
}

impl ScanCursor {
    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// 损坏/伪造游标返回 None，调用方从头扫（宁可重读不可漏读错位）。
    pub fn decode(text: &str) -> Option<ScanCursor> {
        serde_json::from_str(text).ok()
    }
}

/// 一批扫描结果：`next_cursor` 为 None 表示已读完（本批不足 limit）。
/// 不带总数——扫描路径永不 COUNT，进度按调用方累计已写行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanBatch {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default, deserialize_with = "de_normalized_rows")]
    pub rows: Vec<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// 由本批最后一行生成下一游标：本批不足 `limit` 即读完返回 None；
/// 键列能在列名中定位且值全部可用时带键值，否则只带偏移回退。
pub fn next_scan_cursor(
    key_columns: &[String],
    columns: &[String],
    rows: &[Vec<Value>],
    offset_before: u64,
    limit: u32,
) -> Option<String> {
    if rows.len() < limit as usize || rows.is_empty() {
        return None;
    }
    let offset = offset_before + rows.len() as u64;
    let key_values = extract_key_values(key_columns, columns, rows.last()?);
    Some(
        ScanCursor {
            offset,
            key_values,
        }
        .encode(),
    )
}

/// 从一行里按列名（大小写不敏感）抽键值；缺列/NULL/非标量返回 None。
pub fn extract_key_values(
    key_columns: &[String],
    columns: &[String],
    row: &[Value],
) -> Option<Vec<Value>> {
    if key_columns.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(key_columns.len());
    for key in key_columns {
        let idx = columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(key))?;
        let value = row.get(idx)?.clone();
        if !key_value_usable(&value) {
            return None;
        }
        values.push(value);
    }
    Some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(asset: &str) -> ConnectionParams {
        ConnectionParams {
            asset_id: Some(asset.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn cache_roundtrip_and_invalidate_scopes() {
        let p = params("paging-test-asset");
        invalidate_page_cache(&p);
        assert!(cached_table_meta("mysql", &p, Some("shop"), "orders").is_none());
        store_table_meta(
            "mysql",
            &p,
            Some("shop"),
            "orders",
            TableMeta::new(
                vec!["id".into(), "name".into()],
                vec!["id".into()],
            ),
        );
        store_table_total("mysql", &p, Some("shop"), "orders", 42);
        store_table_total("mysql", &p, Some("shop"), "users", 7);
        assert_eq!(
            cached_table_meta("mysql", &p, Some("shop"), "orders")
                .unwrap()
                .key_columns,
            vec!["id".to_string()]
        );
        assert_eq!(cached_table_total("mysql", &p, Some("shop"), "orders"), Some(42));
        // 单表失效（显式刷新）不影响同连接其他表
        invalidate_table_page_cache("mysql", &p, Some("shop"), "orders");
        assert!(cached_table_total("mysql", &p, Some("shop"), "orders").is_none());
        assert_eq!(cached_table_total("mysql", &p, Some("shop"), "users"), Some(7));
        // 按 asset 失效清全部
        invalidate_page_cache_asset("paging-test-asset");
        assert!(cached_table_total("mysql", &p, Some("shop"), "users").is_none());
        // 不同连接同名表互不串
        let other = params("paging-test-other");
        store_table_total("mysql", &other, Some("shop"), "users", 9);
        assert!(cached_table_total("mysql", &p, Some("shop"), "users").is_none());
        invalidate_page_cache(&other);
    }

    #[test]
    fn stable_order_and_keyset_sql() {
        assert_eq!(stable_order_sql(&[], IdentQuote::Backtick), "");
        assert_eq!(
            stable_order_sql(&["id".into()], IdentQuote::Backtick),
            " ORDER BY `id` ASC"
        );
        // 复合键元组比较
        assert_eq!(
            keyset_where_sql(
                "mysql",
                &["tenant".into(), "id".into()],
                &[json!("a'b"), json!(5)],
                IdentQuote::Backtick,
                false,
            )
            .unwrap(),
            "(`tenant`, `id`) > ('a''b', 5)"
        );
        // 反向排序用 <
        assert_eq!(
            keyset_where_sql(
                "postgres",
                &["id".into()],
                &[json!(5)],
                IdentQuote::DoubleQuote,
                true,
            )
            .unwrap(),
            "\"id\" < 5"
        );
        // NULL / 个数不一致 / JSON 值一律回退
        assert!(keyset_where_sql(
            "mysql",
            &["id".into()],
            &[Value::Null],
            IdentQuote::Backtick,
            false
        )
        .is_none());
        assert!(keyset_where_sql(
            "mysql",
            &["a".into(), "b".into()],
            &[json!(1)],
            IdentQuote::Backtick,
            false
        )
        .is_none());
        assert!(keyset_where_sql(
            "postgres",
            &["doc".into()],
            &[json!({"x": 1})],
            IdentQuote::DoubleQuote,
            false
        )
        .is_none());
    }

    #[test]
    fn cursor_encode_decode_and_next() {
        let cols = vec!["id".to_string(), "name".to_string()];
        let rows = vec![vec![json!(1), json!("a")], vec![json!(2), json!("b")]];
        // 不足 limit = 读完
        assert!(next_scan_cursor(&["id".into()], &cols, &rows, 0, 1000).is_none());
        let next = next_scan_cursor(&["id".into()], &cols, &rows, 0, 2).unwrap();
        let cursor = ScanCursor::decode(&next).unwrap();
        assert_eq!(cursor.offset, 2);
        assert_eq!(cursor.key_values, Some(vec![json!(2)]));
        // 无主键：只带偏移回退
        let next = next_scan_cursor(&[], &cols, &rows, 10, 2).unwrap();
        let cursor = ScanCursor::decode(&next).unwrap();
        assert_eq!((cursor.offset, cursor.key_values), (12, None));
        // 键值为 NULL：回退偏移，不生成会漏行的谓词
        let null_rows = vec![vec![Value::Null, json!("x")], vec![Value::Null, json!("y")]];
        let next = next_scan_cursor(&["id".into()], &cols, &null_rows, 0, 2).unwrap();
        assert_eq!(ScanCursor::decode(&next).unwrap().key_values, None);
        // 损坏游标
        assert!(ScanCursor::decode("not json").is_none());
    }
}
