//! 表设计器子模块：fetch_dialects（由 designer.rs 按功能拆分，行为不变）。

use super::*;

pub(super) async fn fetch_sqlserver(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let kind = "sql_server";
    // schema 可能传库名或真实 schema：先按真实 schema 查，查不到再全库按表名找
    let find_schema = |schema_filter: Option<&str>| {
        let condition = match schema_filter {
            Some(schema) => format!(" AND s.name = {}", sql_literal(kind, schema)),
            None => String::new(),
        };
        format!(
            "SELECT s.name FROM sys.tables t JOIN sys.schemas s ON s.schema_id = t.schema_id \
             WHERE t.name = {}{condition} \
             ORDER BY CASE WHEN s.name = 'dbo' THEN 0 ELSE 1 END, s.name",
            sql_literal(kind, table)
        )
    };
    let mut actual_schema: Option<String> = None;
    if let Some(schema) = clean(schema) {
        if let Some(result) = query_opt(driver, params, &find_schema(Some(schema))).await {
            actual_schema = result
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(cell_string);
        }
    }
    if actual_schema.is_none() {
        let result = query_one(driver, params, &find_schema(None)).await?;
        actual_schema = result
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(cell_string);
    }
    let schema_name = actual_schema.ok_or_else(|| err(format!("表 {table} 不存在")))?;
    let schema_lit = sql_literal(kind, &schema_name);
    let table_lit = sql_literal(kind, table);

    let columns = query_one(
        driver,
        params,
        &format!(
            "SELECT c.name, ty.name, c.max_length, c.precision, c.scale, c.is_nullable, \
             c.is_identity, dc.definition, ep.value \
             FROM sys.columns c \
             JOIN sys.tables t ON t.object_id = c.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.types ty ON ty.user_type_id = c.user_type_id \
             LEFT JOIN sys.default_constraints dc \
               ON dc.parent_object_id = c.object_id AND dc.parent_column_id = c.column_id \
             LEFT JOIN sys.extended_properties ep \
               ON ep.major_id = c.object_id AND ep.minor_id = c.column_id \
              AND ep.name = 'MS_Description' \
             WHERE s.name = {schema_lit} AND t.name = {table_lit} ORDER BY c.column_id"
        ),
    )
    .await?;
    let mut design = TableDesign {
        name: table.trim().to_string(),
        schema: Some(schema_name.clone()),
        ..Default::default()
    };
    for row in &columns.rows {
        let Some(name) = row.first().and_then(cell_string) else { continue };
        let data_type = row.get(1).and_then(cell_string).unwrap_or_default();
        let max_length = row.get(2).and_then(cell_i64).unwrap_or(0);
        let precision = row.get(3).and_then(cell_i64).unwrap_or(0);
        let scale = row.get(4).and_then(cell_i64).unwrap_or(0);
        let lower = data_type.to_ascii_lowercase();
        let length = match lower.as_str() {
            "varchar" | "char" | "varbinary" | "binary" => {
                if max_length < 0 {
                    Some("max".to_string())
                } else {
                    Some(max_length.to_string())
                }
            }
            "nvarchar" | "nchar" => {
                if max_length < 0 {
                    Some("max".to_string())
                } else {
                    Some((max_length / 2).to_string())
                }
            }
            "decimal" | "numeric" => Some(format!("{precision},{scale}")),
            "datetime2" | "time" | "datetimeoffset" => Some(scale.to_string()),
            "float" => {
                if precision > 0 && precision != 53 {
                    Some(precision.to_string())
                } else {
                    None
                }
            }
            _ => None,
        };
        // 默认约束定义形如 ((0)) / ('abc')，剥一层外括号
        let default = row
            .get(7)
            .and_then(cell_string)
            .map(|d| {
                let d = d.trim().to_string();
                if d.starts_with('(') && d.ends_with(')') {
                    d[1..d.len() - 1].trim().to_string()
                } else {
                    d
                }
            })
            .filter(|s| !s.is_empty());
        design.columns.push(DesignColumn {
            original_name: Some(name.clone()),
            name,
            data_type,
            length,
            nullable: cell_bool(row.get(5).unwrap_or(&Value::Null)),
            default,
            comment: row.get(8).and_then(cell_string).filter(|s| !s.is_empty()),
            primary_key: false,
            auto_increment: cell_bool(row.get(6).unwrap_or(&Value::Null)),
            ..Default::default()
        });
    }
    // 主键与索引
    if let Some(indexes) = query_opt(
        driver,
        params,
        &format!(
            "SELECT i.name, i.is_unique, i.is_primary_key, c.name \
             FROM sys.indexes i \
             JOIN sys.tables t ON t.object_id = i.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE s.name = {schema_lit} AND t.name = {table_lit} AND i.name IS NOT NULL \
             ORDER BY i.name, ic.key_ordinal"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(name), Some(column)) = (
                row.first().and_then(cell_string),
                row.get(3).and_then(cell_string),
            ) else {
                continue;
            };
            if cell_bool(row.get(2).unwrap_or(&Value::Null)) {
                if let Some(col) = design.columns.iter_mut().find(|c| eq_ci(&c.name, &column)) {
                    col.primary_key = true;
                    col.nullable = false;
                }
            } else {
                match design.indexes.iter_mut().find(|i| i.name == name) {
                    Some(index) => index.columns.push(column),
                    None => design.indexes.push(DesignIndex {
                        original_name: Some(name.clone()),
                        name,
                        columns: vec![column],
                        unique: cell_bool(row.get(1).unwrap_or(&Value::Null)),
                    }),
                }
            }
        }
    }
    // 外键
    if let Some(fks) = query_opt(
        driver,
        params,
        &format!(
            "SELECT fk.name, c.name, rt.name, rc.name, \
             fk.delete_referential_action_desc, fk.update_referential_action_desc \
             FROM sys.foreign_keys fk \
             JOIN sys.tables t ON t.object_id = fk.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
             JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
             JOIN sys.columns c ON c.object_id = fkc.parent_object_id \
              AND c.column_id = fkc.parent_column_id \
             JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id \
              AND rc.column_id = fkc.referenced_column_id \
             WHERE s.name = {schema_lit} AND t.name = {table_lit} \
             ORDER BY fk.name, fkc.constraint_column_id"
        ),
    )
    .await
    {
        let action = |value: Option<String>| {
            value.map(|a| a.replace('_', " ").to_ascii_uppercase())
        };
        for row in &fks.rows {
            let (Some(name), Some(column), Some(ref_table), Some(ref_column)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
                row.get(2).and_then(cell_string),
                row.get(3).and_then(cell_string),
            ) else {
                continue;
            };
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
                    on_delete: action(row.get(4).and_then(cell_string)),
                    on_update: action(row.get(5).and_then(cell_string)),
                }),
            }
        }
    }
    // 表注释
    if let Some(result) = query_opt(
        driver,
        params,
        &format!(
            "SELECT ep.value FROM sys.extended_properties ep \
             JOIN sys.tables t ON t.object_id = ep.major_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             WHERE s.name = {schema_lit} AND t.name = {table_lit} \
             AND ep.minor_id = 0 AND ep.name = 'MS_Description'"
        ),
    )
    .await
    {
        design.comment = result
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(cell_string)
            .filter(|s| !s.is_empty());
    }
    Ok(design)
}

