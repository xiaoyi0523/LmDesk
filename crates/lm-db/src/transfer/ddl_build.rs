//! DDL 拼装：CREATE TABLE（PG/SQLServer/Cassandra）与表清单收集。

use super::*;

// ---------------------------------------------------------------------------
// DDL 导出
// ---------------------------------------------------------------------------

/// information_schema 一列的定义（PostgreSQL / SQLServer 自拼 CREATE 用）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,
    /// information_schema 的 data_type（如 `character varying`、`nvarchar`）。
    pub data_type: String,
    /// PG 的 udt_name（数组/自定义类型还原用），SQLServer 为 None。
    #[serde(default)]
    pub udt_name: Option<String>,
    #[serde(default)]
    pub char_max_length: Option<i64>,
    #[serde(default)]
    pub numeric_precision: Option<i64>,
    #[serde(default)]
    pub numeric_scale: Option<i64>,
    /// SQLServer datetime2/time 的小数秒精度。
    #[serde(default)]
    pub datetime_precision: Option<i64>,
    pub nullable: bool,
    #[serde(default)]
    pub default: Option<String>,
    /// PG 自定义类型的 schema（udt_schema；pg_catalog 不限定）。
    #[serde(default)]
    pub udt_schema: Option<String>,
    /// PG identity 生成方式：`ALWAYS` / `BY DEFAULT`（非 identity 为 None）。
    #[serde(default)]
    pub identity_generation: Option<String>,
    /// SQLServer IDENTITY(seed, increment)。
    #[serde(default)]
    pub identity_seed: Option<i64>,
    #[serde(default)]
    pub identity_increment: Option<i64>,
    /// PG 生成列 / SQLServer 计算列的表达式（有值时不渲染类型与默认值）。
    #[serde(default)]
    pub generated: Option<String>,
    /// SQLServer 计算列是否 PERSISTED。
    #[serde(default)]
    pub generated_persisted: bool,
    /// SQLServer 命名默认约束名（渲染 `CONSTRAINT [名] DEFAULT ...`）。
    #[serde(default)]
    pub default_constraint_name: Option<String>,
}

impl ColumnDef {
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        ColumnDef {
            name: name.into(),
            data_type: data_type.into(),
            udt_name: None,
            char_max_length: None,
            numeric_precision: None,
            numeric_scale: None,
            datetime_precision: None,
            nullable: true,
            default: None,
            udt_schema: None,
            identity_generation: None,
            identity_seed: None,
            identity_increment: None,
            generated: None,
            generated_persisted: false,
            default_constraint_name: None,
        }
    }
}

/// PostgreSQL 类型渲染：varchar/char 带长度，numeric 带精度，
/// ARRAY 用 udt_name 还原 `类型[]`，USER-DEFINED 用 udt_name。
pub(crate) fn pg_type(column: &ColumnDef) -> String {
    let data_type = column.data_type.to_ascii_lowercase();
    match data_type.as_str() {
        "character varying" => match column.char_max_length {
            Some(n) if n > 0 => format!("varchar({n})"),
            _ => "varchar".to_string(),
        },
        "character" => match column.char_max_length {
            Some(n) if n > 0 => format!("char({n})"),
            _ => "char".to_string(),
        },
        "bit varying" | "bit" => match column.char_max_length {
            Some(n) if n > 0 => format!("{data_type}({n})"),
            _ => data_type,
        },
        "numeric" | "decimal" => match (column.numeric_precision, column.numeric_scale) {
            (Some(p), Some(s)) if s > 0 => format!("numeric({p},{s})"),
            (Some(p), _) => format!("numeric({p})"),
            _ => "numeric".to_string(),
        },
        "array" => {
            // udt_name 形如 _int4 / _text，去掉前导下划线加 []；
            // 自定义类型数组（如 _mood）带 schema 限定还原
            let base = column
                .udt_name
                .as_deref()
                .map(|u| u.strip_prefix('_').unwrap_or(u))
                .unwrap_or("text");
            format!("{}[]", pg_udt_name(column, base))
        }
        "user-defined" => match column.udt_name.as_deref() {
            Some(udt) => pg_udt_name(column, udt),
            None => data_type.clone(),
        },
        _ => data_type,
    }
}

/// PG 自定义类型名渲染：udt_schema 非 pg_catalog 时带 schema 限定
/// （枚举/域/composite 在别的 schema 里也能还原）；内置类型
/// （jsonb 等 udt_schema=pg_catalog）保持裸名。
pub(crate) fn pg_udt_name(column: &ColumnDef, udt: &str) -> String {
    match column
        .udt_schema
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "pg_catalog")
    {
        Some(schema) => qualified_name(Some(schema), udt, IdentQuote::DoubleQuote),
        None => udt.to_string(),
    }
}

