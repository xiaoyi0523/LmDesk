//! DB12 跨库迁移：MySQL / PostgreSQL / SQLite 常用类型映射、
//! 写入前差异清单（类型/时区/自增/约束）、不可转换项人工决定、
//! 迁移结果核对（行数+内容校验和）与可重试。

use super::*;

/// 一列的迁移映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrateColumnPlan {
    pub name: String,
    pub source_type: String,
    pub target_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    /// 差异说明（无差异为空）。
    #[serde(default)]
    pub notes: Vec<String>,
    /// 不可自动转换、需人工决定时为 true（计划不可直接执行）。
    #[serde(default)]
    pub needs_decision: bool,
}

/// 迁移计划。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationPlan {
    pub from_kind: String,
    pub to_kind: String,
    pub table: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_schema: Option<String>,
    pub columns: Vec<MigrateColumnPlan>,
    pub create_sql: String,
    /// 索引/外键等约束差异说明。
    #[serde(default)]
    pub constraint_notes: Vec<String>,
    /// 存在 needs_decision 列时为 false，必须先人工处理。
    pub executable: bool,
}

fn split_type(data_type: &str) -> (String, Option<String>, bool) {
    let lower = data_type.trim().to_ascii_lowercase();
    let unsigned = lower.contains("unsigned");
    let base = lower
        .replace(" unsigned", "")
        .trim()
        .to_string();
    if let Some(at) = base.find('(') {
        let name = base[..at].trim().to_string();
        let args = base[at + 1..].trim_end_matches(')').trim().to_string();
        (name, Some(args), unsigned)
    } else {
        (base, None, unsigned)
    }
}

