//! 通用巡检层：实时指标、账号列表、索引列表。

use super::*;

// ---------------------------------------------------------------------------
// 通用巡检层（实时指标 / 账号列表 / 索引列表）
//
// ConnectionParams 没有 kind 字段，种类取自 driver.kind()
// （与 lm_core::AssetKind::as_str 对应，如 "mysql" / "sql_server"）。
// 本层只负责按种类拼 SQL 并经 driver.execute 执行，不感知连接细节；
// SQL 构建抽成纯函数（realtime_queries / users_query / indexes_query）便于单测。
// ---------------------------------------------------------------------------

/// 种类字符串归一化：小写、去空白，并认 AssetKind::from_str 的同义别名。
/// 返回规范名；未知种类返回 None。
pub(crate) fn canonical_kind(kind: &str) -> Option<&'static str> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "mysql" | "mariadb" => Some("mysql"),
        "postgres" | "postgresql" | "pgsql" => Some("postgres"),
        "sqlite" | "sqlite3" => Some("sqlite"),
        "duckdb" => Some("duckdb"),
        "sql_server" | "sqlserver" | "mssql" => Some("sql_server"),
        "mongo" | "mongodb" => Some("mongo"),
        "redis" => Some("redis"),
        "clickhouse" => Some("clickhouse"),
        "elasticsearch" | "es" => Some("elasticsearch"),
        "cassandra" => Some("cassandra"),
        "doris" => Some("doris"),
        "starrocks" => Some("starrocks"),
        "tdengine" | "taos" => Some("tdengine"),
        _ => None,
    }
}

/// 错误信息里展示的种类名（空串时给占位，避免信息里出现空白）。
pub(crate) fn display_kind(kind: &str) -> &str {
    let kind = kind.trim();
    if kind.is_empty() {
        "未指定种类"
    } else {
        kind
    }
}

/// 引用一个 SQL 字符串字面量（ANSI 规则：单引号双写），防注入。
/// 这是给拼进 SQL 的值用的；标识符请用 [`quote_ident`]。
pub fn quote_sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// 按方言引用字符串字面量。MySQL 默认反斜杠也是转义符，
/// 值尾部的 `\` 会把收尾引号转义掉，故 MySQL 还需把 `\` 双写；
/// 其余方言（PG/SQLite/DuckDB/SQLServer）反斜杠是普通字符，只双写单引号。
pub(crate) fn sql_literal(canonical: &str, value: &str) -> String {
    if matches!(canonical, "mysql" | "doris" | "starrocks") {
        format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
    } else {
        quote_sql_literal(value)
    }
}

