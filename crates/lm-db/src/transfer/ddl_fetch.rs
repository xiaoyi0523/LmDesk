//! DDL 导出取数：information_schema / sys.* 查询与 PG/SQLServer 附带对象。

use super::*;

/// 种类是否支持 DDL 导出；不支持时给明确错误。
pub(crate) fn ensure_ddl_supported(kind: &str) -> Result<&'static str> {
    match canonical_kind(kind) {
        Some(
            canonical @ ("mysql" | "doris" | "starrocks" | "clickhouse" | "sqlite" | "duckdb"
            | "postgres" | "sql_server" | "cassandra"),
        ) => Ok(canonical),
        Some("mongo") => Err(DbError::Unsupported(
            "mongo 不支持 DDL 导出（文档型数据库无表结构定义）".to_string(),
        )),
        Some("redis") => Err(DbError::Unsupported(
            "redis 不支持 DDL 导出（键值型数据库无表结构定义）".to_string(),
        )),
        Some("elasticsearch") => Err(DbError::Unsupported(
            "elasticsearch 不支持 DDL 导出（请用索引 mapping 接口查看结构）".to_string(),
        )),
        Some("tdengine") => Err(DbError::Unsupported(
            "tdengine 不支持 DDL 导出".to_string(),
        )),
        _ => Err(DbError::Unsupported(format!(
            "{} 不支持 DDL 导出",
            display_kind(kind)
        ))),
    }
}

/// 单元格 → 字符串（字符串原样，数字/布尔转文本，NULL/对象为 None）。
pub(crate) fn cell_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn cell_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// 执行一条查询并取第一个结果集。
pub(crate) async fn query_one(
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

/// 从 SHOW CREATE TABLE / DESCRIBE 结果里提取建表语句：
/// 优先列名含 create 的列，否则取首行最后一个字符串单元格。
pub(crate) fn extract_create_sql(result: &QueryResult) -> Option<String> {
    let row = result.rows.first()?;
    if let Some(idx) = result
        .columns
        .iter()
        .position(|c| c.to_ascii_lowercase().contains("create"))
    {
        if let Some(sql) = row.get(idx).and_then(cell_string) {
            if !sql.trim().is_empty() {
                return Some(sql);
            }
        }
    }
    row.iter()
        .rev()
        .find_map(cell_string)
        .filter(|s| !s.trim().is_empty())
}

pub(crate) fn default_schema<'a>(
    canonical: &str,
    schema: Option<&'a str>,
    params: &'a ConnectionParams,
) -> Option<&'a str> {
    let schema = schema.map(str::trim).filter(|s| !s.is_empty());
    match canonical {
        "postgres" => Some(schema.unwrap_or("public")),
        "sql_server" => Some(schema.unwrap_or("dbo")),
        "duckdb" => Some(schema.unwrap_or("main")),
        "mysql" | "doris" | "starrocks" | "clickhouse" | "cassandra" => schema.or_else(|| {
            params
                .database
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        }),
        _ => schema,
    }
}

/// information_schema 列查询（PG/SQLServer 共用形状，列序固定）。
pub(crate) fn information_schema_columns_sql(
    canonical: &str,
    schema: &str,
    table: &str,
) -> String {
    let lit = |v: &str| string_literal(canonical, v);
    if canonical == "postgres" {
        // 列序：0名 1类型 2udt 3长度 4精度 5标度 6可空 7默认值
        // 8udt_schema 9identity方式 10生成表达式（is_generated 时）
        format!(
            "SELECT column_name, data_type, udt_name, character_maximum_length, \
             numeric_precision, numeric_scale, is_nullable, column_default, \
             udt_schema, \
             CASE WHEN is_identity = 'YES' THEN identity_generation END, \
             CASE WHEN is_generated = 'ALWAYS' THEN generation_expression END \
             FROM information_schema.columns \
             WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
            lit(schema),
            lit(table)
        )
    } else {
        format!(
            "SELECT COLUMN_NAME, DATA_TYPE, NULL, CHARACTER_MAXIMUM_LENGTH, \
             NUMERIC_PRECISION, NUMERIC_SCALE, IS_NULLABLE, COLUMN_DEFAULT, \
             DATETIME_PRECISION \
             FROM INFORMATION_SCHEMA.COLUMNS \
             WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
            lit(schema),
            lit(table)
        )
    }
}

