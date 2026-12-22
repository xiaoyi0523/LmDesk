//! 表设计器子模块：create（由 designer.rs 按功能拆分，行为不变）。

use super::*;

// ---------------------------------------------------------------------------
// 建表 SQL
// ---------------------------------------------------------------------------

/// 生成建表 SQL（9 方言）。不支持项进 warnings，设计不合法返回中文错误。
pub fn build_create_sql(kind: &str, design: &TableDesign) -> Result<DesignPreview> {
    let kind = design_kind(kind)?;
    if kind == "cassandra" {
        return super::cassandra::build_create_cassandra(design);
    }
    if kind == "mongo" || kind == "elasticsearch" {
        // 文档/索引设计：复用跨类型结构生成（validator / mapping）
        let info = crate::sync::SchemaInfo {
            database: design.schema.clone().unwrap_or_default(),
            tables: vec![crate::sync::TableSchema {
                name: design.name.clone(),
                columns: design
                    .columns
                    .iter()
                    .map(|c| crate::sync::ColumnSchema {
                        name: c.name.clone(),
                        data_type: c.data_type.clone(),
                        nullable: c.nullable,
                        default: c.default.clone(),
                        primary_key: c.primary_key,
                        auto_increment: false,
                        comment: c.comment.clone(),
                    })
                    .collect(),
                ..Default::default()
            }],
            logical_relations: Vec::new(),
        };
        let empty = crate::sync::SchemaInfo::default();
        let items = crate::sync::compare_schema_cross(&info, &empty, kind, kind);
        return Ok(DesignPreview {
            statements: items.into_iter().map(|i| i.sql).collect(),
            warnings: Vec::new(),
        });
    }
    if kind == "tdengine" && tdengine_is_child(design) {
        return Err(err(
            "TDengine 子表不能单独建表，请通过超级表创建（CREATE TABLE 子表 USING 超级表 TAGS (...)）",
        ));
    }
    // SQL Server 新建表时前端 schema 可能传当前库名而非 schema 名，
    // 统一按 dbo 处理，避免生成 [库名].[表] 的错误两段名。
    let mut sqlserver_schema_note: Option<String> = None;
    let owned_design;
    let design = if kind == "sql_server" {
        match clean(design.schema.as_deref()) {
            Some(schema) if !schema.eq_ignore_ascii_case("dbo") => {
                sqlserver_schema_note = Some(schema.to_string());
                owned_design = TableDesign {
                    schema: Some("dbo".to_string()),
                    ..design.clone()
                };
                &owned_design
            }
            _ => design,
        }
    } else {
        design
    };
    let mut warnings = validate_design(kind, design)?;
    if let Some(schema) = sqlserver_schema_note {
        warnings.push(format!(
            "SQL Server 新建表传入的 schema「{schema}」按库名处理，表将建在 dbo 下"
        ));
    }
    let mut statements: Vec<String> = Vec::new();
    let table = design_table(kind, design);
    let pk = pk_columns(design);

    // 与该方言无关的表级选项提示（只提示用户填了的）
    let ignored = |filled: bool, label: &str, warnings: &mut Vec<String>| {
        if filled {
            warnings.push(format!("{label} 在 {kind} 不适用，已忽略"));
        }
    };
    match kind {
        "mysql" => {
            ignored(clean(design.order_by.as_deref()).is_some(), "排序键", &mut warnings);
            ignored(clean(design.tdengine_mode.as_deref()).is_some(), "TDengine 模式", &mut warnings);
        }
        "postgres" | "sqlite" | "duckdb" | "sql_server" => {
            ignored(clean(design.engine.as_deref()).is_some(), "引擎", &mut warnings);
            ignored(clean(design.charset.as_deref()).is_some(), "字符集", &mut warnings);
            ignored(clean(design.collation.as_deref()).is_some(), "排序规则", &mut warnings);
            ignored(clean(design.order_by.as_deref()).is_some(), "排序键", &mut warnings);
            ignored(clean(design.partition_by.as_deref()).is_some(), "分区表达式", &mut warnings);
        }
        "clickhouse" => {
            ignored(clean(design.charset.as_deref()).is_some(), "字符集", &mut warnings);
            ignored(clean(design.collation.as_deref()).is_some(), "排序规则", &mut warnings);
        }
        "doris" | "starrocks" => {
            ignored(clean(design.charset.as_deref()).is_some(), "字符集", &mut warnings);
            ignored(clean(design.collation.as_deref()).is_some(), "排序规则", &mut warnings);
            ignored(clean(design.order_by.as_deref()).is_some(), "排序键", &mut warnings);
            ignored(clean(design.partition_by.as_deref()).is_some(), "分区表达式", &mut warnings);
        }
        _ => {
            // tdengine
            ignored(clean(design.engine.as_deref()).is_some(), "引擎", &mut warnings);
            ignored(clean(design.charset.as_deref()).is_some(), "字符集", &mut warnings);
            ignored(clean(design.collation.as_deref()).is_some(), "排序规则", &mut warnings);
            ignored(clean(design.order_by.as_deref()).is_some(), "排序键", &mut warnings);
            ignored(clean(design.partition_by.as_deref()).is_some(), "分区表达式", &mut warnings);
            if clean(design.comment.as_deref()).is_some() {
                warnings.push("TDengine 建表不支持表注释，已忽略".to_string());
            }
            if design.columns.iter().any(|c| clean(c.comment.as_deref()).is_some())
                || design.tags.iter().any(|c| clean(c.comment.as_deref()).is_some())
            {
                warnings.push("TDengine 不支持字段注释，已忽略".to_string());
            }
            if design.columns.iter().any(|c| clean(c.default.as_deref()).is_some()) {
                warnings.push("TDengine 不支持字段默认值，已忽略".to_string());
            }
        }
    }
    if kind == "sqlite"
        && (clean(design.comment.as_deref()).is_some()
            || design.columns.iter().any(|c| clean(c.comment.as_deref()).is_some()))
    {
        warnings.push("SQLite 不支持表/字段注释，已忽略".to_string());
    }

    match kind {
        "tdengine" => {
            let stable = tdengine_is_super(design);
            let columns = design
                .columns
                .iter()
                .map(|c| format!("  {}", column_def(kind, design, c, ColumnContext::Create, &mut warnings)))
                .collect::<Vec<_>>()
                .join(",\n");
            if stable {
                let tags = design
                    .tags
                    .iter()
                    .map(|c| format!("  {}", column_def(kind, design, c, ColumnContext::Create, &mut warnings)))
                    .collect::<Vec<_>>()
                    .join(",\n");
                statements.push(format!(
                    "CREATE STABLE {table} (\n{columns}\n) TAGS (\n{tags}\n);"
                ));
            } else {
                statements.push(format!("CREATE TABLE {table} (\n{columns}\n);"));
            }
        }
        "clickhouse" => {
            let mut lines: Vec<String> = design
                .columns
                .iter()
                .map(|c| format!("  {}", column_def(kind, design, c, ColumnContext::Create, &mut warnings)))
                .collect();
            for index in &design.indexes {
                lines.push(format!(
                    "  INDEX {} ({}) TYPE minmax GRANULARITY 1",
                    q(kind, &index_display_name(design, index)),
                    q_list(kind, &index.columns)
                ));
                warnings.push(format!(
                    "ClickHouse 索引 {} 已按 minmax 类型生成，如需其他类型请改 SQL",
                    index_display_name(design, index)
                ));
            }
            let engine = clean(design.engine.as_deref()).unwrap_or("MergeTree");
            let mut sql = format!("CREATE TABLE {table} (\n{}\n) ENGINE = {engine}", lines.join(",\n"));
            if let Some(partition) = clean(design.partition_by.as_deref()) {
                sql.push_str(&format!("\nPARTITION BY {partition}"));
            }
            let order_by = match clean(design.order_by.as_deref()) {
                Some(order) => order.to_string(),
                None if !pk.is_empty() => q_list(kind, &pk),
                None => {
                    warnings.push(format!(
                        "未指定排序键，已按首列 {} 作为 ORDER BY",
                        design.columns[0].name
                    ));
                    q(kind, &design.columns[0].name)
                }
            };
            sql.push_str(&format!("\nORDER BY {order_by}"));
            if !pk.is_empty() {
                sql.push_str(&format!("\nPRIMARY KEY ({})", q_list(kind, &pk)));
            }
            if let Some(comment) = clean(design.comment.as_deref()) {
                sql.push_str(&format!("\nCOMMENT {}", sql_literal(kind, comment)));
            }
            sql.push(';');
            statements.push(sql);
        }
        "doris" | "starrocks" => {
            let mut lines: Vec<String> = design
                .columns
                .iter()
                .map(|c| format!("  {}", column_def(kind, design, c, ColumnContext::Create, &mut warnings)))
                .collect();
            for index in &design.indexes {
                lines.push(format!(
                    "  INDEX {} ({})",
                    q(kind, &index_display_name(design, index)),
                    q_list(kind, &index.columns)
                ));
            }
            let model = clean(design.model.as_deref())
                .unwrap_or("duplicate")
                .to_ascii_lowercase();
            let key_columns: Vec<String> = if pk.is_empty() {
                design.columns.iter().map(|c| c.name.trim().to_string()).collect()
            } else {
                pk.clone()
            };
            let model_clause = match model.as_str() {
                "unique" => format!("UNIQUE KEY ({})", q_list(kind, &key_columns)),
                "aggregate" => {
                    // 非键列聚合函数逐列渲染（见下方 lines 重建）
                    format!("AGGREGATE KEY ({})", q_list(kind, &key_columns))
                }
                "primary" if kind == "starrocks" => {
                    format!("PRIMARY KEY ({})", q_list(kind, &key_columns))
                }
                "primary" => {
                    warnings.push("Doris 无 PRIMARY KEY 模型，已按 UNIQUE KEY 创建".to_string());
                    format!("UNIQUE KEY ({})", q_list(kind, &key_columns))
                }
                _ => format!("DUPLICATE KEY ({})", q_list(kind, &key_columns)),
            };
            let distributed: Vec<String> = if design.distributed_by.is_empty() {
                warnings.push(format!(
                    "未指定分桶键，已按首列 {} 分桶",
                    design.columns[0].name
                ));
                vec![design.columns[0].name.trim().to_string()]
            } else {
                design.distributed_by.clone()
            };
            let mut sql = format!(
                "CREATE TABLE {table} (\n{}\n) ENGINE = OLAP\n{model_clause}",
                lines.join(",\n")
            );
            if let Some(comment) = clean(design.comment.as_deref()) {
                sql.push_str(&format!("\nCOMMENT {}", sql_literal(kind, comment)));
            }
            sql.push_str(&format!(
                "\nDISTRIBUTED BY HASH ({})",
                q_list(kind, &distributed)
            ));
            if let Some(buckets) = design.buckets {
                sql.push_str(&format!(" BUCKETS {buckets}"));
            }
            if let Some(replication) = design.replication {
                sql.push_str(&format!(
                    "\nPROPERTIES (\"replication_num\" = \"{replication}\")"
                ));
            }
            sql.push(';');
            statements.push(sql);
        }
        "mysql" => {
            let mut lines: Vec<String> = design
                .columns
                .iter()
                .map(|c| format!("  {}", column_def(kind, design, c, ColumnContext::Create, &mut warnings)))
                .collect();
            if !pk.is_empty() {
                lines.push(format!("  PRIMARY KEY ({})", q_list(kind, &pk)));
            }
            for index in &design.indexes {
                lines.push(format!(
                    "  {}KEY {} ({})",
                    if index.unique { "UNIQUE " } else { "" },
                    q(kind, &index_display_name(design, index)),
                    q_list(kind, &index.columns)
                ));
            }
            for fk in &design.foreign_keys {
                lines.push(format!("  {}", fk_clause(kind, design, fk, &mut warnings)));
            }
            let mut sql = format!("CREATE TABLE {table} (\n{}\n)", lines.join(",\n"));
            if let Some(engine) = clean(design.engine.as_deref()) {
                sql.push_str(&format!(" ENGINE = {engine}"));
            }
            if let Some(charset) = clean(design.charset.as_deref()) {
                sql.push_str(&format!(" DEFAULT CHARSET = {charset}"));
            }
            if let Some(collation) = clean(design.collation.as_deref()) {
                sql.push_str(&format!(" COLLATE = {collation}"));
            }
            if let Some(comment) = clean(design.comment.as_deref()) {
                sql.push_str(&format!(" COMMENT = {}", sql_literal(kind, comment)));
            }
            if let Some(partition) = clean(design.partition_by.as_deref()) {
                sql.push_str(&format!("\nPARTITION BY {partition}"));
            }
            sql.push(';');
            statements.push(sql);
        }
        _ => {
            // postgres / sqlite / duckdb / sql_server
            if kind == "duckdb" {
                for column in design.columns.iter().filter(|c| effective_auto(kind, c)) {
                    statements.push(format!(
                        "CREATE SEQUENCE IF NOT EXISTS {};",
                        q(kind, &duckdb_sequence_name(design, column))
                    ));
                }
            }
            let sqlite_auto_pk = kind == "sqlite"
                && pk.len() == 1
                && design
                    .columns
                    .iter()
                    .find(|c| eq_ci(&c.name, &pk[0]))
                    .map(|c| effective_auto(kind, c))
                    .unwrap_or(false);
            let mut lines: Vec<String> = Vec::new();
            for column in &design.columns {
                if sqlite_auto_pk && eq_ci(&column.name, &pk[0]) {
                    lines.push(format!(
                        "  {} INTEGER PRIMARY KEY AUTOINCREMENT",
                        q(kind, &column.name)
                    ));
                } else {
                    lines.push(format!(
                        "  {}",
                        column_def(kind, design, column, ColumnContext::Create, &mut warnings)
                    ));
                }
            }
            if !pk.is_empty() && !sqlite_auto_pk {
                lines.push(format!("  PRIMARY KEY ({})", q_list(kind, &pk)));
            }
            for fk in &design.foreign_keys {
                lines.push(format!("  {}", fk_clause(kind, design, fk, &mut warnings)));
            }
            statements.push(format!(
                "CREATE TABLE {table} (\n{}\n);",
                lines.join(",\n")
            ));
            for index in &design.indexes {
                statements.push(create_index_sql(kind, design, index));
            }
            // 注释：PG/DuckDB 用 COMMENT ON，SQLServer 用扩展属性
            if matches!(kind, "postgres" | "duckdb") {
                if let Some(comment) = clean(design.comment.as_deref()) {
                    statements.push(format!(
                        "COMMENT ON TABLE {table} IS {};",
                        sql_literal(kind, comment)
                    ));
                }
                for column in &design.columns {
                    if let Some(comment) = clean(column.comment.as_deref()) {
                        statements.push(format!(
                            "COMMENT ON COLUMN {table}.{} IS {};",
                            q(kind, &column.name),
                            sql_literal(kind, comment)
                        ));
                    }
                }
            }
            if kind == "sql_server" {
                if let Some(comment) = clean(design.comment.as_deref()) {
                    statements.push(sqlserver_comment_sql(design, None, comment, false));
                }
                for column in &design.columns {
                    if let Some(comment) = clean(column.comment.as_deref()) {
                        statements.push(sqlserver_comment_sql(
                            design,
                            Some(column.name.trim()),
                            comment,
                            false,
                        ));
                    }
                }
            }
        }
    }

    Ok(DesignPreview {
        statements,
        warnings,
    })
}
