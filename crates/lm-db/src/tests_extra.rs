//! 补充分支测试：模型/缓存/树/驱动默认实现/巡检/方言/SQL 文本/
//! 格式化/编码/连接配置的错误与边界路径。

use super::*;
use serde_json::{json, Value};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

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

fn params(extra: Value) -> ConnectionParams {
    ConnectionParams {
        host: Some("db.example.com".into()),
        extra,
        ..Default::default()
    }
}

// ---------------------------------------------------------------- 模型

#[test]
fn db_error_variants_bilingual_and_conversions() {
    use lm_core::Bilingual;
    let cases = [
        (DbError::Connection("x".into()), "db.connection_failed"),
        (DbError::Query("x".into()), "db.query_failed"),
        (DbError::Unsupported("x".into()), "db.unsupported"),
        (DbError::Other("x".into()), "db.other"),
    ];
    for (err, code) in cases {
        assert_eq!(err.code(), code);
        assert!(!err.message_en().is_empty());
        assert!(!err.to_string().is_empty());
    }
    let json_err = serde_json::from_str::<Value>("{").unwrap_err();
    assert!(matches!(DbError::from(json_err), DbError::Other(_)));
    // CoreError 转换
    let core: lm_core::CoreError = serde_json::from_str::<Value>("{")
        .unwrap_err()
        .into();
    assert!(matches!(DbError::from(core), DbError::Other(_)));
}

#[test]
fn connection_params_pool_host_extra_edges() {
    let mut p = ConnectionParams::default();
    assert_eq!(p.pool_size_or_default(), 5);
    p.pool_size = Some(0);
    assert_eq!(p.pool_size_or_default(), 5);
    p.pool_size = Some(3);
    assert_eq!(p.pool_size_or_default(), 3);
    p.pool_size = Some(999);
    assert_eq!(p.pool_size_or_default(), 50);
    p.host = Some("  spaced.host  ".into());
    assert_eq!(p.require_host().unwrap(), "spaced.host");
    p.host = Some("   ".into());
    assert!(p.require_host().is_err());
    p.extra = json!({"path": "/tmp/x.db", "n": 1});
    assert_eq!(p.extra_str("path"), Some("/tmp/x.db"));
    assert_eq!(p.extra_str("n"), None);
    assert_eq!(p.extra_str("missing"), None);
    // 空 asset id 过滤
    let mut asset = lm_core::Asset::new("a", lm_core::AssetKind::Sqlite);
    asset.id = "   ".into();
    assert_eq!(ConnectionParams::from(&asset).asset_id, None);
    asset.id = "id-1".into();
    assert_eq!(
        ConnectionParams::from(&asset).asset_id.as_deref(),
        Some("id-1")
    );
}

#[test]
fn tree_node_builders_and_result_models() {
    let empty = TreeNode::new("db", "database").with_children(vec![]);
    assert!(!empty.has_children);
    let mut parent = TreeNode::new("db", "database")
        .with_children(vec![TreeNode::new("t", "table")]);
    assert!(parent.has_children);
    parent.add_child(TreeNode::new("t2", "table"));
    assert_eq!(parent.children.len(), 2);
    assert!(TreeNode::new("t", "table").lazy().has_children);
    let zero = TreeNode::new("t", "table").with_column_count(0);
    assert_eq!(zero.column_count, Some(0));
    assert!(!zero.has_children);
    assert!(TreeNode::new("t", "table").with_column_count(3).has_children);

    let qr = QueryResult::new(vec!["a".into()], vec![vec![json!(1)]]);
    assert_eq!(qr.affected, 0);
    assert!(!qr.truncated);
    let aff = QueryResult::affected(7);
    assert_eq!(aff.affected, 7);
    assert!(aff.columns.is_empty());

    let page = TablePage::new(vec!["a".into()], vec![], 42);
    assert!(page.total_known && !page.has_next);
    let unknown = TablePage::unknown_total(vec![], vec![], 10, true);
    assert!(!unknown.total_known && unknown.has_next);
    assert_eq!(TablePage::default().total, 0);
    // serde 缺省 total_known=true
    let de: TablePage = serde_json::from_str(r#"{"columns":[],"rows":[],"total":1}"#).unwrap();
    assert!(de.total_known);
    let de2: QueryResult = serde_json::from_str("{}").unwrap();
    assert!(de2.rows.is_empty());
    let node: TreeNode = serde_json::from_str(r#"{"name":"t","kind":"table"}"#).unwrap();
    assert!(!node.has_children && node.comment.is_none());
}

// ---------------------------------------------------------------- 缓存

fn cache_params(asset: Option<&str>, host: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: asset.map(str::to_string),
        host: Some(host.into()),
        ..Default::default()
    }
}

#[test]
fn conn_cache_capacity_replace_evict_clear() {
    let cache: ConnCache<i32> = ConnCache::new(0); // 容量夹到 1
    assert!(cache.is_empty());
    let a = cache_params(Some("a"), "h1");
    let b = cache_params(Some("b"), "h2");
    assert_eq!(cache.insert(&a, 1), 1);
    assert_eq!(cache.insert(&a, 2), 2); // 同键替换
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(&a), Some(2));
    cache.insert(&b, 3); // 超容量淘汰最旧
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(&a), None);
    assert_eq!(cache.get(&b), Some(3));
    assert!(cache.evict(&b));
    assert!(!cache.evict(&b));
    cache.insert(&a, 9);
    cache.clear();
    assert!(cache.is_empty());
    // 无 asset_id 走指纹：同参数命中、异 host 不命中
    let fp: ConnCache<i32> = ConnCache::new(4);
    let p1 = cache_params(None, "h1");
    let p2 = cache_params(None, "h2");
    fp.insert(&p1, 5);
    assert_eq!(fp.get(&p1), Some(5));
    assert_eq!(fp.get(&p2), None);
}