/// 类型映射：返回 (目标类型, 差异说明, 需人工决定)。
fn map_type(from: &str, to: &str, data_type: &str) -> (String, Vec<String>, bool) {
    let (base, args, unsigned) = split_type(data_type);
    let mut notes = Vec::new();
    let arg = |default: &str| args.clone().unwrap_or_else(|| default.to_string());
    let mapped: Option<String> = match (from, to) {
        // ---- MySQL -> PostgreSQL
        ("mysql", "postgres") => match base.as_str() {
            "tinyint" if args.as_deref() == Some("1") => {
                notes.push("tinyint(1) 按布尔迁移，值 0/1 转 false/true".into());
                Some("boolean".into())
            }
            "tinyint" | "smallint" => Some("smallint".into()),
            "mediumint" | "int" | "integer" => Some(if unsigned { "bigint".into() } else { "integer".into() }),
            "bigint" => {
                if unsigned {
                    notes.push("bigint unsigned 超出 PG bigint 范围，按 numeric(20) 迁移".into());
                    Some("numeric(20)".into())
                } else {
                    Some("bigint".into())
                }
            }
            "float" => Some("real".into()),
            "double" | "double precision" => Some("double precision".into()),
            "decimal" | "numeric" => Some(format!("numeric({})", arg("10,0"))),
            "varchar" | "char" => Some(format!("{}({})", base, arg("255"))),
            "text" | "tinytext" | "mediumtext" | "longtext" => Some("text".into()),
            "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => {
                notes.push("二进制按 bytea 迁移".into());
                Some("bytea".into())
            }
            "date" => Some("date".into()),
            "datetime" => {
                notes.push("datetime 无时区，按 timestamp without time zone 迁移".into());
                Some("timestamp without time zone".into())
            }
            "timestamp" => {
                notes.push("MySQL timestamp 带时区转换，按 timestamptz 迁移，注意会话时区".into());
                Some("timestamp with time zone".into())
            }
            "time" => Some("time".into()),
            "year" => Some("smallint".into()),
            "json" => Some("jsonb".into()),
            "enum" => {
                notes.push("enum 按 varchar + 检查约束需人工确认取值集".into());
                Some("varchar(255)".into())
            }
            "set" => {
                notes.push("set 类型 PG 无对应，需人工决定拆分方式".into());
                return ("text".into(), notes, true);
            }
            "bit" => Some(format!("bit({})", arg("1"))),
            _ => None,
        },
        // ---- PostgreSQL -> MySQL
        ("postgres", "mysql") => match base.as_str() {
            "boolean" | "bool" => {
                notes.push("boolean 按 tinyint(1) 迁移".into());
                Some("tinyint(1)".into())
            }
            "smallint" | "int2" => Some("smallint".into()),
            "integer" | "int" | "int4" => Some("int".into()),
            "bigint" | "int8" => Some("bigint".into()),
            "real" | "float4" => Some("float".into()),
            "double precision" | "float8" => Some("double".into()),
            "numeric" | "decimal" => Some(format!("decimal({})", arg("10,0"))),
            "character varying" | "varchar" => Some(format!("varchar({})", arg("255"))),
            "character" | "char" => Some(format!("char({})", arg("1"))),
            "text" => Some("longtext".into()),
            "bytea" => Some("longblob".into()),
            "date" => Some("date".into()),
            "timestamp without time zone" | "timestamp" => {
                notes.push("无时区时间戳按 datetime 迁移".into());
                Some("datetime".into())
            }
            "timestamp with time zone" | "timestamptz" => {
                notes.push("带时区时间戳按 timestamp 迁移，值按目标会话时区转换".into());
                Some("timestamp".into())
            }
            "time" | "time without time zone" => Some("time".into()),
            "json" | "jsonb" => Some("json".into()),
            "uuid" => {
                notes.push("uuid 按 char(36) 迁移".into());
                Some("char(36)".into())
            }
            "serial" => Some("int".into()),
            "bigserial" => Some("bigint".into()),
            "array" | "integer[]" | "text[]" => {
                notes.push("数组类型 MySQL 无对应，需人工决定（JSON 或拆表）".into());
                return ("json".into(), notes, true);
            }
            _ if base.ends_with("[]") => {
                notes.push("数组类型 MySQL 无对应，需人工决定（JSON 或拆表）".into());
                return ("json".into(), notes, true);
            }
            _ => None,
        },
        // ---- -> SQLite（类型亲和）
        (_, "sqlite") => match base.as_str() {
            "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "int2"
            | "int4" | "int8" | "serial" | "bigserial" | "year" => Some("INTEGER".into()),
            "float" | "double" | "double precision" | "real" | "float4" | "float8" => {
                Some("REAL".into())
            }
            "decimal" | "numeric" => {
                notes.push("SQLite 无定点数，按 NUMERIC 亲和迁移（可能转浮点）".into());
                Some("NUMERIC".into())
            }
            "boolean" | "bool" => Some("INTEGER".into()),
            "blob" | "bytea" | "binary" | "varbinary" | "tinyblob" | "mediumblob"
            | "longblob" => Some("BLOB".into()),
            "json" | "jsonb" | "enum" | "set" | "uuid" => Some("TEXT".into()),
            "date" | "datetime" | "timestamp" | "timestamp without time zone"
            | "timestamp with time zone" | "timestamptz" | "time" => {
                notes.push("日期时间按 TEXT（ISO 格式）迁移".into());
                Some("TEXT".into())
            }
            _ if base.contains("char") || base.contains("text") => Some("TEXT".into()),
            _ => None,
        },
        // ---- SQLite -> MySQL/PostgreSQL（按声明类型亲和推断）
        ("sqlite", "mysql") | ("sqlite", "postgres") => match base.as_str() {
            "integer" | "int" | "bigint" => Some(if to == "mysql" { "bigint".into() } else { "bigint".into() }),
            "real" | "double" | "float" => Some(if to == "mysql" {
                "double".into()
            } else {
                "double precision".into()
            }),
            "numeric" | "decimal" => Some(if to == "mysql" {
                "decimal(18,6)".into()
            } else {
                "numeric(18,6)".into()
            }),
            "blob" => Some(if to == "mysql" { "longblob".into() } else { "bytea".into() }),
            "text" | "" => {
                if base.is_empty() {
                    notes.push("SQLite 列无声明类型，按 text 迁移需人工确认".into());
                    return (
                        if to == "mysql" { "longtext".into() } else { "text".into() },
                        notes,
                        true,
                    );
                }
                Some(if to == "mysql" { "longtext".into() } else { "text".into() })
            }
            _ if base.contains("char") => Some(format!("varchar({})", arg("255"))),
            _ => None,
        },
        _ => None,
    };
    match mapped {
        Some(target) => (target, notes, false),
        None => {
            // 全方言类型映射矩阵兜底（CH/Doris/SR/TD/Cassandra/SQLServer/
            // DuckDB/Mongo/ES/Redis 等），降级说明进 notes
            let (target, note) = crate::sync::map_type(from, to, data_type);
            if let Some(note) = note {
                notes.push(note);
            }
            (target, notes, false)
        }
    }
}

