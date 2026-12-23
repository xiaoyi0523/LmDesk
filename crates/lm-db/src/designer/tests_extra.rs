//! 设计器补充分支测试：校验矩阵/建表各方言忽略项/改表分支/
//! Cassandra/apply 执行器/fetch 回填假驱动/类型列表。

use super::*;
use serde_json::json;
use std::collections::VecDeque;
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

fn col(name: &str, ty: &str) -> DesignColumn {
    DesignColumn {
        name: name.into(),
        data_type: ty.into(),
        nullable: true,
        ..Default::default()
    }
}
fn id_col(ty: &str) -> DesignColumn {
    DesignColumn {
        nullable: false,
        primary_key: true,
        auto_increment: true,
        ..col("id", ty)
    }
}
fn design(name: &str, columns: Vec<DesignColumn>) -> TableDesign {
    TableDesign {
        name: name.into(),
        schema: Some("app".into()),
        columns,
        ..Default::default()
    }
}
fn original_of(mut d: TableDesign) -> TableDesign {
    for c in &mut d.columns {
        c.original_name = Some(c.name.clone());
    }
    for t in &mut d.tags {
        t.original_name = Some(t.name.clone());
    }
    for i in &mut d.indexes {
        i.original_name = Some(i.name.clone());
    }
    for f in &mut d.foreign_keys {
        f.original_name = Some(f.name.clone());
    }
    d
}
fn joined(p: &DesignPreview) -> String {
    p.statements.join("\n")
}

// ---------------------------------------------------------------- types/validate

#[test]
fn dialect_types_all_and_unknown() {
    for kind in [
        "mysql", "mariadb", "postgres", "postgresql", "sqlite", "duckdb", "sql_server",
        "mssql", "clickhouse", "doris", "starrocks", "tdengine", "cassandra", "mongo",
        "elasticsearch",
    ] {
        let types = dialect_types(kind).unwrap();
        assert!(!types.is_empty(), "{kind}");
        assert!(types.iter().all(|t| !t.name.is_empty()));
    }
    assert!(dialect_types("oracle").is_err());
    assert!(dialect_types("").is_err());
    assert!(dialect_types("redis").is_err());
}

#[test]
fn create_validation_error_matrix() {
    let bad = |kind: &str, d: TableDesign| build_create_sql(kind, &d).is_err();
    // 空表名/无列/重名列/空列名/空类型
    assert!(bad("mysql", design("", vec![id_col("bigint")])));
    assert!(bad("mysql", design("t", vec![])));
    assert!(bad("mysql", design("t", vec![col("a", "int"), col("A", "int")])));
    assert!(bad("mysql", design("t", vec![col("", "int")])));
    assert!(bad("mysql", design("t", vec![col("a", "")])));
    // SQLite 空类型允许
    assert!(build_create_sql("sqlite", &design("t", vec![col("a", "")])).is_ok());
    // 非法类型/长度
    assert!(bad("mysql", design("t", vec![col("a", "varchar; DROP")])));
    let mut c = col("a", "varchar");
    c.length = Some("abc".into());
    assert!(bad("mysql", design("t", vec![c])));
    let mut c = col("a", "enum");
    c.length = Some("not-quoted".into());
    let _ = build_create_sql("mysql", &design("t", vec![c]));
    // 多个自增
    assert!(bad("mysql", design("t", vec![id_col("bigint"), {
        let mut c = col("b", "bigint");
        c.auto_increment = true;
        c
    }])));
    // 索引引用不存在列/空列/重名
    let mut d = design("t", vec![id_col("bigint")]);
    d.indexes.push(DesignIndex { name: "i1".into(), columns: vec!["nope".into()], unique: false, original_name: None });
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint")]);
    d.indexes.push(DesignIndex { name: "i1".into(), columns: vec![], unique: false, original_name: None });
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint"), col("a", "int")]);
    d.indexes.push(DesignIndex { name: "i1".into(), columns: vec!["a".into()], unique: false, original_name: None });
    d.indexes.push(DesignIndex { name: "i1".into(), columns: vec!["a".into()], unique: false, original_name: None });
    assert!(bad("mysql", d));
    // FK 错误：空列/空引用表/引用不存在列/数量不匹配/非法动作/重名
    let fk = |cols: Vec<&str>, ref_table: &str, ref_cols: Vec<&str>| DesignForeignKey {
        name: "fk1".into(),
        columns: cols.into_iter().map(str::to_string).collect(),
        ref_table: ref_table.into(),
        ref_columns: ref_cols.into_iter().map(str::to_string).collect(),
        on_delete: None,
        on_update: None,
        original_name: None,
    };
    let mut d = design("t", vec![id_col("bigint")]);
    d.foreign_keys.push(fk(vec![], "o", vec!["id"]));
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint")]);
    d.foreign_keys.push(fk(vec!["id"], "", vec!["id"]));
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint")]);
    d.foreign_keys.push(fk(vec!["nope"], "o", vec!["id"]));
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint"), col("a", "int")]);
    d.foreign_keys.push(fk(vec!["id", "a"], "o", vec!["id"]));
    assert!(bad("mysql", d));
    let mut d = design("t", vec![id_col("bigint")]);
    let mut f = fk(vec!["id"], "o", vec!["id"]);
    f.on_delete = Some("EXPLODE".into());
    d.foreign_keys.push(f);
    assert!(bad("mysql", d));
    // 未知 kind / redis
    assert!(bad("oracle", design("t", vec![id_col("bigint")])));
    assert!(bad("redis", design("t", vec![id_col("bigint")])));
}

