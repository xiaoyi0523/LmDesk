//! 结构拉取扩展方言（审计数据源第 2/8 条）：SQLServer / DuckDB /
//! ClickHouse / Doris / StarRocks / TDengine / Cassandra / Mongo /
//! Elasticsearch / Redis。统一输出 SchemaInfo（表/列/索引/外键），
//! 无原生外键的库附逻辑关系推断。

use super::*;

/// 按列名与主键推断逻辑关系：`xxx_id` 列指向表 `xxx`/`xxxs` 的主键，
/// 或同名主键列跨表出现。仅推断，origin=inferred，用户确认后
/// 由前端持久化并以 confirmed 恢复。
pub fn infer_logical_relations(tables: &[TableSchema]) -> Vec<LogicalRelation> {
    let mut out = Vec::new();
    let pk_of = |t: &TableSchema| -> Option<String> {
        t.columns
            .iter()
            .find(|c| c.primary_key)
            .map(|c| c.name.clone())
    };
    for table in tables {
        for column in &table.columns {
            if column.primary_key {
                continue;
            }
            let lower = column.name.to_ascii_lowercase();
            let Some(base) = lower
                .strip_suffix("_id")
                .or_else(|| lower.strip_suffix("id").filter(|b| b.len() > 2))
            else {
                continue;
            };
            for candidate in tables {
                if candidate.name.eq_ignore_ascii_case(&table.name) {
                    continue;
                }
                let cname = candidate.name.to_ascii_lowercase();
                let singular = cname.strip_suffix('s').unwrap_or(&cname);
                if singular == base || cname == base {
                    if let Some(pk) = pk_of(candidate) {
                        out.push(LogicalRelation {
                            from_table: table.name.clone(),
                            from_column: column.name.clone(),
                            to_table: candidate.name.clone(),
                            to_column: pk,
                            origin: "inferred".into(),
                        });
                    }
                }
            }
        }
    }
    out
}

fn finish(database: String, builder: SchemaBuilder) -> SchemaInfo {
    let logical_relations = infer_logical_relations(&builder.tables);
    SchemaInfo {
        database,
        tables: builder.tables,
        logical_relations,
    }
}

fn col(
    name: String,
    data_type: String,
    nullable: bool,
    default: Option<String>,
    primary_key: bool,
    comment: Option<String>,
) -> ColumnSchema {
    ColumnSchema {
        name,
        data_type,
        nullable,
        default,
        primary_key,
        auto_increment: false,
        comment: comment.filter(|c| !c.is_empty()),
    }
}