/// 生成迁移计划（写入前差异清单）。同种类迁移直接拒绝（用同步功能）。
pub fn plan_migration(
    from_kind: &str,
    to_kind: &str,
    table: &TableSchema,
    target_schema: Option<&str>,
) -> Result<MigrationPlan> {
    let from = workbench_kind(from_kind)?;
    let to = workbench_kind(to_kind)?;
    // 全部已知种类可迁移：MySQL/PG/SQLite 走下方精细映射，
    // 其余种类走 sync 类型映射矩阵（map_type 全方言）+ 降级说明。
    if from == to {
        return Err(DbError::Query(
            "源与目标同种类，请用结构/数据同步而不是跨库迁移".into(),
        ));
    }
    if table.columns.is_empty() {
        return Err(DbError::Query("源表没有列，无法迁移".into()));
    }
    let style = quote_style(to);
    let mut columns = Vec::new();
    let mut defs = Vec::new();
    let mut pk: Vec<String> = Vec::new();
    for col in &table.columns {
        let (target_type, mut notes, needs_decision) = map_type(from, to, &col.data_type);
        if col.auto_increment {
            notes.push(match to {
                "postgres" => "自增列迁移为 GENERATED BY DEFAULT AS IDENTITY，数据导入后需重置序列".into(),
                "mysql" => "自增列迁移为 AUTO_INCREMENT".into(),
                _ => "自增列在 SQLite 按 INTEGER PRIMARY KEY 语义迁移".into(),
            });
        }
        if col.default.is_some() {
            notes.push(format!(
                "默认值表达式 {} 未自动迁移（方言差异），需人工确认",
                col.default.as_deref().unwrap_or("")
            ));
        }
        let mut def = format!("{} {}", quote_ident(&col.name, style), target_type);
        if col.auto_increment {
            match to {
                "postgres" => def.push_str(" GENERATED BY DEFAULT AS IDENTITY"),
                "mysql" => def.push_str(" AUTO_INCREMENT"),
                _ => {}
            }
        }
        if !col.nullable {
            def.push_str(" NOT NULL");
        }
        defs.push(def);
        if col.primary_key {
            pk.push(quote_ident(&col.name, style));
        }
        columns.push(MigrateColumnPlan {
            name: col.name.clone(),
            source_type: col.data_type.clone(),
            target_type,
            nullable: col.nullable,
            primary_key: col.primary_key,
            auto_increment: col.auto_increment,
            notes,
            needs_decision,
        });
    }
    if !pk.is_empty() {
        defs.push(format!("PRIMARY KEY ({})", pk.join(", ")));
    }
    let qualified = qualified_name(target_schema, &table.name, style);
    let create_sql = format!("CREATE TABLE {qualified} (\n  {}\n)", defs.join(",\n  "));

    let mut constraint_notes = Vec::new();
    for index in &table.indexes {
        constraint_notes.push(format!(
            "索引 {}（{}）{}未自动迁移，建表后请按目标方言重建",
            index.name,
            index.columns.join(", "),
            if index.unique { "唯一，" } else { "" }
        ));
    }
    for fk in &table.foreign_keys {
        constraint_notes.push(format!(
            "外键 {}（{} -> {}.{}）未自动迁移，数据导入后请重建",
            fk.name,
            fk.columns.join(", "),
            fk.ref_table,
            fk.ref_columns.join(", ")
        ));
    }
    let executable = columns.iter().all(|c| !c.needs_decision);
    Ok(MigrationPlan {
        from_kind: from.to_string(),
        to_kind: to.to_string(),
        table: table.name.clone(),
        target_schema: target_schema.map(str::to_string),
        columns,
        create_sql,
        constraint_notes,
        executable,
    })
}

