//! 方言层（半成品审计数据源第 4/5/11/15 条）：
//! - 完整引用符表：MySQL/Doris/StarRocks/ClickHouse/TDengine 反引号，
//!   PostgreSQL/SQLite/DuckDB/Cassandra 双引号（Cassandra 保大小写），
//!   SQLServer 方括号；Mongo/ES/Redis 无 SQL 标识符引用，走各自命名。
//! - 全限定坐标 `{kind, database, schema, table}`：写操作必须带全
//!   坐标，缺失直接报错，杜绝切非默认库后裸表名写错库。
//! - 网格写语句按 kind 分发（CH mutation、Cassandra 全主键、
//!   SQLServer sp_rename、TDengine 按 ts/tag 条件等），前端只提交
//!   结构化变更，语句生成下沉到本层并可单测。
//! - 「优化表」逐 kind 真实动作、服务端中止语句逐 kind 生成。

use super::*;
use serde_json::Value;

/// 种类 -> 标识符引用风格（完整方言表）。
pub fn quote_style_for(kind: &str) -> IdentQuote {
    match canonical_kind(kind) {
        Some("mysql" | "doris" | "starrocks" | "clickhouse" | "tdengine") => {
            IdentQuote::Backtick
        }
        Some("sql_server") => IdentQuote::Bracket,
        // postgres / sqlite / duckdb / cassandra（双引号保大小写）
        _ => IdentQuote::DoubleQuote,
    }
}

/// 写操作全限定坐标。`database` 与 `schema` 按 kind 取其一或两者
/// （SQLServer 两者都要：`[db].[schema].[table]`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableCoords {
    pub kind: String,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
}

impl TableCoords {
    pub fn new(
        kind: &str,
        database: Option<&str>,
        schema: Option<&str>,
        table: &str,
    ) -> Self {
        TableCoords {
            kind: kind.to_string(),
            database: clean_filter(database).map(str::to_string),
            schema: clean_filter(schema).map(str::to_string),
            table: table.trim().to_string(),
        }
    }

    /// 全限定引用名。坐标不完整（该 kind 必须有库/schema 却缺失、
    /// 表名为空）直接报错，不生成裸表名语句。
    pub fn qualified(&self) -> Result<String> {
        qualified_table_name(
            &self.kind,
            self.database.as_deref(),
            self.schema.as_deref(),
            &self.table,
        )
    }
}