/// Option 过滤条件归一化：None / 空白串都视为「不过滤」。
pub(crate) fn clean_filter(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// 实时指标 SQL 列表（按种类）。
///
/// - MySQL：`SHOW GLOBAL STATUS` 关键项 + `SHOW PROCESSLIST`
/// - Postgres：`pg_stat_activity` + `pg_stat_database`
/// - SQLite：`PRAGMA database_list / integrity_check / page_count /
///   freelist_count / page_size`（page_size 附带给出，便于算库体积）
/// - SQLServer：`sys.dm_exec_sessions` + `sys.dm_exec_requests`
/// - DuckDB：`PRAGMA database_size` + `SHOW TABLES`
/// - Mongo / Redis / 其他：[`DbError::Unsupported`]（Mongo 的 serverStatus
///   由驱动层另行提供，不走 SQL 通用层）
pub fn realtime_queries(kind: &str) -> Result<Vec<&'static str>> {
    match canonical_kind(kind) {
        Some("mysql") => Ok(vec![
            "SHOW GLOBAL STATUS WHERE Variable_name IN ('Uptime', 'Threads_connected', \
             'Threads_running', 'Max_used_connections', 'Connections', 'Aborted_connects', \
             'Aborted_clients', 'Questions', 'Slow_queries', 'Bytes_received', 'Bytes_sent', \
             'Innodb_buffer_pool_pages_total', 'Innodb_buffer_pool_pages_free', \
             'Innodb_rows_read', 'Innodb_rows_inserted', 'Innodb_rows_updated', \
             'Innodb_rows_deleted', 'Table_locks_waited', 'Created_tmp_disk_tables')",
            "SHOW PROCESSLIST",
        ]),
        Some("postgres") => Ok(vec![
            "SELECT pid, usename, datname, state, wait_event_type, wait_event, backend_type, \
             backend_start, xact_start, query_start, state_change, query \
             FROM pg_stat_activity ORDER BY pid",
            "SELECT datname, numbackends, xact_commit, xact_rollback, blks_read, blks_hit, \
             tup_returned, tup_fetched, tup_inserted, tup_updated, tup_deleted, conflicts, \
             deadlocks, temp_files, temp_bytes, stats_reset \
             FROM pg_stat_database ORDER BY datname",
        ]),
        Some("sqlite") => Ok(vec![
            "PRAGMA database_list",
            "PRAGMA integrity_check",
            "PRAGMA page_count",
            "PRAGMA freelist_count",
            "PRAGMA page_size",
        ]),
        Some("sql_server") => Ok(vec![
            "SELECT session_id, login_time, host_name, program_name, login_name, status, \
             cpu_time, memory_usage, total_elapsed_time, last_request_start_time, \
             last_request_end_time FROM sys.dm_exec_sessions WHERE is_user_process = 1 \
             ORDER BY session_id",
            "SELECT r.session_id, r.status, r.command, r.blocking_session_id, r.wait_type, \
             r.wait_time, r.wait_resource, r.cpu_time, r.total_elapsed_time, r.logical_reads, \
             r.reads, r.writes, DB_NAME(r.database_id) AS database_name, t.text AS sql_text \
             FROM sys.dm_exec_requests r \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t ORDER BY r.session_id",
        ]),
        Some("duckdb") => Ok(vec!["PRAGMA database_size", "SHOW TABLES"]),
        Some("clickhouse") => Ok(vec![
            "SELECT metric, value FROM system.metrics ORDER BY metric",
            "SELECT query_id, user, address, elapsed, read_rows, read_bytes, query \
             FROM system.processes ORDER BY elapsed DESC",
        ]),
        Some("elasticsearch") => Ok(vec![
            "GET /_cat/nodes?v",
            "GET /_cluster/health",
            "GET /_cat/indices?v&s=index",
        ]),
        Some("cassandra") => Ok(vec![
            "SELECT cluster_name, data_center, rack, release_version, native_protocol_version FROM system.local",
            "SELECT peer, data_center, rack, release_version FROM system.peers",
        ]),
        Some("doris") | Some("starrocks") => Ok(vec!["SHOW PROCESSLIST", "SHOW BACKENDS"]),
        Some("tdengine") => Ok(vec![
            "SHOW DNODES",
            "SHOW MNODES",
            "SELECT * FROM information_schema.ins_queries",
        ]),
        Some("redis") => Ok(vec!["INFO", "INFO commandstats", "SLOWLOG GET 20"]),
        Some("mongo") => Err(DbError::Unsupported(
            "mongo 不支持通过 SQL 查询实时指标，serverStatus 由驱动层提供".to_string(),
        )),
        Some(other) => Err(DbError::Unsupported(format!(
            "{other} 不支持实时指标查询"
        ))),
        None => Err(DbError::Unsupported(format!(
            "{} 不支持实时指标查询",
            display_kind(kind)
        ))),
    }
}

/// 实时指标：按 `driver.kind()` 选 SQL，一次 `driver.execute` 执行全部语句
/// （同一连接），每条语句对应一个 [`QueryResult`]，顺序与
/// [`realtime_queries`] 一致。不支持的种类直接返回
/// [`DbError::Unsupported`]，不会调用驱动。
pub async fn realtime_info(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
) -> Result<Vec<QueryResult>> {
    let queries = realtime_queries(driver.kind())?;
    driver.execute(params, &queries.join(";\n")).await
}

