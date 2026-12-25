use super::*;

// ---------------------------------------------------------------- filter

pub(super) fn cond(column: &str, op: FilterOp, value: Option<Value>, values: Vec<Value>) -> FilterCondition {
    FilterCondition {
        column: column.into(),
        op,
        value,
        values,
    }
}

#[test]
pub(super) fn filter_ops_labels_and_errors() {
    for op in [
        FilterOp::Eq, FilterOp::Ne, FilterOp::Lt, FilterOp::Le, FilterOp::Gt, FilterOp::Ge,
        FilterOp::Contains, FilterOp::StartsWith, FilterOp::EndsWith, FilterOp::IsNull,
        FilterOp::IsNotNull, FilterOp::In, FilterOp::Between,
    ] {
        assert!(!op.label().is_empty());
    }
    let build = |kind: &str, conds: Vec<FilterCondition>| {
        build_filtered_page_sql(kind, Some("s"), "t", &conds, &[], &[], 1, 10)
    };
    // 比较运算符
    for (op, sym) in [
        (FilterOp::Eq, "="), (FilterOp::Ne, "<>"), (FilterOp::Lt, "<"),
        (FilterOp::Le, "<="), (FilterOp::Gt, ">"), (FilterOp::Ge, ">="),
    ] {
        let sql = build("postgres", vec![cond("a", op, Some(json!(1)), vec![])]).unwrap();
        assert!(sql.where_sql.contains(sym), "{op:?} {}", sql.where_sql);
    }
    // Ne NULL / 范围 NULL 报错 / 缺值
    assert!(build("postgres", vec![cond("a", FilterOp::Ne, Some(Value::Null), vec![])]).unwrap().where_sql.contains("IS NOT NULL"));
    assert!(build("postgres", vec![cond("a", FilterOp::Lt, Some(Value::Null), vec![])]).is_err());
    assert!(build("postgres", vec![cond("a", FilterOp::Eq, None, vec![])]).is_err());
    assert!(build("postgres", vec![cond(" ", FilterOp::Eq, Some(json!(1)), vec![])]).is_err());
    assert!(build("postgres", vec![cond("a", FilterOp::IsNotNull, None, vec![])]).is_ok());
    // LIKE 三种 + 各方言 CAST
    for kind in ["mysql", "sql_server", "postgres", "clickhouse"] {
        for op in [FilterOp::Contains, FilterOp::StartsWith, FilterOp::EndsWith] {
            let sql = build(kind, vec![cond("name", op, Some(json!("x%y")), vec![])]).unwrap();
            assert!(sql.where_sql.contains("LIKE"), "{kind} {op:?}");
            assert!(sql.where_sql.contains("ESCAPE"), "{kind}");
        }
    }
    // LIKE 非字符串值
    assert!(build("mysql", vec![cond("a", FilterOp::Contains, Some(json!(42)), vec![])]).is_ok());
    // In 空 / Between 数量不对
    assert!(build("mysql", vec![cond("a", FilterOp::In, None, vec![])]).is_err());
    assert!(build("mysql", vec![cond("a", FilterOp::Between, None, vec![json!(1)])]).is_err());
    assert!(build("mysql", vec![cond("a", FilterOp::Between, None, vec![json!(1), json!(2), json!(3)])]).is_err());
    // 表名空 / 未知 kind
    assert!(build_filtered_page_sql("mysql", None, " ", &[], &[], &[], 1, 10).is_err());
    assert!(build_filtered_page_sql("oracle", None, "t", &[], &[], &[], 1, 10).is_err());
}

