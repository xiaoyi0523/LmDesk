use super::*;

// ---------------------------------------------------------------- 驱动默认实现

pub(super) struct FakeDriver {
    pub(super) kind: &'static str,
    pub(super) fail: bool,
    pub(super) executed: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl DbDriver for FakeDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        if self.fail {
            Err(DbError::Connection("down".into()))
        } else {
            Ok(())
        }
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        if self.fail {
            Err(DbError::Query("tree fail".into()))
        } else {
            Ok(sample_tree())
        }
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        _s: Option<&str>,
        _t: &str,
        _page: u32,
        _size: u32,
    ) -> Result<TablePage> {
        Ok(TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.executed.lock().unwrap().push(sql.to_string());
        if self.fail {
            return Err(DbError::Query("exec fail".into()));
        }
        Ok(vec![QueryResult::new(
            vec!["database".into(), "schema".into(), "name".into(), "kind".into()],
            vec![
                vec![json!("app"), json!(null), json!("users"), json!("table")],
                vec![json!("app"), json!(null), json!("user_roles"), json!("table")],
                vec![json!("app"), json!(null), json!("orders"), json!("table")],
            ],
        )])
    }
}

pub(super) fn fake(kind: &'static str) -> FakeDriver {
    FakeDriver {
        kind,
        fail: false,
        executed: Arc::new(Mutex::new(Vec::new())),
    }
}

#[test]
pub(super) fn driver_default_methods_via_fake() {
    let d = fake("mysql");
    let p = params(json!({}));
    assert_eq!(block_on(d.list_databases(&p)).unwrap().len(), 3);
    assert_eq!(
        block_on(d.list_tables(&p, Some("app"), Some("public")))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        block_on(d.list_columns(&p, None, None, "users"))
            .unwrap()
            .len(),
        2
    );
    assert!(block_on(d.open_session(&p)).is_err());
    assert!(block_on(d.cancel_server_query(&p, "1")).is_err());
    // execute_limited 截断
    let limited = block_on(d.execute_limited(&p, "SELECT", 2)).unwrap();
    assert_eq!(limited[0].rows.len(), 2);
    assert!(limited[0].truncated);
    // search_objects 默认实现
    let hits = block_on(d.search_objects(&p, "user", 10)).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].name, "user_roles");
    // 不支持搜索的种类
    let mongo = fake("mongo");
    assert!(block_on(mongo.search_objects(&p, "x", 10)).is_err());
    // 失败驱动透传错误
    let bad = FakeDriver {
        kind: "mysql",
        fail: true,
        executed: Arc::new(Mutex::new(Vec::new())),
    };
    assert!(block_on(bad.list_databases(&p)).is_err());
    assert!(block_on(bad.execute_limited(&p, "SELECT", 1)).is_err());
    assert!(block_on(bad.search_objects(&p, "user", 10)).is_err());
}

pub(super) struct FakeSession {
    pub(super) kind: &'static str,
    pub(super) log: Vec<String>,
    pub(super) fail: bool,
}

#[async_trait::async_trait]
impl DbSession for FakeSession {
    fn server_id(&self) -> Option<String> {
        Some("42".into())
    }
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        self.log.push(sql.to_string());
        if self.fail {
            return Err(DbError::Query("sess fail".into()));
        }
        Ok(vec![QueryResult::new(
            vec!["a".into()],
            vec![vec![json!(1)], vec![json!(2)], vec![json!(3)]],
        )])
    }
}

#[test]
pub(super) fn session_default_methods_all_kinds() {
    for kind in [
        "redis",
        "mongo",
        "elasticsearch",
        "cassandra",
        "tdengine",
        "sql_server",
        "mysql",
        "",
    ] {
        let mut s = FakeSession {
            kind,
            log: Vec::new(),
            fail: false,
        };
        block_on(s.ping()).unwrap();
        assert_eq!(s.log.len(), 1, "{kind}");
        let state = s.state();
        assert_eq!(state.kind, kind);
        assert_eq!(state.server_id.as_deref(), Some("42"));
        assert!(state.connected);
    }
    let mut s = FakeSession {
        kind: "postgres",
        log: Vec::new(),
        fail: false,
    };
    block_on(s.begin()).unwrap();
    block_on(s.commit()).unwrap();
    block_on(s.rollback()).unwrap();
    assert_eq!(s.log, vec!["BEGIN", "COMMIT", "ROLLBACK"]);
    let limited = block_on(s.execute_limited("SELECT", 1)).unwrap();
    assert_eq!(limited[0].rows.len(), 1);
    assert!(block_on(s.execute_prepared_batch("INSERT", vec![])).is_err());
    block_on(s.close()).unwrap();
    // 默认 server_id/kind：最小实现
    struct Bare;
    #[async_trait::async_trait]
    impl DbSession for Bare {
        async fn execute(&mut self, _sql: &str) -> Result<Vec<QueryResult>> {
            Ok(vec![])
        }
    }
    let mut bare = Bare;
    assert_eq!(bare.server_id(), None);
    assert_eq!(bare.kind(), "");
    assert_eq!(bare.state().kind, "");
    block_on(bare.ping()).unwrap();
}