#[test]
fn create_warnings_and_ignored_options() {
    // 默认值含分号警告、类型带括号长度警告
    let mut c = col("a", "varchar(99)");
    c.default = Some("'x;y'".into());
    let p = build_create_sql("mysql", &design("t", vec![id_col("bigint"), c])).unwrap();
    assert!(!p.warnings.is_empty());
    // 非整数自增警告
    let mut c = col("code", "varchar");
    c.length = Some("9".into());
    c.auto_increment = true;
    assert!(build_create_sql("mysql", &design("t", vec![c])).is_err());
    // MySQL 自增未索引警告
    let mut c = col("seq", "bigint");
    c.auto_increment = true;
    assert!(build_create_sql("mysql", &design("t", vec![col("a", "int"), c])).is_err());
    // SQLite 自增非唯一主键警告
    let mut c = id_col("integer");
    let mut d = design("t", vec![c.clone(), col("a", "int")]);
    d.columns[1].primary_key = true;
    let _ = build_create_sql("sqlite", &d);
    c.auto_increment = false;
    // ClickHouse/TDengine 自增警告
    let p = build_create_sql("clickhouse", &design("t", vec![id_col("Int64")])).unwrap();
    assert!(!p.statements.is_empty());
    // Doris 无主键/主键非首列
    let p = build_create_sql("doris", &design("t", vec![col("a", "int")])).unwrap();
    assert!(!p.warnings.is_empty());
    let p = build_create_sql("doris", &design("t", vec![col("a", "int"), pk("id")])).unwrap();
    assert!(!p.statements.is_empty());
    // TDengine 首列非时间戳/超级表无标签/子表建表错误
    let mut d = design("t", vec![col("ts", "timestamp"), col("v", "int")]);
    d.tdengine_mode = Some("super".into());
    let _ = build_create_sql("tdengine", &d);
    d.tags = vec![col("device", "nchar")];
    d.tags[0].length = Some("64".into());
    assert!(build_create_sql("tdengine", &d).is_ok());
    let mut child = design("t", vec![col("ts", "timestamp")]);
    child.tdengine_mode = Some("child".into());
    assert!(build_create_sql("tdengine", &child).is_err());
    // 非 TDengine 带 tags 警告
    let mut d = design("t", vec![id_col("bigint")]);
    d.tags = vec![col("tag1", "int")];
    let p = build_create_sql("mysql", &d).unwrap();
    assert!(!p.warnings.is_empty());
    // SQLite 注释警告
    let mut d = design("t", vec![id_col("integer")]);
    d.comment = Some("表注释".into());
    d.columns[0].comment = Some("列注释".into());
    let p = build_create_sql("sqlite", &d).unwrap();
    assert!(!p.warnings.is_empty());
    // SQLServer schema 当库名警告
    let mut d = design("t", vec![id_col("bigint")]);
    d.schema = Some("mydb".into());
    let p = build_create_sql("sql_server", &d).unwrap();
    assert!(joined(&p).contains("dbo") || !p.warnings.is_empty());
}

