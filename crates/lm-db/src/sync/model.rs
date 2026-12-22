//! 结构模型：列/索引/外键/表结构与同步条目。

use super::*;

// ---------------------------------------------------------------------------
// 结构模型
// ---------------------------------------------------------------------------

/// 一列的结构定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnSchema {
    pub name: String,
    /// 完整类型，如 `varchar(255)`、`int unsigned`、`character varying(64)`、
    /// `timestamp without time zone`；SQLite 无声明类型时为空串。
    pub data_type: String,
    pub nullable: bool,
    /// 默认值 SQL 表达式文本（见模块文档），无默认值时为 `None`。
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub auto_increment: bool,
    #[serde(default)]
    pub comment: Option<String>,
}

impl ColumnSchema {
    /// 新建一列（可空、无默认值、非主键、非自增、无注释）。
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        ColumnSchema {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            default: None,
            primary_key: false,
            auto_increment: false,
            comment: None,
        }
    }
}

impl Default for ColumnSchema {
    fn default() -> Self {
        ColumnSchema::new("", "")
    }
}

/// 一个索引的结构定义（主键索引不包含在内，主键见列的 `primary_key`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct IndexSchema {
    pub name: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub unique: bool,
}

/// 一个外键的结构定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ForeignKeySchema {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_table: String,
    /// 被引用列；为空表示引用被引用表的主键。
    #[serde(default)]
    pub ref_columns: Vec<String>,
    /// `CASCADE` / `SET NULL` / `SET DEFAULT` / `RESTRICT` / `NO ACTION`。
    #[serde(default)]
    pub on_delete: Option<String>,
    #[serde(default)]
    pub on_update: Option<String>,
}

/// 一张表的完整结构定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableSchema {
    pub name: String,
    #[serde(default)]
    pub columns: Vec<ColumnSchema>,
    #[serde(default)]
    pub indexes: Vec<IndexSchema>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKeySchema>,
    /// 表注释（驱动能取到时填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// 引擎/模型（CH MergeTree、Doris 模型、TD 超级表等）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

/// 逻辑关系（无原生外键的库：按列名/类型推断或用户手工连线）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LogicalRelation {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    /// inferred（自动推断）/ confirmed（用户确认）/ manual（手工）。
    #[serde(default)]
    pub origin: String,
}

impl TableSchema {
    /// 主键列名（按列在表中的顺序；无主键时为空）。
    pub fn primary_key_columns(&self) -> Vec<String> {
        self.columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect()
    }

    pub(crate) fn column(&self, name: &str) -> Option<&ColumnSchema> {
        find_ci(&self.columns, name, |c| &c.name)
    }
}

/// 一个库/schema 的全部表结构（ER 图与结构同步的数据源）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SchemaInfo {
    /// 实际拉取的库名（MySQL）/ schema 名（Postgres）/ 附加库名（SQLite，
    /// 主库为 `main`）。
    pub database: String,
    #[serde(default)]
    pub tables: Vec<TableSchema>,
    /// 无原生外键时的逻辑关系（推断 + 用户确认后持久化恢复）。
    #[serde(default)]
    pub logical_relations: Vec<LogicalRelation>,
}

impl SchemaInfo {
    pub(crate) fn table(&self, name: &str) -> Option<&TableSchema> {
        find_ci(&self.tables, name, |t| &t.name)
    }
}

/// 一条同步项：一条（或一组多语句）可执行 SQL 加人读说明。
///
/// `category` 取值：`create_table` / `add_column` / `drop_column` /
/// `modify_column` / `add_index` / `drop_index` / `add_fk` / `drop_fk` /
/// `insert_row` / `update_row` / `delete_row` / `full_replace`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SyncItem {
    /// 确定性 id，如 `add_column:users:email`、`insert_row:users:id=1`。
    pub id: String,
    pub category: String,
    pub table: String,
    pub description: String,
    pub sql: String,
    /// 需人工处理项：预览中明示，执行时计 skipped 永不计成功。
    #[serde(default)]
    pub manual: bool,
}

/// 一张表的数据差异对比结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableDataDiff {
    pub table: String,
    /// 对齐所用的主键列（无主键时为空）。
    #[serde(default)]
    pub primary_key: Vec<String>,
    #[serde(default)]
    pub items: Vec<SyncItem>,
    /// 需要用户注意的问题（无主键、目标缺列、主键为空的行被跳过等）。
    #[serde(default)]
    pub warning: Option<String>,
}