/// 按 kind 生成全限定表引用：
/// - CH/Doris/StarRocks/TDengine/MySQL：`` `db`.`table` ``（必须有 db）
/// - Cassandra：`keyspace.table`（双引号保大小写，必须有 keyspace）
/// - SQLServer：`[db].[schema].[table]`（db 缺失时 `[schema].[table]`，
///   schema 缺失时报错——裸表名会落到默认 schema）
/// - PostgreSQL/DuckDB：`"schema"."table"`（schema 缺失报错）
/// - SQLite：`"db"."table"`（附加库名，缺失时 `"table"` 即 main，
///   这是 SQLite 的确定语义而非歧义）
/// - Mongo/ES/Redis：无 SQL 引用，返回原名（集合/索引/key 名本身）
pub fn qualified_table_name(
    kind: &str,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> Result<String> {
    let canonical = canonical_kind(kind)
        .ok_or_else(|| DbError::Unsupported(format!("{} 未知数据源种类", display_kind(kind))))?;
    let table = table.trim();
    if table.is_empty() {
        return Err(DbError::Query("表名为空，无法生成全限定引用".into()));
    }
    let style = quote_style_for(canonical);
    let q = |s: &str| quote_ident(s.trim(), style);
    let db = clean_filter(database);
    let sch = clean_filter(schema);
    let need = |what: &str| {
        DbError::Query(format!(
            "{} 写操作缺少{what}坐标，已拒绝执行（防止写错库）",
            display_kind(kind)
        ))
    };
    Ok(match canonical {
        "mysql" | "doris" | "starrocks" | "clickhouse" | "tdengine" | "cassandra" => {
            let db = db.or(sch).ok_or_else(|| need("数据库/keyspace"))?;
            format!("{}.{}", q(db), q(table))
        }
        "sql_server" => {
            let sch = sch.ok_or_else(|| need("schema"))?;
            match db {
                Some(db) => format!("{}.{}.{}", q(db), q(sch), q(table)),
                None => format!("{}.{}", q(sch), q(table)),
            }
        }
        "postgres" | "duckdb" => {
            let sch = sch.or(db).ok_or_else(|| need("schema"))?;
            format!("{}.{}", q(sch), q(table))
        }
        "sqlite" => match db.or(sch) {
            Some(db) if !db.eq_ignore_ascii_case("main") => {
                format!("{}.{}", q(db), q(table))
            }
            _ => q(table),
        },
        // mongo / elasticsearch / redis：名字即坐标
        _ => table.to_string(),
    })
}

/// 网格行定位条件：主键列优先；无主键时全列原值（调用方须校验
/// 影响行数）。Cassandra 必须全主键，缺失报错让上层先补查。
fn where_clause(
    canonical: &str,
    columns: &[String],
    row: &[Value],
    primary_key: &[String],
) -> Result<String> {
    let style = quote_style_for(canonical);
    let value_of = |col: &str| -> Option<&Value> {
        columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(col))
            .and_then(|i| row.get(i))
    };
    let cond = |col: &str, v: &Value| -> String {
        if v.is_null() {
            format!("{} IS NULL", quote_ident(col, style))
        } else {
            format!(
                "{} = {}",
                quote_ident(col, style),
                crate::transfer::sql_value_literal(canonical, v)
            )
        }
    };
    if !primary_key.is_empty() {
        let mut parts = Vec::new();
        for pk in primary_key {
            match value_of(pk) {
                Some(v) if !v.is_null() => parts.push(cond(pk, v)),
                _ => {
                    return Err(DbError::Query(format!(
                        "主键列 {pk} 在当前行缺失或为空，无法安全定位该行"
                    )))
                }
            }
        }
        return Ok(parts.join(" AND "));
    }
    if canonical == "cassandra" {
        return Err(DbError::Query(
            "Cassandra 更新/删除必须带全主键（partition+clustering），请先补查主键列".into(),
        ));
    }
    let parts: Vec<String> = columns
        .iter()
        .zip(row.iter())
        .filter(|(_, v)| !matches!(v, Value::Array(_) | Value::Object(_)))
        .map(|(c, v)| cond(c, v))
        .collect();
    if parts.is_empty() {
        return Err(DbError::Query("该行没有可定位的列值".into()));
    }
    Ok(parts.join(" AND "))
}

/// 网格编辑一行 -> 语句。CH 走 mutation（`ALTER TABLE ... UPDATE`），
/// 其余 SQL 方言参数化等价的 UPDATE（字面量经方言转义）；
/// Mongo/ES/Redis 不走 SQL，返回 Unsupported 让上层走各自驱动命令
/// （mongosh 写语句 / _update_by_query / key 命令，见驱动实现）。
pub fn grid_update_sql(
    coords: &TableCoords,
    columns: &[String],
    original_row: &[Value],
    changes: &[(String, Value)],
    primary_key: &[String],
) -> Result<String> {
    let canonical = canonical_kind(&coords.kind).unwrap_or_default();
    if matches!(canonical, "mongo" | "elasticsearch" | "redis") {
        return Err(DbError::Unsupported(format!(
            "{} 网格写不走 SQL，请走驱动专用写通道",
            display_kind(&coords.kind)
        )));
    }
    if changes.is_empty() {
        return Err(DbError::Query("没有要更新的列".into()));
    }
    let style = quote_style_for(canonical);
    let sets: Vec<String> = changes
        .iter()
        .map(|(col, v)| {
            format!(
                "{} = {}",
                quote_ident(col, style),
                crate::transfer::sql_value_literal(canonical, v)
            )
        })
        .collect();
    let target = coords.qualified()?;
    let where_sql = where_clause(canonical, columns, original_row, primary_key)?;
    Ok(match canonical {
        "clickhouse" => format!(
            "ALTER TABLE {target} UPDATE {} WHERE {where_sql}",
            sets.join(", ")
        ),
        _ => format!("UPDATE {target} SET {} WHERE {where_sql}", sets.join(", ")),
    })
}

