//! sync 结构拉取各方言 + 数据对比深度分支：SQL 匹配假驱动。

use super::tests_common::*;
use super::*;

/// 按 SQL 子串匹配返回行；未匹配返回空结果。fail_contains 命中则报错。
struct MatchDriver {
    kind: &'static str,
    rules: Vec<(&'static str, Vec<Vec<Value>>)>,
    fail_contains: Option<&'static str>,
    pages: Mutex<VecDeque<TablePage>>,
}

impl MatchDriver {
    fn new(kind: &'static str) -> Self {
        MatchDriver {
            kind,
            rules: Vec::new(),
            fail_contains: None,
            pages: Mutex::new(VecDeque::new()),
        }
    }
    fn rule(mut self, needle: &'static str, rows: Vec<Vec<Value>>) -> Self {
        self.rules.push((needle, rows));
        self
    }
}

#[async_trait::async_trait]
impl DbDriver for MatchDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(vec![])
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        _s: Option<&str>,
        _t: &str,
        _page: u32,
        _size: u32,
    ) -> Result<TablePage> {
        Ok(self.pages.lock().unwrap().pop_front().unwrap_or_default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        if self.fail_contains.is_some_and(|n| sql.contains(n)) {
            return Err(DbError::Query("boom".into()));
        }
        // 按语句签名精确匹配：多条规则命中时取最长（最具体）的一条，
        // 避免 "sys.tables t" 这类宽泛子串抢走索引/外键查询（审计附录）。
        let best = self.rules.iter()
            .filter(|(needle, _)| sql.contains(needle))
            .max_by_key(|(needle, _)| needle.len());
        if let Some((_, rows)) = best {
            return Ok(vec![QueryResult::new(vec!["c".into()], rows.clone())]);
        }
        Ok(vec![QueryResult::new(vec!["c".into()], vec![])])
    }
}

fn params() -> ConnectionParams {
    ConnectionParams {
        host: Some("h".into()),
        database: Some("app".into()),
        ..Default::default()
    }
}