/// 迁移时单值转换（布尔/JSON/二进制前缀等）。
pub fn convert_migrate_value(from_kind: &str, to_kind: &str, column: &MigrateColumnPlan, value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    let _ = (from_kind, to_kind);
    // tinyint(1) -> boolean
    if column.target_type == "boolean" {
        return match value {
            Value::Bool(b) => Value::Bool(*b),
            Value::Number(n) => Value::Bool(n.as_i64() != Some(0)),
            Value::String(s) => Value::Bool(matches!(s.as_str(), "1" | "true" | "t")),
            other => other.clone(),
        };
    }
    // boolean -> tinyint(1) / INTEGER
    if matches!(column.source_type.to_ascii_lowercase().as_str(), "boolean" | "bool") {
        if let Value::Bool(b) = value {
            return Value::Number(i64::from(*b).into());
        }
    }
    // D06：目标二进制列的驱动展示串打类型标记，文本列不改类型
    if crate::is_binary_type(&column.target_type) {
        return crate::tag_binary_value(&column.target_type, value.clone());
    }
    // 对象/数组 -> JSON 文本列
    if matches!(value, Value::Object(_) | Value::Array(_))
        && matches!(column.target_type.as_str(), "text" | "longtext" | "varchar(255)")
    {
        return Value::String(serde_json::to_string(value).unwrap_or_default());
    }
    value.clone()
}

/// 内容校验和：行按列序规范化后 FNV（迁移前后同口径对比）。
pub fn rows_checksum(rows: &[Vec<Value>]) -> String {
    let mut buf = Vec::new();
    for row in rows {
        for cell in row {
            buf.extend_from_slice(serde_json::to_string(cell).unwrap_or_default().as_bytes());
            buf.push(0x1f);
        }
        buf.push(0x1e);
    }
    fnv1a_hex(&buf)
}

/// 迁移核对结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationVerify {
    pub source_rows: u64,
    pub target_rows: u64,
    pub source_checksum: String,
    pub target_checksum: String,
    pub matched: bool,
    pub notes: Vec<String>,
}

pub fn verify_migration(
    source_rows: &[Vec<Value>],
    target_rows: &[Vec<Value>],
) -> MigrationVerify {
    let source_checksum = rows_checksum(source_rows);
    let target_checksum = rows_checksum(target_rows);
    let mut notes = Vec::new();
    if source_rows.len() != target_rows.len() {
        notes.push(format!(
            "行数不一致：源 {} 行，目标 {} 行",
            source_rows.len(),
            target_rows.len()
        ));
    }
    if source_checksum != target_checksum {
        notes.push(
            "内容校验和不一致（类型转换/排序差异也可能导致，请抽查差异行后重试）".into(),
        );
    }
    MigrationVerify {
        source_rows: source_rows.len() as u64,
        target_rows: target_rows.len() as u64,
        matched: source_rows.len() == target_rows.len() && source_checksum == target_checksum,
        source_checksum,
        target_checksum,
        notes,
    }
}

