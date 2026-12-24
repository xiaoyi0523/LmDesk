//! 通用小工具与结构拉取（MySQL/Postgres/SQLite）。

use super::*;

// ---------------------------------------------------------------------------
// 通用小工具
// ---------------------------------------------------------------------------

/// 种类是否受同步/ER 后端支持；支持时返回规范名。
pub(crate) fn ensure_supported(kind: &str, action: &str) -> Result<&'static str> {
    match canonical_kind(kind) {
        Some(canonical) => Ok(canonical),
        _ => Err(DbError::Unsupported(format!(
            "{} 不支持{action}（未知数据源种类）",
            display_kind(kind)
        ))),
    }
}

/// 精确匹配优先、大小写不敏感兜底地按名字查找（MySQL/SQLite 标识符
/// 大小写不敏感，Postgres 未引用标识符折叠小写）。
pub(crate) fn find_ci<'a, T>(items: &'a [T], name: &str, key: impl Fn(&T) -> &str) -> Option<&'a T> {
    items
        .iter()
        .find(|item| key(item) == name)
        .or_else(|| items.iter().find(|item| key(item).eq_ignore_ascii_case(name)))
}

pub(crate) fn cell_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn cell_bool(value: &Value) -> bool {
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

pub(crate) fn cell_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// 执行一条查询并取第一个结果集。
pub(crate) async fn query_one(driver: &dyn DbDriver, params: &ConnectionParams, sql: &str) -> Result<QueryResult> {
    let mut results = driver.execute(params, sql).await?;
    if results.is_empty() {
        return Ok(QueryResult::default());
    }
    Ok(results.remove(0))
}

/// 表结构拼装器：按查询行顺序建表，索引/外键行往已有表上挂
/// （挂不上——如视图上的索引——直接丢弃）。
pub(crate) struct SchemaBuilder {
    pub(crate) tables: Vec<TableSchema>,
    pub(crate) index_of: HashMap<String, usize>,
}

impl SchemaBuilder {
    pub(crate) fn new() -> Self {
        SchemaBuilder {
            tables: Vec::new(),
            index_of: HashMap::new(),
        }
    }

    pub(crate) fn table_mut(&mut self, name: &str) -> &mut TableSchema {
        if let Some(&idx) = self.index_of.get(name) {
            return &mut self.tables[idx];
        }
        let idx = self.tables.len();
        self.tables.push(TableSchema {
            name: name.to_string(),
            ..Default::default()
        });
        self.index_of.insert(name.to_string(), idx);
        &mut self.tables[idx]
    }

    pub(crate) fn existing_mut(&mut self, name: &str) -> Option<&mut TableSchema> {
        let idx = *self.index_of.get(name)?;
        Some(&mut self.tables[idx])
    }
}

// ---------------------------------------------------------------------------
// 拉取结构
// ---------------------------------------------------------------------------

/// 拉取一个库/schema 的全部表结构（列、索引、外键）。
///
/// - `kind` 仅支持 mysql / postgres / sqlite，其他返回
///   [`DbError::Unsupported`]；
/// - `schema` 缺省：MySQL 用 `p.database`（再缺省用连接的当前库
///   `DATABASE()`），Postgres 用 `public`（`p.database` 是库名而非
///   schema，不作回退，与驱动层 `table_page` 约定一致），SQLite 用
///   `main`（`schema` 可传附加库名）；
/// - 指定的库/schema 不存在时返回 [`DbError::Query`]，而不是空结构，
///   避免把「连错库」误判成「目标是空库」而生成全量建表；
/// - 视图不包含在内；主键索引不进 `indexes`（见列的 `primary_key`）；
///   Postgres 中支撑唯一约束的索引、SQLite 的 autoindex 同样不进
///   `indexes`（它们由约束本身管理）；表达式索引列无法还原，会被跳过；
/// - SQLite 外键没有名字，`name` 合成为 `fk_<表名>_<序号>`；
///   Postgres 外键引用其他 schema 的表时 `ref_table` 只记表名。
pub async fn fetch_schema(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    kind: &str,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    fetch_schema_with_database(driver, p, kind, schema, None).await
}

/// 带目标 database 锁定的结构拉取（审计 R07）。
/// DuckDB 的 `database` 是 catalog，按 catalog+schema 过滤，避免多附加库
/// 同名 schema 串表；其他方言的 database 锁定由命令层改连接参数完成，
/// 这里不重复处理（MySQL 兼容/CH 的 schema 即 database）。
pub async fn fetch_schema_with_database(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    kind: &str,
    schema: Option<&str>,
    database: Option<&str>,
) -> Result<SchemaInfo> {
    let canonical = ensure_supported(kind, "结构拉取/同步")?;
    match canonical {
        "mysql" => fetch_schema_mysql(driver, p, schema).await,
        "postgres" => fetch_schema_postgres(driver, p, schema).await,
        "sqlite" => fetch_schema_sqlite(driver, p, schema).await,
        "sql_server" => fetch_schema_sqlserver(driver, p, schema).await,
        "duckdb" => fetch_schema_duckdb(driver, p, schema, database).await,
        "clickhouse" => fetch_schema_clickhouse(driver, p, schema).await,
        "doris" | "starrocks" => {
            fetch_schema_mysql_compat(driver, p, schema, canonical).await
        }
        "tdengine" => fetch_schema_tdengine(driver, p, schema).await,
        "cassandra" => fetch_schema_cassandra(driver, p, schema).await,
        "mongo" => fetch_schema_mongo(driver, p, schema).await,
        "elasticsearch" => fetch_schema_elasticsearch(driver, p, schema).await,
        "redis" => fetch_schema_redis(driver, p, schema).await,
        _ => Err(DbError::Unsupported(format!(
            "{} 不支持结构拉取",
            display_kind(kind)
        ))),
    }
}

/// MySQL `COLUMN_DEFAULT`（字面值原文）→ 默认值 SQL 表达式文本。
pub(crate) fn mysql_default_to_sql(column_type: &str, raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let value = raw.trim();
    // 表达式默认值以括号呈现，如 (uuid())、(1 + 2)，原样保留
    if value.starts_with('(') {
        return Some(value.to_string());
    }
    let lower = value.to_ascii_lowercase();
    // 关键字默认值原样保留（CURRENT_TIMESTAMP 可带精度括号）
    let keyword = lower.split('(').next().unwrap_or_default().trim();
    if matches!(
        keyword,
        "current_timestamp" | "current_date" | "current_time" | "now" | "localtime"
            | "localtimestamp" | "null" | "true" | "false"
    ) {
        return Some(value.to_string());
    }
    // 数字字面量原样保留
    if value.parse::<f64>().is_ok() && value.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '+' || c == '.') {
        return Some(value.to_string());
    }
    // 字符串/日期/枚举等类型的默认值是裸字面值，生成 DDL 时需要引号
    let ty = column_type.to_ascii_lowercase();
    let needs_quote = [
        "char", "text", "enum", "set", "date", "time", "year", "json", "binary", "blob",
    ]
    .iter()
    .any(|needle| ty.contains(needle));
    if needs_quote {
        Some(sql_value_literal("mysql", &Value::String(raw)))
    } else {
        Some(value.to_string())
    }
}