#[test]
fn fetch_sqlserver_duckdb_clickhouse() {
    // SQLServer：类型长度/精度/max、索引、外键、畸形行
    let d = MatchDriver::new("sql_server")
        // 列查询独有签名（JOIN sys.types + 表注释 tep）；索引/外键查询
        // 也含 sys.tables t，不能用它作列查询的匹配键
        .rule("JOIN sys.types ty", vec![
            vec![json!("users"), json!("id"), json!("bigint"), json!(8), json!(19), json!(0), json!(false), json!(null), json!(true), json!(1), json!("主键"), json!("用户表")],
            vec![json!("users"), json!("name"), json!("nvarchar"), json!(200), json!(0), json!(0), json!(true), json!("('x')"), json!(false), json!(0), json!(null), json!("用户表")],
            vec![json!("users"), json!("bio"), json!("nvarchar"), json!(-1), json!(0), json!(0), json!(true), json!(null), json!(false), json!(0), json!(""), json!("用户表")],
            vec![json!("users"), json!("amount"), json!("decimal"), json!(9), json!(10), json!(2), json!(true), json!(null), json!(false), json!(0), json!(null), json!("用户表")],
            vec![json!("users"), json!("org_id"), json!("bigint"), json!(8), json!(19), json!(0), json!(true), json!(null), json!(false), json!(0), json!(null), json!("用户表")],
            vec![json!("orgs"), json!("id"), json!("bigint"), json!(8), json!(19), json!(0), json!(false), json!(null), json!(true), json!(1), json!(null), json!(null)],
            vec![json!(null), json!("x"), json!("int"), json!(4), json!(10), json!(0), json!(true), json!(null), json!(false), json!(0), json!(null), json!(null)],
        ])
        .rule("FROM sys.indexes i", vec![
            vec![json!("users"), json!("idx_name"), json!(true), json!("name")],
            vec![json!("users"), json!("idx_name"), json!(true), json!("org_id")],
            vec![json!("ghost"), json!("idx_g"), json!(false), json!("x")],
            vec![json!("users"), json!(null), json!(false), json!("x")],
        ])
        .rule("FROM sys.foreign_keys fk", vec![
            vec![json!("users"), json!("fk_org"), json!("org_id"), json!("orgs"), json!("id"), json!("CASCADE"), json!("NO_ACTION")],
            vec![json!("users"), json!("fk_org"), json!("org_id"), json!("orgs"), json!("id"), json!("CASCADE"), json!("NO_ACTION")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "sql_server", None)).unwrap();
    assert_eq!(info.database, "dbo");
    let users = info.table("users").unwrap();
    assert_eq!(users.columns.len(), 5);
    assert!(users.columns[1].data_type.contains("100"));
    assert!(users.columns[2].data_type.contains("max"));
    assert!(users.columns[3].data_type.contains("10,2"));
    assert!(users.columns[0].auto_increment && users.columns[0].primary_key);
    assert_eq!(users.comment.as_deref(), Some("用户表"), "表注释应从 tep 列落入");
    assert_eq!(users.columns[0].comment.as_deref(), Some("主键"));
    assert_eq!(users.indexes[0].columns.len(), 2);
    assert_eq!(users.foreign_keys[0].columns.len(), 2);
    assert!(!info.logical_relations.is_empty());

    // DuckDB：约束 PK/FK/UNIQUE/其他、索引、名称列表两种形态
    let d = MatchDriver::new("duckdb")
        .rule("information_schema.columns", vec![
            vec![json!("users"), json!("id"), json!("BIGINT"), json!("NO"), json!(null)],
            vec![json!("users"), json!("org_id"), json!("BIGINT"), json!("YES"), json!("0")],
            vec![json!("users"), json!("email"), json!("VARCHAR"), json!("YES"), json!(null)],
            vec![json!(null), json!("x"), json!("INT"), json!("YES"), json!(null)],
        ])
        .rule("duckdb_constraints", vec![
            vec![json!("users"), json!("PRIMARY KEY"), json!(["id"]), json!(null), json!(null)],
            vec![json!("users"), json!("FOREIGN KEY"), json!("[org_id]"), json!("orgs"), json!("['id']")],
            vec![json!("users"), json!("UNIQUE"), json!("[email]"), json!(null), json!(null)],
            vec![json!("users"), json!("CHECK"), json!("[id]"), json!(null), json!(null)],
            vec![json!("ghost"), json!("PRIMARY KEY"), json!(["id"]), json!(null), json!(null)],
            vec![json!(null), json!("PRIMARY KEY"), json!(["id"]), json!(null), json!(null)],
        ])
        .rule("duckdb_indexes", vec![
            vec![json!("users"), json!("idx_email"), json!(false), json!("[email]")],
            vec![json!("users"), json!("idx_email"), json!(false), json!("[email]")],
            vec![json!(null), json!("x"), json!(false), json!("[]")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "duckdb", Some("main"))).unwrap();
    let users = info.table("users").unwrap();
    assert!(users.columns[0].primary_key && !users.columns[0].nullable);
    assert_eq!(users.foreign_keys.len(), 1);
    assert_eq!(users.indexes.len(), 2);
    // 约束/索引查询失败容忍
    let mut d2 = MatchDriver::new("duckdb")
        .rule("information_schema.columns", vec![vec![json!("t"), json!("id"), json!("INT"), json!("YES"), json!(null)]]);
    d2.fail_contains = Some("duckdb_");
    let info = block_on(fetch_schema(&d2, &params(), "duckdb", None)).unwrap();
    assert_eq!(info.tables.len(), 1);

    // ClickHouse：表/列/排序键主键/Nullable/默认种类/跳数索引
    let d = MatchDriver::new("clickhouse")
        .rule("system.tables", vec![
            vec![json!("events"), json!("MergeTree"), json!("事件"), json!("id, ts"), json!("id"), json!("toYYYYMM(ts)")],
            vec![json!(null), json!("x"), json!(null), json!(""), json!(""), json!("")],
        ])
        .rule("system.columns", vec![
            vec![json!("events"), json!("id"), json!("Int64"), json!(""), json!(""), json!(""), json!(0)],
            vec![json!("events"), json!("ts"), json!("DateTime"), json!("DEFAULT"), json!("now()"), json!("时间"), json!(0)],
            vec![json!("events"), json!("name"), json!("Nullable(String)"), json!("MATERIALIZED"), json!("'x'"), json!(null), json!(0)],
            vec![json!("events"), json!("calc"), json!("Int64"), json!("ALIAS"), json!("id+1"), json!(null), json!(1)],
            vec![json!("ghost"), json!("x"), json!("Int64"), json!(""), json!(""), json!(null), json!(0)],
        ])
        .rule("data_skipping_indices", vec![
            vec![json!("events"), json!("idx_name"), json!("bloom_filter"), json!("name")],
            vec![json!(null), json!("x"), json!("set"), json!("y")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "clickhouse", None)).unwrap();
    let events = info.table("events").unwrap();
    assert_eq!(events.engine.as_deref(), Some("MergeTree"));
    assert!(events.columns[0].primary_key); // sorting key
    assert!(events.columns[2].nullable);
    assert_eq!(events.columns[1].default.as_deref(), Some("now()"));
    assert_eq!(events.indexes.len(), 1);
}

#[test]
fn fetch_doris_tdengine_cassandra() {
    for kind in ["doris", "starrocks"] {
        let d = MatchDriver::new(kind)
            .rule("information_schema.COLUMNS", vec![
                vec![json!("t"), json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!("主键")],
                vec![json!("t"), json!("v"), json!("bigint"), json!("YES"), json!("0"), json!(""), json!(null)],
                vec![json!(null), json!("x"), json!("int"), json!("YES"), json!(null), json!(""), json!(null)],
            ])
            .rule("SHOW CREATE TABLE", vec![vec![json!("t"), json!("CREATE TABLE t (...) UNIQUE KEY(id) DISTRIBUTED BY HASH(id)")]]);
        let info = block_on(fetch_schema(&d, &params(), kind, None)).unwrap();
        assert_eq!(info.table("t").unwrap().engine.as_deref(), Some("UNIQUE KEY"), "{kind}");
    }
    // Doris 无库报错
    let d = MatchDriver::new("doris");
    let p = ConnectionParams::default();
    assert!(block_on(fetch_schema(&d, &p, "doris", None)).is_err());
    // SHOW CREATE 失败容忍
    let mut d = MatchDriver::new("doris")
        .rule("information_schema.COLUMNS", vec![vec![json!("t"), json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!(null)]]);
    d.fail_contains = Some("SHOW CREATE");
    assert!(block_on(fetch_schema(&d, &params(), "doris", None)).is_ok());

    // TDengine：超级表/子表/标签列
    let d = MatchDriver::new("tdengine")
        .rule("ins_tables", vec![
            vec![json!("meters"), json!("SUPER_TABLE"), json!("")],
            vec![json!("meter_1"), json!("CHILD_TABLE"), json!("meters")],
            vec![json!(null), json!("x"), json!("")],
        ])
        .rule("ins_columns", vec![
            vec![json!("meters"), json!("ts"), json!("TIMESTAMP"), json!(8), json!("")],
            vec![json!("meters"), json!("v"), json!("FLOAT"), json!(4), json!("值")],
            vec![json!("meters"), json!("device"), json!("TAG"), json!(64), json!("")],
            vec![json!("ghost"), json!("x"), json!("INT"), json!(4), json!(null)],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "tdengine", None)).unwrap();
    let meters = info.table("meters").unwrap();
    assert!(meters.columns[0].primary_key);
    assert_eq!(meters.columns[2].comment.as_deref(), Some("标签列"));
    assert!(info.logical_relations.iter().any(|r| r.from_table == "meter_1"));
    let d = MatchDriver::new("tdengine");
    assert!(block_on(fetch_schema(&d, &ConnectionParams::default(), "tdengine", None)).is_err());

    // Cassandra：分区/聚类/普通列排序、索引 options
    let d = MatchDriver::new("cassandra")
        .rule("system_schema.columns", vec![
            vec![json!("users"), json!("created"), json!("timestamp"), json!("clustering"), json!(0)],
            vec![json!("users"), json!("id"), json!("uuid"), json!("partition_key"), json!(0)],
            vec![json!("users"), json!("name"), json!("text"), json!("regular"), json!(-1)],
            vec![json!(null), json!("x"), json!("text"), json!("regular"), json!(0)],
        ])
        .rule("system_schema.indexes", vec![
            vec![json!("users"), json!("idx_name"), json!({"target": "name"})],
            vec![json!("users"), json!("idx_none"), json!({})],
            vec![json!(null), json!("x"), json!({})],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "cassandra", Some("ks"))).unwrap();
    let users = info.table("users").unwrap();
    assert_eq!(users.columns.len(), 3);
    assert_eq!(users.indexes.len(), 2);
    assert_eq!(users.indexes[0].columns, vec!["name"]);
    let d = MatchDriver::new("cassandra");
    assert!(block_on(fetch_schema(&d, &ConnectionParams::default(), "cassandra", None)).is_err());
}

#[test]
fn fetch_mongo_es_redis() {
    // Mongo：集合采样字段类型合并/出现率
    let d = MatchDriver::new("mongo")
        .rule("getCollectionNames", vec![vec![json!("users")], vec![json!("empty")], vec![json!(null)]])
        .rule("users.aggregate", vec![
            vec![json!({"_id": 1, "name": "a", "age": 30, "score": 1.5, "ok": true, "tags": [], "meta": {}, "nothing": null})],
            vec![json!({"_id": 2, "name": "b", "age": "old"})],
            vec![json!("not-object")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "mongo", None)).unwrap();
    let users = info.table("users").unwrap();
    assert!(users.columns.iter().any(|c| c.name == "_id" && c.primary_key));
    assert!(users.columns.iter().any(|c| c.name == "age" && c.data_type.contains('|')));
    assert!(info.table("empty").is_some());
    let d = MatchDriver::new("mongo");
    assert!(block_on(fetch_schema(&d, &ConnectionParams::default(), "mongo", None)).is_err());

    // ES：mapping 嵌套字段、系统索引跳过
    let d = MatchDriver::new("elasticsearch").rule("GET /_mapping", vec![vec![json!({
        "users": {"mappings": {"properties": {
            "name": {"type": "keyword"},
            "addr": {"properties": {"city": {"type": "text"}}},
            "_id": {"type": "keyword"}
        }}},
        ".internal": {"mappings": {"properties": {"x": {"type": "long"}}}},
        "logs": {}
    })]]);
    let info = block_on(fetch_schema(&d, &params(), "elasticsearch", None)).unwrap();
    assert!(info.table(".internal").is_none());
    let users = info.table("users").unwrap();
    assert!(users.columns.iter().any(|c| c.name == "addr.city"));
    assert!(info.table("logs").is_some());
    // ES 空结果
    let d = MatchDriver::new("elasticsearch");
    assert!(block_on(fetch_schema(&d, &params(), "elasticsearch", None)).unwrap().tables.is_empty());

    // Redis：SCAN 两页、key 前缀分组、逐行形态
    struct ScanDriver {
        calls: Mutex<usize>,
    }
    #[async_trait::async_trait]
    impl DbDriver for ScanDriver {
        fn kind(&self) -> &'static str {
            "redis"
        }
        async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
            Ok(())
        }
        async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
            Ok(vec![])
        }
        async fn table_page(&self, _p: &ConnectionParams, _s: Option<&str>, _t: &str, _a: u32, _b: u32) -> Result<TablePage> {
            Ok(TablePage::default())
        }
        async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            let rows = if sql.contains("SCAN 0") {
                vec![vec![json!("5"), json!(["user:1", "user:2", "order/9"])]]
            } else {
                vec![vec![json!(0), json!("session-abc")], vec![json!(true)]]
            };
            Ok(vec![QueryResult::new(vec!["c".into()], rows)])
        }
    }
    let d = ScanDriver { calls: Mutex::new(0) };
    let info = block_on(fetch_schema(&d, &params(), "redis", Some("2"))).unwrap();
    assert_eq!(info.database, "2");
    assert!(info.table("user").is_some());
    assert!(info.table("order").is_some());
    assert!(info.table("session").is_some());
}