pub(crate) fn information_schema_pk_sql(canonical: &str, schema: &str, table: &str) -> String {
    let lit = |v: &str| string_literal(canonical, v);
    if canonical == "postgres" {
        format!(
            "SELECT kcu.column_name FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage kcu \
               ON tc.constraint_name = kcu.constraint_name \
              AND tc.table_schema = kcu.table_schema \
              AND tc.table_name = kcu.table_name \
             WHERE tc.constraint_type = 'PRIMARY KEY' \
               AND tc.table_schema = {} AND tc.table_name = {} \
             ORDER BY kcu.ordinal_position",
            lit(schema),
            lit(table)
        )
    } else {
        format!(
            "SELECT kcu.COLUMN_NAME FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc \
             JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu \
               ON tc.CONSTRAINT_NAME = kcu.CONSTRAINT_NAME \
              AND tc.TABLE_SCHEMA = kcu.TABLE_SCHEMA \
              AND tc.TABLE_NAME = kcu.TABLE_NAME \
             WHERE tc.CONSTRAINT_TYPE = 'PRIMARY KEY' \
               AND tc.TABLE_SCHEMA = {} AND tc.TABLE_NAME = {} \
             ORDER BY kcu.ORDINAL_POSITION",
            lit(schema),
            lit(table)
        )
    }
}

pub(crate) fn parse_column_defs(canonical: &str, result: &QueryResult) -> Vec<ColumnDef> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name = row.first().and_then(cell_string)?;
            let data_type = row.get(1).and_then(cell_string).unwrap_or_default();
            let mut column = ColumnDef::new(name, data_type);
            column.udt_name = row.get(2).and_then(cell_string);
            column.char_max_length = row.get(3).and_then(cell_i64);
            column.numeric_precision = row.get(4).and_then(cell_i64);
            column.numeric_scale = row.get(5).and_then(cell_i64);
            column.nullable = !matches!(
                row.get(6).and_then(cell_string).as_deref(),
                Some("NO") | Some("no") | Some("false") | Some("0")
            );
            column.default = row.get(7).and_then(cell_string);
            if canonical == "postgres" {
                column.udt_schema = row.get(8).and_then(cell_string);
                column.identity_generation = row.get(9).and_then(cell_string);
                column.generated = row.get(10).and_then(cell_string);
            } else {
                column.datetime_precision = row.get(8).and_then(cell_i64);
            }
            Some(column)
        })
        .collect()
}

pub(crate) fn cell_bool(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().is_some_and(|v| v != 0),
        Value::String(s) => matches!(s.trim(), "1" | "true" | "TRUE" | "YES" | "yes"),
        _ => false,
    }
}