pub(super) async fn fetch_clickhouse(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let kind = "clickhouse";
    let database = clean(schema)
        .or_else(|| clean(params.database.as_deref()))
        .unwrap_or("default")
        .to_string();
    let db_lit = sql_literal(kind, &database);
    let table_lit = sql_literal(kind, table);
    let columns = query_one(
        driver,
        params,
        &format!(
            "SELECT name, type, default_kind, default_expression, comment, \
             is_in_primary_key FROM system.columns \
             WHERE database = {db_lit} AND table = {table_lit} ORDER BY position"
        ),
    )
    .await?;
    if columns.rows.is_empty() {
        return Err(err(format!("表 {table} 不存在")));
    }
    let mut design = TableDesign {
        name: table.trim().to_string(),
        schema: Some(database),
        ..Default::default()
    };
    for row in &columns.rows {
        let Some(name) = row.first().and_then(cell_string) else { continue };
        let full_type = row.get(1).and_then(cell_string).unwrap_or_default();
        let (nullable, inner) = if full_type.starts_with("Nullable(") && full_type.ends_with(')') {
            (true, full_type["Nullable(".len()..full_type.len() - 1].to_string())
        } else {
            (false, full_type)
        };
        let (data_type, length) = split_type(&inner);
        let default_kind = row.get(2).and_then(cell_string).unwrap_or_default();
        let default = if default_kind.eq_ignore_ascii_case("DEFAULT") {
            row.get(3).and_then(cell_string).filter(|s| !s.is_empty())
        } else {
            None
        };
        let primary_key = cell_bool(row.get(5).unwrap_or(&Value::Null));
        design.columns.push(DesignColumn {
            original_name: Some(name.clone()),
            name,
            data_type,
            length,
            nullable: nullable && !primary_key,
            default,
            comment: row.get(4).and_then(cell_string).filter(|s| !s.is_empty()),
            primary_key,
            auto_increment: false,
            ..Default::default()
        });
    }
    if let Some(result) = query_opt(
        driver,
        params,
        &format!(
            "SELECT engine, partition_key, sorting_key, comment FROM system.tables \
             WHERE database = {db_lit} AND name = {table_lit}"
        ),
    )
    .await
    {
        if let Some(row) = result.rows.first() {
            design.engine = row.first().and_then(cell_string).filter(|s| !s.is_empty());
            design.partition_by = row.get(1).and_then(cell_string).filter(|s| !s.is_empty());
            design.order_by = row.get(2).and_then(cell_string).filter(|s| !s.is_empty());
            design.comment = row.get(3).and_then(cell_string).filter(|s| !s.is_empty());
        }
    }
    if let Some(indexes) = query_opt(
        driver,
        params,
        &format!(
            "SELECT name, expr FROM system.data_skipping_indices \
             WHERE database = {db_lit} AND table = {table_lit}"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(name), Some(expr)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
            ) else {
                continue;
            };
            let cols: Vec<String> = design
                .columns
                .iter()
                .filter(|c| {
                    expr.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                        .any(|token| eq_ci(token, &c.name))
                })
                .map(|c| c.name.clone())
                .collect();
            if !cols.is_empty() {
                design.indexes.push(DesignIndex {
                    original_name: Some(name.clone()),
                    name,
                    columns: cols,
                    unique: false,
                });
            }
        }
    }
    Ok(design)
}

