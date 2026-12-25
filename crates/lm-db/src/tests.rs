use super::*;
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

/// 极简 block_on（测试里的假驱动 future 立即就绪，无需引入运行时）。
fn block_on<F: Future>(future: F) -> F::Output {
    struct NoopWaker;
    impl Wake for NoopWaker {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

#[test]
fn connection_params_from_asset() {
    let mut asset = lm_core::Asset::new("生产 MySQL", lm_core::AssetKind::Mysql);
    asset.host = Some("db.example.com".to_string());
    asset.username = Some("root".to_string());
    asset.password = Some("pw".to_string());
    asset.database = Some("app".to_string());
    asset.extra = serde_json::json!({"ssl": true});

    let params = ConnectionParams::from(&asset);
    assert_eq!(params.host.as_deref(), Some("db.example.com"));
    assert_eq!(params.port, Some(3306));
    assert_eq!(params.username.as_deref(), Some("root"));
    assert_eq!(params.password.as_deref(), Some("pw"));
    assert_eq!(params.database.as_deref(), Some("app"));
    assert_eq!(params.extra["ssl"], true);
    assert_eq!(params.require_host().unwrap(), "db.example.com");
    assert_eq!(params.port_or(1234), 3306);

    let empty = ConnectionParams::default();
    assert!(matches!(
        empty.require_host(),
        Err(DbError::Connection(_))
    ));
    assert_eq!(empty.port_or(5432), 5432);
}

#[test]
fn ident_quoting_escapes_injection() {
    assert_eq!(quote_mysql_ident("users"), "`users`");
    assert_eq!(quote_mysql_ident("a`b"), "`a``b`");
    assert_eq!(quote_ansi_ident("users"), "\"users\"");
    assert_eq!(quote_ansi_ident("a\"b"), "\"a\"\"b\"");
    assert_eq!(quote_sqlserver_ident("users"), "[users]");
    assert_eq!(quote_sqlserver_ident("a]b"), "[a]]b]");

    assert_eq!(
        qualified_name(Some("app"), "users", IdentQuote::Backtick),
        "`app`.`users`"
    );
    assert_eq!(qualified_name(None, "users", IdentQuote::DoubleQuote), "\"users\"");
    assert_eq!(
        qualified_name(Some("  "), "users", IdentQuote::Bracket),
        "[users]"
    );
}

#[test]
fn pagination_math() {
    assert_eq!(normalize_page(0, 0), (1, DEFAULT_PAGE_SIZE));
    assert_eq!(normalize_page(3, 20), (3, 20));
    assert_eq!(normalize_page(1, 99999), (1, MAX_PAGE_SIZE));

    assert_eq!(page_offset(1, 50), 0);
    assert_eq!(page_offset(0, 50), 0);
    assert_eq!(page_offset(3, 50), 100);
    assert_eq!(page_offset(2, 0), u64::from(DEFAULT_PAGE_SIZE));

    assert_eq!(total_pages(0, 50), 0);
    assert_eq!(total_pages(-5, 50), 0);
    assert_eq!(total_pages(1, 50), 1);
    assert_eq!(total_pages(100, 50), 2);
    assert_eq!(total_pages(101, 50), 3);
}

#[test]
fn escape_like_escapes_wildcards() {
    assert_eq!(escape_like("a%b_c\\d"), "a\\%b\\_c\\\\d");
    assert_eq!(escape_like("plain"), "plain");
}

#[test]
fn read_query_detection() {
    assert!(is_read_query("SELECT * FROM t"));
    assert!(is_read_query("  select 1"));
    assert!(is_read_query("-- 注释\nSHOW TABLES"));
    assert!(is_read_query("/* x */ EXPLAIN SELECT 1"));
    assert!(is_read_query("WITH c AS (SELECT 1) SELECT * FROM c"));
    assert!(!is_read_query("INSERT INTO t VALUES (1)"));
    assert!(!is_read_query("UPDATE t SET a = 1"));
    assert!(!is_read_query("DELETE FROM t"));
    assert!(!is_read_query(""));
}

#[test]
fn write_statement_detection() {
    for sql in [
        "SELECT * FROM t",
        "show tables",
        "DESCRIBE t",
        "EXPLAIN SELECT 1",
        "WITH c AS (SELECT 1) SELECT * FROM c",
        "PRAGMA table_info(t)",
        "USE app",
        "SELECT 'delete from t' AS note",
        "SELECT * FROM t WHERE name = 'into'",
    ] {
        assert!(!is_write_statement(sql), "{sql} 应为只读");
    }
    for sql in [
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "CREATE TABLE t (id INT)",
        "ALTER TABLE t ADD c INT",
        "DROP TABLE t",
        "TRUNCATE TABLE t",
        "GRANT SELECT ON t TO u",
        "REPLACE INTO t VALUES (1)",
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE",
        "WITH x AS (DELETE FROM t RETURNING id) SELECT * FROM x",
        "SELECT * INTO backup FROM t",
        "PRAGMA journal_mode = WAL",
        "EXPLAIN ANALYZE DELETE FROM t",
        "SET sql_mode = ''",
        "CALL proc()",
        "VACUUM",
    ] {
        assert!(is_write_statement(sql), "{sql} 应为写语句");
    }
}

#[test]
fn readonly_guard_blocks_writes_only_when_enabled() {
    let mut params = ConnectionParams::default();
    // 未开启只读：写语句放行
    assert!(ensure_readonly_sql(&params, "DELETE FROM t").is_ok());
    params.extra = serde_json::json!({"config": {"readonly": true}});
    assert!(params.is_readonly());
    assert!(ensure_readonly_sql(&params, "SELECT 1; SHOW TABLES").is_ok());
    // 混合批次任一写语句整批拒绝
    let err = ensure_readonly_sql(&params, "SELECT 1; DROP TABLE t").unwrap_err();
    assert!(err.to_string().contains("只读模式"), "{err}");
    assert!(err.to_string().contains("DROP"), "{err}");
    // extra.readonly 直挂也认
    params.extra = serde_json::json!({"readonly": true});
    assert!(params.is_readonly());
    assert!(ensure_writable(&params, "导入").is_err());
    // Redis 命令白名单
    assert!(ensure_readonly_redis_command(&params, "get").is_ok());
    assert!(ensure_readonly_redis_command(&params, "HGETALL").is_ok());
    assert!(ensure_readonly_redis_command(&params, "SET").is_err());
    assert!(ensure_readonly_redis_command(&params, "FLUSHALL").is_err());
}

#[test]
fn dangerous_statement_detection() {
    assert!(dangerous_statement("DROP TABLE t").is_some());
    assert!(dangerous_statement("truncate table t").is_some());
    assert!(dangerous_statement("DELETE FROM t").is_some());
    assert!(dangerous_statement("UPDATE t SET a = 1").is_some());
    assert!(dangerous_statement("SELECT 1; DELETE FROM t").is_some());
    assert!(dangerous_statement("DELETE FROM t WHERE id = 1").is_none());
    assert!(dangerous_statement("UPDATE t SET a = 1 WHERE id = 2").is_none());
    assert!(dangerous_statement("SELECT * FROM t WHERE note = 'drop table'").is_none());
    assert!(dangerous_statement("INSERT INTO t VALUES (1)").is_none());
}

#[test]
fn query_row_limit_parse_and_truncate() {
    assert_eq!(parse_query_row_limit(None), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("0")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("-5")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("abc")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("500")), 500);
    assert_eq!(parse_query_row_limit(Some("\"250\"")), 250);
    assert_eq!(parse_query_row_limit(Some("999999999")), MAX_QUERY_ROW_LIMIT);

    let mut results = vec![
        QueryResult::new(
            vec!["id".into()],
            (0..5).map(|i| vec![serde_json::json!(i)]).collect(),
        ),
        QueryResult::affected(3),
    ];
    assert_eq!(truncate_results(&mut results, 2), 1);
    assert_eq!(results[0].rows.len(), 2);
    assert!(results[0].truncated);
    assert_eq!(results[0].row_limit, Some(2));
    assert!(!results[1].truncated);
    // 截断标记进 JSON，前端据此提示
    let json = serde_json::to_string(&results[0]).unwrap();
    assert!(json.contains("\"truncated\":true"), "{json}");
}

#[test]
fn split_statements_respects_quotes_and_comments() {
    assert_eq!(
        split_sql_statements("SELECT 1; SELECT 2;"),
        vec!["SELECT 1", "SELECT 2"]
    );
    assert_eq!(
        split_sql_statements("SELECT ';' AS s; SELECT 'it''s;ok'"),
        vec!["SELECT ';' AS s", "SELECT 'it''s;ok'"]
    );
    assert_eq!(
        split_sql_statements("-- 注释;里有分号\nSELECT 1; /* 块;注释 */ SELECT 2"),
        vec!["-- 注释;里有分号\nSELECT 1", "/* 块;注释 */ SELECT 2"]
    );
    assert_eq!(
        split_sql_statements("SELECT `a;b` FROM t"),
        vec!["SELECT `a;b` FROM t"]
    );
    // PG dollar-quoting：函数体内的分号不切分，$tag$ 配对、$1 占位符不误判
    let func = "CREATE FUNCTION f() RETURNS trigger AS $body$ BEGIN NEW.x := 1; RETURN NEW; END; $body$ LANGUAGE plpgsql";
    assert_eq!(
        split_sql_statements(&format!("{func}; CREATE TRIGGER t BEFORE INSERT ON u FOR EACH ROW EXECUTE FUNCTION f();")),
        vec![
            func.to_string(),
            "CREATE TRIGGER t BEFORE INSERT ON u FOR EACH ROW EXECUTE FUNCTION f()".to_string()
        ]
    );
    assert_eq!(
        split_sql_statements("SELECT $$a;b$$, $1; SELECT 2"),
        vec!["SELECT $$a;b$$, $1", "SELECT 2"]
    );
    // SQLServer 方括号标识符（含 ]] 转义）内的分号不切分
    assert_eq!(
        split_sql_statements("SELECT [a;b], [c]];d] FROM t; SELECT 2"),
        vec!["SELECT [a;b], [c]];d] FROM t", "SELECT 2"]
    );
    assert!(split_sql_statements("  ; ; ").is_empty());
    assert!(split_sql_statements("").is_empty());
}

#[test]
fn models_serde_roundtrip() {
    let tree = TreeNode::new("app", "database")
        .with_children(vec![TreeNode::new("users", "table")]);
    let json = serde_json::to_string(&tree).unwrap();
    assert_eq!(serde_json::from_str::<TreeNode>(&json).unwrap(), tree);

    let result = QueryResult::new(
        vec!["id".to_string()],
        vec![vec![serde_json::json!(1)]],
    );
    let json = serde_json::to_string(&result).unwrap();
    assert_eq!(serde_json::from_str::<QueryResult>(&json).unwrap(), result);

    let page = TablePage::new(vec!["id".to_string()], vec![], 42);
    let json = serde_json::to_string(&page).unwrap();
    assert_eq!(serde_json::from_str::<TablePage>(&json).unwrap(), page);
}

/// 假驱动：验证 trait 可作为 trait object 使用且签名符合约定。
struct DummyDriver;

#[async_trait::async_trait]
impl DbDriver for DummyDriver {
    fn kind(&self) -> &'static str {
        "dummy"
    }
    async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
        p.require_host().map(|_| ())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(vec![TreeNode::new("db", "database")])
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage> {
        let _ = (schema, table, page_offset(page, page_size));
        Ok(TablePage::new(vec!["id".to_string()], vec![], 0))
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        Ok(split_sql_statements(sql)
            .iter()
            .map(|_| QueryResult::affected(1))
            .collect())
    }
}