/// 账号列表 SQL（按种类）。
///
/// - MySQL：`SELECT user, host FROM mysql.user`
/// - Postgres：`SELECT rolname, rolsuper, rolcanlogin FROM pg_roles`
/// - SQLServer：`sys.server_principals` 里的登录名（过滤掉服务器角色等）
/// - SQLite / DuckDB：无账号体系，明确 [`DbError::Unsupported`]
/// - Mongo / Redis / 其他：同样 Unsupported（不走 SQL 通用层）
pub fn users_query(kind: &str) -> Result<&'static str> {
    match canonical_kind(kind) {
        Some("mysql") => Ok("SELECT user, host FROM mysql.user ORDER BY user, host"),
        Some("postgres") => Ok(
            "SELECT rolname, rolsuper, rolcanlogin FROM pg_roles ORDER BY rolname",
        ),
        Some("sql_server") => Ok(
            "SELECT name, type_desc, is_disabled, create_date, modify_date, \
             default_database_name, default_language_name FROM sys.server_principals \
             WHERE type IN ('S', 'U', 'G', 'E', 'X') ORDER BY name",
        ),
        Some("clickhouse") => Ok("SELECT name, storage, auth_type FROM system.users ORDER BY name"),
        Some("cassandra") => Ok("SELECT role, is_superuser, can_login FROM system_auth.roles"),
        Some("doris") | Some("starrocks") => Ok("SHOW USERS"),
        Some("tdengine") => Ok("SHOW USERS"),
        // ES 账号走 _security API，经驱动 REST 控制台执行
        Some("elasticsearch") => Ok("GET /_security/user"),
        // SQLite/DuckDB 无服务端账号：应用层账号档案（连接配置
        // extra.config.accounts），list_users 特判返回档案，
        // 执行时由驱动按档案强制表级读写权限（见 account_profiles）。
        Some("sqlite") | Some("duckdb") => Ok(""),
        Some("redis") => Ok("ACL USERS"),
        Some(other) => Err(DbError::Unsupported(format!(
            "{other} 不支持通过 SQL 查询账号列表"
        ))),
        None => Err(DbError::Unsupported(format!(
            "{} 不支持账号列表",
            display_kind(kind)
        ))),
    }
}

/// 账号列表：经 `driver.execute` 执行 [`users_query`]，
/// 返回单元素结果集。不支持的种类不调用驱动。
pub async fn list_users(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
) -> Result<Vec<QueryResult>> {
    if matches!(canonical_kind(driver.kind()), Some("sqlite" | "duckdb")) {
        // 应用层账号档案：无档案时给出当前连接身份一行（管理员），
        // 档案在连接配置中增删改，权限在执行层强制。
        let profiles = account_profiles(params);
        let rows = if profiles.is_empty() {
            vec![vec![
                serde_json::json!("(当前连接)"),
                serde_json::json!("admin"),
                serde_json::json!("未配置账号档案，默认管理员；可在连接配置 accounts 中添加只读/读写档案"),
            ]]
        } else {
            profiles
                .iter()
                .map(|a| {
                    vec![
                        serde_json::json!(a.name),
                        serde_json::json!(a.role),
                        serde_json::json!(a.tables.len()),
                    ]
                })
                .collect()
        };
        return Ok(vec![QueryResult::new(
            vec!["账号".into(), "角色".into(), "表级权限条数".into()],
            rows,
        )]);
    }
    let sql = users_query(driver.kind())?;
    driver.execute(params, sql).await
}

/// 应用层账号档案（SQLite/DuckDB，审计第 13 条）：存连接配置
/// `extra.config.accounts = [{name, role, tables:{表: read|write|none}}]`，
/// 当前账号 `extra.config.current_account`。role: admin/readwrite/readonly。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AccountProfile {
    pub name: String,
    #[serde(default = "default_admin_role")]
    pub role: String,
    #[serde(default)]
    pub tables: std::collections::HashMap<String, String>,
}

fn default_admin_role() -> String {
    "admin".to_string()
}