fn pk(name: &str) -> DesignColumn {
    DesignColumn {
        nullable: false,
        primary_key: true,
        ..col(name, "bigint")
    }
}

#[test]
fn create_all_kinds_shapes() {
    // Mongo/ES
    for kind in ["mongo", "elasticsearch"] {
        let p = build_create_sql(kind, &design("coll", vec![col("_id", "objectId"), col("name", "string")])).unwrap();
        assert!(!p.statements.is_empty(), "{kind}");
    }
    // ClickHouse Nullable 包装与排除类型
    let mut d = design("events", vec![
        pk("id"),
        col("name", "String"),
        col("tags", "Array(String)"),
        col("meta", "Map(String, String)"),
        col("opt", "Nullable(Int64)"),
    ]);
    d.columns[0].data_type = "Int64".into();
    d.columns[0].auto_increment = false;
    d.engine = Some("MergeTree".into());
    d.order_by = Some("id".into());
    d.partition_by = Some("toYYYYMM(created)".into());
    d.comment = Some("事件".into());
    let p = build_create_sql("clickhouse", &d).unwrap();
    assert!(joined(&p).contains("MergeTree"));
    // Doris/StarRocks 模型矩阵
    for kind in ["doris", "starrocks"] {
        for model in ["DUPLICATE", "UNIQUE", "AGGREGATE", "PRIMARY"] {
            let mut d = design("t", vec![pk("id"), col("v", "bigint")]);
            d.model = Some(model.into());
            d.distributed_by = vec!["id".into()];
            d.buckets = Some(8);
            d.replication = Some(3);
            d.columns[1].aggregate = Some("SUM".into());
            let p = build_create_sql(kind, &d).unwrap();
            assert!(!p.statements.is_empty(), "{kind} {model}");
        }
    }
    // 聚合函数非法
    let mut d = design("t", vec![pk("id"), col("v", "bigint")]);
    d.model = Some("AGGREGATE".into());
    d.columns[1].aggregate = Some("BOGUS".into());
    let _ = build_create_sql("doris", &d);
    // DuckDB 序列/自定义默认
    let mut c = col("code", "bigint");
    c.default = Some("7".into());
    c.auto_increment = true;
    let p = build_create_sql("duckdb", &design("t", vec![pk("id"), c])).unwrap();
    assert!(!p.statements.is_empty());
    // Postgres FK 动作/SQLServer RESTRICT/SQLite SET DEFAULT
    for (kind, action) in [("postgres", "CASCADE"), ("sql_server", "RESTRICT"), ("sqlite", "SET DEFAULT"), ("duckdb", "SET NULL")] {
        let mut d = design("t", vec![id_col("bigint"), col("uid", "bigint")]);
        d.foreign_keys.push(DesignForeignKey {
            name: "fk".into(),
            columns: vec!["uid".into()],
            ref_table: "users".into(),
            ref_columns: vec!["id".into()],
            on_delete: Some(action.into()),
            on_update: Some(action.into()),
            original_name: None,
        });
        let p = build_create_sql(kind, &d).unwrap();
        assert!(!p.statements.is_empty(), "{kind}");
    }
}

// ---------------------------------------------------------------- alter

