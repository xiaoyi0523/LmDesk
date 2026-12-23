//! 同步补充分支测试：类型映射矩阵/DDL 生成/对比/ER alter/跨库/
//! 数据对比纯函数与假驱动 fetch。

use super::tests_common::*;
use super::*;
use serde_json::Value;

// ---------------------------------------------------------------- 假驱动

struct QueueDriver {
    kind: &'static str,
    answers: Mutex<VecDeque<Result<Vec<QueryResult>>>>,
    pages: Mutex<VecDeque<Result<TablePage>>>,
    executed: Arc<Mutex<Vec<String>>>,
}

impl QueueDriver {
    fn new(kind: &'static str) -> Self {
        QueueDriver {
            kind,
            answers: Mutex::new(VecDeque::new()),
            pages: Mutex::new(VecDeque::new()),
            executed: Arc::new(Mutex::new(Vec::new())),
        }
    }
    fn answer(&self, rows: Vec<Vec<Value>>) {
        self.answers
            .lock()
            .unwrap()
            .push_back(Ok(vec![QueryResult::new(vec!["c".into()], rows)]));
    }
    fn fail(&self) {
        self.answers
            .lock()
            .unwrap()
            .push_back(Err(DbError::Query("boom".into())));
    }
}

#[async_trait::async_trait]
impl DbDriver for QueueDriver {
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
        self.pages
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(TablePage::default()))
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.executed.lock().unwrap().push(sql.to_string());
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(vec![QueryResult::affected(1)]))
    }
}