#[test]
fn fetch_mysql_pg_sqlite_errors_and_shapes() {
    // MySQL 无库 DATABASE() 为空/有值、库不存在
    let d = MatchDriver::new("mysql");
    assert!(block_on(fetch_schema(&d, &ConnectionParams::default(), "mysql", None)).is_err());
    let d = MatchDriver::new("mysql").rule("DATABASE()", vec![vec![json!("app")]]);
    assert!(block_on(fetch_schema(&d, &ConnectionParams::default(), "mysql", None)).is_err()); // SCHEMATA 空
    // MySQL 全形状
    let d = MatchDriver::new("mysql")
        .rule("SCHEMATA", vec![vec![json!("app")]])
        .rule("information_schema.COLUMNS", vec![
            vec![json!("users"), json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!("auto_increment"), json!("主键")],
            vec![json!("users"), json!("name"), json!("varchar(99)"), json!("YES"), json!("anon"), json!(""), json!(""), json!("")],
            vec![json!(null), json!("x"), json!("int"), json!("YES"), json!(null), json!(""), json!(""), json!(null)],
        ])
        .rule("STATISTICS", vec![
            vec![json!("users"), json!("idx_name"), json!(0), json!("name")],
            vec![json!("users"), json!("idx_expr"), json!(1), json!(null)],
        ])
        .rule("KEY_COLUMN_USAGE", vec![
            vec![json!("users"), json!("fk1"), json!("id"), json!("orgs"), json!("id"), json!("CASCADE"), json!("RESTRICT")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "mysql", None)).unwrap();
    assert!(info.table("users").unwrap().columns[0].auto_increment);
    assert_eq!(info.table("users").unwrap().indexes.len(), 1);

    // Postgres schema 不存在/全形状/动作码
    let d = MatchDriver::new("postgres");
    assert!(block_on(fetch_schema(&d, &params(), "postgres", Some("nope"))).is_err());
    let d = MatchDriver::new("postgres")
        .rule("pg_namespace WHERE", vec![vec![json!("public")]])
        .rule("format_type", vec![
            vec![json!("users"), json!("id"), json!("integer"), json!(true), json!("nextval('s')"), json!(""), json!("主键"), json!(true)],
            vec![json!("users"), json!("uid"), json!("bigint"), json!(false), json!(null), json!("d"), json!(null), json!(false)],
            vec![json!(null), json!("x"), json!("int"), json!(false), json!(null), json!(""), json!(null), json!(false)],
        ])
        .rule("pg_index", vec![vec![json!("users"), json!("idx_uid"), json!(true), json!("uid")]])
        .rule("pg_constraint", vec![
            vec![json!("users"), json!("fk1"), json!("uid"), json!("orgs"), json!("id"), json!("c"), json!("n")],
            vec![json!("users"), json!("fk2"), json!("uid"), json!("orgs"), json!("id"), json!("d"), json!("r")],
            vec![json!("users"), json!("fk3"), json!("uid"), json!("orgs"), json!("id"), json!("a"), json!("x")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "postgres", None)).unwrap();
    let users = info.table("users").unwrap();
    assert!(users.columns[0].auto_increment && users.columns[1].auto_increment);
    assert_eq!(users.foreign_keys.len(), 3);

    // SQLite 附加库不存在/全形状/FK ref 补齐
    let d = MatchDriver::new("sqlite").rule("database_list", vec![vec![json!(0), json!("main"), json!("")]]);
    assert!(block_on(fetch_schema(&d, &params(), "sqlite", Some("attached"))).is_err());
    let d = MatchDriver::new("sqlite")
        .rule("database_list", vec![vec![json!(0), json!("main"), json!("")], vec![json!(2), json!("aux"), json!("/tmp/a.db")]])
        .rule("pragma_table_info", vec![
            vec![json!("orgs"), json!("id"), json!("INTEGER"), json!(0), json!(null), json!(1), json!("CREATE TABLE orgs (id INTEGER PRIMARY KEY AUTOINCREMENT)")],
            vec![json!("users"), json!("id"), json!("INTEGER"), json!(1), json!(null), json!(1), json!("CREATE TABLE users (id INTEGER PRIMARY KEY, org_id INTEGER)")],
            vec![json!("users"), json!("org_id"), json!("INTEGER"), json!(0), json!("0"), json!(0), json!("CREATE TABLE users (id INTEGER PRIMARY KEY, org_id INTEGER)")],
            vec![json!(null), json!("x"), json!("TEXT"), json!(0), json!(null), json!(0), json!("")],
        ])
        .rule("pragma_index_list", vec![
            vec![json!("users"), json!("idx_org"), json!(0), json!("org_id")],
            vec![json!("users"), json!("idx_expr"), json!(1), json!(null)],
        ])
        .rule("pragma_foreign_key_list", vec![
            vec![json!("users"), json!(0), json!("orgs"), json!("org_id"), json!(null), json!("CASCADE"), json!("NO ACTION")],
        ]);
    let info = block_on(fetch_schema(&d, &params(), "sqlite", Some("aux"))).unwrap();
    assert_eq!(info.database, "aux");
    assert!(info.table("orgs").unwrap().columns[0].auto_increment);
    assert_eq!(info.table("users").unwrap().foreign_keys[0].ref_columns, vec!["id"]);
}

// ---------------------------------------------------------------- data compare

fn page_driver(kind: &'static str, pages: Vec<TablePage>) -> MatchDriver {
    let d = MatchDriver::new(kind);
    *d.pages.lock().unwrap() = pages.into();
    d
}

fn tpage(columns: &[&str], rows: Vec<Vec<Value>>) -> TablePage {
    TablePage::new(
        columns.iter().map(|s| s.to_string()).collect(),
        rows.clone(),
        rows.len() as i64,
    )
}

#[test]
fn compare_table_data_branches() {
    let p = params();
    let src_schema = schema_info("app", vec![table("users", vec![pk_col("id", "bigint"), col("name", "varchar(99)")])]);
    let tgt_schema = src_schema.clone();
    let run = |src_pages: Vec<TablePage>, tgt_pages: Vec<TablePage>, kind: &'static str, allow: bool, s: &SchemaInfo, t: &SchemaInfo, table_name: &str| {
        let src = page_driver(kind, src_pages);
        let tgt = page_driver(kind, tgt_pages);
        block_on(compare_table_data(&src, &p, &tgt, &p, kind, Some("app"), Some("app"), table_name, s, t, allow)).unwrap()
    };
    // 增删改 + 空主键行跳过（审计附录：逐操作类型断言，不只数总数。
    // 源 id=1 相同、id=2 更新、id=4 新增、空主键跳过；目标独有 id=3 删除）
    let diff = run(
        vec![tpage(&["id", "name"], vec![
            vec![json!(1), json!("a")], vec![json!(2), json!("b2")],
            vec![json!(4), json!("d")], vec![json!(null), json!("x")],
        ])],
        vec![tpage(&["id", "name"], vec![vec![json!(1), json!("a")], vec![json!(2), json!("b")], vec![json!(3), json!("c")]])],
        "mysql", false, &src_schema, &tgt_schema, "users",
    );
    assert_eq!(diff.items.len(), 3);
    // 执行顺序删 -> 改 -> 插（避免唯一键冲突），每类恰一项
    let cats: Vec<&str> = diff.items.iter().map(|i| i.category.as_str()).collect();
    assert_eq!(cats, ["delete_row", "update_row", "insert_row"]);
    // 真实影响：SQL 必须指向正确的行与新值
    assert!(diff.items[0].sql.contains("DELETE") && diff.items[0].sql.contains("`id` = 3"),
        "{}", diff.items[0].sql);
    assert!(diff.items[1].sql.contains("UPDATE")
        && diff.items[1].sql.contains("'b2'") && diff.items[1].sql.contains("`id` = 2"),
        "{}", diff.items[1].sql);
    assert!(diff.items[1].description.contains("变化列：name"), "{}", diff.items[1].description);
    assert!(diff.items[2].sql.contains("INSERT") && diff.items[2].sql.contains("(4, 'd')"),
        "{}", diff.items[2].sql);
    // 相同行 id=1 与空主键行不得产生任何同步项
    assert!(diff.items.iter().all(|i| !i.sql.contains("`id` = 1") && !i.sql.contains("'x'")));
    let warning = diff.warning.expect("空主键行应有警告");
    assert!(warning.contains("主键为空"), "{warning}");
    // 重复主键拒绝
    let diff = run(
        vec![tpage(&["id", "name"], vec![vec![json!(1), json!("a")], vec![json!(1), json!("a2")]])],
        vec![tpage(&["id", "name"], vec![])],
        "mysql", false, &src_schema, &tgt_schema, "users",
    );
    assert!(diff.items.is_empty() && diff.warning.is_some());
    // 表不存在两边/一边
    let empty = schema_info("app", vec![]);
    let diff = run(vec![], vec![], "mysql", false, &empty, &empty, "users");
    assert!(diff.warning.is_some());
    let diff = run(vec![], vec![], "mysql", false, &src_schema, &empty, "users");
    assert_eq!(diff.primary_key, vec!["id"]);
    // 无共有列
    let other = schema_info("app", vec![table("users", vec![col("zzz", "int")])]);
    let diff = run(vec![], vec![], "mysql", false, &src_schema, &other, "users");
    assert!(diff.items.is_empty());
    // 目标缺列警告但继续
    let tgt_missing = schema_info("app", vec![table("users", vec![pk_col("id", "bigint")])]);
    let diff = run(
        vec![tpage(&["id"], vec![vec![json!(1)]])],
        vec![tpage(&["id"], vec![])],
        "mysql", false, &src_schema, &tgt_missing, "users",
    );
    assert_eq!(diff.items.len(), 1);
    assert!(diff.warning.is_some());
    // 主键不一致/目标无主键
    let tgt_pk2 = schema_info("app", vec![table("users", vec![col("id", "bigint"), pk_col("name", "varchar(99)")])]);
    let diff = run(vec![], vec![], "mysql", false, &src_schema, &tgt_pk2, "users");
    assert!(diff.items.is_empty() && diff.warning.is_some());
    let tgt_nopk = schema_info("app", vec![table("users", vec![col("id", "bigint"), col("name", "varchar(99)")])]);
    let diff = run(vec![], vec![], "mysql", false, &src_schema, &tgt_nopk, "users");
    assert!(diff.items.is_empty());
    // 源无主键用目标主键
    let src_nopk = schema_info("app", vec![table("users", vec![col("id", "bigint"), col("name", "varchar(99)")])]);
    let diff = run(
        vec![tpage(&["id", "name"], vec![vec![json!(1), json!("a")]])],
        vec![tpage(&["id", "name"], vec![])],
        "mysql", false, &src_nopk, &tgt_schema, "users",
    );
    assert_eq!(diff.items.len(), 1);
    // 无主键不允许/允许全量替换（SQL + mongo/es/redis）
    let both_nopk = src_nopk.clone();
    let diff = run(vec![], vec![], "mysql", false, &src_nopk, &both_nopk, "users");
    assert!(diff.items.is_empty());
    for kind in ["mysql", "postgres", "mongo", "elasticsearch", "redis"] {
        let diff = run(
            vec![tpage(&["id", "name"], vec![vec![json!(1), json!("a")]])],
            vec![],
            kind, true, &src_nopk, &both_nopk, "users",
        );
        assert_eq!(diff.items.len(), 1, "{kind}");
        assert_eq!(diff.items[0].category, "full_replace");
    }
    // 主键列目标缺失
    let tgt_no_id = schema_info("app", vec![table("users", vec![col("name", "varchar(99)")])]);
    let diff = run(vec![], vec![], "mysql", true, &src_schema, &tgt_no_id, "users");
    assert!(diff.items.is_empty() && diff.warning.is_some());
}

#[test]
fn compare_data_entry_and_fetch_all_rows() {
    let p = params();
    // 未知 kind
    let src = MatchDriver::new("oracle");
    let tgt = MatchDriver::new("oracle");
    assert!(block_on(compare_data(&src, &p, &tgt, &p, "oracle", None, None, &[], false)).is_err());
    // MySQL 全链路：fetch_schema 两边 + 指定表去重/空白过滤
    let mk = || {
        let d = MatchDriver::new("mysql")
            .rule("SCHEMATA", vec![vec![json!("app")]])
            .rule("information_schema.COLUMNS", vec![
                vec![json!("users"), json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!(""), json!(null)],
            ]);
        *d.pages.lock().unwrap() = vec![tpage(&["id"], vec![vec![json!(1)]])].into();
        d
    };
    let src = mk();
    let tgt = mk();
    let diffs = block_on(compare_data(
        &src, &p, &tgt, &p, "mysql", Some("app"), Some("app"),
        &["users".into(), "USERS".into(), " ".into()], false,
    )).unwrap();
    assert_eq!(diffs.len(), 1);
    // tables 为空用源全部表
    let src = mk();
    let tgt = mk();
    let diffs = block_on(compare_data(&src, &p, &tgt, &p, "mysql", Some("app"), Some("app"), &[], false)).unwrap();
    assert_eq!(diffs.len(), 1);
}

#[test]
fn fetch_duckdb_catalog_lock_filters_schema_queries() {
    // R07：显式 catalog 时结构查询必须带 catalog 过滤，
    // 否则同名 schema 的其他附加库会串表。规则按过滤子串匹配，
    // 过滤缺失则拿不到行、断言失败。
    let d = MatchDriver::new("duckdb")
        .rule("table_catalog = 'analytics'", vec![
            vec![json!("users"), json!("id"), json!("BIGINT"), json!("NO"), json!(null)],
        ])
        .rule("database_name = 'analytics'", vec![
            vec![json!("users"), json!("用户表")],
        ]);
    let info = block_on(fetch_schema_with_database(
        &d, &params(), "duckdb", Some("main"), Some("analytics"),
    ))
    .unwrap();
    let users = info.table("users").expect("catalog 过滤后应拉到 users");
    assert_eq!(users.comment.as_deref(), Some("用户表"));
}