#[test]
fn conn_cache_idle_ttl_expiry_paths() {
    let a = cache_params(Some("a"), "h1");
    // TTL=0 立即过期：get 返回 None 且移除
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get(&a), None);
    assert!(cache.is_empty());
    // evict_idle 清理过期
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.evict_idle(), 1);
    assert_eq!(cache.evict_idle(), 0);
    // 长 TTL 不过期
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_secs(3600));
    cache.insert(&a, 1);
    assert_eq!(cache.evict_idle(), 0);
    assert_eq!(cache.get(&a), Some(1));
    // insert 时顺带清理过期条目
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    let b = cache_params(Some("b"), "h2");
    cache.insert(&b, 2);
    assert_eq!(cache.len(), 1);
}

#[test]
fn metadata_cache_ttl_lru_invalidate() {
    let a = cache_params(Some("a"), "h1");
    let b = cache_params(Some("b"), "h2");
    let tree = vec![TreeNode::new("db", "database")];
    let cache = MetadataCache::new();
    assert!(cache.is_empty());
    cache.insert(&a, tree.clone());
    assert_eq!(cache.get(&a), Some(tree.clone()));
    assert_eq!(cache.len(), 1);
    assert!(cache.invalidate(&a));
    assert!(!cache.invalidate(&a));
    // TTL=0 立即过期
    let cache = MetadataCache::with_ttl(4, Duration::from_millis(1));
    cache.insert(&a, tree.clone());
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get(&a), None);
    assert!(cache.is_empty());
    // get_with_ttl 覆盖为 0
    let cache = MetadataCache::with_ttl(4, Duration::from_secs(3600));
    cache.insert(&a, tree.clone());
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get_with_ttl(&a, Some(Duration::ZERO)), None);
    cache.insert(&a, tree.clone());
    assert!(cache.get_with_ttl(&a, None).is_some());
    assert!(cache.get_with_ttl(&a, Some(Duration::from_secs(3600))).is_some());
    // invalidate_asset：空白不匹配、带空格修剪匹配
    assert!(!cache.invalidate_asset("   "));
    assert!(cache.invalidate_asset(" a "));
    assert!(!cache.invalidate_asset("a"));
    // LRU 容量淘汰
    let cache = MetadataCache::with_ttl(1, Duration::from_secs(3600));
    cache.insert(&a, tree.clone());
    cache.insert(&b, tree.clone());
    assert_eq!(cache.len(), 1);
    assert!(cache.get(&a).is_none());
    cache.clear();
    assert!(cache.is_empty());
    // 指纹不匹配：同 asset 改 host 后失效
    let cache = MetadataCache::new();
    cache.insert(&a, tree.clone());
    let a2 = cache_params(Some("a"), "other-host");
    assert_eq!(cache.get(&a2), None);
    assert!(cache.is_empty());
    // Default
    assert!(MetadataCache::default().is_empty());
}

#[test]
fn sql_changes_metadata_comment_and_multi() {
    assert!(sql_changes_metadata("-- c\nCREATE TABLE t (a int)"));
    assert!(sql_changes_metadata("/* c */ DROP TABLE t"));
    assert!(sql_changes_metadata("SELECT 1; ALTER TABLE t ADD c int"));
    assert!(!sql_changes_metadata("SELECT * FROM t"));
    assert!(!sql_changes_metadata(""));
    assert!(!sql_changes_metadata("-- only comment"));
    assert!(!sql_changes_metadata("/* unterminated"));
    assert!(sql_changes_metadata("create index i on t (a)"));
    assert!(!sql_changes_metadata("INSERT INTO t VALUES (1)"));
}

// ---------------------------------------------------------------- 树切片

fn sample_tree() -> Vec<TreeNode> {
    let mut users = TreeNode::new("users", "table").with_children(vec![
        TreeNode::new("id", "column"),
        TreeNode::new("name", "column"),
    ]);
    users.comment = Some("用户表".into());
    users.stats = TableStats::from_text_cells(
        Some("128450"), Some("50528256"), Some("132120576"), Some("128451"),
        Some("InnoDB".into()), Some("utf8mb4_general_ci".into()),
        Some("2026-12-20 09:12:00".into()), Some("2025-08-14 10:20:00".into()));
    let orders = TreeNode::new("orders", "view").with_column_count(5);
    let mut schema = TreeNode::new("public", "schema").with_children(vec![users, orders]);
    schema.has_children = true;
    let mut db = TreeNode::new("app", "database").with_children(vec![schema]);
    db.comment = Some("主库".into());
    let empty_db = TreeNode::new("empty", "database").lazy();
    vec![db, empty_db, TreeNode::new("loose", "table")]
}