/// SQLServer 类型渲染：字符/二进制带长度（-1 为 max），
/// decimal/numeric 带精度，datetime2/time 带小数秒精度。
pub(crate) fn sqlserver_type(column: &ColumnDef) -> String {
    let data_type = column.data_type.to_ascii_lowercase();
    match data_type.as_str() {
        "char" | "varchar" | "nchar" | "nvarchar" | "binary" | "varbinary" => {
            match column.char_max_length {
                Some(-1) => format!("{data_type}(max)"),
                Some(n) if n > 0 => format!("{data_type}({n})"),
                _ => data_type,
            }
        }
        "decimal" | "numeric" => match (column.numeric_precision, column.numeric_scale) {
            (Some(p), Some(s)) => format!("{data_type}({p},{s})"),
            (Some(p), None) => format!("{data_type}({p})"),
            _ => data_type,
        },
        "datetime2" | "time" | "datetimeoffset" => match column.datetime_precision {
            Some(n) => format!("{data_type}({n})"),
            None => data_type,
        },
        _ => data_type,
    }
}

pub(crate) fn build_create_table(
    style: IdentQuote,
    canonical: &str,
    schema: Option<&str>,
    table: &str,
    columns: &[ColumnDef],
    primary_key: &[String],
    type_of: fn(&ColumnDef) -> String,
) -> String {
    let mut lines: Vec<String> = columns
        .iter()
        .map(|column| {
            let name = quote_ident(&column.name, style);
            // 生成/计算列：PG 带类型 STORED，SQLServer 不带类型
            if let Some(expr) = column
                .generated
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty())
            {
                let mut line = if canonical == "postgres" {
                    format!("  {name} {} GENERATED ALWAYS AS ({expr}) STORED", type_of(column))
                } else {
                    let persisted = if column.generated_persisted {
                        " PERSISTED"
                    } else {
                        ""
                    };
                    format!("  {name} AS ({expr}){persisted}")
                };
                if canonical == "postgres" && !column.nullable {
                    line.push_str(" NOT NULL");
                }
                return line;
            }
            let mut line = format!("  {name} {}", type_of(column));
            if canonical == "postgres" {
                if let Some(generation) = column.identity_generation.as_deref() {
                    let generation = if generation.eq_ignore_ascii_case("ALWAYS") {
                        "ALWAYS"
                    } else {
                        "BY DEFAULT"
                    };
                    line.push_str(&format!(" GENERATED {generation} AS IDENTITY"));
                } else if let Some(default) = column
                    .default
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    line.push_str(&format!(" DEFAULT {default}"));
                }
            } else {
                if let (Some(seed), Some(increment)) =
                    (column.identity_seed, column.identity_increment)
                {
                    line.push_str(&format!(" IDENTITY({seed},{increment})"));
                } else if let Some(default) = column
                    .default
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    match column
                        .default_constraint_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                    {
                        Some(constraint) => line.push_str(&format!(
                            " CONSTRAINT {} DEFAULT {default}",
                            quote_ident(constraint, style)
                        )),
                        None => line.push_str(&format!(" DEFAULT {default}")),
                    }
                }
            }
            if !column.nullable {
                line.push_str(" NOT NULL");
            }
            line
        })
        .collect();
    if !primary_key.is_empty() {
        let cols: Vec<String> = primary_key
            .iter()
            .map(|c| quote_ident(c, style))
            .collect();
        lines.push(format!("  PRIMARY KEY ({})", cols.join(", ")));
    }
    format!(
        "CREATE TABLE {} (\n{}\n)",
        qualified_name(schema, table, style),
        lines.join(",\n")
    )
}

/// PostgreSQL CREATE TABLE 自拼（列 + 默认值/identity/生成列 +
/// NOT NULL + 主键；索引/外键/触发器由导出引擎另行拼装附带）。
pub fn build_pg_create_table(
    schema: Option<&str>,
    table: &str,
    columns: &[ColumnDef],
    primary_key: &[String],
) -> String {
    build_create_table(
        IdentQuote::DoubleQuote,
        "postgres",
        schema,
        table,
        columns,
        primary_key,
        pg_type,
    )
}