pub(crate) async fn fetch_schema_sqlserver(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("dbo").to_string();
    let lit = sql_literal("sql_server", &database);
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT t.name, c.name, ty.name, c.max_length, c.precision, c.scale, \
             c.is_nullable, dc.definition, c.is_identity, \
             CASE WHEN pk.column_id IS NOT NULL THEN 1 ELSE 0 END, \
             CAST(ep.value AS NVARCHAR(4000)), CAST(tep.value AS NVARCHAR(4000)) \
             FROM sys.tables t \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.columns c ON c.object_id = t.object_id \
             JOIN sys.types ty ON ty.user_type_id = c.user_type_id \
             LEFT JOIN sys.default_constraints dc ON dc.object_id = c.default_object_id \
             LEFT JOIN sys.extended_properties ep ON ep.major_id = t.object_id \
               AND ep.minor_id = c.column_id AND ep.name = 'MS_Description' \
             LEFT JOIN sys.extended_properties tep ON tep.major_id = t.object_id \
               AND tep.minor_id = 0 AND tep.name = 'MS_Description' \
             LEFT JOIN (SELECT ic.object_id, ic.column_id FROM sys.index_columns ic \
               JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id \
               WHERE i.is_primary_key = 1) pk \
               ON pk.object_id = t.object_id AND pk.column_id = c.column_id \
             WHERE s.name = {lit} ORDER BY t.name, c.column_id"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let (Some(table), Some(name), Some(base)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
        ) else {
            continue;
        };
        let max_length = cell_i64(row.get(3).unwrap_or(&Value::Null)).unwrap_or(0);
        let precision = cell_i64(row.get(4).unwrap_or(&Value::Null)).unwrap_or(0);
        let scale = cell_i64(row.get(5).unwrap_or(&Value::Null)).unwrap_or(0);
        let data_type = match base.to_ascii_lowercase().as_str() {
            "varchar" | "nvarchar" | "char" | "nchar" | "varbinary" | "binary" => {
                if max_length < 0 {
                    format!("{base}(max)")
                } else if base.to_ascii_lowercase().starts_with('n') {
                    format!("{base}({})", max_length / 2)
                } else {
                    format!("{base}({max_length})")
                }
            }
            "decimal" | "numeric" => format!("{base}({precision},{scale})"),
            _ => base,
        };
        let mut column = col(
            name,
            data_type,
            cell_bool(row.get(6).unwrap_or(&Value::Null)),
            row.get(7).and_then(cell_string),
            cell_bool(row.get(9).unwrap_or(&Value::Null)),
            row.get(10).and_then(cell_string),
        );
        column.auto_increment = cell_bool(row.get(8).unwrap_or(&Value::Null));
        let table_schema = builder.table_mut(&table);
        if table_schema.comment.is_none() {
            table_schema.comment = row
                .get(11)
                .and_then(cell_string)
                .filter(|c| !c.is_empty());
        }
        table_schema.columns.push(column);
    }
    let indexes = query_one(
        driver,
        p,
        &format!(
            "SELECT t.name, i.name, i.is_unique, c.name \
             FROM sys.indexes i \
             JOIN sys.tables t ON t.object_id = i.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE s.name = {lit} AND i.is_primary_key = 0 AND i.name IS NOT NULL \
             ORDER BY t.name, i.name, ic.key_ordinal"
        ),
    )
    .await?;
    push_indexes(&mut builder, &indexes);
    let fks = query_one(
        driver,
        p,
        &format!(
            "SELECT t.name, fk.name, c.name, rt.name, rc.name, \
             fk.delete_referential_action_desc, fk.update_referential_action_desc \
             FROM sys.foreign_keys fk \
             JOIN sys.tables t ON t.object_id = fk.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
             JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
             JOIN sys.columns c ON c.object_id = fkc.parent_object_id AND c.column_id = fkc.parent_column_id \
             JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id \
             WHERE s.name = {lit} ORDER BY t.name, fk.name, fkc.constraint_column_id"
        ),
    )
    .await?;
    push_foreign_keys(&mut builder, &fks);
    Ok(finish(database, builder))
}

