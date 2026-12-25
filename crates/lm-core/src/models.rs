use super::*;

// ---------------------------------------------------------------------------
// 连接类型
// ---------------------------------------------------------------------------

/// 连接种类。serde 表示与 [`AssetKind::as_str`] 一致，均为 snake_case。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Mysql,
    Postgres,
    Sqlite,
    Redis,
    Duckdb,
    SqlServer,
    Mongo,
    Ssh,
    Docker,
    Ftp,
    Telnet,
    Serial,
    LocalTerminal,
    Clickhouse,
    Elasticsearch,
    Cassandra,
    Doris,
    Starrocks,
    Tdengine,
}

impl AssetKind {
    /// 全部种类（顺序与枚举定义一致）。
    pub const ALL: [AssetKind; 19] = [
        AssetKind::Mysql,
        AssetKind::Postgres,
        AssetKind::Sqlite,
        AssetKind::Redis,
        AssetKind::Duckdb,
        AssetKind::SqlServer,
        AssetKind::Mongo,
        AssetKind::Ssh,
        AssetKind::Docker,
        AssetKind::Ftp,
        AssetKind::Telnet,
        AssetKind::Serial,
        AssetKind::LocalTerminal,
        AssetKind::Clickhouse,
        AssetKind::Elasticsearch,
        AssetKind::Cassandra,
        AssetKind::Doris,
        AssetKind::Starrocks,
        AssetKind::Tdengine,
    ];

    /// snake_case 字符串表示，与 serde 序列化结果一致。
    pub fn as_str(&self) -> &'static str {
        match self {
            AssetKind::Mysql => "mysql",
            AssetKind::Postgres => "postgres",
            AssetKind::Sqlite => "sqlite",
            AssetKind::Redis => "redis",
            AssetKind::Duckdb => "duckdb",
            AssetKind::SqlServer => "sql_server",
            AssetKind::Mongo => "mongo",
            AssetKind::Ssh => "ssh",
            AssetKind::Docker => "docker",
            AssetKind::Ftp => "ftp",
            AssetKind::Telnet => "telnet",
            AssetKind::Serial => "serial",
            AssetKind::LocalTerminal => "local_terminal",
            AssetKind::Clickhouse => "clickhouse",
            AssetKind::Elasticsearch => "elasticsearch",
            AssetKind::Cassandra => "cassandra",
            AssetKind::Doris => "doris",
            AssetKind::Starrocks => "starrocks",
            AssetKind::Tdengine => "tdengine",
        }
    }

    /// 由字符串解析（大小写不敏感，容忍连字符/空格，并接受常见别名如
    /// `postgresql`、`sqlserver`、`mongodb`）。无法识别时返回 `None`。
    /// 与 [`AssetKind::as_str`] 往返一致。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        let normalized = s.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let kind = match normalized.as_str() {
            "mysql" | "mariadb" => AssetKind::Mysql,
            "postgres" | "postgresql" | "pgsql" => AssetKind::Postgres,
            "sqlite" | "sqlite3" => AssetKind::Sqlite,
            "redis" => AssetKind::Redis,
            "duckdb" => AssetKind::Duckdb,
            "sql_server" | "sqlserver" | "mssql" => AssetKind::SqlServer,
            "mongo" | "mongodb" => AssetKind::Mongo,
            "ssh" => AssetKind::Ssh,
            "docker" => AssetKind::Docker,
            "ftp" | "sftp" => AssetKind::Ftp,
            "telnet" => AssetKind::Telnet,
            "serial" => AssetKind::Serial,
            "local_terminal" | "localterminal" | "本地终端" => AssetKind::LocalTerminal,
            "clickhouse" => AssetKind::Clickhouse,
            "elasticsearch" | "elastic" | "es" => AssetKind::Elasticsearch,
            "cassandra" => AssetKind::Cassandra,
            "doris" => AssetKind::Doris,
            "starrocks" => AssetKind::Starrocks,
            "tdengine" => AssetKind::Tdengine,
            _ => return None,
        };
        Some(kind)
    }

    /// 该种类的常用默认端口（文件型/串口等无端口概念的返回 `None`）。
    pub fn default_port(&self) -> Option<u16> {
        let port = match self {
            AssetKind::Mysql => 3306,
            AssetKind::Postgres => 5432,
            AssetKind::Sqlite | AssetKind::Duckdb | AssetKind::Serial | AssetKind::LocalTerminal => return None,
            AssetKind::Redis => 6379,
            AssetKind::SqlServer => 1433,
            AssetKind::Mongo => 27017,
            AssetKind::Ssh => 22,
            AssetKind::Docker => 2375,
            AssetKind::Ftp => 21,
            AssetKind::Telnet => 23,
            AssetKind::Clickhouse => 8123,
            AssetKind::Elasticsearch => 9200,
            AssetKind::Cassandra => 9042,
            AssetKind::Doris | AssetKind::Starrocks => 9030,
            AssetKind::Tdengine => 6030,
        };
        Some(port)
    }
}

