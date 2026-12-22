//! ER 编辑 ALTER SQL 生成。

use super::*;

// ---------------------------------------------------------------------------
// ER 编辑 SQL 生成
// ---------------------------------------------------------------------------

pub(crate) fn ensure_name(value: &str, what: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(DbError::Other(format!("{what}不能为空")))
    } else {
        Ok(())
    }
}

/// ER 编辑：新增列的 ALTER SQL。
///
/// - 三种库都支持 `ADD COLUMN`；`column.primary_key` 时 MySQL/Postgres
///   附带 `ADD PRIMARY KEY` 子句（目标表已有主键时执行会失败）；
/// - SQLite 不支持新增主键/自增列、也不支持新增无默认值的 NOT NULL
///   列，这三种情况返回 [`DbError::Unsupported`]（需重建表）。
pub fn alter_add_column_sql(kind: &str, table: &str, column: &ColumnSchema) -> Result<String> {
    let kind = ensure_supported(kind, "ER 编辑")?;
    if kind == "redis" {
        return Err(DbError::Unsupported(
            "redis 无表结构，ER 编辑不适用（key 前缀分组见结构拉取）".into(),
        ));
    }
    match kind {
        "mongo" => {
            return Ok(format!(
                "db.runCommand({{ collMod: {}, validator: {{ $jsonSchema: {{ bsonType: \"object\", properties: {{ {}: {{ bsonType: {} }} }} }} }} }})",
                serde_json::to_string(table).unwrap_or_default(),
                serde_json::to_string(&column.name).unwrap_or_default(),
                serde_json::to_string(&column.data_type).unwrap_or_default()
            ))
        }
        "elasticsearch" => {
            return Ok(format!(
                "PUT /{table}/_mapping\n{}",
                serde_json::json!({ "properties": { &column.name: { "type": column.data_type } } })
            ))
        }
        "cassandra" | "clickhouse" | "tdengine" => {
            return Ok(format!(
                "ALTER TABLE {} ADD COLUMN {} {};",
                q(kind, table),
                q(kind, &column.name),
                column.data_type
            ))
        }
        "sql_server" => {
            return Ok(format!(
                "ALTER TABLE {} ADD {};",
                q(kind, table),
                column_def(kind, column, false)
            ))
        }
        _ => {}
    }
    ensure_name(table, "表名")?;
    ensure_name(&column.name, "列名")?;
    if kind == "sqlite" {
        if column.primary_key || column.auto_increment {
            return Err(DbError::Unsupported(
                "sqlite 不支持通过 ALTER TABLE ADD COLUMN 添加主键/自增列，需重建表"
                    .to_string(),
            ));
        }
        if !column.nullable && column.default.is_none() {
            return Err(DbError::Unsupported(
                "sqlite 不支持新增无默认值的 NOT NULL 列，请给默认值或重建表".to_string(),
            ));
        }
        return Ok(format!(
            "ALTER TABLE {} ADD COLUMN {};",
            q(kind, table),
            column_def(kind, column, false)
        ));
    }
    let mut sql = format!(
        "ALTER TABLE {} ADD COLUMN {}",
        q(kind, table),
        column_def(kind, column, false)
    );
    if column.primary_key {
        sql.push_str(&format!(", ADD PRIMARY KEY ({})", q(kind, &column.name)));
    }
    sql.push(';');
    Ok(sql)
}

/// ER 编辑：删除列的 ALTER SQL（SQLite 需 3.35+，现代版本均满足）。
pub fn alter_drop_column_sql(kind: &str, table: &str, column: &str) -> Result<String> {
    let kind = ensure_supported(kind, "ER 编辑")?;
    ensure_name(table, "表名")?;
    ensure_name(column, "列名")?;
    Ok(format!(
        "ALTER TABLE {} DROP COLUMN {};",
        q(kind, table),
        q(kind, column)
    ))
}

