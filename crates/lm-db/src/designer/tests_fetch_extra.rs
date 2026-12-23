//! 设计器 fetch 回填深度分支：SQL 匹配假驱动。

use super::*;
use serde_json::json;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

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

struct MatchDriver {
    kind: &'static str,
    rules: Vec<(&'static str, Vec<String>, Vec<Vec<Value>>)>,
    fail_contains: Option<&'static str>,
}

impl MatchDriver {
    fn new(kind: &'static str) -> Self {
        MatchDriver { kind, rules: Vec::new(), fail_contains: None }
    }
    fn rule(mut self, needle: &'static str, rows: Vec<Vec<Value>>) -> Self {
        self.rules.push((needle, vec!["c".into()], rows));
        self
    }
    fn rule_cols(mut self, needle: &'static str, cols: Vec<&str>, rows: Vec<Vec<Value>>) -> Self {
        self.rules.push((needle, cols.into_iter().map(str::to_string).collect(), rows));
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
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<crate::TreeNode>> {
        Ok(vec![])
    }
    async fn table_page(&self, _p: &ConnectionParams, _s: Option<&str>, _t: &str, _a: u32, _b: u32) -> Result<crate::TablePage> {
        Ok(crate::TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        if self.fail_contains.is_some_and(|n| sql.contains(n)) {
            return Err(DbError::Query("boom".into()));
        }
        for (needle, cols, rows) in &self.rules {
            if sql.contains(needle) {
                return Ok(vec![QueryResult::new(cols.clone(), rows.clone())]);
            }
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
fn fetch_via_schema_mysql_postgres_sqlite_mongo() {
    // MySQL：sync 拉取 + 表选项
    let d = MatchDriver::new("mysql")
        .rule("SCHEMATA", vec![vec![json!("app")]])
        .rule("information_schema.COLUMNS c", vec![
            vec![json!("users"), json!("id"), json!("bigint unsigned"), json!("NO"), json!(null), json!("PRI"), json!("auto_increment"), json!("主键")],
            vec![json!("users"), json!("name"), json!("varchar(99)"), json!("YES"), json!("anon"), json!(""), json!(""), json!(null)],
        ])
        .rule("CAST(ENGINE AS CHAR)", vec![vec![json!("InnoDB"), json!("utf8mb4_general_ci"), json!("用户表")]]);
    let design = block_on(fetch_table_design(&d, &params(), "mysql", Some("app"), "users")).unwrap();
    assert_eq!(design.engine.as_deref(), Some("InnoDB"));
    assert_eq!(design.charset.as_deref(), Some("utf8mb4"));
    assert_eq!(design.comment.as_deref(), Some("用户表"));
    assert!(design.columns[0].data_type.contains("unsigned"));
    assert_eq!(design.columns[1].length.as_deref(), Some("99"));
    // 表不存在
    assert!(block_on(fetch_table_design(&d, &params(), "mysql", Some("app"), "ghost")).is_err());
    // 表选项查询失败容忍
    let mut d2 = MatchDriver::new("mysql")
        .rule("SCHEMATA", vec![vec![json!("app")]])
        .rule("information_schema.COLUMNS c", vec![vec![json!("users"), json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!(""), json!(null)]]);
    d2.fail_contains = Some("CAST(ENGINE");
    assert!(block_on(fetch_table_design(&d2, &params(), "mysql", Some("app"), "users")).is_ok());

    // Postgres：serial 回填 + 表注释
    let d = MatchDriver::new("postgres")
        .rule("pg_namespace WHERE", vec![vec![json!("public")]])
        .rule("format_type", vec![
            vec![json!("users"), json!("id"), json!("bigint"), json!(true), json!("nextval('s')"), json!(""), json!(null), json!(true)],
            vec![json!("users"), json!("code"), json!("character varying(32)"), json!(false), json!("'x'"), json!(""), json!("编码"), json!(false)],
        ])
        .rule("obj_description", vec![vec![json!("用户表")]]);
    let design = block_on(fetch_table_design(&d, &params(), "postgres", None, "users")).unwrap();
    assert_eq!(design.columns[0].data_type, "bigint");
    assert!(design.columns[0].default.is_none());
    assert_eq!(design.comment.as_deref(), Some("用户表"));

    // SQLite / Mongo / ES 经 schema
    let d = MatchDriver::new("sqlite")
        .rule("database_list", vec![vec![json!(0), json!("main"), json!("")]])
        .rule("pragma_table_info", vec![vec![json!("t"), json!("id"), json!("INTEGER"), json!(1), json!(null), json!(1), json!("CREATE TABLE t (id INTEGER PRIMARY KEY)")]]);
    let design = block_on(fetch_table_design(&d, &params(), "sqlite", None, "t")).unwrap();
    assert_eq!(design.columns.len(), 1);
    let d = MatchDriver::new("mongo")
        .rule("getCollectionNames", vec![vec![json!("users")]])
        .rule("aggregate", vec![vec![json!({"_id": 1, "name": "a"})]]);
    let design = block_on(fetch_table_design(&d, &params(), "mongo", None, "users")).unwrap();
    assert_eq!(design.columns.len(), 2);
    let d = MatchDriver::new("elasticsearch").rule("GET /_mapping", vec![vec![json!({"users": {"mappings": {"properties": {"name": {"type": "keyword"}}}}})]]);
    let design = block_on(fetch_table_design(&d, &params(), "elasticsearch", None, "users")).unwrap();
    assert_eq!(design.columns.len(), 1);
    // Cassandra 经 schema
    let d = MatchDriver::new("cassandra")
        .rule("system_schema.columns", vec![vec![json!("users"), json!("id"), json!("uuid"), json!("partition_key"), json!(0)]]);
    let design = block_on(fetch_table_design(&d, &params(), "cassandra", Some("ks"), "users")).unwrap();
    assert_eq!(design.columns.len(), 1);
}

#[test]
fn fetch_duckdb_full() {
    let d = MatchDriver::new("duckdb")
        .rule("information_schema.columns", vec![
            vec![json!("id"), json!("BIGINT"), json!("NO"), json!("nextval('s')"), json!(null), json!(null), json!(null)],
            vec![json!("name"), json!("VARCHAR"), json!("YES"), json!("'x'"), json!(99), json!(null), json!(null)],
            vec![json!("amount"), json!("DECIMAL"), json!("YES"), json!(null), json!(null), json!(10), json!(2)],
            vec![json!("ratio"), json!("DOUBLE"), json!("no"), json!(null), json!(null), json!(15), json!(0)],
            vec![json!(null), json!("INT"), json!("YES"), json!(null), json!(null), json!(null), json!(null)],
        ])
        .rule("duckdb_indexes", vec![
            vec![json!("pk_idx"), json!(true), json!(true), json!("[id]")],
            vec![json!("idx_name"), json!(false), json!(false), json!("[\"name\"]")],
            vec![json!("idx_empty"), json!(false), json!(false), json!("[]")],
            vec![json!(null), json!(false), json!(false), json!("[id]")],
        ])
        .rule("duckdb_constraints", vec![
            vec![json!("PRIMARY KEY"), json!(["id"])],
            vec![json!("UNIQUE"), json!("[name]")],
            vec![json!("PRIMARY KEY"), json!("[name]")],
            vec![json!("PRIMARY KEY"), json!(null)],
        ])
        .rule("key_column_usage k", vec![
            vec![json!("fk1"), json!("org_id"), json!("orgs"), json!("id"), json!("CASCADE"), json!("NO ACTION")],
            vec![json!("fk1"), json!("org2"), json!("orgs"), json!("id2"), json!("CASCADE"), json!("NO ACTION")],
            vec![json!(null), json!("x"), json!("orgs"), json!("id"), json!(null), json!(null)],
        ])
        .rule("duckdb_columns", vec![
            vec![json!("name"), json!("名称")],
            vec![json!("ghost"), json!("x")],
            vec![json!("id"), json!("")],
        ]);
    let design = block_on(fetch_table_design(&d, &params(), "duckdb", None, "users")).unwrap();
    assert_eq!(design.columns.len(), 4);
    assert!(design.columns[0].auto_increment && design.columns[0].primary_key);
    assert_eq!(design.columns[1].length.as_deref(), Some("99"));
    assert_eq!(design.columns[2].length.as_deref(), Some("10,2"));
    assert_eq!(design.indexes.len(), 1);
    assert_eq!(design.foreign_keys[0].columns.len(), 2);
    assert_eq!(design.columns[1].comment.as_deref(), Some("名称"));
    // 表不存在
    let d = MatchDriver::new("duckdb");
    assert!(block_on(fetch_table_design(&d, &params(), "duckdb", None, "ghost")).is_err());
    // 可选查询全失败容忍
    let mut d = MatchDriver::new("duckdb")
        .rule("information_schema.columns", vec![vec![json!("id"), json!("BIGINT"), json!("NO"), json!(null), json!(null), json!(null), json!(null)]]);
    d.fail_contains = Some("duckdb_");
    assert!(block_on(fetch_table_design(&d, &params(), "duckdb", None, "t")).is_ok());
}

#[test]
fn fetch_sqlserver_clickhouse_full() {
    let d = MatchDriver::new("sql_server")
        .rule("SELECT s.name FROM sys.tables", vec![vec![json!("dbo")]])
        .rule("FROM sys.columns c", vec![
            vec![json!("id"), json!("bigint"), json!(8), json!(19), json!(0), json!(false), json!(true), json!(null), json!("主键")],
            vec![json!("name"), json!("nvarchar"), json!(200), json!(0), json!(0), json!(true), json!(false), json!("('anon')"), json!(null)],
            vec![json!("bio"), json!("varchar"), json!(-1), json!(0), json!(0), json!(true), json!(false), json!(null), json!(null)],
            vec![json!("amount"), json!("decimal"), json!(9), json!(10), json!(2), json!(true), json!(false), json!("((0))"), json!(null)],
            vec![json!("created"), json!("datetime2"), json!(8), json!(27), json!(7), json!(true), json!(false), json!("(sysdatetime())"), json!(null)],
            vec![json!("score"), json!("float"), json!(8), json!(24), json!(0), json!(true), json!(false), json!(null), json!(null)],
            vec![json!("ratio"), json!("float"), json!(8), json!(53), json!(0), json!(true), json!(false), json!(null), json!(null)],
            vec![json!(null), json!("int"), json!(4), json!(10), json!(0), json!(true), json!(false), json!(null), json!(null)],
        ])
        .rule("FROM sys.indexes i", vec![
            vec![json!("PK_users"), json!(true), json!(true), json!("id")],
            vec![json!("idx_name"), json!(false), json!(false), json!("name")],
            vec![json!("idx_name"), json!(false), json!(false), json!("bio")],
            vec![json!(null), json!(false), json!(false), json!("x")],
        ])
        .rule("FROM sys.foreign_keys fk", vec![
            vec![json!("fk1"), json!("id"), json!("orgs"), json!("id"), json!("CASCADE"), json!("NO_ACTION")],
            vec![json!("fk1"), json!("name"), json!("orgs"), json!("name"), json!("CASCADE"), json!("NO_ACTION")],
        ])
        .rule("sys.extended_properties ep", vec![vec![json!("用户表")]]);
    let design = block_on(fetch_table_design(&d, &params(), "sql_server", Some("dbo"), "users")).unwrap();
    assert_eq!(design.columns.len(), 7);
    assert!(design.columns[0].primary_key && design.columns[0].auto_increment);
    assert_eq!(design.columns[1].length.as_deref(), Some("100"));
    assert_eq!(design.columns[2].length.as_deref(), Some("max"));
    assert_eq!(design.columns[3].length.as_deref(), Some("10,2"));
    assert_eq!(design.columns[4].length.as_deref(), Some("7"));
    assert_eq!(design.columns[5].length.as_deref(), Some("24"));
    assert!(design.columns[6].length.is_none());
    assert_eq!(design.indexes[0].columns.len(), 2);
    assert_eq!(design.foreign_keys[0].on_update.as_deref(), Some("NO ACTION"));
    assert_eq!(design.comment.as_deref(), Some("用户表"));
    // schema 查不到回退全库找；表不存在
    let d = MatchDriver::new("sql_server");
    assert!(block_on(fetch_table_design(&d, &params(), "sql_server", Some("mydb"), "ghost")).is_err());
    let d = MatchDriver::new("sql_server")
        .rule("SELECT s.name FROM sys.tables", vec![vec![json!("sales")]])
        .rule("FROM sys.columns c", vec![vec![json!("id"), json!("int"), json!(4), json!(10), json!(0), json!(false), json!(false), json!(null), json!(null)]]);
    let design = block_on(fetch_table_design(&d, &params(), "sql_server", None, "t")).unwrap();
    assert_eq!(design.schema.as_deref(), Some("sales"));

    // ClickHouse
    let d = MatchDriver::new("clickhouse")
        .rule("FROM system.columns", vec![
            vec![json!("id"), json!("Int64"), json!(""), json!(""), json!("主键"), json!(1)],
            vec![json!("name"), json!("Nullable(String)"), json!("DEFAULT"), json!("'x'"), json!(null), json!(0)],
            vec![json!("tags"), json!("Array(String)"), json!("MATERIALIZED"), json!("[]"), json!(null), json!(0)],
            vec![json!(null), json!("Int64"), json!(""), json!(""), json!(null), json!(0)],
        ])
        .rule("FROM system.tables", vec![vec![json!("MergeTree"), json!("toYYYYMM(created)"), json!("id"), json!("事件")]])
        .rule("data_skipping_indices", vec![
            vec![json!("idx_name"), json!("name")],
            vec![json!("idx_none"), json!("ghost_col")],
            vec![json!(null), json!("id")],
        ]);
    let design = block_on(fetch_table_design(&d, &params(), "clickhouse", None, "events")).unwrap();
    assert_eq!(design.columns.len(), 3);
    assert!(design.columns[1].nullable);
    assert_eq!(design.engine.as_deref(), Some("MergeTree"));
    assert_eq!(design.indexes.len(), 1);
    let d = MatchDriver::new("clickhouse");
    assert!(block_on(fetch_table_design(&d, &params(), "clickhouse", None, "ghost")).is_err());
}

#[test]
fn fetch_doris_tdengine_full() {
    for kind in ["doris", "starrocks"] {
        let d = MatchDriver::new(kind)
            .rule("information_schema.COLUMNS", vec![
                vec![json!("id"), json!("bigint"), json!("NO"), json!(null), json!("PRI"), json!("auto_increment"), json!("主键")],
                vec![json!("v"), json!("bigint"), json!("YES"), json!("0"), json!(""), json!(""), json!(null)],
                vec![json!(null), json!("int"), json!("YES"), json!(null), json!(""), json!(""), json!(null)],
            ])
            .rule("TABLE_COMMENT", vec![vec![json!("表注释")]])
            .rule("SHOW CREATE TABLE", vec![vec![json!("t"), json!(
                "CREATE TABLE t (id bigint, v bigint) UNIQUE KEY(`id`) DISTRIBUTED BY HASH(`id`) BUCKETS 8 PROPERTIES (\"replication_num\" = \"3\")"
            )]])
            .rule_cols("SHOW INDEX", vec!["Table", "Non_unique", "Key_name", "Seq_in_index", "Column_name"], vec![
                vec![json!("t"), json!(1), json!("idx_v"), json!(1), json!("v")],
                vec![json!("t"), json!(0), json!("PRIMARY"), json!(1), json!("id")],
                vec![json!("t"), json!(1), json!("idx_v"), json!(2), json!("id")],
            ]);
        let design = block_on(fetch_table_design(&d, &params(), kind, None, "t")).unwrap();
        assert_eq!(design.model.as_deref(), Some("UNIQUE"), "{kind}");
        assert_eq!(design.distributed_by, vec!["id"]);
        assert_eq!(design.buckets, Some(8));
        assert_eq!(design.replication, Some(3));
        assert_eq!(design.indexes[0].columns.len(), 2);
        assert_eq!(design.comment.as_deref(), Some("表注释"));
    }
    // 无库/表不存在
    let d = MatchDriver::new("doris");
    assert!(block_on(fetch_table_design(&d, &ConnectionParams::default(), "doris", None, "t")).is_err());
    assert!(block_on(fetch_table_design(&d, &params(), "doris", None, "ghost")).is_err());

    // TDengine 超级表/子表/普通推断
    let describe = vec![
        vec![json!("ts"), json!("TIMESTAMP"), json!(8), json!("")],
        vec![json!("v"), json!("FLOAT"), json!(4), json!("")],
        vec![json!("device"), json!("NCHAR"), json!(64), json!("TAG")],
        vec![json!(null), json!("INT"), json!(4), json!("")],
    ];
    let d = MatchDriver::new("tdengine")
        .rule("DESCRIBE", describe.clone())
        .rule("ins_stables", vec![vec![json!("meters")]]);
    let design = block_on(fetch_table_design(&d, &params(), "tdengine", None, "meters")).unwrap();
    assert_eq!(design.tdengine_mode.as_deref(), Some("super"));
    assert_eq!(design.tags.len(), 1);
    assert_eq!(design.tags[0].length.as_deref(), Some("64"));
    let d = MatchDriver::new("tdengine")
        .rule("DESCRIBE", describe.clone())
        .rule("ins_tables", vec![vec![json!("meters")]]);
    let design = block_on(fetch_table_design(&d, &params(), "tdengine", None, "meter_1")).unwrap();
    assert_eq!(design.tdengine_mode.as_deref(), Some("child"));
    let d = MatchDriver::new("tdengine").rule("DESCRIBE", vec![vec![json!("ts"), json!("TIMESTAMP"), json!(8), json!("")]]);
    let design = block_on(fetch_table_design(&d, &params(), "tdengine", None, "t")).unwrap();
    assert_eq!(design.tdengine_mode.as_deref(), Some("normal"));
    let d = MatchDriver::new("tdengine");
    assert!(block_on(fetch_table_design(&d, &ConnectionParams::default(), "tdengine", None, "t")).is_err());
    assert!(block_on(fetch_table_design(&d, &params(), "tdengine", None, "ghost")).is_err());
}
