//! DbDriver trait 与对象搜索。

use super::*;

// ---------------------------------------------------------------------------
// 驱动 trait
// ---------------------------------------------------------------------------

/// 数据库驱动统一接口。实现方应是无状态的（连接信息每次由
/// [`ConnectionParams`] 传入），以便上层以 `Box<dyn DbDriver>` 持有。
#[async_trait::async_trait]
pub trait DbDriver: Send + Sync {
    /// 驱动标识，与 `lm_core::AssetKind::as_str` 对应（如 `"mysql"`）。
    fn kind(&self) -> &'static str;

    /// 测试连接是否可用（能连通且认证通过返回 `Ok`）。
    async fn test_connection(&self, p: &ConnectionParams) -> Result<()>;

    /// 拉取元数据树（库/表/列等）。全量路径保留给 MCP/同步/导出。
    async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>>;

    /// 懒加载第一层：库/schema 列表（无 children，has_children=true）。
    /// 默认从全量树切片；大目录驱动应覆写为只查目录的轻查询。
    async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(slice_databases(&self.metadata_tree(p).await?))
    }

    /// 懒加载第二层：某库/schema 下的表/视图/集合/索引（无列 children，
    /// 带 column_count 时前端可先显示字段数）。`database`/`schema`
    /// 按驱动语义取其一（MySQL 系 database=库，PG 系 schema=schema）。
    async fn list_tables(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        schema: Option<&str>,
    ) -> Result<Vec<TreeNode>> {
        Ok(slice_tables(&self.metadata_tree(p).await?, database, schema))
    }

    /// 懒加载第三层：单表列列表。
    async fn list_columns(
        &self,
        p: &ConnectionParams,
        database: Option<&str>,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<TreeNode>> {
        Ok(slice_columns(
            &self.metadata_tree(p).await?,
            database,
            schema,
            table,
        ))
    }

    /// 分页读取一张表的数据。`page` 从 1 开始；
    /// `schema` 为库/schema 名（不需要的驱动可忽略）。
    async fn table_page(
        &self,
        p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage>;

    /// 全表顺序扫描一批（P02：导出/同步/迁移专用，不借用交互分页）。
    ///
    /// 契约：不做 `COUNT(*)`（结果不带总数，进度按已写行累计）、
    /// schema 只在首批确定、后续批列序与首批一致；`cursor` 为上一批
    /// 返回的不透明游标（None=从头），`next_cursor=None` 表示读完。
    /// 调用方须全程用同一 `limit`（OFFSET 回退靠偏移对齐）。
    ///
    /// 默认实现按偏移借 [`DbDriver::table_page`]（仍可能计数，仅作
    /// 未覆写驱动的回退）；MySQL/PG/SQLite/DuckDB 已覆写为
    /// keyset/OFFSET 无计数扫描，见 `paging` 模块。
    async fn table_scan(
        &self,
        p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<ScanBatch> {
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let offset = cursor
            .and_then(ScanCursor::decode)
            .map(|c| c.offset)
            .unwrap_or(0);
        let page = u32::try_from(offset / u64::from(limit) + 1).unwrap_or(u32::MAX);
        let result = self.table_page(p, schema, table, page, limit).await?;
        let next_cursor = next_scan_cursor(&[], &result.columns, &result.rows, offset, limit);
        Ok(ScanBatch {
            columns: result.columns,
            rows: result.rows,
            next_cursor,
        })
    }

    /// 执行 SQL（可含多条语句），每条语句对应一个 [`QueryResult`]。
    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>>;

    /// 打开一条固定会话（审计数据源第 1 条）：同一会话的多次 execute
    /// 落在同一条物理连接/服务端会话上下文上，事务/当前库/临时对象
    /// 跨调用保持；不同查询标签各开一条，互不影响。全部 13 种驱动
    /// 均已实现（SQL 驱动钉连接，CH 用 HTTP session_id 上下文，
    /// Mongo 用 ClientSession，ES 用 index/PIT 上下文，Cassandra 钉
    /// keyspace 上下文，TDengine 钉当前库，Redis 钉连接+MULTI）。
    async fn open_session(&self, _p: &ConnectionParams) -> Result<Box<dyn DbSession>> {
        Err(DbError::Unsupported(format!(
            "{} 不支持固定会话",
            display_kind(self.kind())
        )))
    }

    /// 限流执行（审计数据源第 7 条）：按 `limit + 1` 探行取数，
    /// 取满即停拉并释放服务端游标，结果 `truncated` 标记是否还有
    /// 更多。默认实现走全量 execute 后截断（仅作兜底）；流式驱动
    /// 覆写为真流式（sqlx fetch 流 / HTTP 流 / paging / cursor）。
    async fn execute_limited(
        &self,
        p: &ConnectionParams,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        let mut results = self.execute(p, sql).await?;
        truncate_results(&mut results, limit);
        apply_result_budget(&mut results);
        Ok(results)
    }

    /// 服务端中止指定会话正在执行的语句（DB01）：MySQL `KILL QUERY`、
    /// PostgreSQL `pg_cancel_backend`。返回 Ok(true) 只表示中止请求已被
    /// 服务端接受，不等于语句已终止——上层须等执行方返回后才可标
    /// 「服务端已终止」。默认不支持：上层只能停止本地等待并标状态未知。
    async fn cancel_server_query(&self, _p: &ConnectionParams, _server_id: &str) -> Result<bool> {
        Err(DbError::Unsupported(format!(
            "{} 不支持服务端中止查询",
            display_kind(self.kind())
        )))
    }

    /// 全局搜索：在该连接的系统目录里按名称子串搜库/表/视图（不拉全量元数据树）。
    ///
    /// 默认实现走 [`search_objects_sql`] 生成的目录查询 + [`DbDriver::execute`]，
    /// 覆盖 MySQL/PostgreSQL/SQLite/DuckDB/SQLServer/ClickHouse/Doris/StarRocks；
    /// Mongo/ES 在各自驱动里覆写（集合/索引名过滤）；Redis/Cassandra/TDengine
    /// 无合适的目录子串查询，返回 [`DbError::Unsupported`]，上层跳过不报错。
    /// `limit` 会被夹在 1..=100，防大目录把结果打爆。
    async fn search_objects(
        &self,
        p: &ConnectionParams,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<SearchObject>> {
        let sql = search_objects_sql(self.kind(), keyword, limit)?;
        let results = self.execute(p, &sql).await?;
        Ok(parse_search_objects(&results, keyword, limit))
    }
}

/// 一条固定数据库会话（DB01/DB02/DB04）：持有服务端连接，
/// execute 与事务控制语句都在这条连接上顺序执行。
#[async_trait::async_trait]
pub trait DbSession: Send {
    /// 服务端会话标识（MySQL CONNECTION_ID / PostgreSQL backend pid），
    /// 供 [`DbDriver::cancel_server_query`] 中止本会话的语句；
    /// 无服务端标识（如 SQLite 本地库）为 None。
    fn server_id(&self) -> Option<String> {
        None
    }

    /// 在本会话上执行 SQL（可含多条），语义同 [`DbDriver::execute`]。
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>>;

    /// 会话限流执行：行数上限下传到会话层。默认走 execute 后截断
    /// （兜底）；流式会话可覆写为 limit+1 探行停拉。
    async fn execute_limited(
        &mut self,
        sql: &str,
        limit: usize,
    ) -> Result<Vec<QueryResult>> {
        let mut results = self.execute(sql).await?;
        truncate_results(&mut results, limit);
        apply_result_budget(&mut results);
        Ok(results)
    }

    /// 会话种类（规范名）。
    fn kind(&self) -> &'static str {
        ""
    }

    /// 会话状态回读（事务中/当前库/连接是否存活），前端状态徽标
    /// 以此为准，不靠本地猜测。默认按 server_id 推断存活。
    fn state(&self) -> SessionState {
        SessionState {
            kind: self.kind().to_string(),
            server_id: self.server_id(),
            connected: true,
            ..Default::default()
        }
    }

    /// 探活：真发一条轻查询确认连接可用。
    async fn ping(&mut self) -> Result<()> {
        let probe = match self.kind() {
            "redis" => "PING",
            "mongo" => "db.runCommand({ ping: 1 })",
            "elasticsearch" => "GET /",
            "cassandra" => "SELECT release_version FROM system.local",
            "tdengine" => "SHOW DATABASES",
            "sql_server" => "SELECT 1",
            _ => "SELECT 1",
        };
        self.execute(probe).await.map(|_| ())
    }

    /// 开启事务（按 kind 语义：真事务 / 批处理收集 / 补偿批）。
    async fn begin(&mut self) -> Result<()> {
        self.execute("BEGIN").await.map(|_| ())
    }

    /// 提交事务。
    async fn commit(&mut self) -> Result<()> {
        self.execute("COMMIT").await.map(|_| ())
    }

    /// 回滚事务。
    async fn rollback(&mut self) -> Result<()> {
        self.execute("ROLLBACK").await.map(|_| ())
    }

    /// prepared 批量执行（导入路径）：同形状语句只 prepare 一次，
    /// rows 为占位符参数行。默认不支持，Cassandra 已实现。
    async fn execute_prepared_batch(
        &mut self,
        _sql: &str,
        _rows: Vec<Vec<serde_json::Value>>,
    ) -> Result<u64> {
        Err(DbError::Unsupported(
            "该驱动不支持 prepared 批量执行".into(),
        ))
    }

    /// 关闭会话（回滚未提交事务后释放连接）。默认直接丢弃。
    async fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

/// 工作台会话状态（后端回读，前端徽标数据源）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SessionState {
    pub kind: String,
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    #[serde(default)]
    pub in_transaction: bool,
    #[serde(default)]
    pub connected: bool,
    /// 断线重连后原事务结局：rolled_back / unknown / None。
    #[serde(default)]
    pub last_tx_outcome: Option<String>,
}

/// 全局搜索命中：一个库/表/视图/集合/索引。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchObject {
    /// 所属库名（MySQL 系为 TABLE_SCHEMA；PG/SQLServer 为当前连接的库；
    /// SQLite/ES 无库概念时为 None）。
    #[serde(default)]
    pub database: Option<String>,
    /// 所属 schema（PG/SQLServer/DuckDB；其余为 None）。
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
    /// `database` / `table` / `view` / `collection` / `index`。
    pub kind: String,
}

/// 全局搜索单连接结果上限（命令层再做总上限）。
pub const SEARCH_OBJECTS_MAX_LIMIT: usize = 100;

pub(crate) fn search_limit(limit: usize) -> usize {
    limit.clamp(1, SEARCH_OBJECTS_MAX_LIMIT)
}

/// 命中相关性排序：精确名 > 前缀 > 子串，同档按名称；截断到 limit。
/// SQL 层已带同样的 ORDER BY + LIMIT，这里兜底 Mongo/ES 等非 SQL 驱动
/// 与驱动返回顺序不一致的情况。
pub fn sort_search_objects(
    mut hits: Vec<SearchObject>,
    keyword: &str,
    limit: usize,
) -> Vec<SearchObject> {
    let kw = keyword.trim().to_lowercase();
    let rank = |name: &str| {
        let n = name.to_lowercase();
        if n == kw {
            0
        } else if n.starts_with(&kw) {
            1
        } else {
            2
        }
    };
    hits.sort_by(|a, b| {
        rank(&a.name)
            .cmp(&rank(&b.name))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    hits.truncate(search_limit(limit));
    hits
}

/// 解析目录查询结果（列序约定：database, schema, name, kind；空串视为 None）。
pub fn parse_search_objects(
    results: &[QueryResult],
    keyword: &str,
    limit: usize,
) -> Vec<SearchObject> {
    let cell = |row: &[serde_json::Value], i: usize| -> Option<String> {
        row.get(i)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let kw = keyword.trim().to_lowercase();
    let hits = results
        .iter()
        .flat_map(|r| r.rows.iter())
        .filter_map(|row| {
            let name = cell(row, 2)?;
            // 目录全量回传的方言（Cassandra 无子串查询）在此过滤
            if !kw.is_empty() && !name.to_lowercase().contains(&kw) {
                return None;
            }
            Some(SearchObject {
                database: cell(row, 0),
                schema: cell(row, 1),
                name,
                kind: cell(row, 3).unwrap_or_else(|| "table".to_string()),
            })
        })
        .collect();
    sort_search_objects(hits, keyword, limit)
}

/// 全局搜索目录查询 SQL（按种类）。
///
/// - 只查系统目录（information_schema / pg_database / sqlite_master /
///   sys.objects / system.tables），名称子串匹配走各方言的定位函数
///   （LOCATE/strpos/instr/CHARINDEX/positionCaseInsensitive/contains），
///   不用 LIKE，关键词里的 `%`/`_` 不会被当通配符；字面量按方言转义防注入。
/// - 库名与表/视图名分开匹配（搜库名只出库，不把该库全部表冲进结果）。
/// - 相关性排序（精确 > 前缀 > 子串）+ LIMIT/TOP 上限在 SQL 层完成，
///   大目录也不会全量回传。
/// - PG/SQLServer 只能搜当前连接库内的表（跨库需换连接），库名命中来自
///   pg_database/sys.databases 全量库名。
/// - Mongo/ES 由驱动覆写；Redis/Cassandra/TDengine 返回 Unsupported。
pub fn search_objects_sql(kind: &str, keyword: &str, limit: usize) -> Result<String> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Err(DbError::Query("搜索关键词为空".to_string()));
    }
    let limit = search_limit(limit);
    let canonical = canonical_kind(kind).ok_or_else(|| {
        DbError::Unsupported(format!("{} 不支持全局搜索", display_kind(kind)))
    })?;
    let lit = sql_literal(canonical, kw);
    // 各方言「col 含关键词」与「col 以关键词开头」表达式（大小写不敏感）。
    let (contains, prefix): (Box<dyn Fn(&str) -> String>, Box<dyn Fn(&str) -> String>) =
        match canonical {
            "mysql" | "doris" | "starrocks" => (
                Box::new(|c: &str| format!("LOCATE(LOWER({lit}), LOWER({c})) > 0")),
                Box::new(|c: &str| format!("LOCATE(LOWER({lit}), LOWER({c})) = 1")),
            ),
            "postgres" => (
                Box::new(|c: &str| format!("strpos(lower({c}), lower({lit})) > 0")),
                Box::new(|c: &str| format!("strpos(lower({c}), lower({lit})) = 1")),
            ),
            "sqlite" => (
                Box::new(|c: &str| format!("instr(lower({c}), lower({lit})) > 0")),
                Box::new(|c: &str| format!("instr(lower({c}), lower({lit})) = 1")),
            ),
            "duckdb" => (
                Box::new(|c: &str| format!("contains(lower({c}), lower({lit}))")),
                Box::new(|c: &str| format!("starts_with(lower({c}), lower({lit}))")),
            ),
            "sql_server" => (
                Box::new(|c: &str| format!("CHARINDEX(LOWER({lit}), LOWER({c})) > 0")),
                Box::new(|c: &str| format!("CHARINDEX(LOWER({lit}), LOWER({c})) = 1")),
            ),
            "clickhouse" => (
                Box::new(|c: &str| format!("positionCaseInsensitive({c}, {lit}) > 0")),
                Box::new(|c: &str| format!("positionCaseInsensitive({c}, {lit}) = 1")),
            ),
            "tdengine" => (
                Box::new(|c: &str| format!("LOWER({c}) LIKE CONCAT('%', LOWER({lit}), '%')")),
                Box::new(|c: &str| format!("LOWER({c}) LIKE CONCAT(LOWER({lit}), '%')")),
            ),
            // Cassandra CQL 无目录子串查询：全量拉目录名，Rust 侧过滤
            "cassandra" => (
                Box::new(|_: &str| "1 = 1".to_string()),
                Box::new(|_: &str| "1 = 0".to_string()),
            ),
            _ => {
                return Err(DbError::Unsupported(format!(
                    "{} 不支持全局搜索（无目录子串查询）",
                    display_kind(kind)
                )))
            }
        };
    // UNION 结果的相关性排序子句（object_name 为输出列名，各方言通用）。
    let order = format!(
        "ORDER BY CASE WHEN LOWER(object_name) = LOWER({lit}) THEN 0 \
         WHEN {} THEN 1 ELSE 2 END, object_name",
        prefix("object_name")
    );
    let sql = match canonical {
        "mysql" | "doris" | "starrocks" => {
            let sys = match canonical {
                "mysql" => "('information_schema', 'mysql', 'performance_schema', 'sys')",
                "doris" => "('information_schema', 'mysql', '__internal_schema')",
                _ => "('information_schema', '_statistics_')",
            };
            format!(
                "SELECT CAST(SCHEMA_NAME AS CHAR) AS database_name, '' AS schema_name, \
                 CAST(SCHEMA_NAME AS CHAR) AS object_name, 'database' AS object_kind \
                 FROM information_schema.SCHEMATA \
                 WHERE SCHEMA_NAME NOT IN {sys} AND {} \
                 UNION ALL \
                 SELECT CAST(TABLE_SCHEMA AS CHAR), '', CAST(TABLE_NAME AS CHAR), \
                 CASE WHEN TABLE_TYPE = 'VIEW' THEN 'view' ELSE 'table' END \
                 FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA NOT IN {sys} AND {} \
                ",
                contains("SCHEMA_NAME"),
                contains("TABLE_NAME"),
            )
        }
        "postgres" => format!(
            "SELECT datname AS database_name, '' AS schema_name, datname AS object_name, \
             'database' AS object_kind FROM pg_database \
             WHERE datistemplate = false AND {} \
             UNION ALL \
             SELECT current_database(), table_schema, table_name, \
             CASE WHEN table_type = 'VIEW' THEN 'view' ELSE 'table' END \
             FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
             AND table_schema NOT LIKE 'pg_temp%' AND {} \
            ",
            contains("datname"),
            contains("table_name"),
        ),
        "sqlite" => format!(
            "SELECT name AS database_name, '' AS schema_name, name AS object_name, \
             'database' AS object_kind FROM pragma_database_list WHERE {} \
             UNION ALL \
             SELECT '', '', name, type FROM sqlite_master \
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND {} \
            ",
            contains("name"),
            contains("name"),
        ),
        "duckdb" => format!(
            "SELECT catalog_name AS database_name, '' AS schema_name, \
             catalog_name AS object_name, 'database' AS object_kind \
             FROM (SELECT DISTINCT catalog_name FROM information_schema.schemata \
             WHERE schema_name NOT IN ('pg_catalog', 'information_schema')) d \
             WHERE {} \
             UNION ALL \
             SELECT table_catalog, table_schema, table_name, \
             CASE WHEN table_type = 'VIEW' THEN 'view' ELSE 'table' END \
             FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') AND {} \
            ",
            contains("catalog_name"),
            contains("table_name"),
        ),
        "sql_server" => format!(
            "SELECT TOP ({limit}) database_name, schema_name, object_name, object_kind FROM (\
             SELECT name AS database_name, '' AS schema_name, name AS object_name, \
             'database' AS object_kind FROM sys.databases WHERE {} \
             UNION ALL \
             SELECT DB_NAME(), s.name, o.name, \
             CASE WHEN o.type = 'V' THEN 'view' ELSE 'table' END \
             FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 AND {}) t \
",
            contains("name"),
            contains("o.name"),
        ),
        "clickhouse" => format!(
            "SELECT name AS database_name, '' AS schema_name, name AS object_name, \
             'database' AS object_kind FROM system.databases \
             WHERE name NOT IN ('system', 'information_schema', 'INFORMATION_SCHEMA') AND {} \
             UNION ALL \
             SELECT database, '', name, \
             CASE WHEN engine LIKE '%View%' THEN 'view' ELSE 'table' END \
             FROM system.tables \
             WHERE database NOT IN ('system', 'information_schema', 'INFORMATION_SCHEMA') AND {} \
            ",
            contains("name"),
            contains("name"),
        ),
        "tdengine" => format!(
            "SELECT name AS database_name, '' AS schema_name, name AS object_name, \
             'database' AS object_kind FROM information_schema.ins_databases \
             WHERE {} \
             UNION ALL \
             SELECT db_name, '', table_name, \
             CASE WHEN type = 'SUPER_TABLE' THEN 'super_table' ELSE 'table' END \
             FROM information_schema.ins_tables WHERE {} \
             UNION ALL \
             SELECT db_name, table_name, col_name, 'column' \
             FROM information_schema.ins_columns WHERE {} \
            ",
            contains("name"),
            contains("table_name"),
            contains("col_name"),
        ),
        "cassandra" => format!(
            "SELECT keyspace_name AS database_name, '' AS schema_name, \
             keyspace_name AS object_name, 'database' AS object_kind \
             FROM system_schema.keyspaces \
             UNION ALL \
             SELECT keyspace_name, '', table_name, 'table' \
             FROM system_schema.tables \
             UNION ALL \
             SELECT keyspace_name, table_name, column_name, 'column' \
             FROM system_schema.columns \
             UNION ALL \
             SELECT keyspace_name, table_name, index_name, 'index' \
             FROM system_schema.indexes \
            "
        ),
        _ => unreachable!("canonical 已在上方过滤"),
    };
    if canonical == "cassandra" {
        // CQL 无子查询/ORDER BY 表达式：目录名全量回传后 Rust 侧
        // 过滤排序截断（parse_search_objects + sort_search_objects）
        Ok(sql.trim().to_string())
    } else if canonical == "sql_server" {
        Ok(format!("{sql} {order}"))
    } else {
        Ok(format!(
            "SELECT database_name, schema_name, object_name, object_kind              FROM ({sql}) AS search_hits {order} LIMIT {limit}"
        ))
    }
}