pub(crate) async fn fetch_schema_mysql(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = match clean_filter(schema).or_else(|| clean_filter(p.database.as_deref())) {
        Some(db) => db.to_string(),
        None => {
            let result = query_one(driver, p, "SELECT CAST(DATABASE() AS CHAR)").await?;
            result
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(cell_string)
                .filter(|db| !db.trim().is_empty())
                .ok_or_else(|| {
                    DbError::Query(
                        "未指定数据库（schema 与连接参数 database 均为空，且连接无当前库）"
                            .to_string(),
                    )
                })?
        }
    };
    let lit = sql_literal("mysql", &database);
    // 存在性校验：库不存在与空库要区分开
    let exists = query_one(
        driver,
        p,
        &format!(
            "SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA \
             WHERE SCHEMA_NAME = {lit}"
        ),
    )
    .await?;
    if exists.rows.is_empty() {
        return Err(DbError::Query(format!("数据库 {database} 不存在")));
    }

    // information_schema 的字符串列在 MySQL 8 下是 VARBINARY，
    // 统一 CAST AS CHAR 避免驱动解码成字节数组（与驱动层 metadata_tree 一致）
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT CAST(c.TABLE_NAME AS CHAR), CAST(c.COLUMN_NAME AS CHAR), \
             CAST(c.COLUMN_TYPE AS CHAR), CAST(c.IS_NULLABLE AS CHAR), \
             CAST(c.COLUMN_DEFAULT AS CHAR), CAST(c.COLUMN_KEY AS CHAR), \
             CAST(c.EXTRA AS CHAR), CAST(c.COLUMN_COMMENT AS CHAR), \
             CAST(t.TABLE_COMMENT AS CHAR) \
             FROM information_schema.COLUMNS c \
             JOIN information_schema.TABLES t \
               ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
              AND t.TABLE_TYPE = 'BASE TABLE' \
             WHERE c.TABLE_SCHEMA = {lit} \
             ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let Some(table) = row.first().and_then(cell_string) else { continue };
        let Some(name) = row.get(1).and_then(cell_string) else { continue };
        let data_type = row.get(2).and_then(cell_string).unwrap_or_default();
        let column = ColumnSchema {
            name,
            nullable: !matches!(
                row.get(3).and_then(cell_string).as_deref(),
                Some("NO") | Some("no")
            ),
            default: mysql_default_to_sql(&data_type, row.get(4).and_then(cell_string)),
            primary_key: row.get(5).and_then(cell_string).as_deref() == Some("PRI"),
            auto_increment: row
                .get(6)
                .and_then(cell_string)
                .map(|extra| extra.to_ascii_lowercase().contains("auto_increment"))
                .unwrap_or(false),
            comment: row
                .get(7)
                .and_then(cell_string)
                .filter(|c| !c.is_empty()),
            data_type,
        };
        let table_schema = builder.table_mut(&table);
        if table_schema.comment.is_none() {
            table_schema.comment = row
                .get(8)
                .and_then(cell_string)
                .filter(|c| !c.is_empty());
        }
        table_schema.columns.push(column);
    }

    let indexes = query_one(
        driver,
        p,
        &format!(
            "SELECT CAST(TABLE_NAME AS CHAR), CAST(INDEX_NAME AS CHAR), NON_UNIQUE, \
             CAST(COLUMN_NAME AS CHAR) \
             FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = {lit} AND INDEX_NAME <> 'PRIMARY' \
             ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX"
        ),
    )
    .await?;
    for row in &indexes.rows {
        let (Some(table), Some(index_name), Some(column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(3).and_then(cell_string),
        ) else {
            continue; // 表达式索引的 COLUMN_NAME 为 NULL，跳过该列
        };
        let unique = !cell_bool(row.get(2).unwrap_or(&Value::Null));
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.indexes.iter_mut().find(|i| i.name == index_name) {
                Some(index) => index.columns.push(column),
                None => table_schema.indexes.push(IndexSchema {
                    name: index_name,
                    columns: vec![column],
                    unique,
                }),
            }
        }
    }

    let foreign_keys = query_one(
        driver,
        p,
        &format!(
            "SELECT CAST(k.TABLE_NAME AS CHAR), CAST(k.CONSTRAINT_NAME AS CHAR), \
             CAST(k.COLUMN_NAME AS CHAR), CAST(k.REFERENCED_TABLE_NAME AS CHAR), \
             CAST(k.REFERENCED_COLUMN_NAME AS CHAR), CAST(r.DELETE_RULE AS CHAR), \
             CAST(r.UPDATE_RULE AS CHAR) \
             FROM information_schema.KEY_COLUMN_USAGE k \
             JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
               ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
              AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
              AND r.TABLE_NAME = k.TABLE_NAME \
             WHERE k.TABLE_SCHEMA = {lit} AND k.REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION"
        ),
    )
    .await?;
    for row in &foreign_keys.rows {
        let (Some(table), Some(name), Some(column), Some(ref_table), Some(ref_column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
            row.get(3).and_then(cell_string),
            row.get(4).and_then(cell_string),
        ) else {
            continue;
        };
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.foreign_keys.iter_mut().find(|fk| fk.name == name) {
                Some(fk) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => table_schema.foreign_keys.push(ForeignKeySchema {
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

    Ok(SchemaInfo {
        database,
        tables: builder.tables,
        logical_relations: Vec::new(),
    })
}

pub(crate) async fn fetch_schema_postgres(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("public").to_string();
    let lit = sql_literal("postgres", &database);
    let exists = query_one(
        driver,
        p,
        &format!("SELECT nspname FROM pg_namespace WHERE nspname = {lit}"),
    )
    .await?;
    if exists.rows.is_empty() {
        return Err(DbError::Query(format!("schema {database} 不存在")));
    }

    // format_type 给完整类型（character varying(255) / integer[] 等）；
    // serial 列呈现为 integer + nextval 默认值，identity 列 attidentity 非空
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT c.relname, a.attname, format_type(a.atttypid, a.atttypmod), \
             a.attnotnull, pg_get_expr(d.adbin, d.adrelid), a.attidentity, \
             col_description(c.oid, a.attnum), \
             obj_description(c.oid, 'pg_class'), \
             EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid \
                     AND i.indisprimary AND a.attnum = ANY(i.indkey)) \
             FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 \
              AND NOT a.attisdropped \
             LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum \
             WHERE n.nspname = {lit} AND c.relkind IN ('r', 'p') \
             ORDER BY c.relname, a.attnum"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let Some(table) = row.first().and_then(cell_string) else { continue };
        let Some(name) = row.get(1).and_then(cell_string) else { continue };
        let default = row.get(4).and_then(cell_string);
        let identity = row.get(5).and_then(cell_string).unwrap_or_default();
        let auto_increment = matches!(identity.as_str(), "a" | "d")
            || default
                .as_deref()
                .map(|d| d.to_ascii_lowercase().contains("nextval("))
                .unwrap_or(false);
        let column = ColumnSchema {
            name,
            data_type: row.get(2).and_then(cell_string).unwrap_or_default(),
            nullable: !cell_bool(row.get(3).unwrap_or(&Value::Null)),
            default,
            primary_key: cell_bool(row.get(8).unwrap_or(&Value::Null)),
            auto_increment,
            comment: row.get(6).and_then(cell_string).filter(|c| !c.is_empty()),
        };
        let table_schema = builder.table_mut(&table);
        if table_schema.comment.is_none() {
            table_schema.comment = row
                .get(7)
                .and_then(cell_string)
                .filter(|c| !c.is_empty());
        }
        table_schema.columns.push(column);
    }

    // indkey 是 int2vector，转文本拆开保序；表达式列 attnum=0 会被
    // JOIN 丢弃。主键索引与支撑约束的索引（唯一约束等）不收。
    let indexes = query_one(
        driver,
        p,
        &format!(
            "SELECT t.relname, i.relname, ix.indisunique, a.attname \
             FROM pg_index ix \
             JOIN pg_class t ON t.oid = ix.indrelid \
             JOIN pg_class i ON i.oid = ix.indexrelid \
             JOIN pg_namespace n ON n.oid = t.relnamespace \
             CROSS JOIN LATERAL unnest(string_to_array(ix.indkey::text, ' ')::int[]) \
               WITH ORDINALITY AS k(attnum, ord) \
             JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum \
             WHERE n.nspname = {lit} AND NOT ix.indisprimary \
               AND NOT EXISTS (SELECT 1 FROM pg_constraint con \
                               WHERE con.conindid = ix.indexrelid) \
             ORDER BY t.relname, i.relname, k.ord"
        ),
    )
    .await?;
    for row in &indexes.rows {
        let (Some(table), Some(index_name), Some(column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(3).and_then(cell_string),
        ) else {
            continue;
        };
        let unique = cell_bool(row.get(2).unwrap_or(&Value::Null));
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.indexes.iter_mut().find(|i| i.name == index_name) {
                Some(index) => index.columns.push(column),
                None => table_schema.indexes.push(IndexSchema {
                    name: index_name,
                    columns: vec![column],
                    unique,
                }),
            }
        }
    }

    let foreign_keys = query_one(
        driver,
        p,
        &format!(
            "SELECT t.relname, con.conname, a.attname, rt.relname, ra.attname, \
             con.confdeltype, con.confupdtype \
             FROM pg_constraint con \
             JOIN pg_class t ON t.oid = con.conrelid \
             JOIN pg_namespace n ON n.oid = t.relnamespace \
             JOIN pg_class rt ON rt.oid = con.confrelid \
             CROSS JOIN LATERAL unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
             JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum \
             JOIN pg_attribute ra ON ra.attrelid = rt.oid \
              AND ra.attnum = con.confkey[k.ord] \
             WHERE con.contype = 'f' AND n.nspname = {lit} \
             ORDER BY t.relname, con.conname, k.ord"
        ),
    )
    .await?;
    let action = |value: Option<String>| -> Option<String> {
        value.map(|code| {
            match code.trim() {
                "c" => "CASCADE",
                "n" => "SET NULL",
                "d" => "SET DEFAULT",
                "r" => "RESTRICT",
                _ => "NO ACTION",
            }
            .to_string()
        })
    };
    for row in &foreign_keys.rows {
        let (Some(table), Some(name), Some(column), Some(ref_table), Some(ref_column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
            row.get(3).and_then(cell_string),
            row.get(4).and_then(cell_string),
        ) else {
            continue;
        };
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.foreign_keys.iter_mut().find(|fk| fk.name == name) {
                Some(fk) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => table_schema.foreign_keys.push(ForeignKeySchema {
                    name,
                    columns: vec![column],
                    ref_table,
                    ref_columns: vec![ref_column],
                    on_delete: action(row.get(5).and_then(cell_string)),
                    on_update: action(row.get(6).and_then(cell_string)),
                }),
            }
        }
    }

    Ok(SchemaInfo {
        database,
        tables: builder.tables,
        logical_relations: Vec::new(),
    })
}

pub(crate) async fn fetch_schema_sqlite(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("main").to_string();
    // 附加库名要真实存在（main / temp 恒在 pragma_database_list 里）
    let databases = query_one(driver, p, "PRAGMA database_list").await?;
    let known = databases.rows.iter().any(|row| {
        // pragma_database_list 列序：seq, name, file
        row.get(1)
            .and_then(cell_string)
            .map(|name| name.eq_ignore_ascii_case(&database))
            .unwrap_or(false)
    });
    if !known {
        return Err(DbError::Query(format!(
            "附加库 {database} 不存在（未 ATTACH 或库名不对）"
        )));
    }
    // 主库不加前缀（与驱动层写法一致），附加库加引用后的库名前缀
    let prefix = if database.eq_ignore_ascii_case("main") {
        String::new()
    } else {
        format!("{}.", quote_ident(&database, IdentQuote::DoubleQuote))
    };

    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT m.name, p.name, p.type, p.\"notnull\", p.dflt_value, p.pk, m.sql \
             FROM {prefix}sqlite_master m \
             JOIN {prefix}pragma_table_info(m.name) p ON 1 = 1 \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY m.name, p.cid"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    for row in &columns.rows {
        let Some(table) = row.first().and_then(cell_string) else { continue };
        let Some(name) = row.get(1).and_then(cell_string) else { continue };
        let pk = cell_i64(row.get(5).unwrap_or(&Value::Null)).unwrap_or(0);
        let create_sql = row.get(6).and_then(cell_string).unwrap_or_default();
        let column = ColumnSchema {
            name,
            data_type: row.get(2).and_then(cell_string).unwrap_or_default(),
            // 主键列按不可空呈现（INTEGER PRIMARY KEY 的 pragma notnull 可能为 0）
            nullable: !cell_bool(row.get(3).unwrap_or(&Value::Null)) && pk == 0,
            default: row.get(4).and_then(cell_string),
            primary_key: pk > 0,
            auto_increment: pk > 0
                && create_sql.to_ascii_uppercase().contains("AUTOINCREMENT"),
            comment: None,
        };
        builder.table_mut(&table).columns.push(column);
    }

    // sql IS NOT NULL 排除唯一约束/主键产生的 autoindex
    let indexes = query_one(
        driver,
        p,
        &format!(
            "SELECT m.tbl_name, m.name, il.\"unique\", ii.name \
             FROM {prefix}sqlite_master m \
             JOIN {prefix}pragma_index_list(m.tbl_name) il ON il.name = m.name \
             JOIN {prefix}pragma_index_info(m.name) ii ON 1 = 1 \
             WHERE m.type = 'index' AND m.sql IS NOT NULL \
             ORDER BY m.tbl_name, m.name, ii.seqno"
        ),
    )
    .await?;
    for row in &indexes.rows {
        let (Some(table), Some(index_name), Some(column)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(3).and_then(cell_string),
        ) else {
            continue; // 表达式索引列名为 NULL，跳过
        };
        let unique = cell_bool(row.get(2).unwrap_or(&Value::Null));
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.indexes.iter_mut().find(|i| i.name == index_name) {
                Some(index) => index.columns.push(column),
                None => table_schema.indexes.push(IndexSchema {
                    name: index_name,
                    columns: vec![column],
                    unique,
                }),
            }
        }
    }

    let foreign_keys = query_one(
        driver,
        p,
        &format!(
            "SELECT m.name, fk.id, fk.\"table\", fk.\"from\", fk.\"to\", \
             fk.on_delete, fk.on_update \
             FROM {prefix}sqlite_master m \
             JOIN {prefix}pragma_foreign_key_list(m.name) fk ON 1 = 1 \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY m.name, fk.id, fk.seq"
        ),
    )
    .await?;
    for row in &foreign_keys.rows {
        let (Some(table), Some(ref_table), Some(column)) = (
            row.first().and_then(cell_string),
            row.get(2).and_then(cell_string),
            row.get(3).and_then(cell_string),
        ) else {
            continue;
        };
        let id = cell_i64(row.get(1).unwrap_or(&Value::Null)).unwrap_or(0);
        // SQLite 外键无名字，合成确定性名字供对比与展示
        let name = format!("fk_{table}_{id}");
        // "to" 为空表示引用被引用表主键，稍后按主键列补齐
        let ref_column = row.get(4).and_then(cell_string).unwrap_or_default();
        if let Some(table_schema) = builder.existing_mut(&table) {
            match table_schema.foreign_keys.iter_mut().find(|fk| fk.name == name) {
                Some(fk) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => table_schema.foreign_keys.push(ForeignKeySchema {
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
    // 补齐引用主键的外键 ref_columns（按被引用表主键列序对应）
    let pk_of: HashMap<String, Vec<String>> = builder
        .tables
        .iter()
        .map(|t| (t.name.clone(), t.primary_key_columns()))
        .collect();
    for table in &mut builder.tables {
        for fk in &mut table.foreign_keys {
            if fk.ref_columns.iter().any(|c| c.is_empty()) {
                if let Some(pk) = pk_of.get(&fk.ref_table) {
                    for (i, ref_column) in fk.ref_columns.iter_mut().enumerate() {
                        if ref_column.is_empty() {
                            if let Some(pk_column) = pk.get(i) {
                                *ref_column = pk_column.clone();
                            }
                        }
                    }
                }
                fk.ref_columns.retain(|c| !c.is_empty());
            }
        }
    }

    Ok(SchemaInfo {
        database,
        tables: builder.tables,
        logical_relations: Vec::new(),
    })
}