#[test]
fn driver_trait_object_usable() {
    let driver: Box<dyn DbDriver> = Box::new(DummyDriver);
    assert_eq!(driver.kind(), "dummy");
    let params = ConnectionParams {
        host: Some("localhost".to_string()),
        ..Default::default()
    };
    block_on(driver.test_connection(&params)).unwrap();
    assert!(block_on(driver.test_connection(&ConnectionParams::default())).is_err());
    let tree = block_on(driver.metadata_tree(&params)).unwrap();
    assert_eq!(tree[0].name, "db");
    let page = block_on(driver.table_page(&params, Some("app"), "users", 1, 50)).unwrap();
    assert_eq!(page.total, 0);
    let results = block_on(driver.execute(&params, "SELECT 1; SELECT 2")).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].affected, 1);
}

/// 记录 execute 入参的假驱动（kind 可配），供通用巡检层测试。
struct RecordingDriver {
    kind: &'static str,
    executed: Arc<std::sync::Mutex<Vec<String>>>,
}

impl RecordingDriver {
    fn new(kind: &'static str) -> Self {
        RecordingDriver {
            kind,
            executed: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }
    fn calls(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl DbDriver for RecordingDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(Vec::new())
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        _schema: Option<&str>,
        _table: &str,
        _page: u32,
        _page_size: u32,
    ) -> Result<TablePage> {
        Ok(TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.executed.lock().unwrap().push(sql.to_string());
        Ok(split_sql_statements(sql)
            .iter()
            .map(|_| QueryResult::affected(1))
            .collect())
    }
}

#[test]
fn realtime_queries_per_kind() {
    let mysql = realtime_queries("mysql").unwrap();
    assert_eq!(mysql.len(), 2);
    assert!(mysql[0].starts_with("SHOW GLOBAL STATUS"));
    assert!(mysql[0].contains("'Threads_connected'"));
    assert!(mysql[0].contains("'Uptime'"));
    assert_eq!(mysql[1], "SHOW PROCESSLIST");

    let pg = realtime_queries("postgres").unwrap();
    assert_eq!(pg.len(), 2);
    assert!(pg[0].contains("pg_stat_activity"));
    assert!(pg[1].contains("pg_stat_database"));

    let sqlite = realtime_queries("sqlite").unwrap();
    assert_eq!(
        sqlite,
        vec![
            "PRAGMA database_list",
            "PRAGMA integrity_check",
            "PRAGMA page_count",
            "PRAGMA freelist_count",
            "PRAGMA page_size",
        ]
    );

    let mssql = realtime_queries("sql_server").unwrap();
    assert_eq!(mssql.len(), 2);
    assert!(mssql[0].contains("sys.dm_exec_sessions"));
    assert!(mssql[1].contains("sys.dm_exec_requests"));

    let duckdb = realtime_queries("duckdb").unwrap();
    assert_eq!(duckdb, vec!["PRAGMA database_size", "SHOW TABLES"]);

    // 别名与大小写归一化（与 AssetKind::from_str 对齐）
    assert_eq!(realtime_queries("MariaDB").unwrap(), mysql);
    assert_eq!(realtime_queries(" PostgreSQL ").unwrap(), pg);
    assert_eq!(realtime_queries("sqlite3").unwrap(), sqlite);
    assert_eq!(realtime_queries("sqlserver").unwrap(), mssql);
    assert_eq!(realtime_queries("mssql").unwrap(), mssql);
}

#[test]
fn realtime_queries_unsupported() {
    // Mongo 明确提示 serverStatus 在驱动层
    match realtime_queries("mongo") {
        Err(DbError::Unsupported(msg)) => {
            assert!(msg.contains("mongo"), "{msg}");
            assert!(msg.contains("serverStatus"), "{msg}");
        }
        other => panic!("mongo 应为 Unsupported，实际 {other:?}"),
    }
    assert!(matches!(
        realtime_queries("mongodb"),
        Err(DbError::Unsupported(_))
    ));
    for kind in ["ssh", "不存在", ""] {
        assert!(
            matches!(realtime_queries(kind), Err(DbError::Unsupported(_))),
            "{kind} 应为 Unsupported"
        );
    }
}

#[test]
fn search_objects_sql_per_kind() {
    let mysql = search_objects_sql("mysql", "order", 20).unwrap();
    assert!(mysql.contains("information_schema.SCHEMATA"), "{mysql}");
    assert!(mysql.contains("information_schema.TABLES"), "{mysql}");
    assert!(mysql.contains("LOCATE(LOWER('order'), LOWER(TABLE_NAME)) > 0"), "{mysql}");
    assert!(mysql.ends_with("LIMIT 20"), "{mysql}");
    // 系统库排除
    assert!(mysql.contains("'performance_schema'"), "{mysql}");

    let pg = search_objects_sql("postgres", "user", 10).unwrap();
    assert!(pg.contains("pg_database"), "{pg}");
    assert!(pg.contains("strpos(lower(table_name), lower('user')) > 0"), "{pg}");
    assert!(pg.contains("current_database()"), "{pg}");

    let sqlite = search_objects_sql("sqlite", "log", 5).unwrap();
    assert!(sqlite.contains("sqlite_master"), "{sqlite}");
    assert!(sqlite.contains("pragma_database_list"), "{sqlite}");
    assert!(sqlite.contains("instr(lower(name), lower('log')) > 0"), "{sqlite}");

    let mssql = search_objects_sql("sql_server", "erp", 7).unwrap();
    assert!(mssql.starts_with("SELECT TOP (7)"), "{mssql}");
    assert!(mssql.contains("sys.databases"), "{mssql}");
    assert!(mssql.contains("CHARINDEX(LOWER('erp'), LOWER(o.name)) > 0"), "{mssql}");

    let ch = search_objects_sql("clickhouse", "event", 3).unwrap();
    assert!(ch.contains("system.tables"), "{ch}");
    assert!(ch.contains("positionCaseInsensitive(name, 'event') > 0"), "{ch}");

    for kind in ["duckdb", "doris", "starrocks"] {
        let sql = search_objects_sql(kind, "t", 1).unwrap();
        assert!(sql.contains("LIMIT 1"), "{kind}: {sql}");
    }
    // limit 夹紧
    assert!(search_objects_sql("mysql", "x", 10000)
        .unwrap()
        .ends_with("LIMIT 100"));
    assert!(search_objects_sql("mysql", "x", 0).unwrap().ends_with("LIMIT 1"));
}

#[test]
fn search_objects_sql_escapes_and_unsupported() {
    // 单引号双写、MySQL 反斜杠转义；%/_ 不走 LIKE 无通配问题
    let sql = search_objects_sql("postgres", "a'b%c_d", 5).unwrap();
    assert!(sql.contains("'a''b%c_d'"), "{sql}");
    let sql = search_objects_sql("mysql", "a\\b'c", 5).unwrap();
    assert!(sql.contains("'a\\\\b''c'"), "{sql}");
    // 空关键词与不支持的种类
    assert!(matches!(
        search_objects_sql("mysql", "  ", 5),
        Err(DbError::Query(_))
    ));
    for kind in ["redis", "mongo", "elasticsearch", "ssh", ""] {
        assert!(
            matches!(search_objects_sql(kind, "x", 5), Err(DbError::Unsupported(_))),
            "{kind} 应为 Unsupported"
        );
    }
}

#[test]
fn search_objects_parse_and_sort() {
    let results = vec![QueryResult::new(
        vec!["database_name".into(), "schema_name".into(), "object_name".into(), "object_kind".into()],
        vec![
            vec![serde_json::json!("shop"), serde_json::json!(""), serde_json::json!("my_orders"), serde_json::json!("table")],
            vec![serde_json::json!("shop"), serde_json::json!(""), serde_json::json!("orders"), serde_json::json!("table")],
            vec![serde_json::json!("shop"), serde_json::json!(""), serde_json::json!("order_items"), serde_json::json!("view")],
            vec![serde_json::json!(null), serde_json::json!(null), serde_json::json!(""), serde_json::json!("table")],
        ],
    )];
    let hits = parse_search_objects(&results, "orders", 10);
    let names: Vec<&str> = hits.iter().map(|h| h.name.as_str()).collect();
    // 精确 > 子串，空名行丢弃；order_items 不含 orders 子串被过滤
    // （Cassandra 目录全量回传靠解析侧过滤）
    assert_eq!(names, vec!["orders", "my_orders"]);
    // 前缀档：order_items 以 order 开头，排在子串 my_orders 前
    let hits = parse_search_objects(&results, "order", 10);
    let names: Vec<&str> = hits.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, vec!["order_items", "orders", "my_orders"]);
    assert_eq!(hits[0].database.as_deref(), Some("shop"));
    assert_eq!(hits[0].schema, None);
    assert_eq!(hits.iter().find(|h| h.name == "order_items").unwrap().kind, "view");
    // limit 截断
    assert_eq!(parse_search_objects(&results, "order", 2).len(), 2);
}

#[test]
fn users_query_per_kind() {
    assert!(users_query("mysql")
        .unwrap()
        .contains("SELECT user, host FROM mysql.user"));
    assert!(users_query("postgres")
        .unwrap()
        .contains("SELECT rolname, rolsuper, rolcanlogin FROM pg_roles"));
    assert!(users_query("sql_server")
        .unwrap()
        .contains("sys.server_principals"));
    assert_eq!(users_query("postgresql").unwrap(), users_query("postgres").unwrap());
    assert_eq!(users_query("mssql").unwrap(), users_query("sql_server").unwrap());
}

#[test]
fn users_query_unsupported() {
    // sqlite/duckdb 走应用层账号档案（空 SQL 标记，list_users 特判）
    for kind in ["sqlite", "duckdb"] {
        assert_eq!(users_query(kind).unwrap(), "");
    }
    // ES 走 _security REST、Redis 走 ACL
    assert_eq!(users_query("elasticsearch").unwrap(), "GET /_security/user");
    assert_eq!(users_query("redis").unwrap(), "ACL USERS");
    for kind in ["mongo", "不存在", ""] {
        assert!(
            matches!(users_query(kind), Err(DbError::Unsupported(_))),
            "{kind} 应为 Unsupported"
        );
    }
}

#[test]
fn indexes_query_per_kind_unfiltered() {
    let mysql = indexes_query("mysql", None, None).unwrap();
    assert!(mysql.contains("information_schema.STATISTICS"), "{mysql}");
    assert!(!mysql.contains("WHERE"), "{mysql}");

    // PG / DuckDB 未指定 schema 时排除系统 schema
    let pg = indexes_query("postgres", None, None).unwrap();
    assert!(pg.contains("pg_indexes"), "{pg}");
    assert!(pg.contains("schemaname NOT IN ('pg_catalog'"), "{pg}");

    let sqlite = indexes_query("sqlite", None, None).unwrap();
    assert!(sqlite.contains("FROM sqlite_master WHERE type = 'index'"), "{sqlite}");

    let mssql = indexes_query("sql_server", None, None).unwrap();
    assert!(mssql.contains("sys.indexes"), "{mssql}");
    assert!(mssql.contains("JOIN sys.tables"), "{mssql}");
    assert!(mssql.contains("i.name IS NOT NULL"), "{mssql}");

    let duckdb = indexes_query("duckdb", None, None).unwrap();
    assert!(duckdb.contains("duckdb_indexes()"), "{duckdb}");
    assert!(duckdb.contains("schema_name NOT IN"), "{duckdb}");

    // 空白过滤条件等同不过滤
    assert_eq!(indexes_query("mysql", Some("  "), Some("")).unwrap(), mysql);
}

#[test]
fn indexes_query_with_schema_and_table() {
    let mysql = indexes_query("mysql", Some("app"), Some("users")).unwrap();
    assert!(mysql.contains("TABLE_SCHEMA = 'app'"), "{mysql}");
    assert!(mysql.contains("TABLE_NAME = 'users'"), "{mysql}");

    let pg = indexes_query("postgres", Some("public"), Some("users")).unwrap();
    assert!(pg.contains("schemaname = 'public'"), "{pg}");
    assert!(pg.contains("tablename = 'users'"), "{pg}");
    assert!(!pg.contains("NOT IN"), "{pg}");
    // 显式查系统 schema 时不排除
    let pg_sys = indexes_query("postgres", Some("pg_catalog"), None).unwrap();
    assert!(pg_sys.contains("schemaname = 'pg_catalog'"), "{pg_sys}");
    assert!(!pg_sys.contains("NOT IN"), "{pg_sys}");

    // SQLite schema 为附加库名，标识符引用
    let sqlite = indexes_query("sqlite", Some("aux"), Some("users")).unwrap();
    assert!(sqlite.contains("FROM \"aux\".sqlite_master"), "{sqlite}");
    assert!(sqlite.contains("tbl_name = 'users'"), "{sqlite}");

    let mssql = indexes_query("sql_server", Some("dbo"), Some("users")).unwrap();
    assert!(mssql.contains("s.name = 'dbo'"), "{mssql}");
    assert!(mssql.contains("t.name = 'users'"), "{mssql}");

    let duckdb = indexes_query("duckdb", Some("main"), Some("users")).unwrap();
    assert!(duckdb.contains("schema_name = 'main'"), "{duckdb}");
    assert!(duckdb.contains("table_name = 'users'"), "{duckdb}");
}

#[test]
fn indexes_query_escapes_injection() {
    assert_eq!(quote_sql_literal("plain"), "'plain'");
    assert_eq!(quote_sql_literal("o'brien"), "'o''brien'");

    // 单引号双写：注入串整体留在字面量内
    let evil = "x' OR '1'='1";
    for kind in ["mysql", "postgres", "sqlite", "sql_server", "duckdb"] {
        let sql = indexes_query(kind, None, Some(evil)).unwrap();
        assert!(sql.contains("'x'' OR ''1''=''1'"), "{kind}: {sql}");
        assert!(!sql.contains("'x' OR"), "{kind}: {sql}");
    }
    let sql = indexes_query("postgres", Some(evil), None).unwrap();
    assert!(sql.contains("schemaname = 'x'' OR ''1''=''1'"), "{sql}");

    // MySQL 反斜杠也要双写，否则尾部 \ 会转义收尾引号
    let sql = indexes_query("mysql", Some("a\\'; DROP TABLE users; --"), None).unwrap();
    assert!(sql.contains("'a\\\\''; DROP TABLE users; --'"), "{sql}");
    // 其余方言反斜杠是普通字符，不双写
    let sql = indexes_query("postgres", Some("a\\b"), None).unwrap();
    assert!(sql.contains("'a\\b'"), "{sql}");

    // SQLite schema 走标识符引用，双引号双写
    let sql = indexes_query("sqlite", Some("a\"; DROP TABLE users; --"), None).unwrap();
    assert!(sql.contains("\"a\"\"; DROP TABLE users; --\".sqlite_master"), "{sql}");
}

#[test]
fn indexes_query_unsupported() {
    for kind in ["mongo", "mongodb", "不存在", ""] {
        assert!(
            matches!(
                indexes_query(kind, None, None),
                Err(DbError::Unsupported(_))
            ),
            "{kind} 应为 Unsupported"
        );
    }
}

#[test]
fn inspect_layer_executes_via_driver() {
    let params = ConnectionParams::default();

    // 实时指标：一次 execute 拼全部语句，结果数与语句数一致
    let driver = RecordingDriver::new("mysql");
    let results = block_on(realtime_info(&driver, &params)).unwrap();
    assert_eq!(results.len(), 2);
    let calls = driver.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains("SHOW GLOBAL STATUS"), "{}", calls[0]);
    assert!(calls[0].contains("SHOW PROCESSLIST"), "{}", calls[0]);