/// SQLServer CREATE TABLE 自拼（列 + 默认值/IDENTITY/计算列 +
/// NOT NULL + 主键；索引/外键/触发器由导出引擎另行拼装附带）。
pub fn build_sqlserver_create_table(
    schema: Option<&str>,
    table: &str,
    columns: &[ColumnDef],
    primary_key: &[String],
) -> String {
    build_create_table(
        IdentQuote::Bracket,
        "sql_server",
        schema,
        table,
        columns,
        primary_key,
        sqlserver_type,
    )
}

// ---------------------------------------------------------------------------
// PG / SQLServer DDL 附带对象（索引 / 约束 / 外键 / 触发器）
// ---------------------------------------------------------------------------

/// SQLServer 一个索引（sys.indexes + sys.index_columns 聚合结果）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlServerIndex {
    pub name: String,
    /// CLUSTERED / NONCLUSTERED / COLUMNSTORE 等 type_desc。
    pub type_desc: String,
    pub is_unique: bool,
    pub is_disabled: bool,
    #[serde(default)]
    pub filter: Option<String>,
    /// 键列：(列名, 是否降序)，按 key_ordinal 序。
    pub columns: Vec<(String, bool)>,
    /// INCLUDE 列，按 index_column_id 序。
    #[serde(default)]
    pub included: Vec<String>,
}

/// SQLServer CREATE INDEX 拼装。仅行存储 CLUSTERED/NONCLUSTERED
/// 可拼；列存储/XML/空间等返回 None（调用方以注释如实标注）。
pub fn build_sqlserver_index(
    schema: Option<&str>,
    table: &str,
    index: &SqlServerIndex,
) -> Option<String> {
    let clustered = match index.type_desc.to_ascii_uppercase().as_str() {
        "CLUSTERED" => "CLUSTERED ",
        "NONCLUSTERED" => "NONCLUSTERED ",
        _ => return None,
    };
    if index.columns.is_empty() {
        return None;
    }
    let style = IdentQuote::Bracket;
    let unique = if index.is_unique { "UNIQUE " } else { "" };
    let cols: Vec<String> = index
        .columns
        .iter()
        .map(|(name, desc)| {
            format!(
                "{} {}",
                quote_ident(name, style),
                if *desc { "DESC" } else { "ASC" }
            )
        })
        .collect();
    let mut sql = format!(
        "CREATE {unique}{clustered}INDEX {} ON {} ({})",
        quote_ident(&index.name, style),
        qualified_name(schema, table, style),
        cols.join(", ")
    );
    if !index.included.is_empty() {
        let included: Vec<String> = index
            .included
            .iter()
            .map(|c| quote_ident(c, style))
            .collect();
        sql.push_str(&format!(" INCLUDE ({})", included.join(", ")));
    }
    if let Some(filter) = index.filter.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        sql.push_str(&format!(" WHERE {filter}"));
    }
    if index.is_disabled {
        sql.push_str(&format!(
            ";\nALTER INDEX {} ON {} DISABLE",
            quote_ident(&index.name, style),
            qualified_name(schema, table, style)
        ));
    }
    Some(sql)
}

/// SQLServer 一个外键（sys.foreign_keys + sys.foreign_key_columns 聚合）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlServerForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
    /// NO_ACTION / CASCADE / SET_NULL / SET_DEFAULT（referential_action_desc）。
    pub on_delete: String,
    pub on_update: String,
    pub is_disabled: bool,
    pub is_not_trusted: bool,
}

pub(crate) fn sqlserver_referential_action(desc: &str) -> Option<&'static str> {
    match desc.to_ascii_uppercase().as_str() {
        "CASCADE" => Some("CASCADE"),
        "SET_NULL" => Some("SET NULL"),
        "SET_DEFAULT" => Some("SET DEFAULT"),
        _ => None, // NO_ACTION 为默认，不写
    }
}

/// SQLServer 外键 ALTER TABLE ADD CONSTRAINT 拼装；
/// 禁用/未受信任状态以 NOCHECK 如实还原。
pub fn build_sqlserver_foreign_key(
    schema: Option<&str>,
    table: &str,
    fk: &SqlServerForeignKey,
) -> String {
    let style = IdentQuote::Bracket;
    let quote_cols = |cols: &[String]| {
        cols.iter()
            .map(|c| quote_ident(c, style))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut sql = format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
        qualified_name(schema, table, style),
        quote_ident(&fk.name, style),
        quote_cols(&fk.columns),
        qualified_name(Some(&fk.ref_schema), &fk.ref_table, style),
        quote_cols(&fk.ref_columns)
    );
    if let Some(action) = sqlserver_referential_action(&fk.on_delete) {
        sql.push_str(&format!(" ON DELETE {action}"));
    }
    if let Some(action) = sqlserver_referential_action(&fk.on_update) {
        sql.push_str(&format!(" ON UPDATE {action}"));
    }
    if fk.is_disabled || fk.is_not_trusted {
        // ADD 时默认校验存量数据；原约束禁用/未受信任则补 NOCHECK
        sql.push_str(&format!(
            ";\nALTER TABLE {} NOCHECK CONSTRAINT {}",
            qualified_name(schema, table, style),
            quote_ident(&fk.name, style)
        ));
    }
    sql
}