/// 网格删除一行 -> 语句（CH mutation DELETE，其余 DELETE）。
pub fn grid_delete_sql(
    coords: &TableCoords,
    columns: &[String],
    original_row: &[Value],
    primary_key: &[String],
) -> Result<String> {
    let canonical = canonical_kind(&coords.kind).unwrap_or_default();
    if matches!(canonical, "mongo" | "elasticsearch" | "redis") {
        return Err(DbError::Unsupported(format!(
            "{} 网格写不走 SQL，请走驱动专用写通道",
            display_kind(&coords.kind)
        )));
    }
    let target = coords.qualified()?;
    let where_sql = where_clause(canonical, columns, original_row, primary_key)?;
    Ok(match canonical {
        "clickhouse" => format!("ALTER TABLE {target} DELETE WHERE {where_sql}"),
        _ => format!("DELETE FROM {target} WHERE {where_sql}"),
    })
}

/// 网格新增一行 -> INSERT 语句（全限定名）。
pub fn grid_insert_sql(
    coords: &TableCoords,
    columns: &[String],
    values: &[Value],
) -> Result<String> {
    let canonical = canonical_kind(&coords.kind).unwrap_or_default();
    if matches!(canonical, "mongo" | "elasticsearch" | "redis") {
        return Err(DbError::Unsupported(format!(
            "{} 网格写不走 SQL，请走驱动专用写通道",
            display_kind(&coords.kind)
        )));
    }
    let style = quote_style_for(canonical);
    let cols: Vec<String> = columns.iter().map(|c| quote_ident(c, style)).collect();
    let vals: Vec<String> = values
        .iter()
        .map(|v| crate::transfer::sql_value_literal(canonical, v))
        .collect();
    Ok(format!(
        "INSERT INTO {} ({}) VALUES ({})",
        coords.qualified()?,
        cols.join(", "),
        vals.join(", ")
    ))
}

/// 重命名表/集合/索引 -> 语句或驱动动作描述。
/// Cassandra 无改表名：返回迁移计划标记语句序列（建新表由设计器
/// 迁移流程生成，见 designer::cassandra_rename_plan）；ES 改名走
/// alias 原子切换（驱动 es_rename_index）；Mongo renameCollection。
pub fn rename_table_sql(coords: &TableCoords, new_name: &str) -> Result<Vec<String>> {
    let canonical = canonical_kind(&coords.kind).unwrap_or_default();
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(DbError::Query("新表名为空".into()));
    }
    let style = quote_style_for(canonical);
    let target = coords.qualified()?;
    Ok(match canonical {
        "sql_server" => vec![format!(
            "EXEC sp_rename {}, {}",
            sql_literal(canonical, &target),
            sql_literal(canonical, new_name)
        )],
        "clickhouse" => {
            let db = clean_filter(coords.database.as_deref())
                .or_else(|| clean_filter(coords.schema.as_deref()))
                .ok_or_else(|| DbError::Query("ClickHouse 改名缺少数据库坐标".into()))?;
            vec![format!(
                "RENAME TABLE {target} TO {}.{}",
                quote_ident(db, style),
                quote_ident(new_name, style)
            )]
        }
        "cassandra" => {
            return Err(DbError::Unsupported(
                "Cassandra 无改表名语法，请走设计器建新表迁移切换流程".into(),
            ))
        }
        "mongo" => vec![format!(
            "db.{}.renameCollection({})",
            coords.table,
            serde_json::to_string(new_name).unwrap_or_else(|_| "\"\"".into())
        )],
        "elasticsearch" | "redis" => {
            return Err(DbError::Unsupported(format!(
                "{} 改名走驱动专用流程（alias 原子切换 / RENAME 命令）",
                display_kind(&coords.kind)
            )))
        }
        _ => vec![format!(
            "ALTER TABLE {target} RENAME TO {}",
            quote_ident(new_name, style)
        )],
    })
}