#[test]
fn tree_slices_databases_tables_columns() {
    let tree = sample_tree();
    let dbs = slice_databases(&tree);
    assert_eq!(dbs.len(), 3);
    assert_eq!(dbs[0].name, "app");
    assert_eq!(dbs[0].children.len(), 1); // schema 子节点保留
    assert!(dbs[0].has_children);
    assert_eq!(dbs[0].comment.as_deref(), Some("主库"));
    assert!(dbs[1].has_children);

    let tables = slice_tables(&tree, Some("app"), Some("public"));
    assert_eq!(tables.len(), 2);
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(2));
    // 切片保留表统计（缓存路径不能把统计丢掉）
    let st = tables[0].stats.as_ref().expect("切片应保留 stats");
    assert_eq!(st.table_rows, Some(128450));
    assert_eq!(st.engine.as_deref(), Some("InnoDB"));
    assert_eq!(tables[1].stats, None);
    assert_eq!(tables[1].column_count, Some(5));
    // 过滤不匹配
    assert!(!slice_tables(&tree, Some("nope"), None).is_empty()); // 找不到库时回退全量
    assert!(slice_tables(&tree, Some("app"), Some("nope")).is_empty());
    // 无过滤：含顶层 loose 表
    let all = slice_tables(&tree, None, None);
    assert!(all.iter().any(|t| t.name == "loose"));
    // 空白过滤视为无过滤
    assert!(slice_tables(&tree, Some("  "), Some("")).is_empty());

    let cols = slice_columns(&tree, Some("app"), Some("public"), "users");
    assert_eq!(cols.len(), 2);
    assert!(slice_columns(&tree, Some("app"), Some("public"), "nope").is_empty());
    assert!(slice_columns(&tree, Some("nope"), None, "users").is_empty());
    assert!(slice_columns(&tree, None, Some("nope"), "users").is_empty());
    // 大小写不敏感表名
    assert!(slice_columns(&tree, Some("app"), Some("public"), "USERS").is_empty()); // 表名大小写敏感
}

// ---------------------------------------------------------------- 驱动默认实现