fn params() -> ConnectionParams {
    ConnectionParams {
        host: Some("h".into()),
        database: Some("app".into()),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- 类型映射

#[test]
fn classify_and_map_type_full_matrix() {
    let types = [
        "bool", "boolean", "tinyint", "int8", "byte", "smallint", "int16", "int2",
        "int", "integer", "int32", "int4", "serial", "mediumint", "bigint", "int64",
        "bigserial", "long", "float", "float32", "real", "float4", "double", "float64",
        "double precision", "float8", "decimal(10,2)", "numeric", "money", "decimal128",
        "varchar(99)", "character varying(9)", "nvarchar(9)", "char(2)", "string",
        "varchar(5000)", "text", "longtext", "clob", "date", "date32", "time",
        "datetime", "datetime64(3)", "timestamp", "timestamptz", "json", "jsonb",
        "array", "map", "enum('a')", "blob", "bytea", "varbinary(9)", "uuid",
        "uniqueidentifier", "geometry", "Nullable(Int64)", "LowCardinality(String)",
        "Nullable(Nullable(String))", "",
    ];
    for ty in types {
        let _ = classify_type(ty);
    }
    assert_eq!(classify_type("varchar(5000)").0, TypeClass::Text);
    assert_eq!(classify_type("Nullable(Int64)").0, TypeClass::BigInt);
    assert_eq!(classify_type("decimal(10,2)").1.as_deref(), Some("10,2"));
    // 同种类原样返回
    assert_eq!(map_type("mysql", "mariadb", "varchar(9)"), ("varchar(9)".into(), None));
    // 全目标矩阵
    for tgt in [
        "mongo", "elasticsearch", "redis", "clickhouse", "cassandra", "tdengine",
        "sql_server", "postgres", "sqlite", "duckdb", "mysql", "doris", "starrocks",
        "unknown-target",
    ] {
        for ty in types {
            let (mapped, note) = map_type("mysql", tgt, ty);
            assert!(!mapped.is_empty() || tgt == "unknown-target" || ty.is_empty(), "{tgt} {ty}");
            if ty == "geometry" && matches!(tgt, "postgres" | "sqlite") {
                assert!(note.is_some(), "{tgt}");
            }
        }
    }
    // varchar 长度保留/夹取/缺省
    assert_eq!(map_type("mysql", "postgres", "varchar(99)").0, "varchar(99)");
    assert_eq!(map_type("mysql", "postgres", "varchar").0, "varchar(255)");
    assert_eq!(map_type("mysql", "sql_server", "varchar(9999)").0, "nvarchar(max)");
    assert_eq!(map_type("postgres", "mysql", "varchar(99999)").0, "text");
}

#[test]
fn map_schema_types_defaults_and_fk_downgrade() {
    let mut t = table("orders", vec![
        col("id", "bigint"),
        col("note", "varchar(9)"),
        col("created", "timestamp"),
        col("seq", "int"),
        col("flag", "boolean"),
    ]);
    t.columns[1].default = Some("'x'".into());
    t.columns[2].default = Some("CURRENT_TIMESTAMP".into());
    t.columns[3].default = Some("nextval('s')".into());
    t.columns[4].default = Some("TRUE".into());
    t.foreign_keys.push(ForeignKeySchema {
        name: "fk".into(),
        columns: vec!["id".into(), "note".into()],
        ref_table: "users".into(),
        ref_columns: vec!["id".into()],
        on_delete: None,
        on_update: None,
    });
    let src = schema_info("app", vec![t]);
    // 无 FK 目标：转逻辑关系（zip 截断）
    let mapped = map_schema_types(&src, "mysql", "clickhouse");
    assert!(mapped.tables[0].foreign_keys.is_empty());
    assert_eq!(mapped.logical_relations.len(), 1);
    assert_eq!(mapped.tables[0].columns[1].default.as_deref(), Some("'x'"));
    assert_eq!(mapped.tables[0].columns[3].default, None);
    // 有 FK 目标保留
    let mapped = map_schema_types(&src, "mysql", "postgres");
    assert_eq!(mapped.tables[0].foreign_keys.len(), 1);
    assert_eq!(mapped.tables[0].columns[0].data_type, "bigint");
}

// ---------------------------------------------------------------- DDL 生成

#[test]
fn ddl_gen_helpers_matrix() {
    assert_eq!(dialect("mysql"), "mysql");
    assert_eq!(dialect("oracle"), "ansi");
    assert_eq!(q("mysql", "t"), "`t`");
    assert_eq!(q_table("postgres", Some("public"), "t"), "\"public\".\"t\"");
    assert_eq!(q_table("postgres", None, "t"), "\"t\"");
    assert_eq!(q_list("mysql", &["a".into(), "b".into()]), "`a`, `b`");
    // normalize_type
    for (kind, ty) in [
        ("postgres", "character varying(99)"),
        ("postgres", "integer"),
        ("postgres", "int4"),
        ("postgres", "boolean"),
        ("postgres", "timestamp without time zone"),
        ("mysql", "int(11)"),
        ("mysql", "bigint(20) unsigned"),
        ("mysql", "tinyint(1)"),
        ("mysql", "varchar(9)"),
        ("sqlite", "INTEGER"),
        ("clickhouse", "Int64"),
    ] {
        assert!(!normalize_type(kind, ty).is_empty(), "{kind} {ty}");
    }
    // normalize_default / strip_pg_cast
    assert_eq!(normalize_default(None), None);
    assert_eq!(normalize_default(Some("")), None);
    assert_eq!(normalize_default(Some("  ")), None);
    assert!(normalize_default(Some("('x'::character varying)")).is_some());
    assert!(normalize_default(Some("((1))")).is_some());
    assert!(normalize_default(Some("CURRENT_TIMESTAMP")).is_some());
    assert!(strip_pg_cast("'a''b'::text").is_some());
    assert!(strip_pg_cast("123::int").is_some());
    assert!(strip_pg_cast("true::boolean").is_some());
    assert!(strip_pg_cast("nextval('s'::regclass)").is_none());
    assert!(strip_pg_cast("'unterminated::text").is_none() || strip_pg_cast("'x'").is_some());
    // FK 动作
    for action in [Some("CASCADE"), Some("SET NULL"), Some("SET DEFAULT"), Some("RESTRICT"), Some("NO ACTION"), Some("bogus"), None] {
        let _ = normalize_action("mysql", action);
        let _ = render_action(action);
    }
}

#[test]
fn ddl_gen_column_and_create_matrix() {
    // column_def 各方言
    let mut auto = pk_col("id", "int");
    auto.auto_increment = true;
    for kind in ["mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris"] {
        assert!(!column_def(kind, &auto, false).is_empty(), "{kind}");
        assert!(!column_def(kind, &auto, true).is_empty(), "{kind}");
    }
    let mut c = col("name", "varchar(9)");
    c.nullable = false;
    c.default = Some("'x'".into());
    c.comment = Some("备注".into());
    assert!(column_def("mysql", &c, false).contains("NOT NULL"));
    assert!(column_def("mysql", &c, true).contains("COMMENT") || column_def("mysql", &c, true).contains("备注"));
    let empty_ty = col("x", "");
    assert!(column_def("sqlite", &empty_ty, false).contains("x"));
    assert!(!column_def("mysql", &empty_ty, false).is_empty());
    // PG serial/identity/nextval
    let mut serial = pk_col("id", "serial");
    serial.auto_increment = true;
    assert!(!column_def("postgres", &serial, false).is_empty());
    let mut nv = col("id", "int");
    nv.default = Some("nextval('s'::regclass)".into());
    nv.auto_increment = true;
    assert!(!column_def("postgres", &nv, false).is_empty());
    // fk/index 命名与子句
    let fk = ForeignKeySchema {
        name: String::new(),
        columns: vec!["uid".into()],
        ref_table: "users".into(),
        ref_columns: vec!["id".into()],
        on_delete: Some("CASCADE".into()),
        on_update: Some("SET NULL".into()),
    };
    assert!(!fk_name("orders", &fk).is_empty());
    assert!(fk_clause("mysql", "orders", &fk).contains("REFERENCES"));
    let idx = IndexSchema { name: String::new(), columns: vec!["a".into()], unique: true };
    assert!(!index_name("t", &idx).is_empty());
    for kind in ["mysql", "postgres", "sqlite", "sql_server", "clickhouse", "cassandra"] {
        assert!(!create_index_sql(kind, "t", &idx).is_empty(), "{kind}");
        assert!(!drop_index_sql(kind, "t", "idx1").is_empty(), "{kind}");
        assert!(!add_fk_sql(kind, "t", &fk).is_empty(), "{kind}");
        assert!(!drop_fk_sql(kind, "t", "fk1").is_empty(), "{kind}");
    }
    // create_table_sql 各方言
    let mut t = table("users", vec![auto.clone(), c.clone()]);
    t.indexes.push(IndexSchema { name: "idx".into(), columns: vec!["name".into()], unique: false });
    t.indexes.push(IndexSchema { name: "empty".into(), columns: vec![], unique: false });
    t.foreign_keys.push(fk.clone());
    t.foreign_keys.push(ForeignKeySchema {
        name: "bad".into(), columns: vec![], ref_table: String::new(),
        ref_columns: vec![], on_delete: None, on_update: None,
    });
    for kind in ["mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris", "starrocks", "cassandra", "tdengine", "mongo"] {
        let sql = create_table_sql(kind, &t);
        assert!(!sql.is_empty(), "{kind}");
    }
    // SQLite 自增主键空类型
    let mut lite = table("t", vec![pk_col("id", "")]);
    lite.columns[0].auto_increment = true;
    assert!(create_table_sql("sqlite", &lite).contains("PRIMARY KEY") || create_table_sql("sqlite", &lite).contains("id"));
    // modify
    for kind in ["mysql", "sqlite", "postgres", "duckdb"] {
        assert!(!modify_column_sql(kind, "t", &c, &col("name", "varchar(5)"), true).is_empty(), "{kind}");
    }
    // pg_modify_sql target 有无
    let stmts = pg_modify_sql("t", &c, Some(&col("name", "varchar(5)")), true);
    assert!(!stmts.is_empty());
    let stmts = pg_modify_sql("t", &c, None, false);
    assert!(!stmts.is_empty());
    // sqlite rebuild
    let src = table("t", vec![pk_col("id", "int"), col("a", "text")]);
    let tgt = table("t", vec![pk_col("id", "int"), col("b", "text")]);
    assert!(!sqlite_rebuild_sql(&src, &tgt).is_empty());
    let mut src = src.clone();
    src.indexes.push(IndexSchema { name: "i".into(), columns: vec!["a".into()], unique: false });
    let tgt2 = tgt.clone();
    assert!(sqlite_rebuild_sql(&src, &tgt2).contains("INDEX") || sqlite_rebuild_sql(&src, &tgt2).contains("index"));
}

// ---------------------------------------------------------------- compare

#[test]
fn compare_helpers_and_branches() {
    let a = col("x", "varchar(9)");
    let mut b = col("x", "varchar(19)");
    assert!(!column_changes("mysql", &a, &b).is_empty());
    b = a.clone();
    b.nullable = false;
    assert!(!column_changes("mysql", &a, &b).is_empty());
    b = a.clone();
    b.default = Some("'y'".into());
    assert!(!column_changes("mysql", &a, &b).is_empty());
    b = a.clone();
    b.comment = Some("c".into());
    assert!(!column_changes("mysql", &a, &b).is_empty());
    // SQLite 注释差异忽略
    assert!(column_changes("sqlite", &a, &b).is_empty());
    b = a.clone();
    b.auto_increment = true;
    assert!(!column_changes("mysql", &a, &b).is_empty());
    assert!(column_changes("mysql", &a, &a.clone()).is_empty());
    assert_eq!(display_type(""), "（无类型）");
    assert_eq!(display_type("int"), "int");
    let idx = IndexSchema { name: "i".into(), columns: vec!["a".into()], unique: true };
    assert!(index_same(&idx, &idx.clone()));
    let mut idx2 = idx.clone();
    idx2.unique = false;
    assert!(!index_same(&idx, &idx2));
    let fk = ForeignKeySchema {
        name: "f".into(), columns: vec!["a".into()], ref_table: "o".into(),
        ref_columns: vec!["id".into()], on_delete: Some("CASCADE".into()), on_update: None,
    };
    assert!(fk_same("mysql", &fk, &fk.clone()));
    let mut fk2 = fk.clone();
    fk2.on_delete = Some("SET NULL".into());
    assert!(!fk_same("mysql", &fk, &fk2));
}

#[test]
fn compare_schema_more_branches() {
    // FK 环/自引用建表顺序不死循环
    let mut a = table("a", vec![pk_col("id", "int"), col("b_id", "int")]);
    a.foreign_keys.push(ForeignKeySchema {
        name: "fk_a".into(), columns: vec!["b_id".into()], ref_table: "b".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    let mut b = table("b", vec![pk_col("id", "int"), col("a_id", "int")]);
    b.foreign_keys.push(ForeignKeySchema {
        name: "fk_b".into(), columns: vec!["a_id".into()], ref_table: "a".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    let mut self_ref = table("tree", vec![pk_col("id", "int"), col("parent_id", "int")]);
    self_ref.foreign_keys.push(ForeignKeySchema {
        name: "fk_self".into(), columns: vec!["parent_id".into()], ref_table: "tree".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    let src = schema_info("app", vec![a, b, self_ref]);
    let tgt = schema_info("app", vec![]);
    let items = compare_schema(&src, &tgt, "mysql");
    assert_eq!(items.iter().filter(|i| i.category == "create_table").count(), 3);
    // 加主键列警告 / SQLite NOT NULL 无默认警告
    let src = schema_info("app", vec![table("t", vec![pk_col("id", "int"), pk_col("code", "varchar(9)")])]);
    let tgt = schema_info("app", vec![table("t", vec![pk_col("id", "int")])]);
    let items = compare_schema(&src, &tgt, "mysql");
    assert!(items.iter().any(|i| i.category == "add_column"));
    let mut nn = col("req", "varchar(9)");
    nn.nullable = false;
    let src = schema_info("app", vec![table("t", vec![pk_col("id", "int"), nn])]);
    let items = compare_schema(&src, &tgt, "sqlite");
    assert!(!items.is_empty());
    // 主键不一致各方言
    let src = schema_info("app", vec![table("t", vec![pk_col("id", "int"), col("x", "int")])]);
    let tgt2 = schema_info("app", vec![table("t", vec![col("id", "int"), pk_col("x", "int")])]);
    for kind in ["mysql", "postgres", "sqlite", "doris", "starrocks", "clickhouse"] {
        let items = compare_schema(&src, &tgt2, kind);
        assert!(!items.is_empty(), "{kind}");
    }
    // 空主键 vs 有主键
    let tgt3 = schema_info("app", vec![table("t", vec![col("id", "int"), col("x", "int")])]);
    assert!(!compare_schema(&src, &tgt3, "mysql").is_empty());
    assert!(!compare_schema(&tgt3, &src, "mysql").is_empty());
    // 索引/FK 增删改 + 空索引跳过 + 无效 FK 跳过
    let mut s = table("t", vec![pk_col("id", "int"), col("a", "int")]);
    s.indexes.push(IndexSchema { name: "i_new".into(), columns: vec!["a".into()], unique: true });
    s.indexes.push(IndexSchema { name: "i_empty".into(), columns: vec![], unique: false });
    s.foreign_keys.push(ForeignKeySchema {
        name: "fk_new".into(), columns: vec!["a".into()], ref_table: "o".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    s.foreign_keys.push(ForeignKeySchema {
        name: "fk_bad".into(), columns: vec![], ref_table: String::new(),
        ref_columns: vec![], on_delete: None, on_update: None,
    });
    let mut tg = table("t", vec![pk_col("id", "int"), col("a", "int")]);
    tg.indexes.push(IndexSchema { name: "i_old".into(), columns: vec!["a".into()], unique: false });
    tg.foreign_keys.push(ForeignKeySchema {
        name: "fk_old".into(), columns: vec!["a".into()], ref_table: "o".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    for kind in ["mysql", "sqlite", "postgres"] {
        let items = compare_schema(&schema_info("app", vec![s.clone()]), &schema_info("app", vec![tg.clone()]), kind);
        assert!(!items.is_empty(), "{kind}");
    }
    // drop_fk_item 直接
    let item = drop_fk_item("sqlite", "t", "fk_old", "删除", Some((&s, &tg)));
    assert!(!item.sql.is_empty());
    let item = drop_fk_item("mysql", "t", "fk_old", "删除", None);
    let item2 = drop_fk_item("sqlite", "t", "fk_old", "删除", None);
    assert!(!item2.sql.is_empty());
    assert!(!item.sql.is_empty());
}

// ---------------------------------------------------------------- ER alter

#[test]
fn er_alter_all_kinds_and_validation() {
    let c = col("email", "varchar(99)");
    for kind in [
        "mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse",
        "cassandra", "tdengine", "doris", "starrocks", "mongo", "elasticsearch",
    ] {
        let _ = alter_add_column_sql(kind, "users", &c);
        let _ = alter_drop_column_sql(kind, "users", "email");
        let _ = alter_modify_column_sql(kind, "users", &c);
    }
    assert!(alter_add_column_sql("redis", "t", &c).is_err());
    assert!(alter_add_column_sql("oracle", "t", &c).is_err());
    assert!(alter_add_column_sql("mysql", " ", &c).is_err());
    assert!(alter_add_column_sql("mysql", "t", &col("", "int")).is_err());
    assert!(alter_drop_column_sql("mysql", "t", " ").is_err());
    assert!(alter_drop_column_sql("mysql", " ", "c").is_err());
    // SQLite 加列限制：NOT NULL 无默认 / 主键
    let mut nn = col("req", "varchar(9)");
    nn.nullable = false;
    let _ = alter_add_column_sql("sqlite", "t", &nn);
    let _ = alter_add_column_sql("sqlite", "t", &pk_col("id", "int"));
    // FK alter
    let fk = ForeignKeySchema {
        name: "fk1".into(), columns: vec!["uid".into()], ref_table: "users".into(),
        ref_columns: vec!["id".into()], on_delete: Some("CASCADE".into()), on_update: None,
    };
    for kind in ["mysql", "postgres", "sql_server", "sqlite", "mongo", "redis"] {
        let _ = add_foreign_key_sql(kind, "orders", &fk);
        let _ = drop_foreign_key_sql(kind, "orders", "fk1");
    }
    assert!(add_foreign_key_sql("mysql", " ", &fk).is_err());
    assert!(drop_foreign_key_sql("mysql", "t", " ").is_err());
    let bad_fk = ForeignKeySchema { name: String::new(), columns: vec![], ref_table: String::new(), ref_columns: vec![], on_delete: None, on_update: None };
    assert!(add_foreign_key_sql("mysql", "t", &bad_fk).is_err());
}

// ---------------------------------------------------------------- cross

#[test]
fn cross_compare_and_execute_items() {
    let src = schema_info("app", vec![
        table("users", vec![pk_col("id", "int"), col("name", "varchar(9)")]),
        table("orders", vec![pk_col("id", "int")]),
    ]);
    let tgt = schema_info("app", vec![table("users", vec![pk_col("id", "int")])]);
    for tgt_kind in ["mongo", "elasticsearch", "redis", "mysql", "postgres", "oracle"] {
        let items = compare_schema_cross(&src, &tgt, "mysql", tgt_kind);
        let _ = items.len();
    }
    // ES 已有表更新 mapping
    let items = compare_schema_cross(&src, &tgt, "mysql", "elasticsearch");
    assert!(!items.is_empty());
    // is_comment_only_sql
    assert!(is_comment_only_sql(""));
    assert!(is_comment_only_sql("-- hello"));
    assert!(is_comment_only_sql("/* hello */"));
    assert!(is_comment_only_sql("-- a\n/* b */"));
    assert!(!is_comment_only_sql("SELECT 1"));
    assert!(!is_comment_only_sql("SELECT 1; -- a"));
    // execute_sync_items：manual/comment/成功/失败/进度
    let driver = QueueDriver::new("mysql");
    driver.answer(vec![]); // 成功一条
    driver.fail(); // 失败一条
    let mk_item = |id: &str, sql: &str, manual: bool| SyncItem {
        id: id.into(),
        category: "add_column".into(),
        table: "t".into(),
        description: id.into(),
        sql: sql.into(),
        manual,
    };
    let items = vec![
        mk_item("manual", "ALTER TABLE t ADD c int", true),
        mk_item("comment", "-- only comment", false),
        mk_item("ok", "ALTER TABLE t ADD a int", false),
        mk_item("bad", "ALTER TABLE t ADD b int", false),
    ];
    let progress = Arc::new(Mutex::new(Vec::new()));
    let progress2 = progress.clone();
    let report = block_on(execute_sync_items(
        &driver,
        &params(),
        &items,
        move |done: usize, total: usize| {
            progress2.lock().unwrap().push((done, total));
        },
    ));
    assert_eq!(report.total, 4);
    assert_eq!(report.success, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.skipped, 2);
    assert!(!progress.lock().unwrap().is_empty());
    // 无进度回调
    let report = block_on(execute_sync_items(&driver, &params(), &[], |_, _| {}));
    assert_eq!(report.total, 0);
}

// ---------------------------------------------------------------- data 纯函数

#[test]
fn data_value_key_and_normalize_matrix() {
    assert_eq!(normalize_decimal("001.500").as_deref(), Some("1.5"));
    assert_eq!(normalize_decimal("-0.00").as_deref(), Some("0"));
    assert_eq!(normalize_decimal("+12").as_deref(), Some("12"));
    assert_eq!(normalize_decimal(""), None);
    assert_eq!(normalize_decimal("abc"), None);
    assert_eq!(normalize_decimal("1e5"), None);
    assert!(is_bool_type("boolean"));
    assert!(is_bool_type("tinyint(1)"));
    assert!(!is_bool_type("int"));
    assert!(is_numeric_type("decimal(10,2)"));
    assert!(is_numeric_type("bigint"));
    assert!(!is_numeric_type("varchar(9)"));
    // value_key 等价类
    assert_eq!(value_key(&json!(1), "int"), value_key(&json!("1"), "int"));
    assert_eq!(value_key(&json!(1.50), "decimal(10,2)"), value_key(&json!("1.5"), "decimal(10,2)"));
    assert_eq!(value_key(&json!(true), "boolean"), value_key(&json!(1), "boolean"));
    assert_eq!(value_key(&json!("true"), "boolean"), value_key(&json!(true), "boolean"));
    assert_ne!(value_key(&Value::Null, "int"), value_key(&json!(0), "int"));
    assert_eq!(
        value_key(&json!({"b": 1, "a": 2}), "json"),
        value_key(&json!({"a": 2, "b": 1}), "json")
    );
    assert!(!canonical_json(&json!([1, {"b": 2, "a": 1}])).is_empty());
    assert_eq!(display_value(&Value::Null), "NULL");
    assert!(!display_value(&json!("x")).is_empty());
    assert!(!display_value(&json!(42)).is_empty());
    // align_rows
    let page_cols = vec!["id".to_string(), "name".to_string()];
    let rows = vec![vec![json!(1)], vec![json!(2), json!("b"), json!("extra")]];
    let aligned = align_rows(&page_cols, &rows, &["id".into(), "name".into()], "t", "源").unwrap();
    assert_eq!(aligned[0][1], Value::Null);
    assert!(align_rows(&page_cols, &rows, &["nope".into()], "t", "源").is_err());
    // 空列名按同步列序兜底
    let aligned = align_rows(&[], &rows, &["id".into(), "name".into()], "t", "目标").unwrap();
    assert_eq!(aligned.len(), 2);
}

#[test]
fn data_row_sql_all_kinds() {
    let cols = vec!["id".to_string(), "name".to_string()];
    let row = vec![json!(1), json!("a'b")];
    for kind in ["mysql", "postgres", "sqlite", "mongo", "elasticsearch", "redis", "clickhouse", "cassandra"] {
        let sql = row_insert_sql(kind, None, "users", &cols, &row, &["id".into()]);
        assert!(!sql.is_empty(), "{kind}");
        let pk_pairs = vec![("id".to_string(), json!(1))];
        let del = row_write_sql(kind, None, "users", &pk_pairs, &[], true);
        assert!(!del.is_empty(), "{kind} delete");
        let upd = row_write_sql(kind, None, "users", &pk_pairs, &[("name".into(), json!("b"))], false);
        assert!(!upd.is_empty(), "{kind} update");
    }
    // Redis 无主键
    assert!(!row_insert_sql("redis", None, "users", &cols, &row, &[]).is_empty());
}

// ---------------------------------------------------------------- fetch 假驱动

#[test]
fn fetch_helpers_and_mysql_default() {
    assert!(ensure_supported("mysql", "x").is_ok());
    assert!(ensure_supported("oracle", "x").is_err());
    let items = vec!["Users".to_string(), "orders".to_string()];
    assert_eq!(find_ci(&items, "users", |s| s.as_str()), Some(&items[0]));
    assert_eq!(find_ci(&items, "nope", |s| s.as_str()), None);
    assert_eq!(cell_string(&json!("x")).as_deref(), Some("x"));
    assert_eq!(cell_string(&json!(42)).as_deref(), Some("42"));
    assert_eq!(cell_string(&Value::Null), None);
    assert!(cell_bool(&json!(true)));
    assert!(cell_bool(&json!(1)));
    assert!(cell_bool(&json!("true")));
    assert!(!cell_bool(&json!(0)));
    assert!(!cell_bool(&Value::Null));
    assert_eq!(cell_i64(&json!(5)), Some(5));
    assert_eq!(cell_i64(&json!("6")), Some(6));
    assert_eq!(cell_i64(&json!(true)), Some(1));
    assert_eq!(cell_i64(&Value::Null), None);
    // mysql_default_to_sql
    assert_eq!(mysql_default_to_sql("varchar(9)", Some("abc".into())).as_deref(), Some("'abc'"));
    assert_eq!(mysql_default_to_sql("int", Some("42".into())).as_deref(), Some("42"));
    assert!(mysql_default_to_sql("timestamp", Some("CURRENT_TIMESTAMP".into())).is_some());
    assert!(mysql_default_to_sql("date", Some("2026-01-01".into())).is_some());
    assert!(mysql_default_to_sql("json", Some("{}".into())).is_some());
    assert_eq!(mysql_default_to_sql("int", None), None);
    let mut builder = SchemaBuilder::new();
    builder.table_mut("users");
    builder.table_mut("users");
    assert_eq!(builder.tables.len(), 1);
    assert!(builder.existing_mut("users").is_some());
    assert!(builder.existing_mut("nope").is_none());
}

#[test]
fn fetch_schema_dispatch_errors() {
    let driver = QueueDriver::new("oracle");
    assert!(block_on(fetch_schema(&driver, &params(), "oracle", None)).is_err());
    // MySQL 缺库：DATABASE() 返回空
    let driver = QueueDriver::new("mysql");
    driver.answer(vec![vec![Value::Null]]);
    let mut p = params();
    p.database = None;
    assert!(block_on(fetch_schema(&driver, &p, "mysql", None)).is_err());
    // Mongo 缺库
    let driver = QueueDriver::new("mongo");
    let mut p = params();
    p.database = None;
    assert!(block_on(fetch_schema(&driver, &p, "mongo", None)).is_err());
    // Cassandra 缺 keyspace
    let driver = QueueDriver::new("cassandra");
    let mut p = params();
    p.database = None;
    assert!(block_on(fetch_schema(&driver, &p, "cassandra", None)).is_err());
    // TDengine/Doris 缺库
    for kind in ["tdengine", "doris", "starrocks", "clickhouse"] {
        let driver = QueueDriver::new(kind);
        driver.answer(vec![vec![Value::Null]]);
        driver.fail();
        let mut p = params();
        p.database = None;
        let _ = block_on(fetch_schema(&driver, &p, kind, None));
    }
}

#[test]
fn infer_logical_relations_matrix() {
    let users = table("users", vec![pk_col("id", "int"), col("name", "varchar(9)")]);
    let mut orders = table("orders", vec![
        pk_col("id", "int"),
        col("user_id", "int"),
        col("userId", "int"),
        col("category_id", "int"),
        col("order_id", "int"),
    ]);
    orders.columns[1].primary_key = false;
    let categories = table("categories", vec![pk_col("id", "int")]);
    let no_pk = table("logs", vec![col("user_id", "int")]);
    let rels = infer_logical_relations(&[users, orders, categories, no_pk]);
    assert!(rels.iter().any(|r| r.from_column == "user_id" && r.to_table == "users"));
    assert!(rels.iter().all(|r| r.from_table != r.to_table || r.from_column != "order_id"));
    assert!(infer_logical_relations(&[]).is_empty());
}