pub fn account_profiles(params: &ConnectionParams) -> Vec<AccountProfile> {
    params
        .extra
        .get("config")
        .and_then(|c| c.get("accounts"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// 当前账号档案（未配置/未指定返回 None = 管理员全权限）。
pub fn current_account(params: &ConnectionParams) -> Option<AccountProfile> {
    let name = params
        .extra
        .get("config")
        .and_then(|c| c.get("current_account"))
        .and_then(|v| v.as_str())?;
    account_profiles(params)
        .into_iter()
        .find(|a| a.name == name)
}

/// 按账号档案强制权限：readonly 拦截全部写语句；表级 none/read
/// 拦截对该表的写。语句涉及表名用词元匹配（保守拦截，宁可误拦
/// 也不放行；管理员与未配置档案不拦截）。
pub fn ensure_account_permission(params: &ConnectionParams, sql: &str) -> Result<()> {
    let Some(account) = current_account(params) else {
        return Ok(());
    };
    let role = account.role.to_ascii_lowercase();
    if role == "admin" {
        return Ok(());
    }
    for stmt in split_sql_statements(sql) {
        if !is_write_statement(&stmt) {
            continue;
        }
        if role == "readonly" {
            return Err(DbError::Query(format!(
                "账号 {} 为只读档案，已拦截写语句",
                account.name
            )));
        }
        let words: Vec<String> = stmt
            .to_ascii_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        for (table, perm) in &account.tables {
            if perm.eq_ignore_ascii_case("write") {
                continue;
            }
            if words.iter().any(|w| w == &table.to_ascii_lowercase()) {
                return Err(DbError::Query(format!(
                    "账号 {} 对表 {table} 权限为 {perm}，已拦截写语句",
                    account.name
                )));
            }
        }
    }
    Ok(())
}

/// 索引列表 SQL（按种类），`schema` / `table` 为可选过滤
/// （None 或空白串表示不过滤；值经字符串字面量转义防注入）。
///
/// - MySQL：`information_schema.STATISTICS`（schema 即库名）
/// - Postgres：`pg_indexes`（未指定 schema 时排除 pg_catalog /
///   information_schema 系统索引）
/// - SQLite：`sqlite_master WHERE type = 'index'`（schema 为附加库名，
///   给出时拼 `"<schema>".sqlite_master`，标识符做引用转义）
/// - SQLServer：`sys.indexes` join `sys.tables` / `sys.schemas`
///   （堆的无名索引已排除）
/// - DuckDB：`duckdb_indexes()`（未指定 schema 时排除系统 schema）
/// - Mongo / Redis / 其他：[`DbError::Unsupported`]
pub fn indexes_query(kind: &str, schema: Option<&str>, table: Option<&str>) -> Result<String> {
    let schema = clean_filter(schema);
    let table = clean_filter(table);
    match canonical_kind(kind) {
        Some(canonical @ ("mysql" | "doris" | "starrocks")) => {
            let mut conditions = Vec::new();
            if let Some(schema) = schema {
                conditions.push(format!("TABLE_SCHEMA = {}", sql_literal(canonical, schema)));
            }
            if let Some(table) = table {
                conditions.push(format!("TABLE_NAME = {}", sql_literal(canonical, table)));
            }
            let where_clause = if conditions.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", conditions.join(" AND "))
            };
            Ok(format!(
                "SELECT TABLE_SCHEMA AS schema_name, TABLE_NAME AS table_name, \
                 INDEX_NAME AS index_name, NON_UNIQUE AS non_unique, \
                 SEQ_IN_INDEX AS seq_in_index, COLUMN_NAME AS column_name, \
                 INDEX_TYPE AS index_type, CARDINALITY AS cardinality \
                 FROM information_schema.STATISTICS{where_clause} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX"
            ))
        }
        Some(canonical @ "postgres") => {
            let mut conditions = Vec::new();
            match schema {
                Some(schema) => {
                    conditions.push(format!("schemaname = {}", sql_literal(canonical, schema)))
                }
                None => conditions
                    .push("schemaname NOT IN ('pg_catalog', 'information_schema')".to_string()),
            }
            if let Some(table) = table {
                conditions.push(format!("tablename = {}", sql_literal(canonical, table)));
            }
            Ok(format!(
                "SELECT schemaname AS schema_name, tablename AS table_name, \
                 indexname AS index_name, indexdef AS index_def FROM pg_indexes \
                 WHERE {} ORDER BY schemaname, tablename, indexname",
                conditions.join(" AND ")
            ))
        }
        Some(canonical @ "sqlite") => {
            let source = match schema {
                Some(schema) => format!("{}.sqlite_master", quote_ansi_ident(schema)),
                None => "sqlite_master".to_string(),
            };
            let mut sql = format!(
                "SELECT name AS index_name, tbl_name AS table_name, sql AS index_sql \
                 FROM {source} WHERE type = 'index'"
            );
            if let Some(table) = table {
                sql.push_str(&format!(" AND tbl_name = {}", sql_literal(canonical, table)));
            }
            sql.push_str(" ORDER BY tbl_name, name");
            Ok(sql)
        }
        Some(canonical @ "sql_server") => {
            let mut conditions = vec!["i.name IS NOT NULL".to_string()];
            if let Some(schema) = schema {
                conditions.push(format!("s.name = {}", sql_literal(canonical, schema)));
            }
            if let Some(table) = table {
                conditions.push(format!("t.name = {}", sql_literal(canonical, table)));
            }
            Ok(format!(
                "SELECT s.name AS schema_name, t.name AS table_name, i.name AS index_name, \
                 i.type_desc AS index_type, i.is_unique, i.is_primary_key, i.is_disabled \
                 FROM sys.indexes i \
                 INNER JOIN sys.tables t ON t.object_id = i.object_id \
                 INNER JOIN sys.schemas s ON s.schema_id = t.schema_id \
                 WHERE {} ORDER BY s.name, t.name, i.name",
                conditions.join(" AND ")
            ))
        }
        Some(canonical @ "duckdb") => {
            let mut conditions = Vec::new();
            match schema {
                Some(schema) => {
                    conditions.push(format!("schema_name = {}", sql_literal(canonical, schema)))
                }
                None => conditions
                    .push("schema_name NOT IN ('information_schema', 'pg_catalog')".to_string()),
            }
            if let Some(table) = table {
                conditions.push(format!("table_name = {}", sql_literal(canonical, table)));
            }
            Ok(format!(
                "SELECT database_name, schema_name, table_name, index_name, is_unique, \
                 is_primary, expressions, sql AS index_sql FROM duckdb_indexes() \
                 WHERE {} ORDER BY schema_name, table_name, index_name",
                conditions.join(" AND ")
            ))
        }
        Some(canonical @ "clickhouse") => {
            let mut conditions = Vec::new();
            if let Some(schema) = schema {
                conditions.push(format!("database = {}", sql_literal(canonical, schema)));
            }
            if let Some(table) = table {
                conditions.push(format!("table = {}", sql_literal(canonical, table)));
            }
            let where_clause = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
            Ok(format!("SELECT database AS schema_name, table AS table_name, name AS index_name, type AS index_type, expr AS index_expr FROM system.data_skipping_indices{where_clause} ORDER BY database, table, name"))
        }
        Some(canonical @ "cassandra") => {
            let mut conditions = Vec::new();
            if let Some(schema) = schema {
                conditions.push(format!("keyspace_name = {}", sql_literal(canonical, schema)));
            }
            if let Some(table) = table {
                conditions.push(format!("table_name = {}", sql_literal(canonical, table)));
            }
            let where_clause = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
            Ok(format!("SELECT keyspace_name AS schema_name, table_name, index_name, kind AS index_type, options FROM system_schema.indexes{where_clause}"))
        }
        Some(canonical @ "tdengine") => {
            // TDengine 索引面：超级表 tag 列（tag 索引）+ 子表归属
            let mut conditions = vec!["col_type = 'TAG'".to_string()];
            if let Some(schema) = schema {
                conditions.push(format!("db_name = {}", sql_literal(canonical, schema)));
            }
            if let Some(table) = table {
                conditions.push(format!(
                    "table_name = {}",
                    sql_literal(canonical, table)
                ));
            }
            Ok(format!(
                "SELECT db_name AS schema_name, table_name, col_name AS index_name, \
                 col_type AS index_type FROM information_schema.ins_columns \
                 WHERE {} ORDER BY db_name, table_name, col_name",
                conditions.join(" AND ")
            ))
        }
        // ES 索引管理走 REST：列表/别名/设置经驱动 REST 控制台
        Some("elasticsearch") => Ok(match table {
            Some(index) => format!("GET /{index}"),
            None => "GET /_cat/indices?v&s=index".to_string(),
        }),
        Some("redis") => Ok("INFO keyspace".to_string()),
        Some(other) => Err(DbError::Unsupported(format!(
            "{other} 不支持通过 SQL 查询索引列表"
        ))),
        None => Err(DbError::Unsupported(format!(
            "{} 不支持索引列表",
            display_kind(kind)
        ))),
    }
}

/// 索引列表：经 `driver.execute` 执行 [`indexes_query`]，
/// 返回单元素结果集。不支持的种类不调用驱动。
///
/// MySQL 的 schema 即库名：`schema` 未给出时回退到
/// `params.database`（其余种类的 database 是库名/文件路径，
/// 不是 schema，不做回退）。
pub async fn list_indexes(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: Option<&str>,
) -> Result<Vec<QueryResult>> {
    let effective_schema = match clean_filter(schema) {
        Some(schema) => Some(schema),
        None if matches!(canonical_kind(driver.kind()), Some("mysql" | "doris" | "starrocks")) => {
            clean_filter(params.database.as_deref())
        }
        None => None,
    };
    let sql = indexes_query(driver.kind(), effective_schema, table)?;
    driver.execute(params, &sql).await
}