#[test]
pub(super) fn filter_sort_nulls_and_sqlserver_paging() {
    let sort = |col: &str, desc: bool, nulls: Option<bool>| SortKey {
        column: col.into(),
        descending: desc,
        nulls_first: nulls,
    };
    // PG NULLS FIRST/LAST
    let sql = build_filtered_page_sql("postgres", None, "t", &[], &[sort("a", false, Some(true))], &[], 1, 10).unwrap();
    assert!(sql.order_sql.contains("NULLS FIRST"), "{}", sql.order_sql);
    let sql = build_filtered_page_sql("postgres", None, "t", &[], &[sort("a", true, Some(false))], &[], 1, 10).unwrap();
    assert!(sql.order_sql.contains("NULLS LAST"));
    // MySQL 用 IS NULL 表达式兜底
    let sql = build_filtered_page_sql("mysql", Some("db"), "t", &[], &[sort("a", false, Some(true))], &[], 1, 10).unwrap();
    assert!(sql.order_sql.contains("IS NULL"), "{}", sql.order_sql);
    let sql = build_filtered_page_sql("mysql", Some("db"), "t", &[], &[sort("a", false, Some(false))], &[], 1, 10).unwrap();
    assert!(sql.order_sql.contains("IS NULL"));
    // 排序列空报错；tiebreaker 去重/跳空
    assert!(build_filtered_page_sql("mysql", None, "t", &[], &[sort(" ", false, None)], &[], 1, 10).is_err());
    let sql = build_filtered_page_sql(
        "mysql", Some("db"), "t", &[], &[sort("ID", false, None)],
        &["id".into(), "".into(), "created".into()], 1, 10,
    ).unwrap();
    assert_eq!(sql.order_sql.matches("`id`").count() + sql.order_sql.matches("`ID`").count(), 1);
    assert!(sql.order_sql.contains("created"));
    // SQLServer OFFSET/FETCH 无排序兜底
    let sql = build_filtered_page_sql("sql_server", Some("dbo"), "t", &[], &[], &[], 2, 20).unwrap();
    assert!(sql.page_sql.contains("ORDER BY (SELECT NULL)"), "{}", sql.page_sql);
    assert!(sql.page_sql.contains("OFFSET 20 ROWS FETCH NEXT 20"));
    let sql = build_filtered_page_sql("sql_server", Some("dbo"), "t", &[], &[sort("a", false, None)], &[], 1, 10).unwrap();
    assert!(sql.page_sql.contains("FETCH NEXT 10"));
    // 无条件无排序
    let sql = build_filtered_page_sql("sqlite", None, "t", &[], &[], &[], 0, 0).unwrap();
    assert!(sql.where_sql.is_empty() && sql.order_sql.is_empty());
    assert!(sql.page_sql.contains("LIMIT"));
    // FilterPreset serde 缺省
    let preset: FilterPreset = serde_json::from_str(
        r#"{"id":"1","asset_id":"a","table":"t","name":"n","updated_at":1}"#,
    ).unwrap();
    assert!(preset.conditions.is_empty());
}

// ---------------------------------------------------------------- draft