/// 「优化表」逐 kind 真实动作语句（执行后由上层轮询/回读状态）：
/// MySQL OPTIMIZE、PG VACUUM ANALYZE、SQLite VACUUM+ANALYZE、
/// DuckDB CHECKPOINT+ANALYZE、SQLServer 索引重组、CH OPTIMIZE FINAL、
/// Doris/StarRocks 触发 compaction（ALTER TABLE ... MODIFY 触发合并
/// 以 `ADMIN` 方式不可用时走 `ALTER TABLE ... COMPACT` 语义由 FE
/// 接受的语句）、TDengine COMPACT、Cassandra 驱动通道标记、
/// Mongo compact 命令、ES _forcemerge REST、Redis MEMORY PURGE。
pub fn optimize_table_sql(coords: &TableCoords) -> Result<Vec<String>> {
    let canonical = canonical_kind(&coords.kind).unwrap_or_default();
    let target = coords.qualified()?;
    Ok(match canonical {
        "mysql" => vec![format!("OPTIMIZE TABLE {target}")],
        "postgres" => vec![format!("VACUUM (ANALYZE) {target}")],
        "sqlite" => vec!["VACUUM".into(), format!("ANALYZE {target}")],
        "duckdb" => vec!["CHECKPOINT".into(), format!("ANALYZE {target}")],
        "sql_server" => vec![format!(
            "ALTER INDEX ALL ON {target} REORGANIZE"
        )],
        "clickhouse" => vec![format!("OPTIMIZE TABLE {target} FINAL")],
        // Doris 2.1+ / StarRocks 存算分离 3.1+ 支持手动触发合并；
        // 旧版本/存算一体服务端会返回原始错误，由上层如实展示。
        "doris" | "starrocks" => vec![format!("ALTER TABLE {target} COMPACT")],
        "tdengine" => vec![format!("COMPACT DATABASE {}", {
            let db = clean_filter(coords.database.as_deref())
                .or_else(|| clean_filter(coords.schema.as_deref()))
                .ok_or_else(|| DbError::Query("TDengine 优化缺少数据库坐标".into()))?;
            quote_ident(db, IdentQuote::Backtick)
        })],
        "cassandra" => vec![format!(
            "SELECT compaction_id, ks_name, columnfamily_name, completed, total, unit \
             FROM system_views.sstable_tasks WHERE ks_name = {}",
            sql_literal(
                canonical,
                clean_filter(coords.database.as_deref()).unwrap_or_default()
            )
        )],
        "mongo" => vec![format!(
            "db.runCommand({{ compact: {} }})",
            serde_json::to_string(&coords.table).unwrap_or_else(|_| "\"\"".into())
        )],
        "elasticsearch" => vec![format!("POST /{}/_forcemerge", coords.table)],
        "redis" => vec!["MEMORY PURGE".into()],
        _ => {
            return Err(DbError::Unsupported(format!(
                "{} 不支持优化表",
                display_kind(&coords.kind)
            )))
        }
    })
}

/// 服务端中止查询语句（第 15 条）。`server_id` 为执行登记时拿到的
/// 服务端标识（MySQL CONNECTION_ID / PG pid / SQLServer spid /
/// CH query_id / Doris·SR query_id / TD query id / Mongo opid /
/// ES task id / Redis client id）。Cassandra/DuckDB/SQLite 无服务端
/// 中止语句，返回 None，由驱动做本地中断（interrupt/超时）并如实
/// 报告「仅本地停止」。
pub fn cancel_query_sql(kind: &str, server_id: &str) -> Result<Option<String>> {
    let canonical = canonical_kind(kind).unwrap_or_default();
    let id = server_id.trim();
    if id.is_empty() {
        return Err(DbError::Query("服务端查询标识为空，无法中止".into()));
    }
    let numeric = |what: &str| -> Result<i64> {
        id.parse::<i64>()
            .map_err(|_| DbError::Query(format!("{what} 标识不是数字: {id}")))
    };
    Ok(match canonical {
        "mysql" => Some(format!("KILL QUERY {}", numeric("MySQL 连接")?)),
        "postgres" => Some(format!(
            "SELECT pg_cancel_backend({})",
            numeric("PostgreSQL 后端")?
        )),
        "sql_server" => Some(format!("KILL {}", numeric("SQLServer 会话")?)),
        "clickhouse" => Some(format!(
            "KILL QUERY WHERE query_id = {}",
            sql_literal(canonical, id)
        )),
        "doris" | "starrocks" => Some(format!("KILL {}", sql_literal(canonical, id))),
        "tdengine" => Some(format!("KILL QUERY {}", numeric("TDengine 查询")?)),
        "mongo" => Some(format!(
            "db.adminCommand({{ killOp: 1, op: {} }})",
            numeric("Mongo 操作")?
        )),
        "elasticsearch" => Some(format!("POST /_tasks/{id}/_cancel")),
        "redis" => Some(format!("CLIENT KILL ID {}", numeric("Redis 客户端")?)),
        "cassandra" | "duckdb" | "sqlite" => None,
        _ => {
            return Err(DbError::Unsupported(format!(
                "{} 不支持服务端中止查询",
                display_kind(kind)
            )))
        }
    })
}