    let driver = RecordingDriver::new("sqlite");
    let results = block_on(realtime_info(&driver, &params)).unwrap();
    assert_eq!(results.len(), 5);

    // 账号列表
    let driver = RecordingDriver::new("postgres");
    let results = block_on(list_users(&driver, &params)).unwrap();
    assert_eq!(results.len(), 1);
    assert!(driver.calls()[0].contains("pg_roles"));

    // 索引列表带过滤
    let driver = RecordingDriver::new("duckdb");
    let results = block_on(list_indexes(&driver, &params, Some("main"), Some("t"))).unwrap();
    assert_eq!(results.len(), 1);
    assert!(driver.calls()[0].contains("duckdb_indexes()"));
    assert!(driver.calls()[0].contains("table_name = 't'"));
}

#[test]
fn inspect_layer_unsupported_never_calls_driver() {
    let params = ConnectionParams::default();

    let driver = RecordingDriver::new("mongo");
    assert!(matches!(
        block_on(realtime_info(&driver, &params)),
        Err(DbError::Unsupported(_))
    ));
    assert!(driver.calls().is_empty());

    // sqlite 账号走应用层档案，不调用驱动 execute 也能返回
    let driver = RecordingDriver::new("sqlite");
    let users = block_on(list_users(&driver, &params)).unwrap();
    assert_eq!(users[0].rows.len(), 1);
    assert!(driver.calls().is_empty());

    // redis 索引面走 INFO keyspace
    let driver = RecordingDriver::new("redis");
    assert!(block_on(list_indexes(&driver, &params, None, None)).is_ok());
}

