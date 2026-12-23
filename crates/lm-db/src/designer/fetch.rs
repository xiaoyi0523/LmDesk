//! 表设计器子模块：fetch（由 designer.rs 按功能拆分，行为不变）。

use super::*;

// ---------------------------------------------------------------------------
// 现有表结构回填
// ---------------------------------------------------------------------------

pub(super) fn cell_string(value: &Value) -> Option<String> {
    if let Some(text) = crate::bigint_text(value) {
        return Some(text.to_string());
    }
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(super) fn cell_bool(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "t" | "true" | "yes" | "y" | "1"
        ),
        _ => false,
    }
}

pub(super) fn cell_i64(value: &Value) -> Option<i64> {
    if let Some(text) = crate::bigint_text(value) {
        return text.parse().ok();
    }
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

pub(super) async fn query_one(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    sql: &str,
) -> Result<QueryResult> {
    let mut results = driver.execute(params, sql).await?;
    if results.is_empty() {
        return Ok(QueryResult::default());
    }
    Ok(results.remove(0))
}

/// 可选元数据查询：失败返回 None（索引/注释等补充信息查不到不阻断回填）。
pub(super) async fn query_opt(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    sql: &str,
) -> Option<QueryResult> {
    query_one(driver, params, sql).await.ok()
}

/// 完整类型拆基础类型 + 长度：`varchar(255)` -> (`varchar`, `255`)，
/// `decimal(10,2)` -> (`decimal`, `10,2`)，`enum('a','b')` 同理；
/// 拆不了的（Array(String)、timestamp without time zone 等）整段作基础类型。
pub(super) fn split_type(full: &str) -> (String, Option<String>) {
    let text = full.trim();
    if let Some(open) = text.find('(') {
        if text.ends_with(')') {
            let inner = &text[open + 1..text.len() - 1];
            if valid_length(inner) {
                return (
                    text[..open].trim().to_string(),
                    Some(inner.replace(' ', "")),
                );
            }
        }
    }
    (text.to_string(), None)
}

pub(super) fn design_column_from_schema(kind: &str, column: &ColumnSchema) -> DesignColumn {
    let (mut data_type, mut length) = split_type(&column.data_type);
    // MySQL int unsigned：split 后基础类型是 int，unsigned 在括号外需保留
    let lower_full = column.data_type.trim().to_ascii_lowercase();
    if lower_full.ends_with(" unsigned") && !data_type.to_ascii_lowercase().contains("unsigned") {
        data_type = format!("{data_type} unsigned");
    }
    if kind == "postgres" && column.auto_increment {
        // serial 回填为 integer/bigint + 自增，默认值 nextval 不展示
        data_type = match data_type.to_ascii_lowercase().as_str() {
            "bigint" | "int8" => "bigint".to_string(),
            "smallint" | "int2" => "smallint".to_string(),
            _ => "integer".to_string(),
        };
        length = None;
    }
    let default = if column.auto_increment
        && column
            .default
            .as_deref()
            .map(|d| d.to_ascii_lowercase().contains("nextval("))
            .unwrap_or(false)
    {
        None
    } else {
        column.default.clone()
    };
    DesignColumn {
        original_name: Some(column.name.clone()),
        name: column.name.clone(),
        data_type,
        length,
        nullable: column.nullable && !column.primary_key,
        default,
        comment: column.comment.clone(),
        primary_key: column.primary_key,
        auto_increment: column.auto_increment,
        ..Default::default()
    }
}

pub(super) fn design_from_table_schema(kind: &str, schema: Option<String>, table: &TableSchema) -> TableDesign {
    TableDesign {
        name: table.name.clone(),
        schema,
        columns: table
            .columns
            .iter()
            .map(|c| design_column_from_schema(kind, c))
            .collect(),
        indexes: table
            .indexes
            .iter()
            .map(|i| DesignIndex {
                original_name: Some(i.name.clone()),
                name: i.name.clone(),
                columns: i.columns.clone(),
                unique: i.unique,
            })
            .collect(),
        foreign_keys: table
            .foreign_keys
            .iter()
            .map(|f| DesignForeignKey {
                original_name: Some(f.name.clone()),
                name: f.name.clone(),
                columns: f.columns.clone(),
                ref_table: f.ref_table.clone(),
                ref_columns: f.ref_columns.clone(),
                on_delete: f.on_delete.clone(),
                on_update: f.on_update.clone(),
            })
            .collect(),
        ..Default::default()
    }
}

/// 拉取现有表结构回填设计器。表不存在返回中文错误。
pub async fn fetch_table_design(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    kind: &str,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let kind = design_kind(kind)?;
    if table.trim().is_empty() {
        return Err(err("表名不能为空"));
    }
    match kind {
        "mysql" | "postgres" | "sqlite" | "cassandra" | "mongo" | "elasticsearch" => {
            fetch_via_schema(driver, params, kind, schema, table).await
        }
        "duckdb" => fetch_duckdb(driver, params, schema, table).await,
        "sql_server" => fetch_sqlserver(driver, params, schema, table).await,
        "clickhouse" => fetch_clickhouse(driver, params, schema, table).await,
        "doris" | "starrocks" => fetch_doris_like(driver, params, kind, schema, table).await,
        _ => fetch_tdengine(driver, params, schema, table).await,
    }
}

/// mysql/postgres/sqlite：复用 sync::fetch_schema 再补表级选项。
pub(super) async fn fetch_via_schema(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    kind: &str,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let info = fetch_schema(driver, params, kind, schema).await?;
    let table_schema = info
        .tables
        .iter()
        .find(|t| eq_ci(&t.name, table))
        .ok_or_else(|| err(format!("表 {table} 不存在")))?;
    let mut design = design_from_table_schema(kind, Some(info.database.clone()), table_schema);
    match kind {
        "mysql" => {
            let sql = format!(
                "SELECT CAST(ENGINE AS CHAR), CAST(TABLE_COLLATION AS CHAR), \
                 CAST(TABLE_COMMENT AS CHAR) FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {}",
                sql_literal(kind, &info.database),
                sql_literal(kind, table)
            );
            if let Some(result) = query_opt(driver, params, &sql).await {
                if let Some(row) = result.rows.first() {
                    design.engine = row.first().and_then(cell_string).filter(|s| !s.is_empty());
                    design.collation = row.get(1).and_then(cell_string).filter(|s| !s.is_empty());
                    design.comment = row.get(2).and_then(cell_string).filter(|s| !s.is_empty());
                    design.charset = design
                        .collation
                        .as_deref()
                        .and_then(|c| c.split('_').next())
                        .map(str::to_string);
                }
            }
        }
        "postgres" => {
            let sql = format!(
                "SELECT obj_description(c.oid) FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = {} AND c.relname = {}",
                sql_literal(kind, &info.database),
                sql_literal(kind, table)
            );
            if let Some(result) = query_opt(driver, params, &sql).await {
                design.comment = result
                    .rows
                    .first()
                    .and_then(|r| r.first())
                    .and_then(cell_string)
                    .filter(|s| !s.is_empty());
            }
        }
        _ => {}
    }
    Ok(design)
}

pub(super) async fn fetch_duckdb(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let kind = "duckdb";
    let schema_name = clean(schema).unwrap_or("main").to_string();
    let columns = query_one(
        driver,
        params,
        &format!(
            "SELECT column_name, data_type, is_nullable, column_default, \
             character_maximum_length, numeric_precision, numeric_scale \
             FROM information_schema.columns \
             WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
            sql_literal(kind, &schema_name),
            sql_literal(kind, table)
        ),
    )
    .await?;
    if columns.rows.is_empty() {
        return Err(err(format!("表 {table} 不存在")));
    }
    let mut design = TableDesign {
        name: table.trim().to_string(),
        schema: Some(schema_name.clone()),
        ..Default::default()
    };
    for row in &columns.rows {
        let Some(name) = row.first().and_then(cell_string) else { continue };
        let full_type = row.get(1).and_then(cell_string).unwrap_or_default();
        let (data_type, mut length) = split_type(&full_type);
        if length.is_none() {
            if let Some(max_len) = row.get(4).and_then(cell_i64) {
                length = Some(max_len.to_string());
            } else if let Some(precision) = row.get(5).and_then(cell_i64) {
                let scale = row.get(6).and_then(cell_i64).unwrap_or(0);
                let lower = data_type.to_ascii_lowercase();
                if lower.contains("decimal") || lower.contains("numeric") {
                    length = Some(format!("{precision},{scale}"));
                }
            }
        }
        let default = row.get(3).and_then(cell_string).filter(|s| !s.is_empty());
        let auto = default
            .as_deref()
            .map(|d| d.to_ascii_lowercase().contains("nextval("))
            .unwrap_or(false);
        design.columns.push(DesignColumn {
            original_name: Some(name.clone()),
            name,
            data_type,
            length,
            nullable: !matches!(
                row.get(2).and_then(cell_string).as_deref(),
                Some("NO") | Some("no")
            ),
            default: if auto { None } else { default },
            comment: None,
            primary_key: false,
            auto_increment: auto,
            ..Default::default()
        });
    }
    // 主键/索引：duckdb_indexes 的 expressions 是列名列表文本
    if let Some(indexes) = query_opt(
        driver,
        params,
        &format!(
            "SELECT index_name, is_unique, is_primary, expressions FROM duckdb_indexes() \
             WHERE schema_name = {} AND table_name = {}",
            sql_literal(kind, &schema_name),
            sql_literal(kind, table)
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let Some(name) = row.first().and_then(cell_string) else { continue };
            let unique = cell_bool(row.get(1).unwrap_or(&Value::Null));
            let primary = cell_bool(row.get(2).unwrap_or(&Value::Null));
            let expressions = row.get(3).and_then(cell_string).unwrap_or_default();
            let cols: Vec<String> = expressions
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .map(|c| c.trim().trim_matches('"').trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
            if primary {
                for column in &mut design.columns {
                    if cols.iter().any(|c| eq_ci(c, &column.name)) {
                        column.primary_key = true;
                        column.nullable = false;
                    }
                }
            } else if !cols.is_empty() {
                design.indexes.push(DesignIndex {
                    original_name: Some(name.clone()),
                    name,
                    columns: cols,
                    unique,
                });
            }
        }
    }
    // 主键：duckdb_constraints（duckdb_indexes 不一定含主键）
    if let Some(constraints) = query_opt(
        driver,
        params,
        &format!(
            "SELECT constraint_type, constraint_column_names FROM duckdb_constraints() \
             WHERE schema_name = {} AND table_name = {}",
            sql_literal(kind, &schema_name),
            sql_literal(kind, table)
        ),
    )
    .await
    {
        for row in &constraints.rows {
            let constraint_type = row.first().and_then(cell_string).unwrap_or_default();
            if !constraint_type.eq_ignore_ascii_case("PRIMARY KEY") {
                continue;
            }
            let cols: Vec<String> = match row.get(1) {
                Some(Value::Array(items)) => {
                    items.iter().filter_map(cell_string).collect()
                }
                Some(value) => cell_string(value)
                    .unwrap_or_default()
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|c| c.trim().trim_matches('\"').trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect(),
                None => Vec::new(),
            };
            for column in &mut design.columns {
                if cols.iter().any(|c| eq_ci(c, &column.name)) {
                    column.primary_key = true;
                    column.nullable = false;
                }
            }
        }
    }
    // 外键：information_schema 视图（查不到则为空）
    if let Some(fks) = query_opt(
        driver,
        params,
        &format!(
            "SELECT k.constraint_name, k.column_name, \
             (SELECT k2.table_name FROM information_schema.key_column_usage k2 \
              WHERE k2.constraint_name = r.unique_constraint_name LIMIT 1), \
             (SELECT k2.column_name FROM information_schema.key_column_usage k2 \
              WHERE k2.constraint_name = r.unique_constraint_name \
              AND k2.ordinal_position = k.position_in_unique_constraint LIMIT 1), \
             r.delete_rule, r.update_rule \
             FROM information_schema.key_column_usage k \
             JOIN information_schema.referential_constraints r \
               ON r.constraint_name = k.constraint_name \
             WHERE k.table_schema = {} AND k.table_name = {} \
             ORDER BY k.constraint_name, k.ordinal_position",
            sql_literal(kind, &schema_name),
            sql_literal(kind, table)
        ),
    )
    .await
    {
        for row in &fks.rows {
            let (Some(name), Some(column), Some(ref_table)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
                row.get(2).and_then(cell_string),
            ) else {
                continue;
            };
            let ref_column = row.get(3).and_then(cell_string).unwrap_or_default();
            match design.foreign_keys.iter_mut().find(|f| f.name == name) {
                Some(fk) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => design.foreign_keys.push(DesignForeignKey {
                    original_name: Some(name.clone()),
                    name,
                    columns: vec![column],
                    ref_table,
                    ref_columns: vec![ref_column],
                    on_delete: row.get(4).and_then(cell_string),
                    on_update: row.get(5).and_then(cell_string),
                }),
            }
        }
    }
    // 表/列注释
    if let Some(comments) = query_opt(
        driver,
        params,
        &format!(
            "SELECT column_name, comment FROM duckdb_columns() \
             WHERE schema_name = {} AND table_name = {}",
            sql_literal(kind, &schema_name),
            sql_literal(kind, table)
        ),
    )
    .await
    {
        for row in &comments.rows {
            if let (Some(name), Some(comment)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string).filter(|s| !s.is_empty()),
            ) {
                if let Some(column) = design.columns.iter_mut().find(|c| eq_ci(&c.name, &name)) {
                    column.comment = Some(comment);
                }
            }
        }
    }
    Ok(design)
}