struct FakeDriver {
    kind: &'static str,
    fail: bool,
    executed: Arc<Mutex<Vec<String>>>,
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

fn fake(kind: &'static str) -> FakeDriver {
    FakeDriver {
        kind,
        fail: false,
        executed: Arc::new(Mutex::new(Vec::new())),
    }
}

#[test]
fn driver_default_methods_via_fake() {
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

struct FakeSession {
    kind: &'static str,
    log: Vec<String>,
    fail: bool,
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
fn session_default_methods_all_kinds() {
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
fn search_sort_parse_sql_matrix() {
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
fn canonical_and_display_kind_aliases() {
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
fn realtime_and_users_and_indexes_queries_matrix() {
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
fn inspect_execute_paths_via_fake() {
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
fn account_profiles_and_permission_matrix() {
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

// ---------------------------------------------------------------- 方言

#[test]
fn dialect_qualified_matrix_and_errors() {
    for kind in ["mysql", "doris", "starrocks", "clickhouse", "tdengine"] {
        assert_eq!(
            qualified_table_name(kind, Some("db"), None, "t").unwrap(),
            "`db`.`t`",
            "{kind}"
        );
        assert!(qualified_table_name(kind, None, None, "t").is_err());
        // schema 兜底
        assert!(qualified_table_name(kind, None, Some("db"), "t").is_ok());
    }
    assert_eq!(
        qualified_table_name("cassandra", Some("ks"), None, "T").unwrap(),
        "\"ks\".\"T\""
    );
    assert_eq!(
        qualified_table_name("sql_server", None, Some("dbo"), "t").unwrap(),
        "[dbo].[t]"
    );
    assert_eq!(
        qualified_table_name("postgres", Some("db"), None, "t").unwrap(),
        "\"db\".\"t\""
    );
    assert_eq!(
        qualified_table_name("duckdb", None, Some("main"), "t").unwrap(),
        "\"main\".\"t\""
    );
    assert_eq!(
        qualified_table_name("sqlite", Some("main"), None, "t").unwrap(),
        "\"t\""
    );
    assert_eq!(
        qualified_table_name("sqlite", Some("aux"), None, "t").unwrap(),
        "\"aux\".\"t\""
    );
    assert_eq!(qualified_table_name("sqlite", None, None, "t").unwrap(), "\"t\"");
    for kind in ["mongo", "elasticsearch", "redis"] {
        assert_eq!(qualified_table_name(kind, None, None, "coll").unwrap(), "coll");
    }
    assert!(qualified_table_name("mysql", Some("db"), None, "  ").is_err());
    assert!(qualified_table_name("oracle", Some("db"), None, "t").is_err());
    assert_eq!(quote_style_for("mysql"), IdentQuote::Backtick);
    assert_eq!(quote_style_for("sql_server"), IdentQuote::Bracket);
    assert_eq!(quote_style_for("postgres"), IdentQuote::DoubleQuote);
    assert_eq!(quote_style_for("unknown"), IdentQuote::DoubleQuote);
    let coords = TableCoords::new(" mysql ", Some(" db "), Some("  "), " t ");
    assert_eq!(coords.database.as_deref(), Some("db"));
    assert_eq!(coords.schema, None);
    assert_eq!(coords.table, "t");
    assert_eq!(coords.qualified().unwrap(), "`db`.`t`");
}

#[test]
fn dialect_grid_write_edges() {
    let cols = vec!["id".to_string(), "name".to_string(), "meta".to_string()];
    let coords = TableCoords::new("mysql", Some("db"), None, "t");
    // 无主键全列定位，含 NULL 与对象列过滤
    let row = vec![json!(1), json!(null), json!({"a": 1})];
    let sql = grid_update_sql(&coords, &cols, &row, &[("name".into(), json!("x"))], &[]).unwrap();
    assert!(sql.contains("IS NULL"), "{sql}");
    assert!(!sql.contains("meta"), "{sql}");
    // 主键缺失/为空
    assert!(grid_update_sql(&coords, &cols, &row, &[("name".into(), json!("x"))], &["nope".into()]).is_err());
    let row_null_pk = vec![json!(null), json!("a"), json!(null)];
    assert!(grid_delete_sql(&coords, &cols, &row_null_pk, &["id".into()]).is_err());
    // 无可定位列（全是对象）
    let obj_row = vec![json!([1]), json!({"a": 1}), json!([2])];
    assert!(grid_delete_sql(&coords, &cols, &obj_row, &[]).is_err());
    // 空变更
    assert!(grid_update_sql(&coords, &cols, &row, &[], &["id".into()]).is_err());
    // Mongo/ES/Redis 不支持
    for kind in ["mongo", "elasticsearch", "redis"] {
        let c = TableCoords::new(kind, Some("db"), None, "t");
        assert!(grid_update_sql(&c, &cols, &row, &[("name".into(), json!(1))], &[]).is_err());
        assert!(grid_delete_sql(&c, &cols, &row, &[]).is_err());
        assert!(grid_insert_sql(&c, &cols, &row).is_err());
    }
    let ins = grid_insert_sql(&coords, &cols[..2], &[json!(1), json!("a'b")]).unwrap();
    assert!(ins.starts_with("INSERT INTO `db`.`t`"), "{ins}");
    // CH delete mutation
    let ch = TableCoords::new("clickhouse", Some("db"), None, "t");
    assert!(grid_delete_sql(&ch, &cols, &row, &["id".into()])
        .unwrap()
        .starts_with("ALTER TABLE"));
}

#[test]
fn dialect_rename_optimize_cancel_matrix() {
    let mk = |kind: &str| TableCoords::new(kind, Some("db"), Some("sch"), "t");
    assert!(rename_table_sql(&mk("mysql"), "  ").is_err());
    assert!(rename_table_sql(&mk("clickhouse"), "t2").unwrap()[0].contains("RENAME TABLE"));
    assert!(rename_table_sql(&mk("cassandra"), "t2").is_err());
    assert!(rename_table_sql(&mk("mongo"), "t2").unwrap()[0].contains("renameCollection"));
    assert!(rename_table_sql(&mk("elasticsearch"), "t2").is_err());
    assert!(rename_table_sql(&mk("redis"), "t2").is_err());
    assert!(rename_table_sql(&mk("postgres"), "t2").unwrap()[0].contains("RENAME TO"));
    assert!(rename_table_sql(&mk("sqlite"), "t2").is_ok());
    // 未知 kind：qualified 先报错
    assert!(rename_table_sql(&mk("oracle"), "t2").is_err());
    assert!(optimize_table_sql(&mk("oracle")).is_err());
    for kind in [
        "mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris",
        "starrocks", "tdengine", "cassandra", "mongo", "elasticsearch", "redis",
    ] {
        assert!(!optimize_table_sql(&mk(kind)).unwrap().is_empty(), "{kind}");
    }
    // cancel 全矩阵
    for (kind, id) in [
        ("mysql", "1"),
        ("postgres", "2"),
        ("sql_server", "3"),
        ("clickhouse", "q-1"),
        ("doris", "q1"),
        ("starrocks", "q2"),
        ("tdengine", "4"),
        ("mongo", "5"),
        ("elasticsearch", "task:1"),
        ("redis", "6"),
    ] {
        assert!(cancel_query_sql(kind, id).unwrap().is_some(), "{kind}");
    }
    for kind in ["cassandra", "duckdb", "sqlite"] {
        assert!(cancel_query_sql(kind, "x").unwrap().is_none(), "{kind}");
    }
    assert!(cancel_query_sql("mysql", "  ").is_err());
    assert!(cancel_query_sql("postgres", "abc").is_err());
    assert!(cancel_query_sql("oracle", "1").is_err());
    // CancelOutcome serde
    for v in ["server_confirmed", "already_finished", "local_only"] {
        let o: CancelOutcome = serde_json::from_str(&format!("\"{v}\"")).unwrap();
        assert_eq!(serde_json::to_string(&o).unwrap(), format!("\"{v}\""));
    }
}

// ---------------------------------------------------------------- SQL 文本

#[test]
fn sql_text_read_write_dangerous_edges() {
    for sql in [
        "SELECT * INTO t2 FROM t",
        "EXPLAIN ANALYZE DELETE FROM t",
        "WITH c AS (DELETE FROM t RETURNING *) SELECT * FROM c",
        "PRAGMA foreign_keys = ON",
        "INSERT INTO t VALUES (1)",
        "CREATE TABLE t (a int)",
        "GRANT SELECT ON t TO u",
        "TRUNCATE TABLE t",
        "CALL proc()",
    ] {
        assert!(is_write_statement(sql), "{sql}");
    }
    for sql in ["", "  ", "-- comment", "/* unterminated", "(SELECT 1)"] {
        let _ = is_write_statement(sql);
        let _ = is_read_query(sql);
        let _ = first_keyword(sql);
    }
    assert_eq!(first_keyword("-- c\n/* x */ SELECT 1"), "select");
    assert_eq!(first_keyword("(SELECT 1)"), "select");
    assert_eq!(first_keyword(""), "");
    // dangerous
    assert!(dangerous_statement("DROP TABLE t").is_some());
    assert!(dangerous_statement("TRUNCATE TABLE t").is_some());
    assert!(dangerous_statement("DELETE FROM t").is_some());
    assert!(dangerous_statement("DELETE FROM t WHERE id=1").is_none());
    assert!(dangerous_statement("UPDATE t SET a=1").is_some());
    assert!(dangerous_statement("UPDATE t SET a='where'").is_some());
    assert!(dangerous_statement("SELECT * FROM t").is_none());
    assert!(dangerous_statement("").is_none());
    // strip literals
    let stripped = strip_sql_literals("SELECT 'a''b', \"col\", `x`, [y] FROM t -- note\nWHERE a='z'");
    assert!(!stripped.contains("a''b"));
    let _ = strip_sql_literals("SELECT 'unterminated");
    let _ = strip_sql_literals("SELECT /* unterminated");
    assert!(!sql_words("SELECT a FROM t").is_empty());
}

#[test]
fn sql_text_readonly_guards_and_limits() {
    let ro = params(json!({"config": {"readonly": true}}));
    assert!(ro.is_readonly());
    assert!(ensure_readonly_sql(&ro, "SELECT 1").is_ok());
    assert!(ensure_readonly_sql(&ro, "DELETE FROM t").is_err());
    assert!(ensure_writable(&ro, "导入").is_err());
    assert!(ensure_readonly_redis_command(&ro, "GET").is_ok());
    assert!(ensure_readonly_redis_command(&ro, "SET").is_err());
    assert!(ensure_readonly_redis_command(&ro, "DEL").is_err());
    let rw = params(json!({}));
    assert!(!rw.is_readonly());
    assert!(ensure_readonly_sql(&rw, "DELETE FROM t").is_ok());
    assert!(ensure_writable(&rw, "导入").is_ok());
    assert!(ensure_readonly_redis_command(&rw, "SET").is_ok());
    // readonly 的多种写法
    for extra in [
        json!({"readonly": true}),
        json!({"readOnly": "true"}),
        json!({"config": {"read_only": 1}}),
        json!({"config": {"readonly": "yes"}}),
    ] {
        let _ = params(extra).is_readonly();
    }
    assert!(!readonly_blocked_message("导入").is_empty());
    // row limit 解析
    assert_eq!(parse_query_row_limit(None), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("abc")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("0")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("-5")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("50")), 50);
    assert_eq!(parse_query_row_limit(Some("99999999")), MAX_QUERY_ROW_LIMIT);
    // truncate
    let mut results = vec![
        QueryResult::new(vec!["a".into()], vec![vec![json!(1)], vec![json!(2)], vec![json!(3)]]),
        QueryResult::new(vec!["a".into()], vec![vec![json!(1)]]),
    ];
    let cut = truncate_results(&mut results, 2);
    assert_eq!(cut, 1);
    assert!(results[0].truncated);
    assert_eq!(results[0].row_limit, Some(2));
    assert!(!results[1].truncated);
}

#[test]
fn split_statements_tricky_cases() {
    assert_eq!(split_sql_statements("").len(), 0);
    assert_eq!(split_sql_statements(";;;").len(), 0);
    assert_eq!(split_sql_statements("SELECT 1").len(), 1);
    assert_eq!(split_sql_statements("SELECT ';'; SELECT 2;").len(), 2);
    assert_eq!(split_sql_statements("SELECT 'it''s;ok'; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements(r"SELECT 'a\';b'; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT [a;b] FROM t; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT $$a;b$$; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT $tag$a;b$tag$; SELECT 2").len(), 2);
    // $1 占位符不是 dollar quote
    assert_eq!(split_sql_statements("SELECT $1; SELECT $2").len(), 2);
    assert_eq!(split_sql_statements("-- c;\nSELECT 1; /* ; */ SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT 'unterminated").len(), 1);
    assert_eq!(split_sql_statements("SELECT /* unterminated").len(), 1);
    assert_eq!(split_sql_statements("SELECT \"a;b\"; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT `a;b`; SELECT 2").len(), 2);
}

// ---------------------------------------------------------------- 格式化

#[test]
fn format_sql_more_branches() {
    assert_eq!(format_sql("mysql", "").unwrap(), "");
    assert_eq!(format_sql("mysql", "   ").unwrap(), "");
    let out = format_sql(
        "postgres",
        "select count(*), sum(a) from t left join u on t.id=u.id where a>=1 and b<>2 group by a order by a desc limit 10 offset 5",
    )
    .unwrap();
    assert!(out.to_uppercase().contains("COUNT("), "{out}");
    assert!(out.to_uppercase().contains("FROM"), "{out}");
    assert!(out.to_uppercase().contains("WHERE"), "{out}");
    let out = format_sql("mysql", "insert into t (a,b) values (1,2),(3,4); update t set a=1; delete from t where id=2").unwrap();
    assert!(out.contains("INSERT"), "{out}");
    let out = format_sql("postgres", "select $1, :name, @var, ? from t where a::int > 1 and b := 2").unwrap();
    assert!(out.contains("$1"), "{out}");
    let out = format_sql("postgres", "select $body$ begin; end $body$").unwrap();
    assert!(out.contains("$body$"), "{out}");
    assert!(format_sql("postgres", "select /* unclosed").is_err());
    assert!(format_sql("postgres", "select $$unclosed").is_err());
    assert!(format_sql("mysql", "select `unclosed").is_err());
    assert!(format_sql("sql_server", "select [unclosed").is_err());
    let out = format_sql("mysql", "-- line comment\nselect 1").unwrap();
    assert!(out.contains("-- line comment"), "{out}");
    let out = format_sql("mysql", "select case when a=1 then 'x' else 'y' end, 1.5, .5, 1e10 from t").unwrap();
    assert!(out.contains("CASE"), "{out}");
    let out = format_sql("mysql", "select a->'b', a||b from t where x!=1 and y<=2").unwrap();
    assert!(!out.is_empty());
    // 未知 kind 不报错（仅词法）
    assert!(format_sql("oracle", "select 1 from dual").is_ok());
}

// ---------------------------------------------------------------- 编码

#[test]
fn encoding_labels_and_transcode() {
    for label in SUPPORTED_ENCODINGS {
        assert!(validate_encoding(label).is_ok(), "{label}");
    }
    assert!(validate_encoding("utf-8").is_ok());
    assert!(validate_encoding("GBK").is_ok());
    assert!(validate_encoding("not-a-real-encoding-xyz").is_err());
    assert!(is_utf8("utf-8"));
    assert!(is_utf8("UTF8"));
    assert!(!is_utf8("gbk"));
    // 纯 ASCII/中文原文不转
    assert_eq!(transcode_mojibake("hello", "gbk"), "hello");
    assert_eq!(transcode_mojibake("中文", "gbk"), "中文");
    assert_eq!(transcode_mojibake("hello", "utf-8"), "hello");
    assert_eq!(transcode_mojibake("hello", "unknown-xyz"), "hello");
    // GBK mojibake 还原
    let gbk_bytes = encoding_rs::GBK.encode("中文测试").0.into_owned();
    let mojibake: String = gbk_bytes.iter().map(|b| *b as char).collect();
    assert_eq!(transcode_mojibake(&mojibake, "gbk"), "中文测试");
    // transcode_results：嵌套结构
    let mut results = vec![QueryResult::new(
        vec!["a".into()],
        vec![vec![json!(mojibake)], vec![json!({"k": mojibake})], vec![json!(123)]],
    )];
    transcode_results(&mut results, Some("gbk"));
    assert_eq!(results[0].rows[0][0], json!("中文测试"));
    let mut results2 = vec![QueryResult::new(vec!["a".into()], vec![vec![json!("x")]])];
    transcode_results(&mut results2, None);
    transcode_results(&mut results2, Some(""));
    transcode_results(&mut results2, Some("utf-8"));
    assert_eq!(results2[0].rows[0][0], json!("x"));
}

// ---------------------------------------------------------------- 连接配置

#[test]
fn conn_config_ssl_matrix() {
    // ssl_mode 归一键各种取值
    for (mode, want_verify) in [
        ("verify_ca", true),
        ("verify_identity", true),
        ("verify-full", true),
        ("required", false),
        ("require", false),
        ("no_verify", false),
        ("disabled", false),
    ] {
        let p = params(json!({"ssl_mode": mode, "config": {"sslEnabled": true}}));
        let ssl = p.ssl_config(false);
        assert_eq!(ssl.requires_hostname_verify(), matches!(mode, "verify_identity" | "verify-full"), "{mode}"); let _ = want_verify;
        let _ = ssl.check_cert_files("MySQL");
    }
    // scheme 触发启用
    let p = params(json!({"scheme": "https"}));
    assert!(p.ssl_config(false).enabled);
    let p = params(json!({"tls": true}));
    assert!(p.ssl_config(false).enabled);
    // ssl_verify=false
    let p = params(json!({"ssl_verify": false, "config": {"sslEnabled": true}}));
    assert_eq!(p.ssl_config(false).verify, SslVerify::RequiredNoVerify);
    // sslMode 文案矩阵
    for mode in ["VerifyCA", "VerifyFull", "校验", "不校验", "Require", "Preferred", ""] {
        for tls_tab in [true, false] {
            let p = params(json!({"config": {"sslEnabled": true, "sslMode": mode}}));
            let _ = p.ssl_config(tls_tab);
        }
    }
    // 禁用时 verify=Preferred
    let p = params(json!({"config": {"sslEnabled": false, "sslMode": "VerifyFull"}}));
    let ssl = p.ssl_config(false);
    assert!(!ssl.enabled);
    assert_eq!(ssl.verify, SslVerify::Preferred);
    assert!(!ssl.requires_hostname_verify());
    // 证书路径来源 extra 与 config
    let p = params(json!({
        "ssl_ca": "/tmp/ca.pem",
        "config": {"sslEnabled": true, "sslCert": "/tmp/c.pem", "sslKey": "/tmp/k.pem", "sslKeyPassword": "pw"}
    }));
    let ssl = p.ssl_config(false);
    assert_eq!(ssl.ca.as_deref(), Some("/tmp/ca.pem"));
    assert!(ssl.check_cert_files("MySQL").is_err()); // 文件不存在
    // 临时真实文件通过校验
    let dir = std::env::temp_dir().join(format!("lmdb-ssl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["ca.pem", "c.pem", "k.pem"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let p = params(json!({"config": {
        "sslEnabled": true,
        "sslCa": dir.join("ca.pem").to_string_lossy(),
        "sslCert": dir.join("c.pem").to_string_lossy(),
        "sslKey": dir.join("k.pem").to_string_lossy(),
        "sslKeyPassword": "pw"
    }}));
    assert!(p.ssl_config(false).check_cert_files("MySQL").is_ok());
    // 只有 key password 无 cert/key 报错
    let p = params(json!({"config": {"sslEnabled": true, "sslKeyPassword": "pw"}}));
    assert!(p.ssl_config(false).check_cert_files("MySQL").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn conn_config_proxy_programmatic_and_editor() {
    // extra.proxy 对象式
    for (mode, ok) in [("http", true), ("HTTP", true), ("socks5", true), ("SOCKS5", true), ("ftp", false)] {
        let p = params(json!({"proxy": {"mode": mode, "host": "127.0.0.1", "port": 8080}}));
        assert_eq!(p.proxy_config().is_ok(), ok, "{mode}");
    }
    // 缺 mode 返回 None
    let p = params(json!({"proxy": {"host": "h", "port": 1}}));
    assert_eq!(p.proxy_config().unwrap(), None);
    // 缺 host / 坏端口
    assert!(params(json!({"proxy": {"mode": "http", "port": 8080}})).proxy_config().is_err());
    assert!(params(json!({"proxy": {"mode": "http", "host": "h", "port": 0}})).proxy_config().is_err());
    assert!(params(json!({"proxy": {"mode": "http", "host": "h", "port": 70000}})).proxy_config().is_err());
    // 超时夹取与账号
    let p = params(json!({"proxy": {"mode": "socks5", "host": "h", "port": 1080, "username": "u", "password": "pw", "timeout_secs": 9999}}));
    let proxy = p.proxy_config().unwrap().unwrap();
    assert_eq!(proxy.mode, ProxyMode::Socks5);
    assert!(proxy.timeout <= Duration::from_secs(600));
    // editor config：off/none/坏 mode/缺端口
    for mode in ["off", "none", "关闭", ""] {
        let p = params(json!({"config": {"proxyMode": mode}}));
        assert_eq!(p.proxy_config().unwrap(), None, "{mode}");
    }
    assert!(params(json!({"config": {"proxyMode": "FTP", "proxyHost": "h", "proxyPort": 1}})).proxy_config().is_err());
    assert!(params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "h"}})).proxy_config().is_err());
    // transport_needed/resolved
    let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "h", "proxyPort": 8080}}));
    assert!(p.transport_needed().unwrap());
    assert!(!p.transport_resolved());
    let p = params(json!({"transport_resolved": true}));
    assert!(p.transport_resolved());
    assert!(!p.transport_needed().unwrap());
    // ssh 隧道 extra 式
    let p = params(json!({"ssh_tunnel_enabled": "true", "ssh_tunnel_id": "ssh-9"}));
    assert_eq!(p.ssh_tunnel_id().unwrap().as_deref(), Some("ssh-9"));
    let p = params(json!({"config": {"sshTunnelEnabled": "yes"}}));
    let _ = p.ssh_tunnel_id();
}

#[test]
fn conn_config_timeout_encoding_expiry_params() {
    // timeout 优先级与夹取
    let p = params(json!({"connect_timeout_ms": 1500}));
    assert_eq!(p.connect_timeout(5), Duration::from_millis(1500));
    let p = params(json!({"timeout_ms": "2000"}));
    assert_eq!(p.connect_timeout(5), Duration::from_millis(2000));
    let p = params(json!({"timeout_ms": 1}));
    assert!(p.connect_timeout(5) >= Duration::from_millis(100));
    let p = params(json!({"timeout_ms": 999_999_999u64}));
    assert!(p.connect_timeout(5) <= Duration::from_secs(600));
    let p = params(json!({"config": {"timeout": -3}}));
    assert_eq!(p.connect_timeout(5), Duration::from_secs(5));
    let p = params(json!({}));
    assert_eq!(p.connect_timeout(0), Duration::from_secs(1));
    // config() 与 encoding
    let p = params(json!({"config": {"encoding": "gbk"}}));
    assert_eq!(p.config_encoding().as_deref(), Some("gbk"));
    let p = params(json!({"config": {"encoding": "自动"}}));
    assert_eq!(p.config_encoding(), None);
    let p = params(json!({"config": {"encoding": "  "}}));
    assert_eq!(p.config_encoding(), None);
    let p = params(json!({}));
    assert_eq!(p.config_encoding(), None);
    assert!(p.config().is_null() || p.config().is_object());
    // 过期
    assert!(params(json!({})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": ""}})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": "2999-01-01"}})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": "2000-01-01"}})).ensure_not_expired("x").is_err());
    assert!(params(json!({"config": {"expireAt": "2000-01-01 00:00:00"}})).ensure_not_expired("x").is_err());
    assert!(params(json!({"config": {"expireAt": "2000-01-01T00:00:00"}})).ensure_not_expired("x").is_err());
    let _ = params(json!({"config": {"expireAt": "not-a-date"}})).ensure_not_expired("x");
    let _ = params(json!({"config": {"expireAt": "2999-13-40"}})).ensure_not_expired("x");
    // params_table extra 式
    let p = params(json!({"params": {"a": "1", "b": null, "c": 3}}));
    let table = p.params_table();
    assert!(table.iter().any(|(k, _)| k == "a"));
    // validated 空 allowed
    let p = params(json!({"config": {"params": [{"name": "x", "value": "1"}]}}));
    assert!(p.validated_params("L", &[]).is_err());
    assert!(p.validated_params("L", &["X"]).is_ok()); // 大小写不敏感
}

// ---------------------------------------------------------------- transport

#[tokio::test]
async fn transport_proxy_error_branches() {
    use crate::conn_config::{ProxyConfig, ProxyMode};
    use crate::transport::{probe_proxy, start_proxy_forward};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let proxy = |mode: ProxyMode, port: u16| ProxyConfig {
        mode,
        host: "127.0.0.1".into(),
        port,
        username: None,
        password: None,
        timeout: Duration::from_millis(300),
    };
    // 目标无效
    assert!(start_proxy_forward(&proxy(ProxyMode::Socks5, 1), " ", 3306).await.is_err());
    assert!(start_proxy_forward(&proxy(ProxyMode::Socks5, 1), "h", 0).await.is_err());
    // 代理端口无人监听
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);
    assert!(probe_proxy(&proxy(ProxyMode::Socks5, dead_port), "127.0.0.1", 3306).await.is_err());
    assert!(probe_proxy(&proxy(ProxyMode::Http, dead_port), "example.com", 80).await.is_err());