fn push_indexes(builder: &mut SchemaBuilder, result: &QueryResult) {
    for row in &result.rows {
        let (Some(table), Some(index_name), Some(column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(3).and_then(cell_string),
        ) else {
            continue;
        };
        let unique = cell_bool(row.get(2).unwrap_or(&Value::Null));
        if let Some(t) = builder.existing_mut(&table) {
            match t.indexes.iter_mut().find(|i| i.name == index_name) {
                Some(index) => index.columns.push(column),
                None => t.indexes.push(IndexSchema {
                    name: index_name,
                    columns: vec![column],
                    unique,
                }),
            }
        }
    }
}

fn push_foreign_keys(builder: &mut SchemaBuilder, result: &QueryResult) {
    for row in &result.rows {
        let (Some(table), Some(name), Some(column), Some(ref_table), Some(ref_column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
            row.get(3).and_then(cell_string),
            row.get(4).and_then(cell_string),
        ) else {
            continue;
        };
        if let Some(t) = builder.existing_mut(&table) {
            match t.foreign_keys.iter_mut().find(|fk| fk.name == name) {
                Some(fk) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => t.foreign_keys.push(ForeignKeySchema {
                    name,
                    columns: vec![column],
                    ref_table,
                    ref_columns: vec![ref_column],
                    on_delete: row.get(5).and_then(cell_string),
                    on_update: row.get(6).and_then(cell_string),
                }),
            }
        }
    }
}

pub(crate) async fn fetch_schema_duckdb(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
    // catalog 锁定（R07）：显式传时所有结构查询都按 catalog+schema 过滤
    catalog: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("main").to_string();
    let lit = sql_literal("duckdb", &database);
    let catalog_filter = match clean_filter(catalog) {
        Some(c) => format!(" AND table_catalog = {}", sql_literal("duckdb", c)),
        None => String::new(),
    };
    let db_name_filter = match clean_filter(catalog) {
        Some(c) => format!(" AND database_name = {}", sql_literal("duckdb", c)),
        None => String::new(),
    };
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, column_name, data_type, is_nullable, column_default \
             FROM information_schema.columns \
             WHERE table_schema = {lit}{catalog_filter} ORDER BY table_name, ordinal_position"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let (Some(table), Some(name)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
        ) else {
            continue;
        };
        builder.table_mut(&table).columns.push(col(
            name,
            row.get(2).and_then(cell_string).unwrap_or_default(),
            row.get(3).and_then(cell_string).as_deref() != Some("NO"),
            row.get(4).and_then(cell_string),
            false,
            None,
        ));
    }
    // 表/列注释走 duckdb_tables()/duckdb_columns()，旧版本无此函数时跳过
    if let Ok(comments) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, comment FROM duckdb_tables() \
             WHERE schema_name = {lit}{db_name_filter} AND comment IS NOT NULL"
        ),
    )
    .await
    {
        for row in &comments.rows {
            let (Some(table), Some(comment)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string).filter(|c| !c.is_empty()),
            ) else {
                continue;
            };
            if let Some(t) = builder.existing_mut(&table) {
                t.comment = Some(comment);
            }
        }
    }
    if let Ok(comments) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, column_name, comment FROM duckdb_columns() \
             WHERE schema_name = {lit}{db_name_filter} AND comment IS NOT NULL"
        ),
    )
    .await
    {
        for row in &comments.rows {
            let (Some(table), Some(name), Some(comment)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
                row.get(2).and_then(cell_string).filter(|c| !c.is_empty()),
            ) else {
                continue;
            };
            if let Some(t) = builder.existing_mut(&table) {
                if let Some(c) = t
                    .columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(&name))
                {
                    c.comment = Some(comment);
                }
            }
        }
    }
    // 主键/外键/唯一走 duckdb_constraints()
    if let Ok(constraints) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, constraint_type, constraint_column_names, \
             referenced_table, referenced_column_names \
             FROM duckdb_constraints() WHERE schema_name = {lit}{db_name_filter}"
        ),
    )
    .await
    {
        for row in &constraints.rows {
            let Some(table) = row.first().and_then(cell_string) else {
                continue;
            };
            let kind = row.get(1).and_then(cell_string).unwrap_or_default();
            let cols = parse_name_list(row.get(2));
            match kind.to_ascii_uppercase().as_str() {
                "PRIMARY KEY" => {
                    if let Some(t) = builder.existing_mut(&table) {
                        for c in &mut t.columns {
                            if cols.iter().any(|n| n.eq_ignore_ascii_case(&c.name)) {
                                c.primary_key = true;
                                c.nullable = false;
                            }
                        }
                    }
                }
                "FOREIGN KEY" => {
                    if let (Some(t), Some(ref_table)) = (
                        builder.existing_mut(&table),
                        row.get(3).and_then(cell_string),
                    ) {
                        t.foreign_keys.push(ForeignKeySchema {
                            name: format!("fk_{table}_{}", t.foreign_keys.len()),
                            columns: cols,
                            ref_table,
                            ref_columns: parse_name_list(row.get(4)),
                            on_delete: None,
                            on_update: None,
                        });
                    }
                }
                "UNIQUE" => {
                    if let Some(t) = builder.existing_mut(&table) {
                        t.indexes.push(IndexSchema {
                            name: format!("uq_{table}_{}", cols.join("_")),
                            columns: cols,
                            unique: true,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    if let Ok(indexes) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, index_name, is_unique, expressions \
             FROM duckdb_indexes() WHERE schema_name = {lit}{db_name_filter}"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(table), Some(name)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
            ) else {
                continue;
            };
            if let Some(t) = builder.existing_mut(&table) {
                if !t.indexes.iter().any(|i| i.name == name) {
                    t.indexes.push(IndexSchema {
                        name,
                        columns: parse_name_list(row.get(3)),
                        unique: cell_bool(row.get(2).unwrap_or(&Value::Null)),
                    });
                }
            }
        }
    }
    Ok(finish(database, builder))
}

/// DuckDB 约束列名可能是 JSON 数组或 `[a, b]` 文本。
fn parse_name_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(Value::String(s)) => s
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|part| part.trim().trim_matches('\'').trim_matches('"').to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) async fn fetch_schema_clickhouse(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .unwrap_or("default")
        .to_string();
    let lit = sql_literal("clickhouse", &database);
    let tables = query_one(
        driver,
        p,
        &format!(
            "SELECT name, engine, comment, sorting_key, primary_key, partition_key \
             FROM system.tables WHERE database = {lit} ORDER BY name"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    let mut sorting_keys: HashMap<String, Vec<String>> = HashMap::new();
    for row in &tables.rows {
        let Some(table) = row.first().and_then(cell_string) else {
            continue;
        };
        let engine = row.get(1).and_then(cell_string);
        let sorting = row.get(3).and_then(cell_string).unwrap_or_default();
        sorting_keys.insert(
            table.clone(),
            sorting
                .split(',')
                .map(|s| s.trim().trim_matches('`').to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        );
        let t = builder.table_mut(&table);
        t.engine = engine;
        t.comment = row.get(2).and_then(cell_string).filter(|c| !c.is_empty());
    }
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT table, name, type, default_kind, default_expression, comment, is_in_primary_key \
             FROM system.columns WHERE database = {lit} ORDER BY table, position"
        ),
    )
    .await?;
    for row in &columns.rows {
        let (Some(table), Some(name), Some(data_type)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
        ) else {
            continue;
        };
        let nullable = data_type.starts_with("Nullable(");
        let pk = cell_bool(row.get(6).unwrap_or(&Value::Null))
            || sorting_keys
                .get(&table)
                .is_some_and(|keys| keys.iter().any(|k| k.eq_ignore_ascii_case(&name)));
        let default = match row.get(3).and_then(cell_string).as_deref() {
            Some("DEFAULT") | Some("MATERIALIZED") | Some("ALIAS") => {
                row.get(4).and_then(cell_string)
            }
            _ => None,
        };
        if let Some(t) = builder.existing_mut(&table) {
            t.columns.push(col(
                name,
                data_type,
                nullable,
                default,
                pk,
                row.get(5).and_then(cell_string),
            ));
        }
    }
    if let Ok(indexes) = query_one(
        driver,
        p,
        &format!(
            "SELECT table, name, type, expr FROM system.data_skipping_indices \
             WHERE database = {lit} ORDER BY table, name"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(table), Some(name)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
            ) else {
                continue;
            };
            if let Some(t) = builder.existing_mut(&table) {
                t.indexes.push(IndexSchema {
                    name,
                    columns: row
                        .get(3)
                        .and_then(cell_string)
                        .map(|e| vec![e])
                        .unwrap_or_default(),
                    unique: false,
                });
            }
        }
    }
    Ok(finish(database, builder))
}

/// Doris/StarRocks：information_schema 与 MySQL 同形，模型信息从
/// SHOW CREATE TABLE 解析（DUPLICATE/UNIQUE/AGGREGATE/PRIMARY KEY）。
pub(crate) async fn fetch_schema_mysql_compat(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
    canonical: &str,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定数据库".into()))?
        .to_string();
    let lit = sql_literal(canonical, &database);
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT CAST(c.TABLE_NAME AS CHAR), CAST(c.COLUMN_NAME AS CHAR), \
             CAST(c.COLUMN_TYPE AS CHAR), CAST(c.IS_NULLABLE AS CHAR), \
             CAST(c.COLUMN_DEFAULT AS CHAR), CAST(c.COLUMN_KEY AS CHAR), \
             CAST(c.COLUMN_COMMENT AS CHAR), CAST(t.TABLE_COMMENT AS CHAR) \
             FROM information_schema.COLUMNS c \
             LEFT JOIN information_schema.TABLES t \
               ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
             WHERE c.TABLE_SCHEMA = {lit} \
             ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let (Some(table), Some(name)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
        ) else {
            continue;
        };
        let column = col(
            name,
            row.get(2).and_then(cell_string).unwrap_or_default(),
            row.get(3).and_then(cell_string).as_deref() != Some("NO"),
            row.get(4).and_then(cell_string),
            row.get(5).and_then(cell_string).as_deref() == Some("PRI"),
            row.get(6).and_then(cell_string),
        );
        let table_schema = builder.table_mut(&table);
        if table_schema.comment.is_none() {
            table_schema.comment = row
                .get(7)
                .and_then(cell_string)
                .filter(|c| !c.is_empty());
        }
        table_schema.columns.push(column);
    }
    // 模型与分区：逐表 SHOW CREATE TABLE 解析（表数受控，失败跳过该表模型）
    let names: Vec<String> = builder.tables.iter().map(|t| t.name.clone()).collect();
    for name in names {
        let sql = format!(
            "SHOW CREATE TABLE {}.{}",
            quote_ident(&database, IdentQuote::Backtick),
            quote_ident(&name, IdentQuote::Backtick)
        );
        if let Ok(result) = query_one(driver, p, &sql).await {
            let ddl = result
                .rows
                .first()
                .and_then(|r| r.get(1))
                .and_then(cell_string)
                .unwrap_or_default();
            let upper = ddl.to_ascii_uppercase();
            let model = ["AGGREGATE KEY", "UNIQUE KEY", "DUPLICATE KEY", "PRIMARY KEY"]
                .iter()
                .find(|m| upper.contains(**m))
                .map(|m| m.to_string());
            if let Some(t) = builder.existing_mut(&name) {
                t.engine = model;
            }
        }
    }
    Ok(finish(database, builder))
}

pub(crate) async fn fetch_schema_tdengine(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定数据库".into()))?
        .to_string();
    let lit = sql_literal("tdengine", &database);
    let tables = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, type, stable_name FROM information_schema.ins_tables \
             WHERE db_name = {lit} ORDER BY table_name"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    let mut child_of: Vec<(String, String)> = Vec::new();
    for row in &tables.rows {
        let Some(table) = row.first().and_then(cell_string) else {
            continue;
        };
        let kind = row.get(1).and_then(cell_string).unwrap_or_default();
        let stable = row.get(2).and_then(cell_string).unwrap_or_default();
        let t = builder.table_mut(&table);
        t.engine = Some(kind.clone());
        if !stable.is_empty() && stable != table {
            child_of.push((table, stable));
        }
    }
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, col_name, col_type, col_length, col_note \
             FROM information_schema.ins_columns WHERE db_name = {lit} \
             ORDER BY table_name, col_name"
        ),
    )
    .await?;
    for row in &columns.rows {
        let (Some(table), Some(name), Some(data_type)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
        ) else {
            continue;
        };
        let is_tag = data_type.eq_ignore_ascii_case("TAG");
        if let Some(t) = builder.existing_mut(&table) {
            let mut column = col(
                name,
                if is_tag {
                    "TAG".to_string()
                } else {
                    data_type
                },
                true,
                None,
                t.columns.is_empty() && !is_tag, // 首列 ts 为主键语义
                row.get(4).and_then(cell_string),
            );
            if is_tag {
                column.comment = Some("标签列".into());
            }
            t.columns.push(column);
        }
    }
    // 超级表-子表关系进逻辑关系
    let mut info = finish(database, builder);
    for (child, stable) in child_of {
        info.logical_relations.push(LogicalRelation {
            from_table: child,
            from_column: "tbname".into(),
            to_table: stable,
            to_column: "tbname".into(),
            origin: "inferred".into(),
        });
    }
    Ok(info)
}

