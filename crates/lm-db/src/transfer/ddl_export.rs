//! 单表 DDL 分段组装与 DDL 导出引擎。

use super::*;

/// 单表 DDL 分段：main 为建表及附带索引/约束，deferred 为外键/触发器
/// （整库导出时统一放到所有表之后，保证引用目标先建好）。
pub(crate) struct DdlParts {
    pub(crate) main: String,
    pub(crate) deferred: Vec<String>,
}

impl DdlParts {
    pub(crate) fn simple(main: String) -> Self {
        DdlParts {
            main,
            deferred: Vec::new(),
        }
    }
}

/// 单表 DDL（不带结尾分号；内部语句以分号分隔）。
pub(crate) async fn ddl_for_table(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<DdlParts> {
    let canonical = ensure_ddl_supported(driver.kind())?;
    let style = ident_quote_style(driver.kind());
    let schema = default_schema(canonical, schema, params);
    match canonical {
        "mysql" | "doris" | "starrocks" | "clickhouse" => {
            let sql = format!(
                "SHOW CREATE TABLE {}",
                qualified_name(schema, table, style)
            );
            let result = query_one(driver, params, &sql).await?;
            extract_create_sql(&result)
                .map(DdlParts::simple)
                .ok_or_else(|| {
                    DbError::Query(format!("未取到表 {table} 的建表语句（表可能不存在）"))
                })
        }
        "sqlite" => {
            // schema 忽略（附加库不在支持范围，sqlite_master 指主库）
            let lit = string_literal(canonical, table);
            let result = query_one(
                driver,
                params,
                &format!(
                    "SELECT sql FROM sqlite_master \
                     WHERE name = {lit} AND type IN ('table', 'view') AND sql IS NOT NULL"
                ),
            )
            .await?;
            let create = result
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(cell_string)
                .ok_or_else(|| DbError::Query(format!("表 {table} 不存在")))?;
            let indexes = query_one(
                driver,
                params,
                &format!(
                    "SELECT sql FROM sqlite_master \
                     WHERE tbl_name = {lit} AND type = 'index' AND sql IS NOT NULL \
                     ORDER BY name"
                ),
            )
            .await?;
            let mut parts = vec![create.trim_end().trim_end_matches(';').to_string()];
            for row in &indexes.rows {
                if let Some(sql) = row.first().and_then(cell_string) {
                    parts.push(sql.trim_end().trim_end_matches(';').to_string());
                }
            }
            Ok(DdlParts::simple(parts.join(";\n")))
        }
        "duckdb" => {
            let schema_name = schema.unwrap_or("main");
            let (s_lit, t_lit) = (
                string_literal(canonical, schema_name),
                string_literal(canonical, table),
            );
            let mut create = None;
            for (source, name_column) in
                [("duckdb_tables()", "table_name"), ("duckdb_views()", "view_name")]
            {
                let result = query_one(
                    driver,
                    params,
                    &format!(
                        "SELECT sql FROM {source} \
                         WHERE schema_name = {s_lit} AND {name_column} = {t_lit}"
                    ),
                )
                .await?;
                create = result
                    .rows
                    .first()
                    .and_then(|r| r.first())
                    .and_then(cell_string)
                    .filter(|s| !s.trim().is_empty());
                if create.is_some() {
                    break;
                }
            }
            let create = create
                .ok_or_else(|| DbError::Query(format!("表 {schema_name}.{table} 不存在")))?;
            let indexes = query_one(
                driver,
                params,
                &format!(
                    "SELECT sql FROM duckdb_indexes() \
                     WHERE schema_name = {s_lit} AND table_name = {t_lit} \
                       AND sql IS NOT NULL ORDER BY index_name"
                ),
            )
            .await
            .unwrap_or_default();
            let mut parts = vec![create.trim_end().trim_end_matches(';').to_string()];
            for row in &indexes.rows {
                if let Some(sql) = row.first().and_then(cell_string) {
                    parts.push(sql.trim_end().trim_end_matches(';').to_string());
                }
            }
            Ok(DdlParts::simple(parts.join(";\n")))
        }
        "postgres" | "sql_server" => {
            let schema_name = schema.unwrap_or(if canonical == "postgres" {
                "public"
            } else {
                "dbo"
            });
            // 视图：取视图定义拼 CREATE VIEW
            let view_sql = if canonical == "postgres" {
                format!(
                    "SELECT definition FROM pg_views WHERE schemaname = {} AND viewname = {}",
                    string_literal(canonical, schema_name),
                    string_literal(canonical, table)
                )
            } else {
                format!(
                    "SELECT VIEW_DEFINITION FROM INFORMATION_SCHEMA.VIEWS \
                     WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {}",
                    string_literal(canonical, schema_name),
                    string_literal(canonical, table)
                )
            };
            if let Ok(view) = query_one(driver, params, &view_sql).await {
                if let Some(definition) = view
                    .rows
                    .first()
                    .and_then(|r| r.first())
                    .and_then(cell_string)
                    .filter(|s| !s.trim().is_empty())
                {
                    let definition = definition.trim().trim_end_matches(';');
                    // SQLServer 的 VIEW_DEFINITION 自带 CREATE VIEW 全文
                    if definition
                        .trim_start()
                        .to_ascii_lowercase()
                        .starts_with("create")
                    {
                        return Ok(DdlParts::simple(definition.to_string()));
                    }
                    return Ok(DdlParts::simple(format!(
                        "CREATE OR REPLACE VIEW {} AS\n{definition}",
                        qualified_name(Some(schema_name), table, style)
                    )));
                }
            }
            let columns_result = query_one(
                driver,
                params,
                &information_schema_columns_sql(canonical, schema_name, table),
            )
            .await?;
            let mut columns = parse_column_defs(canonical, &columns_result);
            if columns.is_empty() {
                return Err(DbError::Query(format!(
                    "表 {schema_name}.{table} 不存在或无列信息"
                )));
            }
            let pk_result = query_one(
                driver,
                params,
                &information_schema_pk_sql(canonical, schema_name, table),
            )
            .await
            .unwrap_or_default();
            let primary_key: Vec<String> = pk_result
                .rows
                .iter()
                .filter_map(|r| r.first().and_then(cell_string))
                .collect();
            // 附带对象：索引/约束跟建表走，外键/触发器 deferred
            let (pre, post, deferred) = if canonical == "postgres" {
                pg_ddl_extras(driver, params, schema_name, table, &columns).await
            } else {
                let notes =
                    sqlserver_column_extras(driver, params, schema_name, table, &mut columns)
                        .await;
                let (mut post, deferred) =
                    sqlserver_ddl_extras(driver, params, schema_name, table).await;
                post.splice(0..0, notes);
                (Vec::new(), post, deferred)
            };
            let create = if canonical == "postgres" {
                build_pg_create_table(Some(schema_name), table, &columns, &primary_key)
            } else {
                build_sqlserver_create_table(Some(schema_name), table, &columns, &primary_key)
            };
            let mut main_parts: Vec<String> = pre;
            main_parts.push(create);
            main_parts.extend(post);
            Ok(DdlParts {
                main: main_parts.join(";\n"),
                deferred,
            })
        }
        "cassandra" => {
            let describe = format!(
                "DESCRIBE TABLE {}",
                qualified_name(schema, table, style)
            );
            if let Ok(result) = query_one(driver, params, &describe).await {
                if let Some(sql) = extract_create_sql(&result) {
                    return Ok(DdlParts::simple(
                        sql.trim_end().trim_end_matches(';').to_string(),
                    ));
                }
            }
            // DESCRIBE 是 cqlsh 命令，原生协议多半报错：system_schema 兜底自拼
            let keyspace = schema.ok_or_else(|| {
                DbError::Query("Cassandra DDL 导出需要 keyspace（schema）".to_string())
            })?;
            let result = query_one(
                driver,
                params,
                &format!(
                    "SELECT column_name, kind, position, type FROM system_schema.columns \
                     WHERE keyspace_name = {} AND table_name = {}",
                    string_literal(canonical, keyspace),
                    string_literal(canonical, table)
                ),
            )
            .await?;
            let columns: Vec<CassandraColumn> = result
                .rows
                .iter()
                .filter_map(|row| {
                    Some(CassandraColumn {
                        name: row.first().and_then(cell_string)?,
                        kind: row.get(1).and_then(cell_string).unwrap_or_default(),
                        position: row.get(2).and_then(cell_i64).unwrap_or(0),
                        data_type: row.get(3).and_then(cell_string).unwrap_or_default(),
                    })
                })
                .collect();
            if columns.is_empty() {
                return Err(DbError::Query(format!(
                    "表 {keyspace}.{table} 不存在或无列信息"
                )));
            }
            Ok(DdlParts::simple(build_cassandra_create_table(
                Some(keyspace),
                table,
                &columns,
            )))
        }
        "mongo" => mongo_ddl(driver, params, schema, table)
            .await
            .map(DdlParts::simple),
        "elasticsearch" => es_ddl(driver, params, table).await.map(DdlParts::simple),
        "redis" => redis_ddl(driver, params, schema, table)
            .await
            .map(DdlParts::simple),
        "tdengine" => td_ddl(driver, params, schema, table)
            .await
            .map(DdlParts::simple),
        _ => unreachable!("ensure_ddl_supported 已过滤"),
    }
}

/// 导出 DDL：`table` 给定时单表，否则经 `metadata_tree` 枚举
/// （`schema` 可作库/schema 过滤）逐表导出。返回导出表数。
///
/// - MySQL/Doris/StarRocks/ClickHouse：`SHOW CREATE TABLE`
/// - SQLite：`sqlite_master.sql`（附索引）；DuckDB：`duckdb_tables().sql`（附索引）
/// - PostgreSQL/SQLServer：information_schema 自拼 + 索引/唯一/检查
///   约束/外键/触发器（PG 含触发器函数与 serial 序列，SQLServer
///   含 IDENTITY/计算列/命名默认约束；视图取视图定义）。外键与
///   触发器统一 deferred 到所有建表之后，整库文件可顺序执行恢复；
///   某段查询失败时以注释行如实标注，不假装完整
/// - Cassandra：`DESCRIBE TABLE`，失败时 system_schema 自拼兜底
/// - Mongo：createCollection（validator/options）+ createIndex 脚本
/// - ES：settings/mappings/aliases 的 PUT 索引脚本
/// - Redis：逐键 TYPE/TTL/值生成的恢复命令脚本（上限 1000 键）
/// - TDengine：SHOW CREATE TABLE，失败时 ins_columns 自拼超级表/表
pub async fn export_ddl<W: Write + Send>(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: Option<&str>,
    writer: &mut W,
) -> Result<u64> {
    ensure_ddl_supported(driver.kind())?;
    let targets: Vec<(Option<String>, String)> = match table.map(str::trim).filter(|t| !t.is_empty())
    {
        Some(table) => vec![(schema.map(str::to_string), table.to_string())],
        None => {
            let tree = driver.metadata_tree(params).await?;
            let tables = collect_tables(&tree, schema, driver.kind());
            if tables.is_empty() {
                if let Some(filter) = schema.map(str::trim).filter(|s| !s.is_empty()) {
                    if !collect_tables(&tree, None, driver.kind()).is_empty() {
                        return Err(DbError::Query(format!(
                            "在 {filter} 下未找到可导出的表"
                        )));
                    }
                }
            }
            tables
        }
    };
    let io_err = |e: std::io::Error| DbError::Other(format!("写入导出文件失败: {e}"));
    writer
        .write_all(format!("-- LmDesk DDL 导出（{}）\n\n", driver.kind()).as_bytes())
        .map_err(io_err)?;
    let mut count: u64 = 0;
    let mut deferred: Vec<String> = Vec::new();
    for (target_schema, target_table) in &targets {
        let ddl = ddl_for_table(driver, params, target_schema.as_deref(), target_table).await?;
        let sql_kind = !matches!(
            canonical_kind(driver.kind()),
            Some("mongo" | "redis" | "elasticsearch")
        );
        if sql_kind {
            writer
                .write_all(ddl.main.trim_end().trim_end_matches(';').as_bytes())
                .and_then(|_| writer.write_all(b";\n\n"))
                .map_err(io_err)?;
        } else {
            writer
                .write_all(ddl.main.trim_end().as_bytes())
                .and_then(|_| writer.write_all(b"\n\n"))
                .map_err(io_err)?;
        }
        deferred.extend(ddl.deferred);
        count += 1;
    }
    if !deferred.is_empty() {
        writer
            .write_all("-- 外键与触发器（所有表建好后统一添加）\n".as_bytes())
            .map_err(io_err)?;
        for stmt in &deferred {
            let stmt = stmt.trim_end().trim_end_matches(';');
            writer
                .write_all(stmt.as_bytes())
                .and_then(|_| writer.write_all(b";\n\n"))
                .map_err(io_err)?;
        }
    }
    Ok(count)
}