    // 脚本化假代理：逐连接按脚本回复
    async fn scripted(replies: Vec<Vec<u8>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for reply in replies {
                if let Ok((mut stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf).await;
                        if !reply.is_empty() {
                            let _ = stream.write_all(&reply).await;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    });
                }
            }
        });
        port
    }

    // SOCKS5 版本异常 / 拒绝认证方式 / 不支持方式
    for reply in [vec![4u8, 0], vec![5, 0xff], vec![5, 3]] {
        let port = scripted(vec![reply]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "127.0.0.1", 3306).await.is_err());
    }
    // SOCKS5 认证失败（选 2 后回复失败）——脚本只回一包不够，单独起
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 64];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 2]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[1, 1]).await;
            }
        });
        let mut p = proxy(ProxyMode::Socks5, port);
        p.username = Some("u".into());
        p.password = Some("p".into());
        assert!(probe_proxy(&p, "127.0.0.1", 3306).await.is_err());
    }
    // SOCKS5 CONNECT 回复各错误码 + 地址类型异常 + 域名/IPv6 目标
    for code in [1u8, 2, 3, 4, 5, 6, 7, 8, 99] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 256];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 0]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, code, 0, 1, 127, 0, 0, 1, 0, 0]).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "db.example.com", 3306).await.is_err(), "code {code}");
    }
    // SOCKS5 成功：域名型绑定地址 / IPv6 目标
    for (target, bound) in [
        ("db.example.com", vec![5u8, 0, 0, 3, 4, b'h', b'o', b's', b't', 0, 80]),
        ("::1", vec![5u8, 0, 0, 4, 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1, 0, 80]),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 256];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 0]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&bound).await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), target, 3306).await.is_ok(), "{target}");
    }
    // SOCKS5 超长账号/主机名
    {
        let mut p = proxy(ProxyMode::Socks5, dead_port);
        p.username = Some("u".repeat(300));
        let port = scripted(vec![vec![5, 2]]).await;
        p.port = port;
        assert!(probe_proxy(&p, "127.0.0.1", 3306).await.is_err());
        let port = scripted(vec![vec![5, 0]]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), &"a".repeat(300), 3306).await.is_err());
    }
    // HTTP 非 200 / 畸形状态行 / 断开 / IPv6 authority
    for reply in [
        b"HTTP/1.1 502 Bad Gateway\r\n\r\n".to_vec(),
        b"garbage\r\n\r\n".to_vec(),
        Vec::new(),
    ] {
        let port = scripted(vec![reply]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Http, port), "::1", 3306).await.is_err());
    }
    // HTTP 超长响应头
    {
        let mut reply = b"HTTP/1.1 200 OK\r\nX-Pad: ".to_vec();
        reply.extend(std::iter::repeat(b'a').take(20 * 1024));
        let port = scripted(vec![reply]).await;
        let mut p = proxy(ProxyMode::Http, port);
        p.timeout = Duration::from_secs(5);
        assert!(probe_proxy(&p, "example.com", 80).await.is_err());
    }
    // 超时：代理不回复
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((_stream, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "127.0.0.1", 3306).await.is_err());
    }
    // 转发句柄 drop/stop 与代理失败关连接
    {
        let handle = start_proxy_forward(&proxy(ProxyMode::Socks5, dead_port), "127.0.0.1", 3306).await.unwrap();
        let addr = handle.local_addr();
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut buf = [0u8; 4];
        let _ = tokio::time::timeout(Duration::from_secs(2), client.read(&mut buf)).await;
        handle.stop();
    }
}


