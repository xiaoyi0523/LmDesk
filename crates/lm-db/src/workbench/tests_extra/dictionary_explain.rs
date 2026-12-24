use super::*;

// ---------------------------------------------------------------- migrate

#[test]
pub(super) fn migrate_type_matrix_all_directions() {
    let plan_for = |from: &str, to: &str, types: &[&str]| {
        let cols: Vec<ColumnSchema> = types
            .iter()
            .enumerate()
            .map(|(i, ty)| col(&format!("c{i}"), ty))
            .collect();
        plan_migration(from, to, &table("t", cols), None).unwrap()
    };
    // MySQL -> PG 全类型
    let p = plan_for("mysql", "postgres", &[
        "tinyint(1)", "tinyint", "smallint", "mediumint", "int unsigned", "bigint",
        "bigint unsigned", "float", "double", "decimal(10,2)", "varchar(9)", "char",
        "text", "longtext", "blob", "varbinary(9)", "date", "datetime", "timestamp",
        "time", "year", "json", "enum('a','b')", "bit(4)", "geometry",
    ]);
    assert_eq!(p.columns[0].target_type, "boolean");
    assert!(p.executable);
    assert!(p.create_sql.contains("CREATE TABLE"));
    // set 需人工决定
    let p = plan_for("mysql", "postgres", &["set('a','b')"]);
    assert!(!p.executable && p.columns[0].needs_decision);
    // PG -> MySQL
    let p = plan_for("postgres", "mysql", &[
        "boolean", "int2", "int4", "int8", "float4", "float8", "numeric(9,2)",
        "character varying(9)", "character", "text", "bytea", "date",
        "timestamp without time zone", "timestamptz", "time without time zone",
        "jsonb", "uuid", "serial", "bigserial", "custom_type",
    ]);
    assert_eq!(p.columns[0].target_type, "tinyint(1)");
    let p = plan_for("postgres", "mysql", &["integer[]", "text[]", "varchar[]"]);
    assert!(!p.executable);
    // -> SQLite
    let p = plan_for("mysql", "sqlite", &[
        "int", "bigint", "double", "decimal(9,2)", "boolean", "blob", "json",
        "datetime", "varchar(9)", "text", "geometry",
    ]);
    assert_eq!(p.columns[0].target_type, "INTEGER");
    // SQLite -> MySQL/PG
    for to in ["mysql", "postgres"] {
        let p = plan_for("sqlite", to, &["INTEGER", "REAL", "NUMERIC", "BLOB", "TEXT", "varchar(9)", "weird"]);
        assert!(!p.columns.is_empty());
        let p = plan_for("sqlite", to, &[""]);
        assert!(!p.executable);
    }
    // 其他方向走 sync 矩阵兜底
    let p = plan_for("clickhouse", "mysql", &["Int64", "String"]);
    assert!(!p.columns.is_empty());
    // 同种类/空列/未知种类报错
    assert!(plan_migration("mysql", "mysql", &table("t", vec![col("a", "int")]), None).is_err());
    assert!(plan_migration("mysql", "postgres", &table("t", vec![]), None).is_err());
    assert!(plan_migration("oracle", "postgres", &table("t", vec![col("a", "int")]), None).is_err());
    // 自增/默认值/主键/索引/外键说明
    let mut id = pk_col("id", "int");
    id.auto_increment = true;
    let mut name = col("name", "varchar(9)");
    name.default = Some("'x'".into());
    name.nullable = false;
    let mut t = table("t", vec![id, name]);
    t.indexes.push(crate::sync::IndexSchema { name: "i1".into(), columns: vec!["name".into()], unique: true });
    t.indexes.push(crate::sync::IndexSchema { name: "i2".into(), columns: vec!["name".into()], unique: false });
    t.foreign_keys.push(crate::sync::ForeignKeySchema {
        name: "fk".into(), columns: vec!["id".into()], ref_table: "o".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    for to in ["postgres", "mysql", "sqlite"] {
        let from = if to == "mysql" { "postgres" } else { "mysql" };
        let p = plan_migration(from, to, &t, Some("sch")).unwrap();
        assert_eq!(p.constraint_notes.len(), 3, "{to}");
        assert!(p.create_sql.contains("PRIMARY KEY"), "{to}");
    }
}

#[test]
pub(super) fn migrate_convert_value_and_verify() {
    let plan_col = |src: &str, tgt: &str| MigrateColumnPlan {
        name: "c".into(),
        source_type: src.into(),
        target_type: tgt.into(),
        nullable: true,
        primary_key: false,
        auto_increment: false,
        notes: vec![],
        needs_decision: false,
    };
    let bool_col = plan_col("tinyint(1)", "boolean");
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &json!(1)), json!(true));
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &json!(0)), json!(false));
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &json!("t")), json!(true));
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &json!("x")), json!(false));
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &json!(true)), json!(true));
    assert_eq!(convert_migrate_value("mysql", "postgres", &bool_col, &Value::Null), Value::Null);
    let int_col = plan_col("boolean", "tinyint(1)");
    assert_eq!(convert_migrate_value("postgres", "mysql", &int_col, &json!(true)), json!(1));
    assert_eq!(convert_migrate_value("postgres", "mysql", &int_col, &json!(false)), json!(0));
    let text_col = plan_col("json", "text");
    assert_eq!(
        convert_migrate_value("mysql", "sqlite", &text_col, &json!({"a": 1})),
        json!("{\"a\":1}")
    );
    assert_eq!(
        convert_migrate_value("mysql", "sqlite", &text_col, &json!([1])),
        json!("[1]")
    );
    assert_eq!(convert_migrate_value("mysql", "sqlite", &text_col, &json!("s")), json!("s"));
    // checksum / verify
    let rows = vec![vec![json!(1), json!("a")]];
    assert_eq!(rows_checksum(&rows), rows_checksum(&rows.clone()));
    assert_ne!(rows_checksum(&rows), rows_checksum(&[]));
    let ok = verify_migration(&rows, &rows);
    assert!(ok.matched && ok.notes.is_empty());
    let bad = verify_migration(&rows, &[]);
    assert!(!bad.matched && bad.notes.len() == 2);
    let diff = verify_migration(&rows, &vec![vec![json!(2), json!("a")]]);
    assert!(!diff.matched && diff.notes.len() == 1);
}