impl std::fmt::Display for AssetKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// 连接模型
// ---------------------------------------------------------------------------

/// 连接标签。`color` 为前端展示用的颜色值（如 `#409eff`），
/// 反序列化缺省时取 [`Tag::DEFAULT_COLOR`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub name: String,
    #[serde(default = "default_tag_color")]
    pub color: String,
}

impl Tag {
    /// 标签默认颜色。
    pub const DEFAULT_COLOR: &'static str = "#409eff";

    /// 新建一个默认颜色的标签。
    pub fn new(name: impl Into<String>) -> Self {
        Tag {
            name: name.into(),
            color: Self::DEFAULT_COLOR.to_string(),
        }
    }
}

pub(crate) fn default_tag_color() -> String {
    Tag::DEFAULT_COLOR.to_string()
}

/// 一条连接（数据库连接、SSH 主机等）。
///
/// `id` 为空、时间戳为 0 时，[`AssetStore::create`] 会自动生成/填充。
/// `extra` 放种类特有的扩展参数（如 SSH 私钥路径、Redis DB 编号、SSL 选项），
/// 整体加密落盘，可以安全地在里面放敏感内容。
/// `favorite` 收藏连接在 [`AssetStore::list`] 中置顶；`tags` 以明文 JSON
/// 落盘以便按标签搜索（标签本身不含敏感信息）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub kind: AssetKind,
    #[serde(default)]
    pub group: Option<String>,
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
    #[serde(default)]
    pub extra: serde_json::Value,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub last_connected_at: Option<i64>,
    /// 软删除时间戳（Unix 秒）；`None` 表示未删除，`Some` 表示在回收站中。
    #[serde(default)]
    pub deleted_at: Option<i64>,
    /// 是否收藏；收藏连接在列表中置顶。反序列化缺省为 `false`。
    #[serde(default)]
    pub favorite: bool,
    /// 标签列表。反序列化缺省为空。
    #[serde(default)]
    pub tags: Vec<Tag>,
}