// ---------------------------------------------------------------- 搜索

#[test]
pub(super) fn search_sort_parse_sql_matrix() {
    let obj = |name: &str| SearchObject {
        database: None,
        schema: None,
        name: name.into(),
        kind: "table".into(),
    };
    let hits = sort_search_objects(vec![obj("xuser"), obj("users"), obj("user"), obj("USER2"), obj("other")], "user", 10);
    assert_eq!(hits[0].name, "user");
    assert_eq!(hits[1].name, "USER2");
    assert_eq!(hits.len(), 5);
    let hits = sort_search_objects(vec![obj("a"), obj("ab"), obj("abc")], "", 2);
    assert_eq!(hits.len(), 2);
    let hits = sort_search_objects(vec![obj("a")], "a", 0); // limit 夹到 1
    assert_eq!(hits.len(), 1);

    // parse：空单元格/缺 kind/数字单元格
    let results = vec![QueryResult::new(
        vec!["database".into(), "schema".into(), "name".into(), "kind".into()],
        vec![
            vec![json!(""), json!("  "), json!("t1"), json!("")],
            vec![json!(null), json!("pub"), json!("t2"), json!("view")],
            vec![json!(123), json!(null), json!(456), json!("table")],
            vec![json!("db"), json!(null), json!(""), json!("table")],
        ],
    )];
    let parsed = parse_search_objects(&results, "", 10);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].database, None);
    assert_eq!(parsed[0].kind, "table");
    assert_eq!(parsed[1].schema.as_deref(), Some("pub"));
    assert!(parse_search_objects(&[], "x", 10).is_empty());

    for kind in [
        "mysql",
        "mariadb",
        "postgres",
        "postgresql",
        "sqlite",
        "duckdb",
        "sql_server",
        "mssql",
        "clickhouse",
        "doris",
        "starrocks",
        "cassandra",
        "tdengine",
    ] {
        let sql = search_objects_sql(kind, "us'er", 5).unwrap();
        assert!(!sql.is_empty(), "{kind}");
        assert!(!sql.contains("us'er"), "{kind} 应转义: {sql}");
    }
    assert!(search_objects_sql("mysql", "", 5).is_err());
    assert!(search_objects_sql("mongo", "x", 5).is_err());
    assert!(search_objects_sql("redis", "x", 5).is_err());
    assert!(search_objects_sql("elasticsearch", "x", 5).is_err());
    assert!(search_objects_sql("unknown-kind", "x", 5).is_err());
    assert!(search_objects_sql("", "x", 5).is_err());
}

// ---------------------------------------------------------------- 巡检

#[test]
pub(super) fn canonical_and_display_kind_aliases() {
    for (input, want) in [
        ("mysql", "mysql"),
        ("MariaDB", "mysql"),
        (" postgres ", "postgres"),
        ("postgresql", "postgres"),
        ("mssql", "sql_server"),
        ("sqlserver", "sql_server"),
        ("es", "elasticsearch"),
        ("mongodb", "mongo"),
    ] {
        assert_eq!(canonical_kind(input), Some(want), "{input}");
    }
    assert_eq!(canonical_kind(""), None);
    assert_eq!(canonical_kind("oracle"), None);
    assert!(!display_kind("mysql").is_empty());
    assert!(!display_kind("whatever").is_empty());
    assert_eq!(quote_sql_literal("a'b"), "'a''b'");
    assert!(sql_literal("mysql", "a\\b").contains("\\\\"));
    assert_eq!(clean_filter(Some(" x ")), Some("x"));
    assert_eq!(clean_filter(Some("  ")), None);
    assert_eq!(clean_filter(None), None);
}