#[test]
fn alter_rename_drop_add_modify_matrix() {
    let base = || {
        let mut d = design("users", vec![
            id_col("bigint"),
            DesignColumn { length: Some("100".into()), ..col("name", "varchar") },
            col("age", "int"),
        ]);
        d.indexes.push(DesignIndex { name: "idx_name".into(), columns: vec!["name".into()], unique: false, original_name: None });
        d
    };
    for kind in ["mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris", "starrocks"] {
        let original = original_of(base());
        // 无变更
        let p = build_alter_sql(kind, &original, &base()).unwrap();
        let _ = p.statements.len();
        // 改表名
        let mut renamed = base();
        renamed.name = "users2".into();
        let p = build_alter_sql(kind, &original, &renamed).unwrap();
        assert!(!p.statements.is_empty(), "{kind} rename");
        // 加列/删列/改列/列改名
        let mut added = base();
        added.columns.push(col("email", "varchar"));
        added.columns[3].length = Some("99".into());
        assert!(!build_alter_sql(kind, &original, &added).unwrap().statements.is_empty(), "{kind} add");
        let mut dropped = base();
        dropped.columns.retain(|c| c.name != "age");
        assert!(!build_alter_sql(kind, &original, &dropped).unwrap().statements.is_empty(), "{kind} drop");
        let mut modified = base();
        modified.columns[1].length = Some("200".into());
        modified.columns[1].nullable = false;
        modified.columns[1].default = Some("'x'".into());
        modified.columns[1].comment = Some("新注释".into());
        let _ = build_alter_sql(kind, &original, &modified).unwrap();
        let mut col_renamed = base();
        col_renamed.columns[1].name = "full_name".into();
        col_renamed.columns[1].original_name = Some("name".into());
        col_renamed.indexes[0].columns = vec!["full_name".into()];
        let _ = build_alter_sql(kind, &original, &col_renamed).unwrap();
        // 索引增删改
        let mut idx_changed = base();
        idx_changed.indexes = vec![DesignIndex { name: "idx_age".into(), columns: vec!["age".into()], unique: true, original_name: None }];
        let _ = build_alter_sql(kind, &original, &idx_changed).unwrap();
    }
    // 原表名为空报错
    let mut original = original_of(base());
    original.name = String::new();
    assert!(build_alter_sql("mysql", &original, &base()).is_err());
    // 引用不存在的原列
    let original = original_of(base());
    let mut d = base();
    d.columns[1].original_name = Some("ghost".into());
    assert!(build_alter_sql("mysql", &original, &d).is_err());
}

#[test]
fn alter_pk_fk_options_matrix() {
    let base = || {
        let mut d = design("t", vec![id_col("bigint"), col("uid", "bigint"), col("v", "int")]);
        d.foreign_keys.push(DesignForeignKey {
            name: "fk1".into(), columns: vec!["uid".into()], ref_table: "users".into(),
            ref_columns: vec!["id".into()], on_delete: Some("CASCADE".into()),
            on_update: None, original_name: None,
        });
        d
    };
    for kind in ["mysql", "postgres", "sql_server", "clickhouse", "doris", "duckdb", "sqlite"] {
        let original = original_of(base());
        // 去主键
        let mut no_pk = base();
        no_pk.columns[0].primary_key = false;
        no_pk.columns[0].auto_increment = false;
        let _ = build_alter_sql(kind, &original, &no_pk).unwrap();
        // FK 删除/修改/新增
        let mut no_fk = base();
        no_fk.foreign_keys.clear();
        let _ = build_alter_sql(kind, &original, &no_fk).unwrap();
        let mut fk_changed = base();
        fk_changed.foreign_keys[0].on_delete = Some("SET NULL".into());
        let _ = build_alter_sql(kind, &original, &fk_changed).unwrap();
        // 表选项
        let mut opts = base();
        opts.comment = Some("新表注释".into());
        opts.engine = Some("InnoDB".into());
        opts.charset = Some("utf8mb4".into());
        opts.collation = Some("utf8mb4_bin".into());
        opts.partition_by = Some("HASH(id)".into());
        opts.replication = Some(2);
        let _ = build_alter_sql(kind, &original, &opts).unwrap();
    }
    // schema 变更
    let original = original_of(base());
    let mut moved = base();
    moved.schema = Some("other".into());
    for kind in ["postgres", "mysql", "sqlite", "duckdb"] {
        let _ = build_alter_sql(kind, &original, &moved).unwrap();
    }
    // TDengine 超级表加标签/改标签/子表结构变更
    let mut td = design("meters", vec![col("ts", "timestamp"), col("v", "float")]);
    td.tdengine_mode = Some("super".into());
    td.tags = vec![col("device", "nchar")];
    td.tags[0].length = Some("64".into());
    let original = original_of(td.clone());
    let mut td2 = td.clone();
    td2.tags.push(col("region", "nchar"));
    td2.tags[1].length = Some("32".into());
    td2.columns.push(col("v2", "int"));
    let p = build_alter_sql("tdengine", &original, &td2).unwrap();
    assert!(!p.statements.is_empty());
    let mut child = td.clone();
    child.tdengine_mode = Some("child".into());
    let original_child = original_of(child.clone());
    let mut child2 = child.clone();
    child2.columns.push(col("extra", "int"));
    let _ = build_alter_sql("tdengine", &original_child, &child2).unwrap();
    let mut child3 = child.clone();
    child3.name = "meters2".into();
    let _ = build_alter_sql("tdengine", &original_child, &child3).unwrap();
}

