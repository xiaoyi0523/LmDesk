//! 表设计器子模块：model（由 designer.rs 按功能拆分，行为不变）。

use super::*;

// 设计模型（字段名与前端契约严格一致）
// ---------------------------------------------------------------------------

/// 一张表的完整设计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableDesign {
    pub name: String,
    /// 库/schema 名（MySQL/Doris/StarRocks/ClickHouse/TDengine 为库名，
    /// Postgres/SQLServer/DuckDB 为 schema，SQLite 为附加库名）。
    #[serde(default)]
    pub schema: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    /// 存储引擎（MySQL 如 `InnoDB`，ClickHouse 如 `MergeTree`，
    /// Doris/StarRocks 固定 `OLAP`）。
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub charset: Option<String>,
    #[serde(default)]
    pub collation: Option<String>,
    /// ClickHouse `ORDER BY` 排序键表达式。
    #[serde(default)]
    pub order_by: Option<String>,
    /// 分区表达式（ClickHouse `PARTITION BY`、MySQL 分区子句后半段）。
    #[serde(default)]
    pub partition_by: Option<String>,
    /// Doris/StarRocks 数据模型：`DUPLICATE` / `UNIQUE` / `AGGREGATE` /
    /// `PRIMARY`（StarRocks 主键模型，回填时出现；大小写不敏感）。
    #[serde(default)]
    pub model: Option<String>,
    /// Doris/StarRocks 分桶键列。
    #[serde(default)]
    pub distributed_by: Vec<String>,
    /// Doris/StarRocks 分桶数。
    #[serde(default)]
    pub buckets: Option<i64>,
    /// Doris/StarRocks 副本数（`replication_num`）。
    #[serde(default)]
    pub replication: Option<i64>,
    /// TDengine 模式：`super` 超级表（兼容 `stable`）/ `normal` 普通表 /
    /// `child` 子表（仅回填时出现，结构由超级表决定）。
    #[serde(default)]
    pub tdengine_mode: Option<String>,
    #[serde(default)]
    pub columns: Vec<DesignColumn>,
    /// TDengine 超级表标签列。
    #[serde(default)]
    pub tags: Vec<DesignColumn>,
    #[serde(default)]
    pub indexes: Vec<DesignIndex>,
    #[serde(default)]
    pub foreign_keys: Vec<DesignForeignKey>,
    /// 方言表选项（Cassandra compaction/compression/TTL/复制策略，
    /// Doris/StarRocks 分区等），键值原文拼入 WITH/PROPERTIES。
    #[serde(default)]
    pub options: std::collections::HashMap<String, String>,
}

/// 设计中的一列。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DesignColumn {
    /// 原列名（改表时对应原表列；为空表示新增列）。
    #[serde(default)]
    pub original_name: Option<String>,
    pub name: String,
    /// 基础类型，如 `varchar`、`decimal`、`character varying`。
    pub data_type: String,
    /// 长度/精度，如 `"255"`、`"10,2"`；枚举为 `"'a','b'"`。
    #[serde(default)]
    pub length: Option<String>,
    #[serde(default = "default_true")]
    pub nullable: bool,
    /// 默认值 SQL 表达式文本。
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub auto_increment: bool,
    /// Doris/StarRocks 聚合模型聚合函数（SUM/REPLACE/MAX/MIN/
    /// REPLACE_IF_NOT_NULL/HLL_UNION/BITMAP_UNION）。
    #[serde(default)]
    pub aggregate: Option<String>,
    /// Cassandra clustering 列排序方向（ASC/DESC）；有值即 clustering key。
    #[serde(default)]
    pub clustering_order: Option<String>,
    /// Cassandra 静态列。
    #[serde(default)]
    pub static_column: bool,
}

pub(super) fn default_true() -> bool {
    true
}

/// 设计中的一个索引（主键不在内，主键见列的 `primary_key`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DesignIndex {
    #[serde(default)]
    pub original_name: Option<String>,
    pub name: String,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub unique: bool,
}

/// 设计中的一个外键。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DesignForeignKey {
    #[serde(default)]
    pub original_name: Option<String>,
    pub name: String,
    #[serde(default)]
    pub columns: Vec<String>,
    pub ref_table: String,
    /// 被引用列；为空表示引用被引用表主键。
    #[serde(default)]
    pub ref_columns: Vec<String>,
    /// `CASCADE` / `SET NULL` / `SET DEFAULT` / `RESTRICT` / `NO ACTION`。
    #[serde(default)]
    pub on_delete: Option<String>,
    #[serde(default)]
    pub on_update: Option<String>,
}

/// SQL 预览：可执行语句列表 + 需用户注意的警告（不支持项、无变更等）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DesignPreview {
    #[serde(default)]
    pub statements: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// 方言常用类型（前端类型下拉数据源）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TypeInfo {
    pub name: String,
    /// 长度填写提示，如「长度，如 255」；None 表示该类型不带长度。
    #[serde(default)]
    pub length_hint: Option<String>,
    /// 选中该类型时预填的长度。
    #[serde(default)]
    pub default_length: Option<String>,
}