#[test]
pub(super) fn realtime_and_users_and_indexes_queries_matrix() {
    for kind in [
        "mysql",
        "postgres",
        "sqlite",
        "duckdb",
        "sql_server",
        "clickhouse",
        "doris",
        "starrocks",
        "tdengine",
        "cassandra",
        "elasticsearch",
        "redis",
    ] {
        assert!(!realtime_queries(kind).unwrap().is_empty(), "{kind}");
        assert!(users_query(kind).is_ok(), "{kind}");
        assert!(indexes_query(kind, Some("s"), Some("t")).is_ok(), "{kind}");
        assert!(indexes_query(kind, None, None).is_ok(), "{kind}");
        assert!(indexes_query(kind, Some("s"), None).is_ok(), "{kind}");
        assert!(indexes_query(kind, None, Some("t")).is_ok(), "{kind}");
    }
    assert!(realtime_queries("mongo").is_err());
    assert!(realtime_queries("unknown").is_err());
    assert!(users_query("mongo").is_err());
    assert!(users_query("unknown").is_err());
    assert!(indexes_query("mongo", None, Some("t")).is_err());
    assert!(indexes_query("unknown", None, None).is_err());
    // sqlite/duckdb users 为空串（走账号档案）
    assert_eq!(users_query("sqlite").unwrap(), "");
    assert_eq!(users_query("duckdb").unwrap(), "");
}

#[test]
pub(super) fn inspect_execute_paths_via_fake() {
    let p = params(json!({"database": "app"}));
    let mut p = p;
    p.database = Some("app".into());
    let d = fake("mysql");
    let info = block_on(realtime_info(&d, &p)).unwrap();
    assert!(!info.is_empty());
    // 不支持种类不调用驱动
    let d2 = fake("mongo");
    assert!(block_on(realtime_info(&d2, &p)).is_err());
    assert!(d2.executed.lock().unwrap().is_empty());
    // list_users：mysql 走驱动；sqlite 无档案返回空
    assert!(block_on(list_users(&d, &p)).is_ok());
    let sqlite = fake("sqlite");
    let users = block_on(list_users(&sqlite, &params(json!({})))).unwrap();
    assert_eq!(users[0].rows.len(), 1); // 无档案给当前连接一行
    // sqlite 有档案
    let with_profiles = params(json!({"config": {"accounts": [
        {"name": "admin", "role": "admin"},
        {"name": "ro", "role": "readonly"}
    ]}}));
    let users = block_on(list_users(&sqlite, &with_profiles)).unwrap();
    assert_eq!(users[0].rows.len(), 2);
    // list_indexes：mysql schema 回退 database
    let d3 = fake("mysql");
    assert!(block_on(list_indexes(&d3, &p, None, Some("users"))).is_ok());
    let sqls = d3.executed.lock().unwrap().clone();
    assert!(sqls[0].contains("app"), "{}", sqls[0]);
    let d4 = fake("postgres");
    assert!(block_on(list_indexes(&d4, &p, Some("pub"), Some("t"))).is_ok());
    let mongo = fake("mongo");
    assert!(block_on(list_indexes(&mongo, &p, None, None)).is_err());
}

#[test]
pub(super) fn account_profiles_and_permission_matrix() {
    // 无档案：不限制
    let p = params(json!({}));
    assert!(account_profiles(&p).is_empty());
    assert!(current_account(&p).is_none());
    assert!(ensure_account_permission(&p, "DROP TABLE t").is_ok());
    // 畸形 config
    let p = params(json!({"config": {"accounts": "nope"}}));
    assert!(account_profiles(&p).is_empty());
    let p = params(json!({"config": {"accounts": [{"role": "admin"}, 42, {"name": "  "}]}}));
    assert!(account_profiles(&p).is_empty());

    let mk = |role: &str, tables: Value| {
        params(json!({"config": {
            "accounts": [{"name": "u1", "role": role, "tables": tables}],
            "current_account": "u1"
        }}))
    };
    let admin = mk("admin", json!({}));
    assert!(current_account(&admin).is_some());
    assert!(ensure_account_permission(&admin, "DELETE FROM t").is_ok());
    let ro = mk("readonly", json!({}));
    assert!(ensure_account_permission(&ro, "SELECT * FROM t").is_ok());
    assert!(ensure_account_permission(&ro, "UPDATE t SET a=1").is_err());
    assert!(ensure_account_permission(&ro, "DROP TABLE t").is_err());
    // readwrite + 表级权限
    let rw = mk("readwrite", json!({"users": "write", "orders": "read", "logs": "none"}));
    assert!(ensure_account_permission(&rw, "UPDATE users SET a=1").is_ok());
    assert!(ensure_account_permission(&rw, "UPDATE orders SET a=1").is_err());
    assert!(ensure_account_permission(&rw, "DELETE FROM logs").is_err());
    assert!(ensure_account_permission(&rw, "SELECT * FROM users").is_ok());
    // 当前账号不存在于档案
    let p = params(json!({"config": {
        "accounts": [{"name": "u1", "role": "readonly"}],
        "current_account": "ghost"
    }}));
    assert!(current_account(&p).is_none());
    assert!(ensure_account_permission(&p, "UPDATE t SET a=1").is_ok());
}