#[test]
pub(super) fn draft_store_edges_and_json_collection() {
    let dir = std::env::temp_dir().join(format!("lmdb-draft-extra-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = DraftStore::new(&dir);
    assert_eq!(store.dir(), dir.as_path());
    assert!(store.list().is_empty()); // 目录不存在
    assert_eq!(store.load("missing").unwrap(), None);
    assert!(!store.delete("missing").unwrap());
    for bad in ["", "a/b", "a.b", "a b", "../x"] {
        assert!(store.load(bad).is_err(), "{bad}");
        assert!(store.delete(bad).is_err(), "{bad}");
    }
    let mk = |id: &str, updated: i64| QueryDraft {
        id: id.into(),
        asset_id: "a".into(),
        asset_name: String::new(),
        kind: "mysql".into(),
        database: None,
        title: String::new(),
        sql: "SELECT 1".into(),
        cursor: 0,
        updated_at: updated,
        dirty: true,
    };
    store.save(&mk("d1", 100)).unwrap();
    store.save(&mk("d2", 200)).unwrap();
    let list = store.list();
    assert_eq!(list[0].id, "d2"); // 新到旧
    // 非 json 文件忽略
    std::fs::write(dir.join("note.txt"), "x").unwrap();
    assert_eq!(store.list().len(), 2);
    // load 损坏文件报错
    std::fs::write(dir.join("bad.json"), "{oops").unwrap();
    assert!(store.load("bad").is_err());
    // save 非法 id
    assert!(store.save(&mk("a/b", 1)).is_err());
    // serde 缺省 dirty=true
    let d: QueryDraft = serde_json::from_str(r#"{"id":"x","asset_id":"a","sql":"s","updated_at":1}"#).unwrap();
    assert!(d.dirty);
    // JSON 集合往返/损坏隔离/不存在
    let path = dir.join("sub").join("items.json");
    save_json_collection(&path, &vec!["a".to_string(), "b".to_string()]).unwrap();
    assert_eq!(load_json_collection::<String>(&path), vec!["a", "b"]);
    std::fs::write(&path, "{broken").unwrap();
    assert!(load_json_collection::<String>(&path).is_empty());
    assert!(path.with_extension("json.bad").exists());
    assert!(load_json_collection::<String>(&dir.join("nope.json")).is_empty());
    // save 到父路径是文件时报错
    let file_parent = dir.join("afile");
    std::fs::write(&file_parent, "x").unwrap();
    assert!(save_json_collection(&file_parent.join("x.json"), &vec![1]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- params

#[test]
pub(super) fn template_params_all_types_and_errors() {
    // 类型别名与中文
    let params = extract_template_params(
        "{{a:string}} {{b:int}} {{c:日期}} {{d:timestamp}} {{e:boolean}} {{f:nullable}} {{g}} {{h:float=1.5}}",
    ).unwrap();
    assert_eq!(params.len(), 8);
    assert_eq!(params[0].param_type, ParamType::Text);
    for ty in [ParamType::Text, ParamType::Number, ParamType::Date, ParamType::DateTime, ParamType::Bool, ParamType::NullableText] {
        assert!(!ty.label().is_empty());
    }
    // 同名同类型去重、异类型报错
    assert_eq!(extract_template_params("{{a:text}} {{a:text}}").unwrap().len(), 1);
    assert!(extract_template_params("{{a:text}} {{a:number}}").is_err());
    assert!(extract_template_params("{{a:bogus}}").is_err());
    assert!(extract_template_params("{{:text}}").is_err());
    assert!(extract_template_params("{{a:text").is_err());
    // 注释/字符串内忽略
    assert!(extract_template_params("/* {{a}} */ SELECT 1").unwrap().is_empty());
    assert!(extract_template_params("SELECT \"{{a}}\", `{{b}}`").unwrap().is_empty());
    // bind 各类型
    let bind = |tpl: &str, v: Value| bind_template("postgres", tpl, &v);
    assert_eq!(bind("{{a:datetime}}", json!({"a": "2026-01-02 03:04:05"})).unwrap(), "'2026-01-02 03:04:05'");
    assert_eq!(bind("{{a:datetime}}", json!({"a": "2026-01-02T03:04"})).unwrap(), "'2026-01-02 03:04'");
    assert!(bind("{{a:datetime}}", json!({"a": "2026-01-02"})).is_err());
    assert!(bind("{{a:datetime}}", json!({"a": "2026-01-02 99:99"})).is_err());
    assert!(bind("{{a:date}}", json!({"a": "2026/01/02"})).is_err());
    assert!(bind("{{a:date}}", json!({"a": "1800-01-01"})).is_err());
    assert_eq!(bind("{{a:bool}}", json!({"a": "是"})).unwrap(), "TRUE");
    assert_eq!(bind("{{a:bool}}", json!({"a": "否"})).unwrap(), "FALSE");
    assert_eq!(bind("{{a:bool}}", json!({"a": 0})).unwrap(), "FALSE");
    assert!(bind("{{a:bool}}", json!({"a": "maybe"})).is_err());
    assert_eq!(bind("{{a:null}}", json!({"a": ""})).unwrap(), "NULL");
    assert_eq!(bind("{{a:null}}", json!({"a": "NULL"})).unwrap(), "NULL");
    assert_eq!(bind("{{a:null}}", json!({"a": "x"})).unwrap(), "'x'");
    assert_eq!(bind("{{a:text}}", json!({"a": null})).unwrap(), "NULL");
    assert!(bind("{{a:text}}", json!({"a": {"x": 1}})).is_err());
    assert!(bind("{{a:text}}", json!({"a": [1]})).is_err());
    assert!(bind("{{a:number}}", json!({"a": "inf"})).is_err());
    assert!(bind("{{a:number}}", json!({"a": "nan"})).is_err());
    assert_eq!(bind("{{a:number}}", json!({"a": 3.5})).unwrap(), "3.5");
    assert_eq!(bind("SELECT 1", json!({})).unwrap(), "SELECT 1");
    assert!(bind_template("oracle", "{{a}}", &json!({"a": "x"})).is_err());
    // values 非对象时走默认值/报错
    assert_eq!(bind("{{a:text=hi}}", json!(null)).unwrap(), "'hi'");
    assert!(bind("{{a:text}}", json!("nope")).is_err());
    // validate_snippet 错误
    let mk = |name: &str, sql: &str| SqlSnippet {
        id: "1".into(), name: name.into(), category: String::new(), sql: sql.into(), updated_at: 0,
    };
    assert!(validate_snippet(&mk(" ", "SELECT 1")).is_err());
    assert!(validate_snippet(&mk("n", " ")).is_err());
    assert!(validate_snippet(&mk("n", "SELECT {{a:bogus}}")).is_err());
}

// ---------------------------------------------------------------- backup

pub(super) fn manifest(id: &str, created: i64) -> BackupManifest {
    BackupManifest {
        id: id.into(),
        asset_name: "db".into(),
        kind: "mysql".into(),
        server_version: None,
        schema: None,
        scope: BackupScope::default(),
        file: format!("{id}.sql"),
        bytes: 3,
        checksum: fnv1a_hex(b"abc"), sha256: String::new(),
        table_rows: vec![("users".into(), 10), ("orders".into(), 5)],
        index_count: 2,
        constraint_count: 1,
        trigger_count: 1,
        created_at: created,
        plan_id: Some("p".into()), asset_id: Some("a".into()), manual: false,
    }
}

#[test]
pub(super) fn backup_plan_prune_verify_matrix() {
    let plan = |enabled: bool, interval: u64, last: Option<i64>| BackupPlan {
        id: "p".into(),
        asset_id: "a".into(),
        asset_name: String::new(),
        schema: None,
        scope: BackupScope::default(),
        dir: "/tmp".into(),
        interval_hours: interval,
        keep: 3,
        last_run_at: last,
        enabled,
        version: 0,
    };
    assert!(!backup_plan_due(&plan(false, 1, None), 999999));
    assert!(!backup_plan_due(&plan(true, 0, None), 999999));
    assert!(backup_plan_due(&plan(true, 1, None), 0));
    assert!(!backup_plan_due(&plan(true, 2, Some(1000)), 1000 + 3600));
    assert!(backup_plan_due(&plan(true, 2, Some(1000)), 1000 + 7200));
    // prune（D02：同计划内淘汰；无计划上下文的旧入口不删）
    let ms = vec![manifest("a", 100), manifest("b", 300), manifest("c", 200)];
    let mut prune_plan = plan(true, 1, None);
    prune_plan.keep = 0;
    assert!(backups_to_prune_for_plan(&ms, &prune_plan).is_empty());
    prune_plan.keep = 3;
    assert!(backups_to_prune_for_plan(&ms, &prune_plan).is_empty());
    prune_plan.keep = 5;
    assert!(backups_to_prune_for_plan(&ms, &prune_plan).is_empty());
    prune_plan.keep = 1;
    assert_eq!(backups_to_prune_for_plan(&ms, &prune_plan), vec!["c", "a"]);
    assert!(backups_to_prune_for_plan(&[], &prune_plan).is_empty());
    assert!(backups_to_prune(&ms, 1).is_empty(), "旧入口无隔离上下文不清理");
    // 同名异连接 / 异库 / 异范围 / 手工都不参加清理
    let mut alien = manifest("alien", 50);
    alien.asset_id = Some("other-asset".into());
    let mut other_schema = manifest("schema", 40);
    other_schema.schema = Some("other_db".into());
    let mut manual = manifest("manual", 30);
    manual.manual = true;
    let mut all = ms.clone();
    all.extend([alien, other_schema, manual]);
    assert_eq!(backups_to_prune_for_plan(&all, &prune_plan), vec!["c", "a"]);
    // verify file
    let m = manifest("a", 100);
    assert!(verify_backup_file(&m, b"abc").is_ok());
    assert!(verify_backup_file(&m, b"ab").is_err());
    assert!(verify_backup_file(&m, b"abd").is_err());
    // verify restore 全对/全错/计数为 0 跳过
    let ok = verify_restore(&m, &[("users".into(), 10), ("orders".into(), 5)], 2, 1, 1);
    assert!(ok.matched && ok.notes.is_empty());
    let bad = verify_restore(&m, &[("users".into(), 9)], 0, 0, 0);
    assert!(!bad.matched);
    assert_eq!(bad.notes.len(), 5); // 2 表 + 索引/约束/触发器
    assert_eq!(bad.table_rows[1], ("orders".into(), 5, 0));
    let mut m0 = manifest("z", 1);
    m0.index_count = 0;
    m0.constraint_count = 0;
    m0.trigger_count = 0;
    m0.table_rows = vec![];
    assert!(verify_restore(&m0, &[], 99, 99, 99).matched);
    // object_count_sql / server_version_sql
    for kind in ["mysql", "postgres", "sqlite"] {
        assert!(object_count_sql(kind, Some("s")).is_some(), "{kind}");
        assert!(object_count_sql(kind, None).is_some(), "{kind}");
        assert!(server_version_sql(kind).is_some(), "{kind}");
    }
    for kind in ["duckdb", "clickhouse", "mongo", "oracle", ""] {
        assert!(object_count_sql(kind, None).is_none(), "{kind}");
        assert!(server_version_sql(kind).is_none(), "{kind}");
    }
    let (idx, _, trg) = object_count_sql("mysql", Some("app")).unwrap();
    assert!(idx.contains("'app'") && trg.contains("'app'"));
    // serde 缺省
    let scope: BackupScope = serde_json::from_str("{}").unwrap();
    assert!(scope.include_structure && scope.include_data);
    let plan_de: BackupPlan = serde_json::from_str(
        r#"{"id":"p","asset_id":"a","scope":{},"dir":"/tmp"}"#,
    ).unwrap();
    assert!(plan_de.enabled);
}

// ---------------------------------------------------------------- dictionary

#[test]
pub(super) fn dictionary_empty_and_escaping() {
    let mut t = table("user|info", vec![pk_col("id", "int"), col("na<me", "varchar(9)")]);
    t.columns[1].comment = Some("a|b & <c>".into());
    t.columns[1].default = Some("'x'".into());
    t.indexes.push(crate::sync::IndexSchema {
        name: "idx1".into(),
        columns: vec!["na<me".into()],
        unique: false,
    });
    t.foreign_keys.push(crate::sync::ForeignKeySchema {
        name: "fk1".into(),
        columns: vec!["id".into()],
        ref_table: "other table".into(),
        ref_columns: vec!["id".into()],
        on_delete: None,
        on_update: Some("CASCADE".into()),
    });
    let md = dictionary_markdown("字典", Some("public"), &[t.clone()]);
    assert!(md.contains("public"));
    assert!(md.contains("user\\|info") || md.contains("user|info"));
    assert!(md.contains("索引"));
    assert!(md.contains("外键"));
    let md2 = dictionary_markdown("字典", None, &[]);
    assert!(md2.contains("表目录"));
    let md3 = dictionary_markdown("字典", Some(""), &[table("x", vec![])]);
    assert!(!md3.contains("模式/库"));
    let html = dictionary_html("<标题>", Some("s&s"), &[t.clone()]);
    assert!(html.contains("&lt;标题&gt;"));
    assert!(html.contains("&amp;"));
    assert!(dictionary_html("t", None, &[]).contains("</html>"));
    let sheets = dictionary_sheets(&[t]);
    assert_eq!(sheets.len(), 2);
    assert_eq!(sheets[0].name, "表目录");
    assert!(sheets[1].rows.len() >= 4); // 2 列 + 索引 + 外键
    assert_eq!(dictionary_sheets(&[]).len(), 1);
}