/// SQLServer 唯一约束 ALTER TABLE ADD CONSTRAINT 拼装。
pub fn build_sqlserver_unique_constraint(
    schema: Option<&str>,
    table: &str,
    name: &str,
    clustered: bool,
    columns: &[String],
) -> String {
    let style = IdentQuote::Bracket;
    let cols: Vec<String> = columns.iter().map(|c| quote_ident(c, style)).collect();
    format!(
        "ALTER TABLE {} ADD CONSTRAINT {} UNIQUE {}({})",
        qualified_name(schema, table, style),
        quote_ident(name, style),
        if clustered { "CLUSTERED " } else { "NONCLUSTERED " },
        cols.join(", ")
    )
}

/// Cassandra 一列的定义（system_schema.columns）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CassandraColumn {
    pub name: String,
    /// partition_key / clustering / regular / static。
    pub kind: String,
    pub position: i64,
    pub data_type: String,
}

/// Cassandra CREATE TABLE 自拼：分区键 + 聚类键组 PRIMARY KEY。
/// （DESCRIBE TABLE 是 cqlsh 命令、走不了原生协议，引擎层先试
/// DESCRIBE、失败后用 system_schema 走这里兜底。）
pub fn build_cassandra_create_table(
    keyspace: Option<&str>,
    table: &str,
    columns: &[CassandraColumn],
) -> String {
    let style = IdentQuote::DoubleQuote;
    let mut lines: Vec<String> = columns
        .iter()
        .map(|c| format!("  {} {}", quote_ident(&c.name, style), c.data_type))
        .collect();
    let keys = |kind: &str| -> Vec<String> {
        let mut cols: Vec<&CassandraColumn> =
            columns.iter().filter(|c| c.kind == kind).collect();
        cols.sort_by_key(|c| c.position);
        cols.iter().map(|c| quote_ident(&c.name, style)).collect()
    };
    let partition = keys("partition_key");
    let clustering = keys("clustering");
    if !partition.is_empty() {
        let partition_part = if partition.len() == 1 {
            partition[0].clone()
        } else {
            format!("({})", partition.join(", "))
        };
        let mut all = vec![partition_part];
        all.extend(clustering);
        lines.push(format!("  PRIMARY KEY ({})", all.join(", ")));
    }
    format!(
        "CREATE TABLE {} (\n{}\n)",
        qualified_name(keyspace, table, style),
        lines.join(",\n")
    )
}

/// 从元数据树枚举表（整库 DDL 用）：只收 `kind == "table"` 的节点，
/// 有效 schema 取父节点名（SQLServer 树为 库→schema→表，取 schema；
/// SQLite 父节点是文件名，有效 schema 为 None）。
/// `schema` 过滤时，任一祖先名匹配即收（库名/schema 名都可作过滤）。
/// 返回 `(schema, table)` 列表，已去重、保持树序。
pub fn collect_tables(
    tree: &[TreeNode],
    schema: Option<&str>,
    kind: &str,
) -> Vec<(Option<String>, String)> {
    let is_sqlite = canonical_kind(kind) == Some("sqlite");
    let filter = schema.map(str::trim).filter(|s| !s.is_empty());
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    fn walk(
        nodes: &[TreeNode],
        ancestors: &mut Vec<String>,
        filter: Option<&str>,
        is_sqlite: bool,
        out: &mut Vec<(Option<String>, String)>,
    ) {
        for node in nodes {
            if node.kind == "table" {
                let matched = match filter {
                    None => true,
                    Some(f) => ancestors.iter().any(|a| a == f),
                };
                if matched {
                    let effective = if is_sqlite {
                        None
                    } else {
                        ancestors.last().cloned()
                    };
                    let entry = (effective, node.name.clone());
                    if !out.contains(&entry) {
                        out.push(entry);
                    }
                }
            }
            ancestors.push(node.name.clone());
            walk(&node.children, ancestors, filter, is_sqlite, out);
            ancestors.pop();
        }
    }
    walk(tree, &mut Vec::new(), filter, is_sqlite, &mut out);
    out
}