#[test]
fn list_indexes_mysql_schema_falls_back_to_database() {
    let params = ConnectionParams {
        database: Some("app".to_string()),
        ..Default::default()
    };

    // MySQL 未给 schema 时用 params.database
    let driver = RecordingDriver::new("mysql");
    block_on(list_indexes(&driver, &params, None, Some("users"))).unwrap();
    assert!(driver.calls()[0].contains("TABLE_SCHEMA = 'app'"), "{}", driver.calls()[0]);

    // 显式 schema 优先于 database
    let driver = RecordingDriver::new("mysql");
    block_on(list_indexes(&driver, &params, Some("other"), None)).unwrap();
    assert!(driver.calls()[0].contains("TABLE_SCHEMA = 'other'"));
    assert!(!driver.calls()[0].contains("'app'"));

    // 其余种类 database 不是 schema，不回退（PG 仍排除系统 schema）
    let driver = RecordingDriver::new("postgres");
    block_on(list_indexes(&driver, &params, None, None)).unwrap();
    assert!(!driver.calls()[0].contains("schemaname = 'app'"));
    assert!(driver.calls()[0].contains("NOT IN"));
}

#[test]
fn conn_cache_by_asset_id_and_fingerprint() {
    let cache: ConnCache<String> = ConnCache::new(2);
    let mut params = ConnectionParams {
        asset_id: Some("asset-1".to_string()),
        host: Some("db.example.com".to_string()),
        password: Some("pw1".to_string()),
        ..Default::default()
    };
    assert!(cache.get(&params).is_none());
    cache.insert(&params, "conn-1".to_string());
    assert_eq!(cache.get(&params).as_deref(), Some("conn-1"));

    // 同连接改密码 -> 指纹入键，新旧参数是两条独立条目互不串用
    // （旧条目靠 evict/idle 回收；删改连接时 evict 按资产前缀全清）
    params.password = Some("pw2".to_string());
    assert!(cache.get(&params).is_none());
    cache.insert(&params, "conn-2".to_string());
    assert_eq!(cache.get(&params).as_deref(), Some("conn-2"));
    assert_eq!(cache.len(), 2);

    // 无 asset_id 按参数指纹共享；参数不同不共享
    let anon = ConnectionParams {
        host: Some("h".to_string()),
        ..Default::default()
    };
    cache.insert(&anon, "anon-conn".to_string());
    assert_eq!(cache.get(&anon).as_deref(), Some("anon-conn"));
    let other = ConnectionParams {
        host: Some("other".to_string()),
        ..Default::default()
    };
    assert!(cache.get(&other).is_none());

    // 容量上限淘汰旧条目
    let third = ConnectionParams {
        asset_id: Some("asset-3".to_string()),
        ..Default::default()
    };
    cache.insert(&third, "conn-3".to_string());
    assert_eq!(cache.len(), 2);

    // evict / clear
    assert!(cache.evict(&third));
    assert!(!cache.evict(&third));
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn conn_cache_idle_eviction_and_lru() {
    use std::time::Duration;
    let cache: ConnCache<String> = ConnCache::with_idle_ttl(2, Duration::from_millis(30));
    let mk = |id: &str| ConnectionParams {
        asset_id: Some(id.to_string()),
        ..Default::default()
    };
    cache.insert(&mk("a"), "ca".into());
    cache.insert(&mk("b"), "cb".into());
    // 刷新 a 的使用时间，容量淘汰应淘汰最久未用的 b
    assert_eq!(cache.get(&mk("a")).as_deref(), Some("ca"));
    cache.insert(&mk("c"), "cc".into());
    assert!(cache.get(&mk("b")).is_none(), "LRU 应淘汰 b");
    assert_eq!(cache.get(&mk("a")).as_deref(), Some("ca"));
    // 空闲过期后 get 不命中且条目被回收
    std::thread::sleep(Duration::from_millis(45));
    assert!(cache.get(&mk("a")).is_none(), "空闲过期应失效");
    assert_eq!(cache.evict_idle(), 0, "get 已顺手回收全部过期条目");
    assert!(cache.is_empty());
    // ZERO ttl 不回收
    let keep: ConnCache<String> = ConnCache::with_idle_ttl(2, Duration::ZERO);
    keep.insert(&mk("a"), "ca".into());
    std::thread::sleep(Duration::from_millis(35));
    assert_eq!(keep.get(&mk("a")).as_deref(), Some("ca"));
    assert_eq!(keep.evict_idle(), 0);
}

#[test]
fn metadata_cache_ttl_fingerprint_invalidate() {
    use std::time::Duration;
    let cache = MetadataCache::with_ttl(2, Duration::from_millis(40));
    let mut params = ConnectionParams {
        asset_id: Some("asset-1".to_string()),
        host: Some("h".to_string()),
        ..Default::default()
    };
    let tree = vec![TreeNode::new("app", "database")];
    assert!(cache.get(&params).is_none());
    cache.insert(&params, tree.clone());
    assert_eq!(cache.get(&params), Some(tree));
    // 参数变化指纹不命中
    params.host = Some("h2".to_string());
    assert!(cache.get(&params).is_none());
    cache.insert(&params, vec![TreeNode::new("app2", "database")]);
    // TTL 覆盖为 ZERO = 不用缓存
    assert!(cache.get_with_ttl(&params, Some(Duration::ZERO)).is_none());
    // 按 asset id 失效
    assert!(cache.invalidate_asset("asset-1"));
    assert!(!cache.invalidate_asset("asset-1"));
    assert!(cache.is_empty());
    // TTL 到期失效
    cache.insert(&params, vec![TreeNode::new("app2", "database")]);
    std::thread::sleep(Duration::from_millis(55));
    assert!(cache.get(&params).is_none());
    assert!(cache.is_empty());
}

#[test]
fn sql_changes_metadata_detection() {
    assert!(sql_changes_metadata("CREATE TABLE t (id INT)"));
    assert!(sql_changes_metadata("SELECT 1; DROP TABLE t"));
    assert!(sql_changes_metadata("-- comment\nALTER TABLE t ADD c INT"));
    assert!(sql_changes_metadata("/* x */ truncate table t"));
    assert!(!sql_changes_metadata("SELECT * FROM t"));
    assert!(!sql_changes_metadata("INSERT INTO t VALUES (1)"));
    assert!(!sql_changes_metadata(""));
}

#[test]
fn metadata_lazy_slices() {
    let tree = vec![TreeNode::new("app", "database").with_children(vec![
        TreeNode::new("public", "schema").with_children(vec![
            TreeNode::new("users", "table").with_children(vec![
                TreeNode::new("id", "column"),
                TreeNode::new("name", "column"),
            ]),
        ]),
        TreeNode::new("orders", "table").lazy(),
    ])];
    let dbs = slice_databases(&tree);
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0].children.len(), 1); // 只留 schema 名
    assert!(dbs[0].has_children);
    let tables = slice_tables(&tree, Some("app"), Some("public"));
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].column_count, Some(2));
    assert!(tables[0].children.is_empty());
    let cols = slice_columns(&tree, Some("app"), Some("public"), "users");
    assert_eq!(cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "name"]);
    assert!(slice_tables(&tree, Some("missing"), None).is_empty());
}