pub(crate) async fn fetch_schema_cassandra(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定 keyspace".into()))?
        .to_string();
    let lit = sql_literal("cassandra", &database);
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, column_name, type, kind, position \
             FROM system_schema.columns WHERE keyspace_name = {lit}"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    let mut rows: Vec<Vec<Value>> = columns.rows.clone();
    rows.sort_by(|a, b| {
        let key = |r: &Vec<Value>| {
            (
                r.first().and_then(cell_string).unwrap_or_default(),
                cell_i64(r.get(4).unwrap_or(&Value::Null)).unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    for row in &rows {
        let (Some(table), Some(name), Some(data_type)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
        ) else {
            continue;
        };
        let kind = row.get(3).and_then(cell_string).unwrap_or_default();
        let pk = matches!(kind.as_str(), "partition_key" | "clustering");
        let mut column = col(name, data_type, !pk, None, pk, None);
        if pk {
            column.comment = Some(kind);
        }
        builder.table_mut(&table).columns.push(column);
    }
    if let Ok(indexes) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, index_name, options FROM system_schema.indexes \
             WHERE keyspace_name = {lit}"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(table), Some(name)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
            ) else {
                continue;
            };
            // options 是 map，target 键为被索引列
            let target = row
                .get(2)
                .and_then(|v| v.get("target"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if let Some(t) = builder.existing_mut(&table) {
                t.indexes.push(IndexSchema {
                    name,
                    columns: target.into_iter().collect(),
                    unique: false,
                });
            }
        }
    }
    Ok(finish(database, builder))
}

/// Mongo：集合 + 多文档采样字段（经驱动 mongosh 执行通道）。
pub(crate) async fn fetch_schema_mongo(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定数据库".into()))?
        .to_string();
    let collections = query_one(
        driver,
        p,
        &format!(
            "db.getSiblingDB({}).getCollectionNames()",
            serde_json::to_string(&database).unwrap_or_default()
        ),
    )
    .await?;
    let names: Vec<String> = collections
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(cell_string))
        .collect();
    let mut builder = SchemaBuilder::new();
    for name in names {
        let sample = query_one(
            driver,
            p,
            &format!(
                "db.getSiblingDB({}).{}.aggregate([{{ $sample: {{ size: 100 }} }}])",
                serde_json::to_string(&database).unwrap_or_default(),
                name
            ),
        )
        .await
        .unwrap_or_default();
        let mut fields: Vec<(String, String, usize)> = Vec::new();
        for row in &sample.rows {
            if let Some(Value::Object(map)) = row.first() {
                for (field, value) in map {
                    let ty = json_type_name(value);
                    match fields.iter_mut().find(|(n, _, _)| n == field) {
                        Some((_, types, count)) => {
                            if !types.split('|').any(|t| t == ty) {
                                types.push('|');
                                types.push_str(ty);
                            }
                            *count += 1;
                        }
                        None => fields.push((field.clone(), ty.to_string(), 1)),
                    }
                }
            }
        }
        let total = sample.rows.len().max(1);
        let t = builder.table_mut(&name);
        t.engine = Some("collection".into());
        for (field, types, count) in fields {
            let mut column = col(
                field.clone(),
                types,
                count < total,
                None,
                field == "_id",
                Some(format!("出现率 {:.0}%", count as f64 * 100.0 / total as f64)),
            );
            column.primary_key = field == "_id";
            t.columns.push(column);
        }
    }
    Ok(finish(database, builder))
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int64",
        Value::Number(_) => "double",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// ES：GET /_mapping 全索引映射 -> 表/列（字段类型）。
pub(crate) async fn fetch_schema_elasticsearch(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    _schema: Option<&str>,
) -> Result<SchemaInfo> {
    let result = query_one(driver, p, "GET /_mapping").await?;
    let mut builder = SchemaBuilder::new();
    if let Some(Value::Object(indices)) = result.rows.first().and_then(|r| r.first()) {
        for (index, def) in indices {
            if index.starts_with('.') {
                continue;
            }
            let t = builder.table_mut(index);
            t.engine = Some("index".into());
            collect_es_fields(
                def.get("mappings")
                    .and_then(|m| m.get("properties"))
                    .unwrap_or(&Value::Null),
                "",
                &mut t.columns,
            );
        }
    }
    Ok(finish(String::new(), builder))
}

fn collect_es_fields(properties: &Value, prefix: &str, out: &mut Vec<ColumnSchema>) {
    let Value::Object(map) = properties else {
        return;
    };
    for (name, def) in map {
        let full = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let ty = def
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("object")
            .to_string();
        out.push(col(full.clone(), ty, true, None, name == "_id", None));
        if let Some(sub) = def.get("properties") {
            collect_es_fields(sub, &full, out);
        }
    }
}

/// Redis：key 前缀分组为「表」，类型为列语义（SCAN 分页，不全量 KEYS）。
pub(crate) async fn fetch_schema_redis(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("0").to_string();
    let mut builder = SchemaBuilder::new();
    let mut cursor = 0u64;
    let mut scanned = 0usize;
    loop {
        let result = query_one(
            driver,
            p,
            &format!("SCAN {cursor} COUNT 500"),
        )
        .await?;
        // 驱动返回一行：[cursor, [keys...]] 或逐 key 行，两种都认
        let mut next_cursor: Option<u64> = None;
        let mut keys: Vec<String> = Vec::new();
        for row in &result.rows {
            for cell in row {
                match cell {
                    Value::Array(items) => {
                        for item in items {
                            if let Some(k) = item.as_str() {
                                keys.push(k.to_string());
                            }
                        }
                    }
                    Value::String(s) => {
                        if next_cursor.is_none() {
                            if let Ok(n) = s.parse::<u64>() {
                                next_cursor = Some(n);
                                continue;
                            }
                        }
                        keys.push(s.clone());
                    }
                    Value::Number(n) => {
                        if next_cursor.is_none() {
                            next_cursor = n.as_u64();
                        }
                    }
                    _ => {}
                }
            }
        }
        for key in keys {
            scanned += 1;
            let prefix = key
                .split([':', '/', '-'])
                .next()
                .unwrap_or(&key)
                .to_string();
            let t = builder.table_mut(&prefix);
            t.engine = Some("key-prefix".into());
            if t.columns.is_empty() {
                t.columns.push(col(
                    "key".into(),
                    "string".into(),
                    false,
                    None,
                    true,
                    None,
                ));
                t.columns.push(col(
                    "value".into(),
                    "any".into(),
                    true,
                    None,
                    false,
                    None,
                ));
            }
        }
        match next_cursor {
            Some(0) | None => break,
            Some(n) => cursor = n,
        }
        if scanned > 200_000 {
            break;
        }
    }
    Ok(finish(database, builder))
}
