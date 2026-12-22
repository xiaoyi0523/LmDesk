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
    #[serde(default)]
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
            rows,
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
    #[serde(default)]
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
            rows,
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
            rows,
            total: total_lower_bound,
            total_known: false,
            has_next,
        }
    }
}