#[test]
fn connection_params_carries_asset_id() {
    let mut asset = lm_core::Asset::new("x", lm_core::AssetKind::Redis);
    asset.id = "id-123".to_string();
    assert_eq!(
        ConnectionParams::from(&asset).asset_id.as_deref(),
        Some("id-123")
    );
    asset.id = String::new();
    assert_eq!(ConnectionParams::from(&asset).asset_id, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conn_cache_single_flight_concurrent_miss() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let cache = std::sync::Arc::new(ConnCache::<String>::new(16));
    let params = ConnectionParams {
        asset_id: Some("asset-sf".to_string()),
        host: Some("db.example.com".to_string()),
        ..Default::default()
    };
    let creates = std::sync::Arc::new(AtomicUsize::new(0));
    let mut join = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let cache = cache.clone();
        let params = params.clone();
        let creates = creates.clone();
        join.spawn(async move {
            cache
                .get_or_create(&params, || async {
                    creates.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                    Ok::<_, String>("pool-1".to_string())
                })
                .await
        });
    }
    while let Some(done) = join.join_next().await {
        assert_eq!(done.unwrap().unwrap(), "pool-1");
    }
    assert_eq!(creates.load(Ordering::SeqCst), 1, "50 并发 miss 只建一个池");

    // 同资产不同指纹是另一个键，独立创建不串用
    let mut other = params.clone();
    other.host = Some("other.example.com".to_string());
    let value = cache
        .get_or_create(&other, || async { Ok::<_, String>("pool-2".to_string()) })
        .await
        .unwrap();
    assert_eq!(value, "pool-2");
    assert_eq!(cache.get(&params).as_deref(), Some("pool-1"));

    // create 失败不缓存，下一次可重试成功
    let failing = ConnectionParams {
        asset_id: Some("asset-fail".to_string()),
        ..Default::default()
    };
    let err = cache
        .get_or_create(&failing, || async { Err::<String, _>("boom".to_string()) })
        .await;
    assert!(err.is_err());
    let ok = cache
        .get_or_create(&failing, || async { Ok::<_, String>("recovered".to_string()) })
        .await
        .unwrap();
    assert_eq!(ok, "recovered");

    // evict 按资产前缀清全部参数版本（命令层只有 id 时也能真失效）
    let id_only = ConnectionParams {
        asset_id: Some("asset-sf".to_string()),
        ..Default::default()
    };
    assert!(cache.evict(&id_only));
    assert!(cache.get(&params).is_none());
    assert!(cache.get(&other).is_none());
}
