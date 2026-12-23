//! 统一错误、连接参数与结果模型（树/查询结果/表分页）。

use super::*;

/// lm-db 统一错误类型。
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// 连接失败（网络不通、认证失败、参数缺失等）。
    #[error("连接失败: {0}")]
    Connection(String),
    /// 查询/执行失败（SQL 语法错误、表不存在等）。
    #[error("查询失败: {0}")]
    Query(String),
    /// 该驱动不支持此操作。
    #[error("不支持的操作: {0}")]
    Unsupported(String),
    /// 其他错误。
    #[error("{0}")]
    Other(String),
}

impl From<lm_core::CoreError> for DbError {
    fn from(err: lm_core::CoreError) -> Self {
        DbError::Other(err.to_string())
    }
}

impl From<serde_json::Error> for DbError {
    fn from(err: serde_json::Error) -> Self {
        DbError::Other(err.to_string())
    }
}


impl lm_core::Bilingual for DbError {
    fn code(&self) -> &'static str {
        match self {
            DbError::Connection(_) => "db.connection_failed",
            DbError::Query(_) => "db.query_failed",
            DbError::Unsupported(_) => "db.unsupported",
            DbError::Other(_) => "db.other",
        }
    }
    fn message_en(&self) -> String {
        match self {
            DbError::Connection(e) => format!("Connection failed: {e}"),
            DbError::Query(e) => format!("Query failed: {e}"),
            DbError::Unsupported(e) => format!("Unsupported operation: {e}"),
            // Other 多为透传的底层/中文文案，走前缀表兜底翻译
            DbError::Other(e) => lm_core::translate_message(e).message_en,
        }
    }
}

pub type Result<T> = std::result::Result<T, DbError>;

/// 大整数标签键（DB-05）：超出 JS 安全整数范围的 i64/u64 以
/// `{"$lm_bigint":"<十进制字符串>"}` 传输，防前端 Number 丢精度
/// （如相邻 ID 9007199254740992/…993 被并成同一个值，写回选错行）。
/// 显示/导出/写回各层必须识别此标签还原十进制文本，见
/// [`bigint_text`] 与前端 `real.js` 的 `bigIntText`。
pub const BIGINT_TAG: &str = "$lm_bigint";
/// JS `Number.MAX_SAFE_INTEGER`（2^53-1）。
pub const JS_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// 构造大整数标签值（`text` 须为规范十进制整数串）。
pub fn bigint_value(text: impl Into<String>) -> serde_json::Value {
    serde_json::json!({ BIGINT_TAG: text.into() })
}

/// 若值是大整数标签，返回其十进制文本；标签内容非规范整数串
/// （空/前导零/非数字）时返回 None，按普通对象处理不冒充数字。
pub fn bigint_text(value: &serde_json::Value) -> Option<&str> {
    let obj = value.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    let text = obj.get(BIGINT_TAG)?.as_str()?;
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
        || text == "-0"
    {
        return None;
    }
    Some(text)
}

/// 递归归一化：整数 Number 超出 JS 安全范围改大整数标签；
/// 安全范围内整数、浮点、字符串等原样保留。嵌套数组/对象
/// （PG int8[]、JSON 列、Mongo 文档）一并处理。
pub fn normalize_bigints(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if i.unsigned_abs() > JS_MAX_SAFE_INTEGER as u64 {
                    return bigint_value(i.to_string());
                }
            } else if let Some(u) = n.as_u64() {
                if u > JS_MAX_SAFE_INTEGER as u64 {
                    return bigint_value(u.to_string());
                }
            }
            Value::Number(n)
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(normalize_bigints).collect())
        }
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, normalize_bigints(v)))
                .collect(),
        ),
        other => other,
    }
}

/// 反归一化（JSON 文件导出用）：标签还原为 JSON 数字原文保精度；
/// 超 u64 的标签（CSV 导入的超范围整数）保持字符串不丢位。
pub fn untag_bigints(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    if let Some(text) = bigint_text(&value) {
        if let Ok(i) = text.parse::<i64>() {
            return Value::from(i);
        }
        if let Ok(u) = text.parse::<u64>() {
            return Value::from(u);
        }
        return Value::String(text.to_string());
    }
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(untag_bigints).collect()),
        Value::Object(map) => {
            Value::Object(map.into_iter().map(|(k, v)| (k, untag_bigints(v))).collect())
        }
        other => other,
    }
}

fn normalize_rows(rows: Vec<Vec<serde_json::Value>>) -> Vec<Vec<serde_json::Value>> {
    rows.into_iter()
        .map(|row| row.into_iter().map(normalize_bigints).collect())
        .collect()
}