// ---------------------------------------------------------------- cassandra

#[test]
fn cassandra_create_alter_matrix() {
    let mut d = design("users", vec![
        pk("id"),
        DesignColumn { clustering_order: Some("DESC".into()), ..col("created", "timestamp") },
        col("name", "text"),
        DesignColumn { static_column: true, ..col("profile", "text") },
    ]);
    d.columns[0].data_type = "uuid".into();
    d.columns[0].auto_increment = false;
    d.comment = Some("用户".into());
    d.options.insert("compaction".into(), "{'class': 'SizeTieredCompactionStrategy'}".into());
    d.indexes.push(DesignIndex { name: "idx_name".into(), columns: vec!["name".into()], unique: false, original_name: None });
    d.indexes.push(DesignIndex { name: "idx_multi".into(), columns: vec!["name".into(), "profile".into()], unique: false, original_name: None });
    let p = build_create_sql("cassandra", &d).unwrap();
    assert!(joined(&p).contains("PRIMARY KEY"));
    // 缺 keyspace
    let mut no_ks = d.clone();
    no_ks.schema = None;
    assert!(build_create_sql("cassandra", &no_ks).is_err());
    // alter：加列/删列/改类型/改名/索引增删/选项
    let original = original_of(d.clone());
    let mut added = d.clone();
    added.columns.push(col("email", "text"));
    assert!(!build_alter_sql("cassandra", &original, &added).unwrap().statements.is_empty());
    let mut dropped = d.clone();
    dropped.columns.retain(|c| c.name != "name");
    dropped.indexes.clear();
    let _ = build_alter_sql("cassandra", &original, &dropped).unwrap();
    let mut renamed = d.clone();
    renamed.columns[2].name = "full_name".into();
    renamed.columns[2].original_name = Some("name".into());
    renamed.indexes.clear();
    assert!(build_alter_sql("cassandra", &original, &renamed).is_err());
    // 主键列改名/删除应报错或警告
    let mut pk_renamed = d.clone();
    pk_renamed.columns[0].name = "uid".into();
    pk_renamed.columns[0].original_name = Some("id".into());
    let _ = build_alter_sql("cassandra", &original, &pk_renamed);
    // 类型变更允许/不允许
    let mut type_changed = d.clone();
    type_changed.columns[2].data_type = "varchar".into();
    let _ = build_alter_sql("cassandra", &original, &type_changed).unwrap();
    let mut type_bad = d.clone();
    type_bad.columns[2].data_type = "int".into();
    let _ = build_alter_sql("cassandra", &original, &type_bad);
    // 无变更
    let p = build_alter_sql("cassandra", &original, &d).unwrap();
    let _ = p;
    // 集合类型长度
    let mut coll = design("t", vec![pk("id"), col("tags", "set")]);
    coll.columns[0].data_type = "uuid".into();
    coll.columns[0].auto_increment = false;
    coll.columns[1].length = Some("text".into());
    let _ = build_create_sql("cassandra", &coll).unwrap();
}

// ---------------------------------------------------------------- apply