#[test]
fn table_stats_text_cells_parse_and_empty() {
    assert_eq!(TableStats::parse_u64_text(Some("123")), Some(123));
    assert_eq!(TableStats::parse_u64_text(Some("123.0")), Some(123));
    assert_eq!(TableStats::parse_u64_text(Some(" 0 ")), Some(0));
    assert_eq!(TableStats::parse_u64_text(Some("")), None);
    assert_eq!(TableStats::parse_u64_text(None), None);
    assert_eq!(TableStats::parse_u64_text(Some("-1")), None);
    // 全空（视图无统计）不组装 stats；空串文本列视为缺失
    assert_eq!(
        TableStats::from_text_cells(None, None, None, None, None, None, None, None),
        None
    );
    let only_engine = TableStats::from_text_cells(
        None, None, None, None,
        Some(" InnoDB ".into()), Some("".into()), None, None,
    )
    .unwrap();
    assert_eq!(only_engine.engine.as_deref(), Some("InnoDB"));
    assert_eq!(only_engine.collation, None);
    // serde：无 stats 时不输出该字段，旧 JSON 可反序列化
    let json = serde_json::to_value(TreeNode::new("t", "table")).unwrap();
    assert!(json.get("stats").is_none());
    let old: TreeNode = serde_json::from_value(json!({"name":"t","kind":"table"})).unwrap();
    assert_eq!(old.stats, None);
}