/// 反序列化行数据时同样归一化（历史记录/旧载荷里的裸大整数
/// 不绕过标签直达前端）。
fn de_normalized_rows<'de, D>(deserializer: D) -> std::result::Result<Vec<Vec<serde_json::Value>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let rows = Vec::<Vec<serde_json::Value>>::deserialize(deserializer)?;
    Ok(normalize_rows(rows))
}

// ---------------------------------------------------------------------------
// 连接参数
// ---------------------------------------------------------------------------

/// 传给驱动的连接参数（由连接转换而来，密码已解密）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ConnectionParams {
    /// 连接 id（命令层由连接转换时填入），驱动连接缓存以此为键；
    /// 手工构造参数（测试/一次性连接）可不填，缓存退回按参数指纹匹配。
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    /// 种类特有的扩展参数（SSL、文件路径、Redis DB 编号等），透传连接的 extra。
    #[serde(default)]
    pub extra: serde_json::Value,
    /// 连接池大小（设置页「连接池大小」下发，审计四-24）；None 用驱动默认 5。
    #[serde(default)]
    pub pool_size: Option<u32>,
}

impl From<&lm_core::Asset> for ConnectionParams {
    fn from(asset: &lm_core::Asset) -> Self {
        ConnectionParams {
            asset_id: Some(asset.id.clone()).filter(|id| !id.trim().is_empty()),
            host: asset.host.clone(),
            port: asset.port,
            username: asset.username.clone(),
            password: asset.password.clone(),
            database: asset.database.clone(),
            extra: asset.extra.clone(),
            pool_size: None,
        }
    }
}

impl ConnectionParams {
    /// 有效连接池大小：设置值夹在 1..=50，缺失用默认 5。
    pub fn pool_size_or_default(&self) -> u32 {
        self.pool_size.filter(|n| *n > 0).map(|n| n.min(50)).unwrap_or(5)
    }

    /// 会话配置指纹（DB-07）：连接配置变更后旧工作台会话失效的判据。
    /// 含种类/主机/端口/账号/密码/默认库/extra（SSL/代理/隧道/路径等），
    /// 不含连接池大小（全局设置变更不应丢会话上下文）与连接名等
    /// 非连接字段。密码只进哈希，指纹本身不含明文。
    pub fn session_fingerprint(&self, kind: &str) -> String {
        fn canonical(value: &serde_json::Value, out: &mut String) {
            match value {
                serde_json::Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort();
                    out.push('{');
                    for key in keys {
                        out.push_str(&serde_json::to_string(key).unwrap_or_default());
                        out.push(':');
                        canonical(&map[key], out);
                        out.push(',');
                    }
                    out.push('}');
                }
                serde_json::Value::Array(items) => {
                    out.push('[');
                    for item in items {
                        canonical(item, out);
                        out.push(',');
                    }
                    out.push(']');
                }
                other => out.push_str(&other.to_string()),
            }
        }
        let mut text = String::new();
        text.push_str(kind);
        for field in [
            self.host.as_deref(),
            self.username.as_deref(),
            self.password.as_deref(),
            self.database.as_deref(),
        ] {
            text.push('\u{1f}');
            text.push_str(field.unwrap_or_default().trim());
        }
        text.push('\u{1f}');
        text.push_str(&self.port.map(|p| p.to_string()).unwrap_or_default());
        text.push('\u{1f}');
        canonical(&self.extra, &mut text);
        // FNV-1a 64（与命令层缓存指纹同算法）
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in text.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// host（为空/缺失时返回连接错误，供驱动在连接前统一校验）。
    pub fn require_host(&self) -> Result<&str> {
        match self.host.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            Some(host) => Ok(host),
            None => Err(DbError::Connection("未填写主机地址".to_string())),
        }
    }

    /// 端口，未填时用驱动给的默认值。
    pub fn port_or(&self, default: u16) -> u16 {
        self.port.unwrap_or(default)
    }

    /// 从 extra 里取字符串参数（如 sqlite 的文件路径 `extra.path`）。
    pub fn extra_str(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(serde_json::Value::as_str)
    }
}

// ---------------------------------------------------------------------------
// 统一结果模型
// ---------------------------------------------------------------------------