/// 从 SHOW CREATE TABLE 文本里提取括号内标识符列表（键列/分桶键）。
pub(super) fn parse_create_ident_list(create_sql: &str, keyword: &str) -> Option<Vec<String>> {
    let upper = create_sql.to_ascii_uppercase();
    let start = upper.find(keyword)? + keyword.len();
    let rest = &create_sql[start..];
    let open = rest.find('(')?;
    let close = rest[open..].find(')')? + open;
    let inner = &rest[open + 1..close];
    let idents: Vec<String> = inner
        .split(',')
        .map(|part| {
            part.trim()
                .trim_matches('`')
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches('`')
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect();
    if idents.is_empty() {
        None
    } else {
        Some(idents)
    }
}

pub(super) async fn fetch_doris_like(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    kind: &str,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let database = clean(schema)
        .or_else(|| clean(params.database.as_deref()))
        .ok_or_else(|| err("未指定数据库（schema 与连接参数 database 均为空）"))?
        .to_string();
    let db_lit = sql_literal(kind, &database);
    let table_lit = sql_literal(kind, table);
    let columns = query_one(
        driver,
        params,
        &format!(
            "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), \
             CAST(IS_NULLABLE AS CHAR), CAST(COLUMN_DEFAULT AS CHAR), \
             CAST(COLUMN_KEY AS CHAR), CAST(EXTRA AS CHAR), CAST(COLUMN_COMMENT AS CHAR) \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = {db_lit} AND TABLE_NAME = {table_lit} \
             ORDER BY ORDINAL_POSITION"
        ),
    )
    .await?;
    if columns.rows.is_empty() {
        return Err(err(format!("表 {table} 不存在")));
    }
    let mut design = TableDesign {
        name: table.trim().to_string(),
        schema: Some(database.clone()),
        engine: Some("OLAP".to_string()),
        ..Default::default()
    };
    for row in &columns.rows {
        let Some(name) = row.first().and_then(cell_string) else { continue };
        let full_type = row.get(1).and_then(cell_string).unwrap_or_default();
        let (data_type, length) = split_type(&full_type);
        let primary_key = row.get(4).and_then(cell_string).as_deref() == Some("PRI");
        design.columns.push(DesignColumn {
            original_name: Some(name.clone()),
            name,
            data_type,
            length,
            nullable: !matches!(
                row.get(2).and_then(cell_string).as_deref(),
                Some("NO") | Some("no")
            ) && !primary_key,
            default: row.get(3).and_then(cell_string).filter(|s| !s.is_empty()),
            comment: row.get(6).and_then(cell_string).filter(|s| !s.is_empty()),
            primary_key,
            auto_increment: row
                .get(5)
                .and_then(cell_string)
                .map(|extra| extra.to_ascii_lowercase().contains("auto_increment"))
                .unwrap_or(false),
            ..Default::default()
        });
    }
    // 表注释
    if let Some(result) = query_opt(
        driver,
        params,
        &format!(
            "SELECT CAST(TABLE_COMMENT AS CHAR) FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = {db_lit} AND TABLE_NAME = {table_lit}"
        ),
    )
    .await
    {
        design.comment = result
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(cell_string)
            .filter(|s| !s.is_empty());
    }
    // 模型/分桶/副本：解析 SHOW CREATE TABLE
    if let Some(result) = query_opt(
        driver,
        params,
        &format!(
            "SHOW CREATE TABLE {}.{}",
            q(kind, &database),
            q(kind, table)
        ),
    )
    .await
    {
        let create_sql = result
            .rows
            .first()
            .and_then(|r| r.get(1).or_else(|| r.first()))
            .and_then(cell_string)
            .unwrap_or_default();
        let upper = create_sql.to_ascii_uppercase();
        for (keyword, model) in [
            ("DUPLICATE KEY", "DUPLICATE"),
            ("UNIQUE KEY", "UNIQUE"),
            ("AGGREGATE KEY", "AGGREGATE"),
            ("PRIMARY KEY", "PRIMARY"),
        ] {
            if upper.contains(keyword) {
                design.model = Some(model.to_string());
                if let Some(key_columns) = parse_create_ident_list(&create_sql, keyword) {
                    for column in &mut design.columns {
                        if key_columns.iter().any(|k| eq_ci(k, &column.name)) {
                            column.primary_key = true;
                            column.nullable = false;
                        }
                    }
                }
                break;
            }
        }
        design.distributed_by =
            parse_create_ident_list(&create_sql, "DISTRIBUTED BY HASH").unwrap_or_default();
        if let Some(idx) = upper.find("BUCKETS") {
            let digits: String = create_sql[idx + "BUCKETS".len()..]
                .chars()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            design.buckets = digits.parse().ok();
        }
        if let Some(idx) = upper.find("REPLICATION_NUM") {
            let digits: String = create_sql[idx..]
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            design.replication = digits.parse().ok();
        }
    }
    // 索引：SHOW INDEX（查不到则为空）
    if let Some(indexes) = query_opt(
        driver,
        params,
        &format!("SHOW INDEX FROM {}.{}", q(kind, &database), q(kind, table)),
    )
    .await
    {
        // 列序（MySQL 协议）：Table, Non_unique, Key_name, Seq_in_index, Column_name, ...
        let key_idx = indexes
            .columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case("Key_name"))
            .unwrap_or(2);
        let column_idx = indexes
            .columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case("Column_name"))
            .unwrap_or(4);
        for row in &indexes.rows {
            let (Some(name), Some(column)) = (
                row.get(key_idx).and_then(cell_string),
                row.get(column_idx).and_then(cell_string),
            ) else {
                continue;
            };
            if name.eq_ignore_ascii_case("PRIMARY") {
                continue;
            }
            match design.indexes.iter_mut().find(|i| i.name == name) {
                Some(index) => index.columns.push(column),
                None => design.indexes.push(DesignIndex {
                    original_name: Some(name.clone()),
                    name,
                    columns: vec![column],
                    unique: false,
                }),
            }
        }
    }
    Ok(design)
}