// ---------------------------------------------------------------- explain

#[test]
pub(super) fn explain_sql_all_kinds_and_guards() {
    for kind in [
        "mysql", "doris", "starrocks", "postgres", "duckdb", "sqlite", "sql_server",
        "clickhouse", "tdengine", "cassandra", "redis",
    ] {
        for analyze in [false, true] {
            let sql = explain_sql(kind, "SELECT * FROM t", analyze).unwrap();
            assert!(!sql.is_empty(), "{kind} {analyze}");
        }
    }
    assert!(explain_sql("mysql", "EXPLAIN SELECT 1", false).unwrap().contains("FORMAT=JSON"));
    assert!(explain_sql("postgres", "EXPLAIN (ANALYZE) SELECT 1", false).is_ok());
    assert!(explain_sql("postgres", "explain analyze select 1", false).is_ok());
    assert!(explain_sql("mysql", "EXPLAIN FORMAT=JSON SELECT 1", false).is_ok());
    assert!(explain_sql("mysql", "", false).is_err());
    assert!(explain_sql("mysql", "SELECT 1; SELECT 2", false).is_err());
    assert!(explain_sql("mysql", "DELETE FROM t", true).is_err());
    assert!(explain_sql("mysql", "DELETE FROM t", false).is_ok());
    assert!(explain_sql("oracle", "SELECT 1", false).is_err());
    // Mongo
    assert!(explain_sql("mongo", "db.users.find({})", false).unwrap().contains("explain"));
    assert_eq!(
        explain_sql("mongo", "db.users.find({}).explain(\"x\")", false).unwrap(),
        "db.users.find({}).explain(\"x\")"
    );
    assert!(explain_sql("mongo", "SELECT 1", false).is_err());
    // ES
    assert!(explain_sql("elasticsearch", "{\"query\":{}}", false).unwrap().contains("profile"));
    assert!(explain_sql("elasticsearch", "{bad json", false).is_err());
    assert!(explain_sql("elasticsearch", "SELECT * FROM idx", false).unwrap().contains("_sql/translate"));
}