/// 取结果集首列全部非空字符串（PG 附带对象查询的统一形状）。
pub(crate) fn first_column_strings(result: &QueryResult) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|row| row.first().and_then(cell_string))
        .map(|s| s.trim().trim_end_matches(';').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 一段附带对象查询：失败时降级为注释行如实标注，不拖垮整表 DDL，
/// 也不假装完整。返回语句列表（注释也算一条，以 `--` 开头）。
pub(crate) async fn ddl_section(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    label: &str,
    sql: &str,
) -> Vec<String> {
    match query_one(driver, params, sql).await {
        Ok(result) => first_column_strings(&result),
        Err(e) => vec![format!("-- {label}查询失败，未导出: {e}")],
    }
}

/// PG 附带对象：(建表前序列, 建表后索引/约束, deferred 外键/触发器)。
pub(crate) async fn pg_ddl_extras(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: &str,
    table: &str,
    columns: &[ColumnDef],
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let lit = |v: &str| string_literal("postgres", v);
    let (s, t) = (lit(schema), lit(table));
    let qualified = qualified_name(Some(schema), table, IdentQuote::DoubleQuote);

    // serial 序列（deptype 'a' 的 owned sequence；identity 的内部
    // 序列 deptype 'i' 由 GENERATED AS IDENTITY 自建，不重复导出）
    let identity_cols: Vec<&str> = columns
        .iter()
        .filter(|c| c.identity_generation.is_some())
        .map(|c| c.name.as_str())
        .collect();
    let mut pre: Vec<String> = Vec::new();
    let mut post: Vec<String> = Vec::new();
    let seq_sql = format!(
        "SELECT seq_ns.nspname, seq.relname, att.attname \
         FROM pg_class seq \
         JOIN pg_namespace seq_ns ON seq_ns.oid = seq.relnamespace \
         JOIN pg_depend dep ON dep.objid = seq.oid AND dep.deptype = 'a' \
         JOIN pg_class tbl ON tbl.oid = dep.refobjid \
         JOIN pg_namespace tbl_ns ON tbl_ns.oid = tbl.relnamespace \
         JOIN pg_attribute att ON att.attrelid = tbl.oid AND att.attnum = dep.refobjsubid \
         WHERE seq.relkind = 'S' AND tbl_ns.nspname = {s} AND tbl.relname = {t}"
    );
    match query_one(driver, params, &seq_sql).await {
        Ok(result) => {
            for row in &result.rows {
                let (Some(seq_schema), Some(seq_name), Some(col)) = (
                    row.first().and_then(cell_string),
                    row.get(1).and_then(cell_string),
                    row.get(2).and_then(cell_string),
                ) else {
                    continue;
                };
                if identity_cols.contains(&col.as_str()) {
                    continue;
                }
                let seq_qualified =
                    qualified_name(Some(&seq_schema), &seq_name, IdentQuote::DoubleQuote);
                pre.push(format!("CREATE SEQUENCE IF NOT EXISTS {seq_qualified}"));
                post.push(format!(
                    "ALTER SEQUENCE {seq_qualified} OWNED BY {}.{}",
                    qualified,
                    quote_ident(&col, IdentQuote::DoubleQuote)
                ));
            }
        }
        Err(e) => pre.push(format!("-- 序列查询失败，未导出: {e}")),
    }

    // 索引：排除主键与约束背书的索引（唯一约束在约束段导出，避免重复）
    post.extend(
        ddl_section(
            driver,
            params,
            "索引",
            &format!(
                "SELECT pg_get_indexdef(idx.indexrelid) \
                 FROM pg_index idx \
                 JOIN pg_class tbl ON tbl.oid = idx.indrelid \
                 JOIN pg_namespace ns ON ns.oid = tbl.relnamespace \
                 WHERE ns.nspname = {s} AND tbl.relname = {t} \
                   AND NOT idx.indisprimary \
                   AND NOT EXISTS (SELECT 1 FROM pg_constraint con \
                                   WHERE con.conindid = idx.indexrelid) \
                 ORDER BY idx.indexrelid::regclass::text"
            ),
        )
        .await,
    );
    // 唯一/检查约束（主键已在建表内）
    post.extend(
        pg_constraint_statements(driver, params, schema, table, &qualified, "uc").await,
    );

    // deferred：外键 + 触发器函数 + 触发器
    let mut deferred: Vec<String> = Vec::new();
    deferred.extend(pg_constraint_statements(driver, params, schema, table, &qualified, "f").await);
    // 触发器函数（CREATE OR REPLACE，重复导出无害）
    deferred.extend(
        ddl_section(
            driver,
            params,
            "触发器函数",
            &format!(
                "SELECT pg_get_functiondef(trg.tgfoid) \
                 FROM pg_trigger trg \
                 JOIN pg_class tbl ON tbl.oid = trg.tgrelid \
                 JOIN pg_namespace ns ON ns.oid = tbl.relnamespace \
                 WHERE ns.nspname = {s} AND tbl.relname = {t} \
                   AND NOT trg.tgisinternal \
                 GROUP BY trg.tgfoid"
            ),
        )
        .await,
    );
    deferred.extend(
        ddl_section(
            driver,
            params,
            "触发器",
            &format!(
                "SELECT pg_get_triggerdef(trg.oid) \
                 FROM pg_trigger trg \
                 JOIN pg_class tbl ON tbl.oid = trg.tgrelid \
                 JOIN pg_namespace ns ON ns.oid = tbl.relnamespace \
                 WHERE ns.nspname = {s} AND tbl.relname = {t} \
                   AND NOT trg.tgisinternal ORDER BY trg.tgname"
            ),
        )
        .await,
    );
    // 禁用状态的触发器补 DISABLE
    deferred.extend(
        ddl_section(
            driver,
            params,
            "禁用触发器",
            &format!(
                "SELECT 'ALTER TABLE {qualified} DISABLE TRIGGER ' || quote_ident(trg.tgname) \
                 FROM pg_trigger trg \
                 JOIN pg_class tbl ON tbl.oid = trg.tgrelid \
                 JOIN pg_namespace ns ON ns.oid = tbl.relnamespace \
                 WHERE ns.nspname = {s} AND tbl.relname = {t} \
                   AND NOT trg.tgisinternal AND trg.tgenabled = 'D'"
            ),
        )
        .await,
    );
    (pre, post, deferred)
}

/// PG 约束段：`ALTER TABLE ... ADD CONSTRAINT "名" <pg_get_constraintdef>`。
/// `contype` 为 'f'（外键）或 'uc'（唯一/检查）。失败降级注释。
pub(crate) async fn pg_constraint_statements(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: &str,
    table: &str,
    qualified: &str,
    contype: &str,
) -> Vec<String> {
    let lit = |v: &str| string_literal("postgres", v);
    let types = if contype == "f" { "'f'" } else { "'u', 'c'" };
    let label = if contype == "f" { "外键" } else { "唯一/检查约束" };
    let sql = format!(
        "SELECT con.conname, pg_get_constraintdef(con.oid) \
         FROM pg_constraint con \
         JOIN pg_class tbl ON tbl.oid = con.conrelid \
         JOIN pg_namespace ns ON ns.oid = tbl.relnamespace \
         WHERE ns.nspname = {} AND tbl.relname = {} \
           AND con.contype IN ({types}) ORDER BY con.conname",
        lit(schema),
        lit(table)
    );
    match query_one(driver, params, &sql).await {
        Ok(result) => result
            .rows
            .iter()
            .filter_map(|row| {
                let name = row.first().and_then(cell_string)?;
                let definition = row.get(1).and_then(cell_string)?;
                Some(format!(
                    "ALTER TABLE {qualified} ADD CONSTRAINT {} {}",
                    quote_ident(&name, IdentQuote::DoubleQuote),
                    definition.trim()
                ))
            })
            .collect(),
        Err(e) => vec![format!("-- {label}查询失败，未导出: {e}")],
    }
}

/// SQLServer 索引查询结果聚合：一行一个索引列。
/// 列序：0索引名 1type_desc 2is_unique 3is_disabled 4filter
/// 5列名 6is_descending 7is_included 8is_unique_constraint。
/// 返回 (普通索引, 唯一约束 (名, 是否聚集, 列))；主键索引已在
/// 查询里排除，唯一约束单独走 ADD CONSTRAINT 还原约束名。
pub(crate) fn parse_sqlserver_indexes(
    result: &QueryResult,
) -> (Vec<SqlServerIndex>, Vec<(String, bool, Vec<String>)>) {
    let mut indexes: Vec<SqlServerIndex> = Vec::new();
    let mut uniques: Vec<(String, bool, Vec<String>)> = Vec::new();
    for row in &result.rows {
        let Some(name) = row.first().and_then(cell_string) else {
            continue;
        };
        let type_desc = row.get(1).and_then(cell_string).unwrap_or_default();
        let column = row.get(5).and_then(cell_string).unwrap_or_default();
        let is_included = row.get(7).is_some_and(cell_bool);
        if row.get(8).is_some_and(cell_bool) {
            let clustered = type_desc.eq_ignore_ascii_case("CLUSTERED");
            match uniques.iter_mut().find(|(n, _, _)| *n == name) {
                Some((_, _, cols)) => {
                    if !is_included && !column.is_empty() {
                        cols.push(column);
                    }
                }
                None => uniques.push((
                    name,
                    clustered,
                    if is_included || column.is_empty() {
                        Vec::new()
                    } else {
                        vec![column]
                    },
                )),
            }
            continue;
        }
        let index = match indexes.iter_mut().find(|idx| idx.name == name) {
            Some(idx) => idx,
            None => {
                indexes.push(SqlServerIndex {
                    name: name.clone(),
                    type_desc,
                    is_unique: row.get(2).is_some_and(cell_bool),
                    is_disabled: row.get(3).is_some_and(cell_bool),
                    filter: row.get(4).and_then(cell_string),
                    columns: Vec::new(),
                    included: Vec::new(),
                });
                indexes.last_mut().expect("刚推入")
            }
        };
        if column.is_empty() {
            continue;
        }
        if is_included {
            index.included.push(column);
        } else {
            index
                .columns
                .push((column, row.get(6).is_some_and(cell_bool)));
        }
    }
    (indexes, uniques)
}

/// SQLServer 外键查询结果聚合：一行一对列。
/// 列序：0约束名 1列 2引用schema 3引用表 4引用列
/// 5delete动作 6update动作 7is_disabled 8is_not_trusted。
pub(crate) fn parse_sqlserver_foreign_keys(result: &QueryResult) -> Vec<SqlServerForeignKey> {
    let mut fks: Vec<SqlServerForeignKey> = Vec::new();
    for row in &result.rows {
        let Some(name) = row.first().and_then(cell_string) else {
            continue;
        };
        let fk = match fks.iter_mut().find(|fk| fk.name == name) {
            Some(fk) => fk,
            None => {
                fks.push(SqlServerForeignKey {
                    name: name.clone(),
                    columns: Vec::new(),
                    ref_schema: row.get(2).and_then(cell_string).unwrap_or_default(),
                    ref_table: row.get(3).and_then(cell_string).unwrap_or_default(),
                    ref_columns: Vec::new(),
                    on_delete: row.get(5).and_then(cell_string).unwrap_or_default(),
                    on_update: row.get(6).and_then(cell_string).unwrap_or_default(),
                    is_disabled: row.get(7).is_some_and(cell_bool),
                    is_not_trusted: row.get(8).is_some_and(cell_bool),
                });
                fks.last_mut().expect("刚推入")
            }
        };
        if let Some(col) = row.get(1).and_then(cell_string) {
            fk.columns.push(col);
        }
        if let Some(col) = row.get(4).and_then(cell_string) {
            fk.ref_columns.push(col);
        }
    }
    fks
}

/// SQLServer 列附加属性回填：IDENTITY 种子/增量、计算列、命名默认约束。
/// 任一查询失败只跳过该属性（不拖垮 DDL），返回失败注释列表。
pub(crate) async fn sqlserver_column_extras(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: &str,
    table: &str,
    columns: &mut [ColumnDef],
) -> Vec<String> {
    let lit = |v: &str| string_literal("sql_server", v);
    let (s, t) = (lit(schema), lit(table));
    let mut notes = Vec::new();
    let apply = |columns: &mut [ColumnDef],
                 result: &QueryResult,
                 mut f: Box<dyn FnMut(&mut ColumnDef, &[Value])>| {
        for row in &result.rows {
            if let Some(name) = row.first().and_then(cell_string) {
                if let Some(column) = columns.iter_mut().find(|c| c.name == name) {
                    f(column, row);
                }
            }
        }
    };
    // IDENTITY(seed, increment)：seed/increment 是 numeric，转 int 读
    match query_one(
        driver,
        params,
        &format!(
            "SELECT c.name, CAST(ic.seed_value AS bigint), CAST(ic.increment_value AS bigint) \
             FROM sys.identity_columns ic \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             JOIN sys.tables tb ON tb.object_id = ic.object_id \
             JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
             WHERE sc.name = {s} AND tb.name = {t}"
        ),
    )
    .await
    {
        Ok(result) => apply(
            columns,
            &result,
            Box::new(|column, row| {
                column.identity_seed = row.get(1).and_then(cell_i64);
                column.identity_increment = row.get(2).and_then(cell_i64);
            }),
        ),
        Err(e) => notes.push(format!("-- IDENTITY 查询失败，未导出: {e}")),
    }
    // 计算列定义 + 是否持久化
    match query_one(
        driver,
        params,
        &format!(
            "SELECT c.name, cc.definition, cc.is_persisted \
             FROM sys.computed_columns cc \
             JOIN sys.columns c ON c.object_id = cc.object_id AND c.column_id = cc.column_id \
             JOIN sys.tables tb ON tb.object_id = cc.object_id \
             JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
             WHERE sc.name = {s} AND tb.name = {t}"
        ),
    )
    .await
    {
        Ok(result) => apply(
            columns,
            &result,
            Box::new(|column, row| {
                column.generated = row.get(1).and_then(cell_string);
                column.generated_persisted = row.get(2).is_some_and(cell_bool);
            }),
        ),
        Err(e) => notes.push(format!("-- 计算列查询失败，未导出: {e}")),
    }
    // 命名默认约束（定义以 sys.default_constraints 为准覆盖 information_schema）
    match query_one(
        driver,
        params,
        &format!(
            "SELECT c.name, dc.name, dc.definition \
             FROM sys.default_constraints dc \
             JOIN sys.columns c ON c.object_id = dc.parent_object_id \
               AND c.column_id = dc.parent_column_id \
             JOIN sys.tables tb ON tb.object_id = dc.parent_object_id \
             JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
             WHERE sc.name = {s} AND tb.name = {t}"
        ),
    )
    .await
    {
        Ok(result) => apply(
            columns,
            &result,
            Box::new(|column, row| {
                column.default_constraint_name = row.get(1).and_then(cell_string);
                if let Some(definition) = row.get(2).and_then(cell_string) {
                    column.default = Some(definition);
                }
            }),
        ),
        Err(e) => notes.push(format!("-- 默认约束查询失败，未导出: {e}")),
    }
    notes
}

/// SQLServer 附带对象：(建表后索引/唯一/检查约束, deferred 外键/触发器)。
pub(crate) async fn sqlserver_ddl_extras(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: &str,
    table: &str,
) -> (Vec<String>, Vec<String>) {
    let lit = |v: &str| string_literal("sql_server", v);
    let (s, t) = (lit(schema), lit(table));
    let mut post: Vec<String> = Vec::new();
    let mut deferred: Vec<String> = Vec::new();

    // 索引 + 唯一约束（主键索引排除，建表内已有 PRIMARY KEY）
    let index_sql = format!(
        "SELECT i.name, i.type_desc, i.is_unique, i.is_disabled, i.filter_definition, \
         c.name, ic.is_descending_key, ic.is_included_column, i.is_unique_constraint \
         FROM sys.indexes i \
         JOIN sys.tables tb ON tb.object_id = i.object_id \
         JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
         LEFT JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
         LEFT JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
         WHERE sc.name = {s} AND tb.name = {t} \
           AND i.is_primary_key = 0 AND i.is_hypothetical = 0 AND i.type > 0 \
         ORDER BY i.name, ic.is_included_column, \
           CASE WHEN ic.key_ordinal > 0 THEN ic.key_ordinal ELSE ic.index_column_id END"
    );
    match query_one(driver, params, &index_sql).await {
        Ok(result) => {
            let (indexes, uniques) = parse_sqlserver_indexes(&result);
            for index in &indexes {
                match build_sqlserver_index(Some(schema), table, index) {
                    Some(sql) => post.push(sql),
                    None => post.push(format!(
                        "-- 索引 {} 为 {} 类型，未自动导出，请手工重建",
                        index.name, index.type_desc
                    )),
                }
            }
            for (name, clustered, cols) in &uniques {
                if !cols.is_empty() {
                    post.push(build_sqlserver_unique_constraint(
                        Some(schema),
                        table,
                        name,
                        *clustered,
                        cols,
                    ));
                }
            }
        }
        Err(e) => post.push(format!("-- 索引查询失败，未导出: {e}")),
    }
    // 检查约束（含禁用状态还原）
    let check_sql = format!(
        "SELECT cc.name, cc.definition, cc.is_disabled, cc.is_not_trusted \
         FROM sys.check_constraints cc \
         JOIN sys.tables tb ON tb.object_id = cc.parent_object_id \
         JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
         WHERE sc.name = {s} AND tb.name = {t} ORDER BY cc.name"
    );
    match query_one(driver, params, &check_sql).await {
        Ok(result) => {
            for row in &result.rows {
                let (Some(name), Some(definition)) = (
                    row.first().and_then(cell_string),
                    row.get(1).and_then(cell_string),
                ) else {
                    continue;
                };
                let mut sql = format!(
                    "ALTER TABLE {} ADD CONSTRAINT {} CHECK {}",
                    qualified_name(Some(schema), table, IdentQuote::Bracket),
                    quote_ident(&name, IdentQuote::Bracket),
                    definition.trim()
                );
                if row.get(2).is_some_and(cell_bool) || row.get(3).is_some_and(cell_bool) {
                    sql.push_str(&format!(
                        ";\nALTER TABLE {} NOCHECK CONSTRAINT {}",
                        qualified_name(Some(schema), table, IdentQuote::Bracket),
                        quote_ident(&name, IdentQuote::Bracket)
                    ));
                }
                post.push(sql);
            }
        }
        Err(e) => post.push(format!("-- 检查约束查询失败，未导出: {e}")),
    }
    // 外键（deferred：引用表可能尚未建）
    let fk_sql = format!(
        "SELECT fk.name, pc.name, rs.name, rt.name, rc.name, \
         fk.delete_referential_action_desc, fk.update_referential_action_desc, \
         fk.is_disabled, fk.is_not_trusted \
         FROM sys.foreign_keys fk \
         JOIN sys.tables tb ON tb.object_id = fk.parent_object_id \
         JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
         JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
         JOIN sys.schemas rs ON rs.schema_id = rt.schema_id \
         JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
         JOIN sys.columns pc ON pc.object_id = fkc.parent_object_id \
           AND pc.column_id = fkc.parent_column_id \
         JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id \
           AND rc.column_id = fkc.referenced_column_id \
         WHERE sc.name = {s} AND tb.name = {t} \
         ORDER BY fk.name, fkc.constraint_column_id"
    );
    match query_one(driver, params, &fk_sql).await {
        Ok(result) => {
            for fk in parse_sqlserver_foreign_keys(&result) {
                deferred.push(build_sqlserver_foreign_key(Some(schema), table, &fk));
            }
        }
        Err(e) => deferred.push(format!("-- 外键查询失败，未导出: {e}")),
    }
    // 触发器：sys.sql_modules.definition 为完整 CREATE TRIGGER 原文
    let trigger_sql = format!(
        "SELECT tr.name, m.definition, tr.is_disabled \
         FROM sys.triggers tr \
         JOIN sys.tables tb ON tb.object_id = tr.parent_id \
         JOIN sys.schemas sc ON sc.schema_id = tb.schema_id \
         LEFT JOIN sys.sql_modules m ON m.object_id = tr.object_id \
         WHERE sc.name = {s} AND tb.name = {t} AND tr.is_ms_shipped = 0 \
         ORDER BY tr.name"
    );
    match query_one(driver, params, &trigger_sql).await {
        Ok(result) => {
            for row in &result.rows {
                let name = row.first().and_then(cell_string).unwrap_or_default();
                match row.get(1).and_then(cell_string).filter(|d| !d.trim().is_empty()) {
                    Some(definition) => {
                        deferred.push(
                            definition.trim().trim_end_matches(';').trim().to_string(),
                        );
                        if row.get(2).is_some_and(cell_bool) {
                            deferred.push(format!(
                                "DISABLE TRIGGER {} ON {}",
                                quote_ident(&name, IdentQuote::Bracket),
                                qualified_name(Some(schema), table, IdentQuote::Bracket)
                            ));
                        }
                    }
                    None => deferred.push(format!(
                        "-- 触发器 {name} 定义不可读（可能已加密），未导出"
                    )),
                }
            }
        }
        Err(e) => deferred.push(format!("-- 触发器查询失败，未导出: {e}")),
    }
    (post, deferred)
}