/// 元数据树节点（库 → 表 → 列等层级由各驱动自行组织）。
/// `kind` 为节点类别字符串，约定取值如 `database` / `schema` / `table` /
/// `view` / `column` / `index`，前端据此选图标。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeNode {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub children: Vec<TreeNode>,
    /// 懒加载：该节点是否还有下层（children 未拉取时为 true）。
    #[serde(default)]
    pub has_children: bool,
    /// 节点注释（表注释等，驱动能取到时填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// 表的列数（list_tables 顺带聚合，不拉列名时供列表展示）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_count: Option<u64>,
}

impl TreeNode {
    pub fn new(name: impl Into<String>, kind: impl Into<String>) -> Self {
        TreeNode {
            name: name.into(),
            kind: kind.into(),
            children: Vec::new(),
            has_children: false,
            comment: None,
            column_count: None,
        }
    }

    pub fn with_children(mut self, children: Vec<TreeNode>) -> Self {
        self.has_children = !children.is_empty();
        self.children = children;
        self
    }

    pub fn lazy(mut self) -> Self {
        self.has_children = true;
        self
    }

    pub fn with_column_count(mut self, count: u64) -> Self {
        self.column_count = Some(count);
        self.has_children = count > 0;
        self
    }

    pub fn add_child(&mut self, child: TreeNode) {
        self.children.push(child);
    }
}

/// 一条语句的执行结果。查询类语句填 `columns` / `rows`；
/// 写类语句填 `affected`（影响行数），`columns` / `rows` 为空。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct QueryResult {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default, deserialize_with = "de_normalized_rows")]
    pub rows: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    pub affected: u64,
    /// 结果行数超过查询上限被截断时为 true，前端据此提示。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// 截断时实际应用的行数上限（未截断为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_limit: Option<usize>,
}

impl QueryResult {
    pub fn new(columns: Vec<String>, rows: Vec<Vec<serde_json::Value>>) -> Self {
        QueryResult {
            columns,
            rows: normalize_rows(rows),
            affected: 0,
            truncated: false,
            row_limit: None,
        }
    }

    /// 写语句结果（只有影响行数）。
    pub fn affected(affected: u64) -> Self {
        QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected,
            truncated: false,
            row_limit: None,
        }
    }
}

/// 表数据分页结果：`rows` 为当前页，`total` 为全表行数。
///
/// Cassandra 这类无廉价总数的驱动不做全表 `COUNT(*)`：`total_known=false`
/// 时 `total` 只是已确认的下界（当前页末尾位置，有下一页时再 +1），
/// 是否还有下一页看 `has_next`，前端据此显示「至少 N 行」而非假总数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TablePage {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default, deserialize_with = "de_normalized_rows")]
    pub rows: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    pub total: i64,
    /// `total` 是否为确切总数（旧数据/旧驱动缺省为 true）。
    #[serde(default = "default_total_known")]
    pub total_known: bool,
    /// 是否还有下一页（仅 `total_known=false` 时由驱动填写）。
    #[serde(default)]
    pub has_next: bool,
}

pub(crate) fn default_total_known() -> bool {
    true
}

impl Default for TablePage {
    fn default() -> Self {
        TablePage {
            columns: Vec::new(),
            rows: Vec::new(),
            total: 0,
            total_known: true,
            has_next: false,
        }
    }
}

impl TablePage {
    pub fn new(columns: Vec<String>, rows: Vec<Vec<serde_json::Value>>, total: i64) -> Self {
        TablePage {
            columns,
            rows: normalize_rows(rows),
            total,
            total_known: true,
            has_next: false,
        }
    }

    /// 总数未知版：`total` 为下界，`has_next` 指示是否还有下一页。
    pub fn unknown_total(
        columns: Vec<String>,
        rows: Vec<Vec<serde_json::Value>>,
        total_lower_bound: i64,
        has_next: bool,
    ) -> Self {
        TablePage {
            columns,
            rows: normalize_rows(rows),
            total: total_lower_bound,
            total_known: false,
            has_next,
        }
    }
}