#[test]
pub(super) fn explain_parse_all_shapes() {
    let qr = |rows: Vec<Vec<Value>>| QueryResult::new(vec!["plan".into()], rows);
    // PG JSON 字符串与对象两种
    let pg = json!([{"Plan": {"Node Type": "Index Scan", "Relation Name": "users",
        "Index Name": "idx", "Plan Rows": 10, "Total Cost": 8.5,
        "Actual Rows": 9, "Actual Total Time": 0.1,
        "Index Cond": "(id = 1)", "Sort Key": ["a", "b"],
        "Plans": [{"Node Type": "Seq Scan", "Relation Name": "t2"}]}}]);
    let r = parse_explain_result("postgres", "SELECT", true, &qr(vec![vec![json!(pg.to_string())]])).unwrap();
    assert_eq!(r.mode, "actual");
    assert_eq!(r.roots[0].scan_type, "index_scan");
    assert_eq!(r.roots[0].children.len(), 1);
    let r = parse_explain_result("duckdb", "SELECT", false, &qr(vec![vec![pg]])).unwrap();
    assert_eq!(r.mode, "estimate");
    assert!(!r.warnings.is_empty());
    assert!(parse_explain_result("postgres", "S", false, &qr(vec![])).is_err());
    assert!(parse_explain_result("postgres", "S", false, &qr(vec![vec![json!("{bad")]])).is_err());
    // MySQL JSON
    let my = json!({"query_block": {"select_id": 1, "nested_loop": [
        {"table": {"table_name": "users", "access_type": "ALL", "rows_examined_per_scan": 100,
                   "cost_info": {"read_cost": "10.5"}, "attached_condition": "a=1",
                   "possible_keys": ["idx1"]}},
        {"table": {"table_name": "orders", "access_type": "ref", "key": "idx2"}},
        {"table": {"table_name": "x", "access_type": "index"}},
        {"table": {"table_name": "y", "access_type": "range"}},
        {"table": {"table_name": "z", "access_type": "weird"}}
    ]}});
    let r = parse_explain_result("mysql", "S", false, &qr(vec![vec![json!(my.to_string())]])).unwrap();
    assert_eq!(r.roots.len(), 5);
    assert_eq!(r.roots[0].scan_type, "seq_scan");
    // MySQL 无表节点兜底
    let r = parse_explain_result("mysql", "S", false, &qr(vec![vec![json!({"query_block": {}})]])).unwrap();
    assert_eq!(r.roots.len(), 1);
    assert!(parse_explain_result("mysql", "S", false, &qr(vec![])).is_err());
    // MySQL ANALYZE 文本 / Doris 文本
    let r = parse_explain_result("mysql", "S", true, &qr(vec![vec![json!("-> Table scan on users")], vec![json!(42)]])).unwrap();
    assert_eq!(r.roots.len(), 2);
    let r = parse_explain_result("doris", "S", false, &qr(vec![vec![json!("PLAN FRAGMENT")]])).unwrap();
    assert_eq!(r.roots.len(), 1);
    // SQLite 树
    let r = parse_explain_result("sqlite", "S", false, &QueryResult::new(
        vec!["id".into(), "parent".into(), "notused".into(), "detail".into()],
        vec![
            vec![json!(1), json!(0), json!(0), json!("SCAN users")],
            vec![json!(2), json!(1), json!(0), json!("SEARCH orders USING INDEX idx_o (uid=?)")],
            vec![json!(3), json!(0), json!(0), json!("SCAN t USING COVERING INDEX idx_t")],
            vec![json!(4), json!(99), json!(0), json!("USE TEMP B-TREE FOR ORDER BY")],
            vec![json!(5), json!(0), json!(0), json!(123)],
        ],
    )).unwrap();
    assert!(r.roots.len() >= 3);
    // 通用文本 / XML / 空
    let r = parse_explain_result("clickhouse", "S", false, &qr(vec![vec![json!("Expression\nFilter\n")]])).unwrap();
    assert_eq!(r.roots.len(), 2);
    let xml = "<ShowPlanXML><RelOp PhysicalOp=\"Index Scan\" LogicalOp=\"Index Scan\" EstimateRows=\"10\" EstimatedTotalSubtreeCost=\"1.5\"></RelOp><RelOp></RelOp></ShowPlanXML>";
    let r = parse_explain_result("sql_server", "S", false, &qr(vec![vec![json!(xml)]])).unwrap();
    assert_eq!(r.roots.len(), 2);
    assert_eq!(r.roots[0].estimated_rows, Some(10.0));
    let r = parse_explain_result("redis", "S", false, &qr(vec![])).unwrap();
    assert_eq!(r.roots[0].label, "计划为空");
    assert!(parse_explain_result("oracle", "S", false, &qr(vec![])).is_err());
    // 多结果集合并
    assert!(parse_explain_results("mysql", "S", false, &[]).is_err());
    assert!(parse_explain_results("mysql", "S", false, &[qr(vec![])]).is_err());
    let merged = parse_explain_results("clickhouse", "S", false, &[
        qr(vec![]),
        qr(vec![vec![json!("Scan a")]]),
        qr(vec![vec![json!("Scan b")]]),
    ]).unwrap();
    assert_eq!(merged.roots.len(), 2);
    assert!(merged.raw.contains("Scan a") && merged.raw.contains("Scan b"));
}

#[test]
pub(super) fn explain_compare_plans_matrix() {
    let node = |scan: &str, cost: Option<f64>, rows: Option<f64>, children: Vec<PlanNode>| PlanNode {
        label: "n".into(),
        scan_type: scan.into(),
        cost,
        estimated_rows: rows,
        children,
        ..Default::default()
    };
    let before = ExplainResult {
        mode: "estimate".into(),
        sql: "S".into(),
        roots: vec![node("seq_scan", Some(100.0), Some(1000.0), vec![node("seq_scan", Some(10.0), None, vec![])])],
        raw: String::new(),
        warnings: vec![],
    };
    let after = ExplainResult {
        mode: "actual".into(),
        sql: "S".into(),
        roots: vec![node("index_scan", Some(10.0), Some(10.0), vec![])],
        raw: String::new(),
        warnings: vec![],
    };
    let cmp = compare_plans(&before, &after);
    assert_eq!(cmp.before_seq_scans, 2);
    assert_eq!(cmp.after_seq_scans, 0);
    assert!(cmp.summary.iter().any(|s| s.contains("降低")));
    assert!(cmp.summary.iter().any(|s| s.contains("口径不同")));
    let same = compare_plans(&after, &after);
    assert!(same.summary.iter().any(|s| s.contains("不变")));
    let empty = ExplainResult { mode: "estimate".into(), sql: String::new(), roots: vec![], raw: String::new(), warnings: vec![] };
    let cmp = compare_plans(&empty, &empty);
    assert!(cmp.before_cost.is_none());
}