/// ER 编辑：修改列定义到 `column` 描述的目标状态。
///
/// - MySQL：`MODIFY COLUMN` 全量定义；
/// - Postgres：`ALTER COLUMN TYPE / SET|DROP NOT NULL / SET|DROP DEFAULT`
///   子句组合；目标为自增列时不动默认值（保留已有 serial/identity 机制），
///   注释变化不在此函数处理（无旧列信息无法判断）；
/// - SQLite：返回 [`DbError::Unsupported`]（改列需重建表）。
pub fn alter_modify_column_sql(kind: &str, table: &str, column: &ColumnSchema) -> Result<String> {
    let kind = ensure_supported(kind, "ER 编辑")?;
    match kind {
        "clickhouse" => {
            return Ok(format!(
                "ALTER TABLE {} MODIFY COLUMN {} {};",
                q(kind, table),
                q(kind, &column.name),
                column.data_type
            ))
        }
        "cassandra" => {
            return Ok(format!(
                "ALTER TABLE {} ALTER {} TYPE {};",
                q(kind, table),
                q(kind, &column.name),
                column.data_type
            ))
        }
        "sql_server" => {
            return Ok(format!(
                "ALTER TABLE {} ALTER COLUMN {};",
                q(kind, table),
                column_def(kind, column, false)
            ))
        }
        "doris" | "starrocks" => {
            return Ok(format!(
                "ALTER TABLE {} MODIFY COLUMN {};",
                q(kind, table),
                column_def(kind, column, true)
            ))
        }
        "elasticsearch" => {
            return Ok(format!(
                "PUT /{table}/_mapping\n{}",
                serde_json::json!({ "properties": { &column.name: { "type": column.data_type } } })
            ))
        }
        "mongo" | "redis" | "tdengine" => {
            return Err(DbError::Unsupported(format!(
                "{} 改列走结构同步/设计器流程",
                display_kind(kind)
            )))
        }
        _ => {}
    }
    ensure_name(table, "表名")?;
    ensure_name(&column.name, "列名")?;
    match kind {
        "mysql" => Ok(format!(
            "ALTER TABLE {} MODIFY COLUMN {};",
            q(kind, table),
            column_def(kind, column, true)
        )),
        "sqlite" => Err(DbError::Unsupported(
            "sqlite 不支持修改列定义，需重建表（新建表 → 拷贝数据 → 删旧表 → 改名）"
                .to_string(),
        )),
        _ => Ok(pg_modify_sql(table, column, None, false)),
    }
}

/// ER 编辑：新增外键的 ALTER SQL。`fk.name` 为空时按
/// `fk_<表名>_<首列>` 合成；`fk.ref_columns` 为空表示引用被引用表主键。
/// SQLite 不支持 ALTER 加外键，返回 [`DbError::Unsupported`]。
pub fn add_foreign_key_sql(kind: &str, table: &str, fk: &ForeignKeySchema) -> Result<String> {
    let kind = ensure_supported(kind, "ER 编辑")?;
    ensure_name(table, "表名")?;
    ensure_name(&fk.ref_table, "被引用表名")?;
    if fk.columns.is_empty() || fk.columns.iter().any(|c| c.trim().is_empty()) {
        return Err(DbError::Other("外键列不能为空".to_string()));
    }
    if kind == "sqlite" {
        return Err(DbError::Unsupported(
            "sqlite 不支持通过 ALTER TABLE 添加外键，需重建表".to_string(),
        ));
    }
    Ok(add_fk_sql(kind, table, fk))
}

/// ER 编辑：删除外键的 ALTER SQL。
/// SQLite 不支持 ALTER 删外键，返回 [`DbError::Unsupported`]。
pub fn drop_foreign_key_sql(kind: &str, table: &str, fk_name: &str) -> Result<String> {
    let kind = ensure_supported(kind, "ER 编辑")?;
    ensure_name(table, "表名")?;
    ensure_name(fk_name, "外键名")?;
    if kind == "sqlite" {
        return Err(DbError::Unsupported(
            "sqlite 不支持通过 ALTER TABLE 删除外键，需重建表".to_string(),
        ));
    }
    Ok(drop_fk_sql(kind, table, fk_name))
}