#[cfg(test)]
mod bigint_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn safe_boundary_stays_number_beyond_tagged() {
        // DB-05 边界回归：±(2^53-1) 保持数字，之外打标签
        let r = QueryResult::new(
            vec!["id".into()],
            vec![
                vec![json!(9_007_199_254_740_991i64)],
                vec![json!(-9_007_199_254_740_991i64)],
                vec![json!(9_007_199_254_740_992i64)],
                vec![json!(9_007_199_254_740_993i64)],
                vec![json!(-9_007_199_254_740_993i64)],
                vec![json!(i64::MIN)],
                vec![json!(i64::MAX)],
                vec![json!(u64::MAX)],
                vec![json!(1.5)],
                vec![json!("9007199254740993")],
            ],
        );
        assert_eq!(r.rows[0][0], json!(9_007_199_254_740_991i64));
        assert_eq!(r.rows[1][0], json!(-9_007_199_254_740_991i64));
        // 相邻 ID 不被合并
        assert_eq!(bigint_text(&r.rows[2][0]), Some("9007199254740992"));
        assert_eq!(bigint_text(&r.rows[3][0]), Some("9007199254740993"));
        assert_ne!(r.rows[2][0], r.rows[3][0]);
        assert_eq!(bigint_text(&r.rows[4][0]), Some("-9007199254740993"));
        assert_eq!(bigint_text(&r.rows[5][0]), Some("-9223372036854775808"));
        assert_eq!(bigint_text(&r.rows[6][0]), Some("9223372036854775807"));
        assert_eq!(bigint_text(&r.rows[7][0]), Some("18446744073709551615"));
        assert_eq!(r.rows[8][0], json!(1.5));
        // 文本列原样，不冒充大整数
        assert_eq!(r.rows[9][0], json!("9007199254740993"));
        assert_eq!(bigint_text(&r.rows[9][0]), None);
    }

    #[test]
    fn nested_and_table_page_and_deserialize_normalized() {
        let page = TablePage::new(
            vec!["ids".into(), "doc".into()],
            vec![vec![
                json!([9_007_199_254_740_993i64, 1]),
                json!({"id": 18_446_744_073_709_551_615u64}),
            ]],
            1,
        );
        assert_eq!(bigint_text(&page.rows[0][0][0]), Some("9007199254740993"));
        assert_eq!(page.rows[0][0][1], json!(1));
        assert_eq!(
            bigint_text(&page.rows[0][1]["id"]),
            Some("18446744073709551615")
        );
        // 旧载荷裸大整数反序列化也归一化
        let r: QueryResult =
            serde_json::from_str(r#"{"columns":["id"],"rows":[[9007199254740993]]}"#).unwrap();
        assert_eq!(bigint_text(&r.rows[0][0]), Some("9007199254740993"));
    }

    #[test]
    fn untag_roundtrip_and_invalid_tag_rejected() {
        let tagged = normalize_bigints(json!([u64::MAX, i64::MIN, 42]));
        assert_eq!(untag_bigints(tagged), json!([u64::MAX, i64::MIN, 42]));
        for bad in [
            json!({"$lm_bigint": ""}),
            json!({"$lm_bigint": "007"}),
            json!({"$lm_bigint": "-0"}),
            json!({"$lm_bigint": "12a"}),
            json!({"$lm_bigint": "9007199254740993", "x": 1}),
            json!({"$lm_bigint": 9007199254740993i64}),
        ] {
            assert_eq!(bigint_text(&bad), None, "{bad}");
        }
    }
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;
    use serde_json::json;

    fn params() -> ConnectionParams {
        ConnectionParams {
            asset_id: Some("a1".into()),
            host: Some("db.example.com".into()),
            port: Some(3306),
            username: Some("app".into()),
            password: Some("secret".into()),
            database: Some("appdb".into()),
            extra: json!({"config": {"sslEnabled": true, "encoding": "utf8mb4"}}),
            pool_size: Some(5),
        }
    }

    #[test]
    fn fingerprint_ignores_pool_size_and_key_order() {
        let base = params().session_fingerprint("mysql");
        let mut other = params();
        other.pool_size = Some(20);
        other.extra = json!({"config": {"encoding": "utf8mb4", "sslEnabled": true}});
        assert_eq!(base, other.session_fingerprint("mysql"));
        assert!(!base.contains("secret"));
    }

    #[test]
    fn fingerprint_changes_with_connection_config() {
        let base = params().session_fingerprint("mysql");
        for mutate in [
            |p: &mut ConnectionParams| p.host = Some("other.example.com".into()),
            |p: &mut ConnectionParams| p.port = Some(3307),
            |p: &mut ConnectionParams| p.username = Some("root".into()),
            |p: &mut ConnectionParams| p.password = Some("changed".into()),
            |p: &mut ConnectionParams| p.database = Some("otherdb".into()),
            |p: &mut ConnectionParams| {
                p.extra = json!({"config": {"sslEnabled": false, "encoding": "utf8mb4"}})
            },
        ] {
            let mut changed = params();
            mutate(&mut changed);
            assert_ne!(base, changed.session_fingerprint("mysql"));
        }
        assert_ne!(base, params().session_fingerprint("postgres"));
    }
}