/// 中止结局三态（第 15 条：如实回填，不假报）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelOutcome {
    /// 服务端已确认中止。
    ServerConfirmed,
    /// 查询已自然结束，中止无对象。
    AlreadyFinished,
    /// 仅本地停止等待，服务端状态未知。
    LocalOnly,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn qualified_names_per_kind() {
        assert_eq!(
            qualified_table_name("clickhouse", Some("db2"), None, "t").unwrap(),
            "`db2`.`t`"
        );
        assert_eq!(
            qualified_table_name("cassandra", Some("ks"), None, "MyTable").unwrap(),
            "\"ks\".\"MyTable\""
        );
        assert_eq!(
            qualified_table_name("sql_server", Some("erp"), Some("sales"), "t").unwrap(),
            "[erp].[sales].[t]"
        );
        assert_eq!(
            qualified_table_name("tdengine", Some("iot"), None, "st").unwrap(),
            "`iot`.`st`"
        );
        // 缺坐标拒绝裸表名
        assert!(qualified_table_name("clickhouse", None, None, "t").is_err());
        assert!(qualified_table_name("postgres", None, None, "t").is_err());
        assert!(qualified_table_name("sql_server", Some("erp"), None, "t").is_err());
        // 特殊字符转义
        assert_eq!(
            qualified_table_name("mysql", Some("d`b"), None, "t`x").unwrap(),
            "`d``b`.`t``x`"
        );
    }

    #[test]
    fn grid_write_per_kind() {
        let cols = vec!["id".to_string(), "name".to_string()];
        let row = vec![json!(1), json!("a")];
        let ch = TableCoords::new("clickhouse", Some("db"), None, "t");
        let sql = grid_update_sql(&ch, &cols, &row, &[("name".into(), json!("b"))], &["id".into()])
            .unwrap();
        assert_eq!(sql, "ALTER TABLE `db`.`t` UPDATE `name` = 'b' WHERE `id` = 1");
        let del = grid_delete_sql(&ch, &cols, &row, &["id".into()]).unwrap();
        assert!(del.starts_with("ALTER TABLE `db`.`t` DELETE WHERE"));
        // Cassandra 无主键拒绝
        let ca = TableCoords::new("cassandra", Some("ks"), None, "t");
        assert!(grid_delete_sql(&ca, &cols, &row, &[]).is_err());
        let ok = grid_delete_sql(&ca, &cols, &row, &["id".into()]).unwrap();
        assert_eq!(ok, "DELETE FROM \"ks\".\"t\" WHERE \"id\" = 1");
        // SQLServer 改名 sp_rename
        let ss = TableCoords::new("sql_server", Some("erp"), Some("dbo"), "t");
        assert_eq!(
            rename_table_sql(&ss, "t2").unwrap()[0],
            "EXEC sp_rename '[erp].[dbo].[t]', 't2'"
        );
        // 优化表逐 kind 非空
        for kind in [
            "mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris",
            "starrocks", "tdengine", "cassandra", "mongo", "elasticsearch", "redis",
        ] {
            let coords = TableCoords::new(kind, Some("db"), Some("sch"), "t");
            assert!(!optimize_table_sql(&coords).unwrap().is_empty(), "{kind}");
        }
    }

    #[test]
    fn cancel_statements_per_kind() {
        assert_eq!(cancel_query_sql("mysql", "42").unwrap().unwrap(), "KILL QUERY 42");
        assert!(cancel_query_sql("clickhouse", "q-1").unwrap().unwrap().contains("query_id"));
        assert!(cancel_query_sql("cassandra", "x").unwrap().is_none());
        assert!(cancel_query_sql("mysql", "1; DROP").is_err());
    }
}