pub(super) async fn fetch_tdengine(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<TableDesign> {
    let kind = "tdengine";
    let database = clean(schema)
        .or_else(|| clean(params.database.as_deref()))
        .ok_or_else(|| err("未指定数据库（schema 与连接参数 database 均为空）"))?
        .to_string();
    let describe = query_one(
        driver,
        params,
        &format!("DESCRIBE {}.{}", q(kind, &database), q(kind, table)),
    )
    .await?;
    if describe.rows.is_empty() {
        return Err(err(format!("表 {table} 不存在")));
    }
    let mut design = TableDesign {
        name: table.trim().to_string(),
        schema: Some(database.clone()),
        ..Default::default()
    };
    for row in &describe.rows {
        // DESCRIBE 列序：field, type, length, note
        let Some(name) = row.first().and_then(cell_string) else { continue };
        let data_type = row.get(1).and_then(cell_string).unwrap_or_default();
        let length_value = row.get(2).and_then(cell_i64).unwrap_or(0);
        let note = row.get(3).and_then(cell_string).unwrap_or_default();
        let length = if length_value > 0
            && matches!(
                data_type.to_ascii_uppercase().as_str(),
                "BINARY" | "VARCHAR" | "NCHAR" | "VARBINARY"
            ) {
            Some(length_value.to_string())
        } else {
            None
        };
        let column = DesignColumn {
            original_name: Some(name.clone()),
            name,
            data_type,
            length,
            nullable: true,
            default: None,
            comment: None,
            primary_key: false,
            auto_increment: false,
            ..Default::default()
        };
        if note.to_ascii_uppercase().contains("TAG") {
            design.tags.push(column);
        } else {
            design.columns.push(column);
        }
    }
    // 区分超级表/子表/普通表（information_schema 查不到时按标签推断）
    let db_lit = sql_literal(kind, &database);
    let table_lit = sql_literal(kind, table);
    let mut mode: Option<String> = None;
    if let Some(result) = query_opt(
        driver,
        params,
        &format!(
            "SELECT stable_name FROM information_schema.ins_stables \
             WHERE db_name = {db_lit} AND stable_name = {table_lit}"
        ),
    )
    .await
    {
        if !result.rows.is_empty() {
            mode = Some("super".to_string());
        }
    }
    if mode.is_none() {
        if let Some(result) = query_opt(
            driver,
            params,
            &format!(
                "SELECT stable_name FROM information_schema.ins_tables \
                 WHERE db_name = {db_lit} AND table_name = {table_lit}"
            ),
        )
        .await
        {
            if let Some(stable_name) = result
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(cell_string)
                .filter(|s| !s.is_empty())
            {
                let _ = stable_name;
                mode = Some("child".to_string());
            }
        }
    }
    design.tdengine_mode = Some(mode.unwrap_or_else(|| {
        if design.tags.is_empty() {
            "normal".to_string()
        } else {
            "super".to_string()
        }
    }));
    Ok(design)
}