/// 按计划为指定表名生成建表 SQL（D05 暂存表用，与正式表同结构）。
pub fn migration_create_sql(
    plan: &MigrationPlan, target_schema: Option<&str>, table: &str,
) -> String {
    let style = quote_style(&plan.to_kind);
    let mut defs = Vec::new();
    let mut pk = Vec::new();
    for col in &plan.columns {
        let mut def = format!("{} {}", quote_ident(&col.name, style), col.target_type);
        if col.auto_increment {
            match plan.to_kind.as_str() {
                "postgres" => def.push_str(" GENERATED BY DEFAULT AS IDENTITY"),
                "mysql" => def.push_str(" AUTO_INCREMENT"),
                _ => {}
            }
        }
        if !col.nullable {
            def.push_str(" NOT NULL");
        }
        defs.push(def);
        if col.primary_key {
            pk.push(quote_ident(&col.name, style));
        }
    }
    if !pk.is_empty() {
        defs.push(format!("PRIMARY KEY ({})", pk.join(", ")));
    }
    format!(
        "CREATE TABLE {} (\n  {}\n)",
        qualified_name(target_schema, table, style),
        defs.join(",\n  ")
    )
}

/// 单行内容指纹（D05 流式核对：只留每行哈希，不驻留全表行）。
pub fn row_fingerprint(row: &[Value]) -> String {
    let mut buf = Vec::new();
    for cell in row {
        buf.extend_from_slice(serde_json::to_string(cell).unwrap_or_default().as_bytes());
        buf.push(0x1f);
    }
    fnv1a_hex(&buf)
}

/// 由行指纹集合生成核对结果（排序后比对，行序无关）。
pub fn verify_migration_fingerprints(
    source: &[String], target: &[String],
) -> MigrationVerify {
    let mut src = source.to_vec();
    let mut tgt = target.to_vec();
    src.sort();
    tgt.sort();
    let source_checksum = fnv1a_hex(src.join("\n").as_bytes());
    let target_checksum = fnv1a_hex(tgt.join("\n").as_bytes());
    let mut notes = Vec::new();
    if src.len() != tgt.len() {
        notes.push(format!(
            "行数不一致：源 {} 行，目标 {} 行", src.len(), tgt.len()));
    }
    if src != tgt {
        notes.push(
            "内容校验和不一致（类型转换/排序差异也可能导致，请抽查差异行后重试）".into());
    }
    MigrationVerify {
        source_rows: src.len() as u64,
        target_rows: tgt.len() as u64,
        matched: src == tgt,
        source_checksum,
        target_checksum,
        notes,
    }
}

/// D05 表切换（rename）语句：旧表改名保留回滚、暂存表改名转正。
/// MySQL 多表 RENAME 单语句原子；其余方言两条 ALTER，调用方
/// 在第二条失败时把旧表改回原名补偿。`old_exists=false` 时只转正。
pub fn migration_switch_sql(
    kind: &str,
    target_schema: Option<&str>,
    table: &str,
    staging: &str,
    rollback: &str,
    old_exists: bool,
) -> Vec<String> {
    let style = quote_style(kind);
    let q = |name: &str| qualified_name(target_schema, name, style);
    let bare = |name: &str| quote_ident(name, style);
    if kind == "mysql" {
        if old_exists {
            vec![format!(
                "RENAME TABLE {} TO {}, {} TO {}",
                q(table), q(rollback), q(staging), q(table))]
        } else {
            vec![format!("RENAME TABLE {} TO {}", q(staging), q(table))]
        }
    } else if old_exists {
        vec![
            format!("ALTER TABLE {} RENAME TO {}", q(table), bare(rollback)),
            format!("ALTER TABLE {} RENAME TO {}", q(staging), bare(table)),
        ]
    } else {
        vec![format!("ALTER TABLE {} RENAME TO {}", q(staging), bare(table))]
    }
}

/// D05 切换失败补偿：把已改名的旧表改回原名。
pub fn migration_rollback_sql(
    kind: &str, target_schema: Option<&str>, table: &str, rollback: &str,
) -> String {
    let style = quote_style(kind);
    if kind == "mysql" {
        format!("RENAME TABLE {} TO {}",
            qualified_name(target_schema, rollback, style),
            qualified_name(target_schema, table, style))
    } else {
        format!("ALTER TABLE {} RENAME TO {}",
            qualified_name(target_schema, rollback, style),
            quote_ident(table, style))
    }
}