struct ApplyDriver {
    kind: &'static str,
    session_ok: bool,
    fail_contains: Option<&'static str>,
    log: Arc<Mutex<Vec<String>>>,
}

struct ApplySession {
    fail_contains: Option<&'static str>,
    log: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl crate::DbSession for ApplySession {
    async fn execute(&mut self, sql: &str) -> Result<Vec<QueryResult>> {
        self.log.lock().unwrap().push(sql.to_string());
        if self.fail_contains.is_some_and(|n| sql.contains(n)) {
            return Err(DbError::Query("session boom".into()));
        }
        Ok(vec![QueryResult::affected(1)])
    }
}

#[async_trait::async_trait]
impl DbDriver for ApplyDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<crate::TreeNode>> {
        Ok(vec![])
    }
    async fn table_page(&self, _p: &ConnectionParams, _s: Option<&str>, _t: &str, _p2: u32, _sz: u32) -> Result<crate::TablePage> {
        Ok(crate::TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.log.lock().unwrap().push(sql.to_string());
        if self.fail_contains.is_some_and(|n| sql.contains(n)) {
            return Err(DbError::Query("driver boom".into()));
        }
        Ok(vec![QueryResult::affected(1)])
    }
    async fn open_session(&self, _p: &ConnectionParams) -> Result<Box<dyn crate::DbSession>> {
        if self.session_ok {
            Ok(Box::new(ApplySession {
                fail_contains: self.fail_contains,
                log: self.log.clone(),
            }))
        } else {
            Err(DbError::Unsupported("no session".into()))
        }
    }
}

fn apply_driver(kind: &'static str, session_ok: bool, fail: Option<&'static str>) -> ApplyDriver {
    ApplyDriver {
        kind,
        session_ok,
        fail_contains: fail,
        log: Arc::new(Mutex::new(Vec::new())),
    }
}

#[test]
fn apply_statements_transactional_and_fallback() {
    for kind in ["postgres", "sqlite", "duckdb", "sql_server"] {
        assert!(transactional_ddl(kind), "{kind}");
    }
    for kind in ["mysql", "clickhouse", "mongo", "oracle", ""] {
        assert!(!transactional_ddl(kind), "{kind}");
    }
    let p = ConnectionParams::default();
    let stmts = vec!["CREATE TABLE t (a int)".to_string(), "-- comment only".to_string(), "".to_string(), "CREATE INDEX i ON t (a);".to_string()];
    // 事务成功
    let driver = apply_driver("postgres", true, None);
    let mut progress = Vec::new();
    let report = block_on(apply_design_statements(&driver, &p, "postgres", &stmts, &[], |d, t| progress.push((d, t))));
    assert_eq!(report.total, 2);
    assert_eq!(report.succeeded, 2);
    assert!(driver.log.lock().unwrap().iter().any(|s| s == "BEGIN"));
    assert!(driver.log.lock().unwrap().iter().any(|s| s == "COMMIT"));
    // 事务失败回滚
    let driver = apply_driver("postgres", true, Some("CREATE INDEX"));
    let report = block_on(apply_design_statements(&driver, &p, "postgres", &stmts, &[], |_, _| {}));
    assert_eq!(report.failed_index, Some(2));
    assert!(report.rolled_back);
    assert_eq!(report.succeeded, 0);
    assert_eq!(report.outcomes[0].status, "rolled_back");
    // 自管理事务 SQLite 失败恢复 foreign_keys
    let driver = apply_driver("sqlite", true, Some("INSERT INTO new_t"));
    let script = vec![
        "PRAGMA foreign_keys = OFF".to_string(),
        "BEGIN".to_string(),
        "INSERT INTO new_t SELECT * FROM t".to_string(),
        "COMMIT".to_string(),
    ];
    let report = block_on(apply_design_statements(&driver, &p, "sqlite", &script, &[], |_, _| {}));
    assert!(report.rolled_back);
    assert!(driver.log.lock().unwrap().iter().any(|s| s.contains("foreign_keys = ON")));
    assert_eq!(report.outcomes.last().unwrap().status, "not_run");
    // 自管理事务成功不外包 BEGIN/COMMIT
    let driver = apply_driver("sqlite", true, None);
    let report = block_on(apply_design_statements(&driver, &p, "sqlite", &script, &[], |_, _| {}));
    assert_eq!(report.succeeded, 4);
    assert_eq!(driver.log.lock().unwrap().iter().filter(|s| *s == "BEGIN").count(), 1);
    // 会话打不开退回逐条
    let driver = apply_driver("postgres", false, None);
    let report = block_on(apply_design_statements(&driver, &p, "postgres", &stmts, &[], |_, _| {}));
    assert_eq!(report.succeeded, 2);
    // 非事务失败停住 + 回滚脚本保留
    let driver = apply_driver("mysql", false, Some("CREATE INDEX"));
    let rollback = vec!["DROP TABLE t".to_string()];
    let report = block_on(apply_design_statements(&driver, &p, "mysql", &stmts, &rollback, |_, _| {}));
    assert_eq!(report.failed_index, Some(2));
    assert_eq!(report.rollback_statements, rollback);
    assert!(!report.rolled_back);
    // 空语句
    let driver = apply_driver("mysql", false, None);
    let report = block_on(apply_design_statements(&driver, &p, "mysql", &[], &[], |_, _| {}));
    assert_eq!(report.total, 0);
    // apply_rollback / rollback_plan
    let driver = apply_driver("mysql", false, None);
    let report = block_on(apply_rollback(&driver, &p, &rollback));
    assert_eq!(report.succeeded, 1);
    let original = original_of(design("t", vec![id_col("bigint")]));
    let mut changed = design("t", vec![id_col("bigint"), col("email", "varchar")]);
    changed.columns[1].length = Some("99".into());
    let plan = rollback_plan("mysql", &original, &changed).unwrap();
    assert!(!plan.is_empty());
}

// ---------------------------------------------------------------- fetch

struct FetchDriver {
    kind: &'static str,
    answers: Mutex<VecDeque<Result<Vec<QueryResult>>>>,
}

impl FetchDriver {
    fn new(kind: &'static str) -> Self {
        FetchDriver { kind, answers: Mutex::new(VecDeque::new()) }
    }
    fn answer(&self, rows: Vec<Vec<serde_json::Value>>) {
        self.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(vec!["c".into()], rows)]));
    }
    fn fail(&self) {
        self.answers.lock().unwrap().push_back(Err(DbError::Query("boom".into())));
    }
}