impl Asset {
    /// 新建一条尚未落盘的连接（id/时间戳留空，由 store 填充；端口取种类默认值）。
    pub fn new(name: impl Into<String>, kind: AssetKind) -> Self {
        Asset {
            id: String::new(),
            name: name.into(),
            kind,
            group: None,
            host: None,
            port: kind.default_port(),
            username: None,
            password: None,
            database: None,
            extra: serde_json::Value::Null,
            created_at: 0,
            updated_at: 0,
            last_connected_at: None,
            deleted_at: None,
            favorite: false,
            tags: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 隧道配置
// ---------------------------------------------------------------------------

/// SSH 隧道配置（仅配置的持久化，隧道本身的建立由上层负责）。
///
/// `kind` 取值：`local`（本地转发）、`remote`（远程转发）、
/// `dynamic`（动态 SOCKS 转发）。`local` / `remote` 必须给出
/// `target_host` + `target_port`，`dynamic` 不要求目标。
/// `id` 为空、时间戳为 0 时，[`AssetStore::tunnel_create`] 会自动填充；
/// `bind_host` 为空时默认 `127.0.0.1`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelConfig {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `local` | `remote` | `dynamic`
    #[serde(default)]
    pub kind: String,
    /// 承载隧道的 SSH 连接 id（可空，由上层决定如何解析）。
    #[serde(default)]
    pub ssh_asset_id: Option<String>,
    #[serde(default)]
    pub bind_host: String,
    #[serde(default)]
    pub bind_port: u16,
    #[serde(default)]
    pub target_host: Option<String>,
    #[serde(default)]
    pub target_port: Option<u16>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl Default for TunnelConfig {
    fn default() -> Self {
        TunnelConfig {
            id: String::new(),
            name: String::new(),
            kind: "local".to_string(),
            ssh_asset_id: None,
            bind_host: "127.0.0.1".to_string(),
            bind_port: 0,
            target_host: None,
            target_port: None,
            created_at: 0,
            updated_at: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// 查询历史
// ---------------------------------------------------------------------------

/// `result_json` 落盘上限（256KB）；超出部分截断并追加截断标记。
pub const QUERY_HISTORY_RESULT_MAX_BYTES: usize = 256 * 1024;
/// 结果被截断时追加在 `result_json` 末尾的标记。
pub const QUERY_HISTORY_TRUNCATION_MARKER: &str = "\n...[已截断：结果超过 256KB]";

/// 一条查询历史记录。
///
/// `id` 为空、`created_at` 为 0 时，[`AssetStore::history_add`] 会自动填充。
/// `result_json` 超过 [`QUERY_HISTORY_RESULT_MAX_BYTES`] 时截断并追加
/// [`QUERY_HISTORY_TRUNCATION_MARKER`]，截断后的内容随返回值一并给出。
/// `favorite` 的记录在过期清理（[`AssetStore::history_cleanup`]）中豁免。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryHistory {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    /// 查询所属连接种类或来源标识（如 `mysql`、`redis`），原样保存。
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub sql: String,
    #[serde(default)]
    pub result_json: String,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub created_at: i64,
}

impl Default for QueryHistory {
    fn default() -> Self {
        QueryHistory {
            id: String::new(),
            asset_id: String::new(),
            asset_name: String::new(),
            kind: String::new(),
            sql: String::new(),
            result_json: String::new(),
            duration_ms: 0,
            success: false,
            error: None,
            favorite: false,
            created_at: 0,
        }
    }
}

/// 查询历史摘要（P04）：列表/分页/动态只回摘要，不带 `result_json`
/// 全文；详情按 ID 经 `history_get` 懒加载。`result_bytes` 为落盘
/// 结果字节数，`has_result` 表示是否有可回放结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryHistorySummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub sql: String,
    #[serde(default)]
    pub result_bytes: i64,
    #[serde(default)]
    pub has_result: bool,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// 最近打开
// ---------------------------------------------------------------------------

/// 最近打开上限（超出按 opened_at 淘汰最旧）。
pub const RECENT_OPENS_MAX: usize = 50;

/// 一条最近打开记录（连接本体 + 最近打开时间毫秒 + 累计打开次数）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentAsset {
    pub asset: Asset,
    pub opened_at: i64,
    pub open_count: i64,
}

// ---------------------------------------------------------------------------
// 连接健康检查
// ---------------------------------------------------------------------------

/// 一条连接的最近一次连接健康检查结果（每连接一行，覆盖更新）。
///
/// `status` 取值：`online`（最近一次检查成功）、`offline`（失败）、
/// `unknown`（预留，[`AssetStore::health_record`] 只写入前两种）。
/// `checked_at` 为最近一次检查时间；`last_success_at` 为最近一次检查
/// 成功的时间，失败时保留旧值，从未成功过则为 `None`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetHealth {
    #[serde(default)]
    pub asset_id: String,
    /// `online` | `offline` | `unknown`
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub latency_ms: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub checked_at: i64,
    #[serde(default)]
    pub last_success_at: Option<i64>,
}

// ---------------------------------------------------------------------------
// AI 会话
// ---------------------------------------------------------------------------

/// 一条 AI 对话会话（`model_id` 为创建时选用的模型配置 id，可空）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiSession {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// 本会话已落库 usage 累计（列表查询聚合，无用量时为 0）。
    #[serde(default)]
    pub prompt_tokens: i64,
    #[serde(default)]
    pub completion_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
}

/// 一条 AI 对话消息（role: user / assistant / system）。
/// assistant 可带 `reasoning_content` 与 token usage；user 可带图片
/// data URL 列表（多模态历史，重启后仍能续聊/展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMessage {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub reasoning_content: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub prompt_tokens: Option<i64>,
    #[serde(default)]
    pub completion_tokens: Option<i64>,
    #[serde(default)]
    pub total_tokens: Option<i64>,
    /// 本轮工具执行证据摘要（A16）：重启恢复/防重复执行用，
    /// 只存工具名/状态/账本/错误分类/脱敏摘要，不存原始参数与结果。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AiToolEvidence>,
}

/// 一条工具执行证据（A16）。落库前经 ai_policy::sanitize_tool_evidence
/// 脱敏限长。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AiToolEvidence {
    #[serde(default)]
    pub tool: String,
    /// done / error / denied / blocked / timeout 等终局状态。
    #[serde(default)]
    pub status: String,
    /// 本机文件变更账本 id（远端变更无本机账本，保持 None，A10）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    /// 脱敏后的一行摘要（路径/目标等，不含内容与密钥）。
    #[serde(default)]
    pub summary: String,
}

/// 追加消息时附带的元数据（usage 落库、推理过程、图片）。
#[derive(Debug, Clone, Default)]
pub struct AiMessageMeta {
    pub reasoning_content: String,
    pub images: Vec<String>,
    /// (prompt_tokens, completion_tokens, total_tokens)
    pub usage: Option<(i64, i64, i64)>,
    /// 工具执行证据摘要（A16），落库前自动脱敏限长。
    pub tool_calls: Vec<AiToolEvidence>,
}