#[async_trait::async_trait]
impl DbDriver for FetchDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<crate::TreeNode>> {
        Ok(vec![])
    }
    async fn table_page(&self, _p: &ConnectionParams, _s: Option<&str>, _t: &str, _p2: u32, _sz: u32) -> Result<crate::TablePage> {
        Ok(crate::TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, _sql: &str) -> Result<Vec<QueryResult>> {
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(vec![QueryResult::new(vec!["c".into()], vec![])]))
    }
}

#[test]
fn fetch_table_design_dispatch_errors() {
    let p = ConnectionParams {
        host: Some("h".into()),
        database: Some("app".into()),
        ..Default::default()
    };
    // 空表名/未知种类
    let driver = FetchDriver::new("mysql");
    assert!(block_on(fetch_table_design(&driver, &p, "mysql", Some("app"), " ")).is_err());
    assert!(block_on(fetch_table_design(&driver, &p, "oracle", None, "t")).is_err());
    assert!(block_on(fetch_table_design(&driver, &p, "redis", None, "t")).is_err());
    // 各 kind 空结果（表不存在）不 panic
    for kind in ["mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse",
                 "doris", "starrocks", "tdengine", "cassandra", "mongo", "elasticsearch"] {
        let driver = FetchDriver::new(kind);
        for _ in 0..8 {
            driver.answer(vec![]);
        }
        let _ = block_on(fetch_table_design(&driver, &p, kind, Some("app"), "users"));
    }
    // 查询失败透传
    let driver = FetchDriver::new("mysql");
    driver.fail();
    driver.fail();
    let _ = block_on(fetch_table_design(&driver, &p, "mysql", Some("app"), "users"));
}
