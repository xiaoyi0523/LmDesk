//! 工作台补充分支测试：任务/事务/筛选/草稿/参数/备份/字典/迁移/
//! 执行计划/测试数据/批量编辑/XLSX/inflate 的边界与错误路径。

use super::*;
use serde_json::json;

fn col(name: &str, ty: &str) -> ColumnSchema {
    ColumnSchema::new(name, ty)
}
fn pk_col(name: &str, ty: &str) -> ColumnSchema {
    let mut c = col(name, ty);
    c.primary_key = true;
    c.nullable = false;
    c
}
fn table(name: &str, columns: Vec<ColumnSchema>) -> TableSchema {
    TableSchema {
        name: name.into(),
        columns,
        ..Default::default()
    }
}

// ---------------------------------------------------------------- mod

#[test]
fn workbench_kind_and_value_literal_matrix() {
    assert_eq!(workbench_kind("mysql").unwrap(), "mysql");
    assert!(workbench_kind("oracle").is_err());
    assert_eq!(value_literal("mysql", &Value::Null).unwrap(), "NULL");
    assert_eq!(value_literal("postgres", &json!(true)).unwrap(), "TRUE");
    assert_eq!(value_literal("duckdb", &json!(false)).unwrap(), "FALSE");
    assert_eq!(value_literal("mysql", &json!(true)).unwrap(), "1");
    assert_eq!(value_literal("sqlite", &json!(false)).unwrap(), "0");
    assert_eq!(value_literal("mysql", &json!(42)).unwrap(), "42");
    assert_eq!(value_literal("mysql", &json!(-7)).unwrap(), "-7");
    assert_eq!(
        value_literal("mysql", &json!(18446744073709551615u64)).unwrap(),
        "18446744073709551615"
    );
    assert_eq!(value_literal("mysql", &json!(1.5)).unwrap(), "1.5");
    assert!(value_literal("mysql", &json!("a'b")).unwrap().contains("a''b"));
    assert!(value_literal("mysql", &json!({"a": 1})).unwrap().contains("a"));
    assert!(value_literal("mysql", &json!([1, 2])).unwrap().contains('1'));
    assert!(fnv1a_hex(b"").starts_with("fnv1a64:"));
    assert_ne!(fnv1a_hex(b"a"), fnv1a_hex(b"b"));
    assert!(now_secs() > 0);
}

// ---------------------------------------------------------------- task

#[test]
fn task_states_labels_and_registry_edges() {
    for (state, terminal) in [
        (QueryTaskState::Queued, false),
        (QueryTaskState::Running, false),
        (QueryTaskState::StopRequested, false),
        (QueryTaskState::ServerTerminated, true),
        (QueryTaskState::Unknown, true),
        (QueryTaskState::Completed, true),
        (QueryTaskState::Failed, true),
    ] {
        assert_eq!(state.is_terminal(), terminal);
        assert!(!state.label().is_empty());
    }
    assert_eq!(parse_error_position("error position: 5"), Some(5));
    assert_eq!(parse_error_position("POSITION 9 x"), Some(9));
    assert_eq!(parse_error_position("position: 0"), None);
    assert_eq!(parse_error_position("position: abc"), None);
    assert_eq!(parse_error_position("no position here"), None);
    for e in [
        "Query execution was interrupted",
        "canceling statement due to user request",
        "statement timeout cancel",
        "process killed",
        "查询被终止",
        "语句被取消",
    ] {
        assert!(is_killed_error(e), "{e}");
    }
    assert!(!is_killed_error("syntax error"));
    assert!(!is_killed_error("statement timeout"));
    // classify 全组合
    assert_eq!(classify_finish(true, true, false, Some("other")), QueryTaskState::ServerTerminated);
    assert_eq!(classify_finish(false, true, false, Some("killed")), QueryTaskState::Failed);
    assert_eq!(classify_finish(true, false, false, None), QueryTaskState::Completed);

    let reg = QueryTaskRegistry::default();
    assert!(reg.get("nope").is_none());
    assert!(reg.request_stop("nope").is_err());
    assert!(reg.mark_running("nope", None).is_none());
    assert!(reg.finish("nope", QueryTaskState::Completed, "x", vec![]).is_none());
    assert!(!reg.remove("nope"));
    assert!(reg.active_for_asset("a").is_empty());
    reg.register("t1", "tab", "asset").unwrap();
    // mark_running 不带 server_id 保留原值
    reg.mark_running("t1", Some("9".into()));
    let snap = reg.mark_running("t1", None).unwrap();
    assert_eq!(snap.server_id.as_deref(), Some("9"));
    reg.finish("t1", QueryTaskState::Completed, "done", vec![]);
    // 终局后 mark_running 不改状态
    assert_eq!(reg.mark_running("t1", None).unwrap().state, QueryTaskState::Completed);
    assert!(reg.active_for_asset("asset").is_empty());
    assert!(reg.remove("t1"));
    // outcomes：结果缺失/空语句/无结果导出
    let out = outcomes_from_batch("SELECT 1; SELECT 2", Ok(vec![QueryResult::affected(1)]), 10);
    assert!(out[1].error.is_some());
    assert!(outcomes_from_batch("", Ok(vec![]), 5).is_empty());
    assert!(outcomes_from_batch("", Err("boom".into()), 5).is_empty());
    let no_result = StatementOutcome::default();
    assert!(outcome_to_csv(&no_result).is_err());
}

#[test]
fn task_registry_terminal_ttl_and_caps() {
    // QUERY-01 TTL：终局结果过保留期清理，未终局永不淘汰
    let reg = QueryTaskRegistry::with_limits(60, 32, 100_000);
    reg.register("done", "tab1", "a").unwrap();
    reg.finish("done", QueryTaskState::Completed, "ok", vec![]);
    reg.register("running", "tab2", "a").unwrap();
    let finished_at = reg.get("done").unwrap().finished_at.unwrap();
    assert_eq!(reg.prune_expired(finished_at + 59), 0);
    assert!(reg.get("done").is_some());
    assert_eq!(reg.prune_expired(finished_at + 60), 1);
    // get 触发清理后查不到；未终局还在
    assert!(reg.get("running").is_some());
    assert_eq!(reg.len(), 1);

    // QUERY-01 个数上限：超限淘汰最旧终局，最新保留（同秒完成也按序）
    let reg = QueryTaskRegistry::with_limits(3600, 2, 100_000);
    for i in 0..4 {
        let id = format!("t{i}");
        reg.register(&id, &format!("tab{i}"), "a").unwrap();
        reg.finish(&id, QueryTaskState::Completed, "ok", vec![]);
    }
    assert_eq!(reg.len(), 2);
    assert!(reg.get("t0").is_none());
    assert!(reg.get("t1").is_none());
    assert!(reg.get("t3").is_some());

    // QUERY-01 行数预算：多任务结果行叠加超预算淘汰最旧，最新保留
    let outcome = |rows: usize| StatementOutcome {
        result: Some(QueryResult::new(
            vec!["c".into()],
            (0..rows).map(|_| vec![json!(1)]).collect(),
        )),
        ..Default::default()
    };
    let reg = QueryTaskRegistry::with_limits(3600, 32, 10);
    reg.register("big1", "tab1", "a").unwrap();
    reg.finish("big1", QueryTaskState::Completed, "ok", vec![outcome(8)]);
    reg.register("big2", "tab2", "a").unwrap();
    reg.finish("big2", QueryTaskState::Completed, "ok", vec![outcome(8)]);
    assert!(reg.get("big1").is_none(), "超行数预算应淘汰最旧");
    assert!(reg.get("big2").is_some(), "最新结果始终保留");
    // 单任务本身超预算也保留到 TTL，不让刚跑完的结果取不走
    let reg = QueryTaskRegistry::with_limits(3600, 32, 5);
    reg.register("huge", "tab", "a").unwrap();
    reg.finish("huge", QueryTaskState::Completed, "ok", vec![outcome(50)]);
    assert!(reg.get("huge").is_some());

    // 终局不被迟到 finish 覆盖（放弃等待后执行方返回）
    let reg = QueryTaskRegistry::new();
    reg.register("t", "tab", "a").unwrap();
    reg.finish("t", QueryTaskState::Unknown, "已放弃", vec![]);
    let snap = reg
        .finish("t", QueryTaskState::Completed, "迟到完成", vec![outcome(3)])
        .unwrap();
    assert_eq!(snap.state, QueryTaskState::Unknown);
    assert!(snap.outcomes.is_empty());
}

// ---------------------------------------------------------------- session/tx

#[test]
fn tx_all_kinds_and_savepoint_edges() {
    let fresh = TxState::new();
    assert!(!fresh.has_uncommitted());
    assert!(fresh.uncommitted_warning().is_none());
    let mut in_tx = TxState::new();
    tx_apply(&mut in_tx, &TxAction::Begin);
    assert!(in_tx.uncommitted_warning().is_some());
    assert!(!in_tx.has_uncommitted());
    // 各 kind BEGIN 语句
    for (kind, want) in [
        ("mysql", "START TRANSACTION"),
        ("doris", "START TRANSACTION"),
        ("starrocks", "START TRANSACTION"),
        ("sql_server", "BEGIN TRANSACTION"),
        ("clickhouse", "BEGIN TRANSACTION"),
        ("redis", "MULTI"),
        ("postgres", "BEGIN"),
        ("mongo", "BEGIN"),
        ("cassandra", "BEGIN"),
    ] {
        assert_eq!(tx_statements(kind, &fresh, &TxAction::Begin).unwrap(), vec![want], "{kind}");
    }
    assert!(tx_statements("mysql", &in_tx, &TxAction::Begin).is_err());
    assert!(tx_statements("oracle", &fresh, &TxAction::Begin).is_err());
    // commit/rollback：redis EXEC/DISCARD；autocommit 关时不在事务也可发
    assert_eq!(tx_statements("redis", &in_tx, &TxAction::Commit).unwrap(), vec!["EXEC"]);
    assert_eq!(tx_statements("redis", &in_tx, &TxAction::Rollback).unwrap(), vec!["DISCARD"]);
    assert_eq!(tx_statements("mysql", &in_tx, &TxAction::Rollback).unwrap(), vec!["ROLLBACK"]);
    assert!(tx_statements("mysql", &fresh, &TxAction::Rollback).is_err());
    let mut manual = TxState::new();
    manual.autocommit = false;
    assert!(tx_statements("mysql", &manual, &TxAction::Commit).is_ok());
    // SetAutocommit 各 kind
    assert_eq!(
        tx_statements("doris", &fresh, &TxAction::SetAutocommit { enabled: true }).unwrap(),
        vec!["SET autocommit = 1"]
    );
    assert!(tx_statements("redis", &fresh, &TxAction::SetAutocommit { enabled: false }).unwrap().is_empty());
    // 保存点：不支持 kind / 不在事务 / 坏名 / 不存在 / 释放
    assert!(tx_statements("redis", &in_tx, &TxAction::Savepoint { name: "s".into() }).is_err());
    assert!(tx_statements("mysql", &fresh, &TxAction::Savepoint { name: "s".into() }).is_err());
    for bad in ["", "1x", "a-b", "a b", &"x".repeat(65)] {
        assert!(
            tx_statements("mysql", &in_tx, &TxAction::Savepoint { name: bad.into() }).is_err(),
            "{bad:?}"
        );
    }
    assert!(tx_statements("mysql", &in_tx, &TxAction::RollbackToSavepoint { name: "no".into() }).is_err());
    assert!(tx_statements("mysql", &in_tx, &TxAction::ReleaseSavepoint { name: "no".into() }).is_err());
    let mut st = in_tx.clone();
    tx_apply(&mut st, &TxAction::Savepoint { name: "s1".into() });
    tx_apply(&mut st, &TxAction::Savepoint { name: "s1".into() }); // 重复不重复加
    tx_apply(&mut st, &TxAction::Savepoint { name: "s2".into() });
    tx_apply(&mut st, &TxAction::Savepoint { name: "bad-name".into() }); // 非法忽略
    assert_eq!(st.savepoints, vec!["s1", "s2"]);
    assert!(tx_statements("mysql", &st, &TxAction::RollbackToSavepoint { name: "s1".into() }).is_ok());
    assert!(tx_statements("sql_server", &st, &TxAction::ReleaseSavepoint { name: "s1".into() }).is_err());
    assert!(tx_statements("mysql", &st, &TxAction::ReleaseSavepoint { name: "s2".into() }).is_ok());
    tx_apply(&mut st, &TxAction::ReleaseSavepoint { name: "s1".into() });
    assert!(st.savepoints.is_empty());
    tx_apply(&mut st, &TxAction::RollbackToSavepoint { name: "ghost".into() });
    tx_apply(&mut st, &TxAction::ReleaseSavepoint { name: "ghost".into() });
    // tx_before_execute
    assert!(tx_before_execute("mysql", &fresh).unwrap().is_empty());
    assert!(tx_before_execute("mysql", &in_tx).unwrap().is_empty());
    assert_eq!(tx_before_execute("mysql", &manual).unwrap(), vec!["START TRANSACTION"]);
    // tx_note_executed：ROLLBACK TO SAVEPOINT 不结束事务
    let mut st = TxState::new();
    tx_note_executed(&mut st, "SELECT 1");
    assert_eq!(st.pending_statements, 0);
    tx_note_executed(&mut st, "START TRANSACTION; UPDATE t SET a=1; ROLLBACK TO SAVEPOINT s1");
    assert!(st.in_transaction);
    assert_eq!(st.pending_statements, 2);
    tx_note_executed(&mut st, "ROLLBACK");
    assert!(!st.in_transaction);
    // TxAction serde
    let a: TxAction = serde_json::from_str(r#"{"action":"savepoint","name":"s1"}"#).unwrap();
    assert!(matches!(a, TxAction::Savepoint { .. }));
    let st2: TxState = serde_json::from_str(r#"{"autocommit":true,"in_transaction":false}"#).unwrap();
    assert!(st2.savepoints.is_empty());
}

// ---------------------------------------------------------------- filter

fn cond(column: &str, op: FilterOp, value: Option<Value>, values: Vec<Value>) -> FilterCondition {
    FilterCondition {
        column: column.into(),
        op,
        value,
        values,
    }
}

#[test]
fn filter_ops_labels_and_errors() {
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
fn filter_sort_nulls_and_sqlserver_paging() {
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
fn draft_store_edges_and_json_collection() {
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
fn template_params_all_types_and_errors() {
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

fn manifest(id: &str, created: i64) -> BackupManifest {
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
    }
}

#[test]
fn backup_plan_prune_verify_matrix() {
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
    };
    assert!(!backup_plan_due(&plan(false, 1, None), 999999));
    assert!(!backup_plan_due(&plan(true, 0, None), 999999));
    assert!(backup_plan_due(&plan(true, 1, None), 0));
    assert!(!backup_plan_due(&plan(true, 2, Some(1000)), 1000 + 3600));
    assert!(backup_plan_due(&plan(true, 2, Some(1000)), 1000 + 7200));
    // prune
    let ms = vec![manifest("a", 100), manifest("b", 300), manifest("c", 200)];
    assert!(backups_to_prune(&ms, 0).is_empty());
    assert!(backups_to_prune(&ms, 3).is_empty());
    assert!(backups_to_prune(&ms, 5).is_empty());
    assert_eq!(backups_to_prune(&ms, 1), vec!["c", "a"]);
    assert!(backups_to_prune(&[], 1).is_empty());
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
fn dictionary_empty_and_escaping() {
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

// ---------------------------------------------------------------- migrate

#[test]
fn migrate_type_matrix_all_directions() {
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
fn migrate_convert_value_and_verify() {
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
fn explain_sql_all_kinds_and_guards() {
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
fn explain_parse_all_shapes() {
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
fn explain_compare_plans_matrix() {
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

// ---------------------------------------------------------------- testdata

#[test]
fn testdata_all_column_kinds_and_rules() {
    let mut t = table("t", vec![
        pk_col("id", "bigint"),
        col("flag", "boolean"),
        col("tiny", "tinyint(1)"),
        col("amount", "decimal(10,2)"),
        col("score", "double"),
        col("born", "date"),
        col("created", "timestamp"),
        col("at_time", "time"),
        col("meta", "json"),
        col("uid", "uuid"),
        col("email", "varchar(99)"),
        col("phone", "varchar(20)"),
        col("mobile", "varchar(20)"),
        col("name", "varchar(50)"),
    ]);
    let batch = generate_test_data("mysql", Some("db"), &t, 5, 42, &[]).unwrap();
    assert_eq!(batch.rows.len(), 5);
    assert!(batch.cleanup_sql.is_some());
    assert!(batch.insert_sql[0].contains("INSERT INTO"));
    // 确定性
    let again = generate_test_data("mysql", Some("db"), &t, 5, 42, &[]).unwrap();
    assert_eq!(batch.rows, again.rows);
    // 枚举+权重/前缀/范围规则
    let rules = vec![
        TestDataColumnRule {
            column: "name".into(),
            enum_values: vec![json!("a"), json!("b")],
            weights: vec![3, 1],
            prefix: Some("pre".into()),
            ..Default::default()
        },
        TestDataColumnRule {
            column: "amount".into(),
            min: Some(json!(10.0)),
            max: Some(json!(20.0)),
            ..Default::default()
        },
        TestDataColumnRule {
            column: "score".into(),
            min: Some(json!(0)),
            max: Some(json!(1)),
            ..Default::default()
        },
    ];
    assert!(generate_test_data("postgres", None, &t, 20, 7, &rules).is_ok());
    // 权重长度不匹配走均匀；唯一字符串枚举拼序号
    t.indexes.push(crate::sync::IndexSchema { name: "uq".into(), columns: vec!["name".into()], unique: true });
    let rules2 = vec![TestDataColumnRule {
        column: "name".into(),
        enum_values: vec![json!("x")],
        weights: vec![1, 2],
        ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t, 3, 1, &rules2).unwrap();
    let name_idx = batch.columns.iter().position(|c| c == "name").unwrap();
    assert!(batch.rows[0][name_idx].as_str().unwrap().contains("-0"));
    // 行数边界
    assert!(generate_test_data("mysql", None, &t, 0, 1, &[]).is_err());
    assert!(generate_test_data("mysql", None, &t, 100_001, 1, &[]).is_err());
    assert!(generate_test_data("oracle", None, &t, 1, 1, &[]).is_err());
    // 超过 100 行分批 INSERT
    let batch = generate_test_data("sqlite", None, &t, 250, 3, &[]).unwrap();
    assert_eq!(batch.insert_sql.len(), 3);
}

#[test]
fn testdata_fk_autoincrement_and_cleanup_shapes() {
    // 外键非空无池报错；可空无池填 NULL；有池轮转
    let mut t = table("child", vec![pk_col("id", "int"), col("parent_id", "int")]);
    t.columns[1].nullable = false;
    t.foreign_keys.push(crate::sync::ForeignKeySchema {
        name: "fk".into(), columns: vec!["parent_id".into()], ref_table: "p".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    assert!(generate_test_data("mysql", None, &t, 2, 1, &[]).is_err());
    let rules = vec![TestDataColumnRule {
        column: "parent_id".into(),
        fk_pool: vec![json!(10), json!(20)],
        ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t, 3, 1, &rules).unwrap();
    assert_eq!(batch.rows[2][1], json!(10));
    t.columns[1].nullable = true;
    let batch = generate_test_data("mysql", None, &t, 2, 1, &[]).unwrap();
    assert_eq!(batch.rows[0][1], Value::Null);
    // 自增主键不生成 + 无清理
    let mut t2 = table("t2", vec![pk_col("id", "int"), col("name", "varchar(9)")]);
    t2.columns[0].auto_increment = true;
    let batch = generate_test_data("mysql", None, &t2, 2, 1, &[]).unwrap();
    assert_eq!(batch.columns, vec!["name"]);
    assert!(batch.cleanup_sql.is_none());
    assert!(!batch.notes.is_empty());
    // 复合主键清理 OR 条件
    let t3 = table("t3", vec![pk_col("a", "int"), pk_col("b", "varchar(9)"), col("v", "int")]);
    let batch = generate_test_data("postgres", Some("public"), &t3, 2, 1, &[]).unwrap();
    assert!(batch.cleanup_sql.unwrap().contains(" OR "));
    // 无主键无清理
    let t4 = table("t4", vec![col("v", "int")]);
    assert!(generate_test_data("mysql", None, &t4, 1, 1, &[]).unwrap().cleanup_sql.is_none());
    // 整数范围规则 min>max
    let rules = vec![TestDataColumnRule {
        column: "v".into(), min: Some(json!(50)), max: Some(json!(10)), ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t4, 2, 1, &rules).unwrap();
    assert_eq!(batch.rows[0][0], json!(50));
}

// ---------------------------------------------------------------- batchedit

#[test]
fn batchedit_changeset_lifecycle() {
    let mut cs = ChangeSet::new();
    assert!(cs.record(vec![], "name", json!("a"), json!("b")).is_err());
    let pk = vec![("id".to_string(), json!(1))];
    // 改回原值不记录
    cs.record(pk.clone(), "name", json!("a"), json!("a")).unwrap();
    assert!(cs.rows.is_empty());
    cs.record(pk.clone(), "name", json!("a"), json!("b")).unwrap();
    cs.record(pk.clone(), "age", json!(1), json!(2)).unwrap();
    assert_eq!(cs.pending_count(), 1);
    // 重复编辑保留最初 old
    cs.record(pk.clone(), "name", json!("b"), json!("c")).unwrap();
    assert_eq!(cs.rows[0].changes[0].old_value, json!("a"));
    assert_eq!(cs.rows[0].changes[0].new_value, json!("c"));
    // 改回原值移除该变更
    cs.record(pk.clone(), "name", json!("c"), json!("a")).unwrap();
    assert_eq!(cs.rows[0].changes.len(), 1);
    // key 类型区分
    let k1 = RowChange { pk: vec![("id".into(), json!(1))], changes: vec![], status: "pending".into(), message: None }.key();
    let k2 = RowChange { pk: vec![("id".into(), json!("1"))], changes: vec![], status: "pending".into(), message: None }.key();
    assert_ne!(k1, k2);
    // apply_outcomes：成功移除/冲突保留/失败保留/未提及保留
    let pk2 = vec![("id".to_string(), json!(2))];
    let pk3 = vec![("id".to_string(), json!(3))];
    cs.record(pk2.clone(), "name", json!("x"), json!("y")).unwrap();
    cs.record(pk3.clone(), "name", json!("x"), json!("y")).unwrap();
    let key_of = |pk: &[(String, Value)]| RowChange {
        pk: pk.to_vec(), changes: vec![], status: "pending".into(), message: None,
    }.key();
    cs.apply_outcomes(&[
        (key_of(&pk), true, None),
        (key_of(&pk2), false, Some("乐观锁冲突".into())),
        (key_of(&pk3), false, Some("连接失败".into())),
    ]);
    assert_eq!(cs.rows.len(), 2);
    assert_eq!(cs.rows[0].status, "conflict");
    assert_eq!(cs.rows[1].status, "failed");
    assert_eq!(cs.pending_count(), 0);
    assert!(cs.revert_row(&pk2));
    assert!(!cs.revert_row(&pk2));
    // serde 缺省 status
    let rc: RowChange = serde_json::from_str(r#"{"pk":[],"changes":[]}"#).unwrap();
    assert_eq!(rc.status, "pending");
}

#[test]
fn batchedit_preview_and_paste() {
    let row = RowChange {
        pk: vec![("id".into(), json!(1))],
        changes: vec![
            CellChange { column: "name".into(), old_value: json!("a"), new_value: json!("b") },
            CellChange { column: "note".into(), old_value: Value::Null, new_value: json!("x") },
            CellChange { column: "id".into(), old_value: json!(1), new_value: json!(2) },
        ],
        status: "pending".into(),
        message: None,
    };
    let sql = preview_change_sql("mysql", Some("db"), "t", &row).unwrap();
    assert!(sql.contains("IS NULL"), "{sql}");
    assert_eq!(sql.matches("`id` = 1").count(), 1); // 主键旧值不重复
    let empty_pk = RowChange { pk: vec![], ..row.clone() };
    assert!(preview_change_sql("mysql", None, "t", &empty_pk).is_err());
    let no_change = RowChange { changes: vec![], ..row.clone() };
    assert!(preview_change_sql("mysql", None, "t", &no_change).is_err());
    assert!(preview_change_sql("oracle", None, "t", &row).is_err());

    // parse_paste TSV/CSV/引号/CRLF/尾随空行
    assert_eq!(parse_paste("a\tb\n1\t2\n"), vec![vec!["a", "b"], vec!["1", "2"]]);
    assert_eq!(parse_paste("a,b\n\"x,y\",\"q\"\"z\""), vec![vec!["a", "b"], vec!["x,y", "q\"z"]]);
    assert_eq!(parse_paste("a\r\nb\rc"), vec![vec!["a"], vec!["b"], vec!["c"]]);
    assert_eq!(parse_paste("\"multi\nline\",2"), vec![vec!["multi\nline", "2"]]);
    assert!(parse_paste("").is_empty());
    assert!(parse_paste("\n\n").is_empty());
    assert_eq!(parse_paste("a,"), vec![vec!["a", ""]]);

    // paste_into_changeset 类型推断
    let columns = vec!["id".into(), "name".into(), "age".into(), "flag".into(), "score".into()];
    let page = vec![
        vec![json!(1), json!("a"), json!(10), json!(true), json!(1.5)],
        vec![json!(2), json!("b"), json!(20), json!(false), json!(2.5)],
    ];
    let mut cs = ChangeSet::new();
    let applied = paste_into_changeset(
        &mut cs, &columns, &["id".into()], &page, 0, 1,
        "x\t11\tfalse\t2.5\nNULL\tbad\tmaybe\tnotanum",
    ).unwrap();
    assert_eq!(applied, 8);
    assert_eq!(cs.rows.len(), 2);
    // 主键列粘贴跳过、超页行截断、超列截断
    let mut cs = ChangeSet::new();
    let applied = paste_into_changeset(&mut cs, &columns, &["id".into()], &page, 0, 0, "9\tz\n8\ty\n7\tw").unwrap();
    assert_eq!(applied, 2);
    // 错误：无主键/缺主键列/主键为空
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns, &[], &page, 0, 0, "x").is_err());
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns, &["nope".into()], &page, 0, 0, "x").is_err());
    let page_null_pk = vec![vec![Value::Null, json!("a")]];
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns[..2], &["id".into()], &page_null_pk, 0, 1, "x").is_err());
}

// ---------------------------------------------------------------- xlsx

#[test]
fn xlsx_write_read_edges_and_names() {
    assert!(write_xlsx(&[]).is_err());
    assert_eq!(excel_column_name(0), "A");
    assert_eq!(excel_column_name(1), "A");
    assert_eq!(excel_column_name(26), "Z");
    assert_eq!(excel_column_name(27), "AA");
    assert_eq!(excel_column_name(702), "ZZ");
    let sheet = |name: &str| XlsxSheet {
        name: name.into(),
        columns: vec!["id".into(), "when".into(), "note".into()],
        rows: vec![
            vec![json!(1234567890123456789i64), json!("2026-01-02 03:04:05"), json!("")],
            vec![json!(1.5), json!("not-a-date"), Value::Null],
            vec![json!(true), json!("2026-02-03"), json!({"k": 1})],
            vec![json!(false), json!("2026-02-03T04:05"), json!([1, 2])],
        ],
        text_columns: vec!["id".into()],
        date_columns: vec!["when".into()],
    };
    let bytes = write_xlsx(&[
        sheet("数据[]:*?/\\表"),
        sheet("数据[]:*?/\\表"),
        sheet(""),
        sheet(&"长".repeat(40)),
    ]).unwrap();
    let read = read_xlsx(&bytes).unwrap();
    assert_eq!(read.len(), 4);
    assert_ne!(read[0].name, read[1].name); // 重名去重
    assert!(read[0].rows.len() >= 5);
    // 无表头 sheet
    let bytes = write_xlsx(&[XlsxSheet {
        name: "s".into(), columns: vec![], rows: vec![vec![json!(1)]], text_columns: vec![], date_columns: vec![],
    }]).unwrap();
    assert_eq!(read_xlsx(&bytes).unwrap()[0].rows[0][0].value, json!(1));
    // 坏数据
    assert!(read_xlsx(&[]).is_err());
    assert!(read_xlsx(b"not a zip at all, definitely not").is_err());
    assert!(read_xlsx(&bytes[..bytes.len() / 2]).is_err());
}

#[test]
fn xlsx_import_mapping_all_types() {
    let cell = |v: Value| XlsxCell { value: v, is_text: false, is_date: false };
    let text_cell = |s: &str| XlsxCell { value: json!(s), is_text: true, is_date: false };
    let sheet = XlsxReadSheet {
        name: "导入".into(),
        rows: vec![
            vec![text_cell("name"), text_cell("age"), text_cell("born"), text_cell("flag")],
            vec![text_cell("alice"), text_cell("30"), text_cell("2026/01/02"), text_cell("是")],
            vec![cell(Value::Null), cell(Value::Null), cell(Value::Null), cell(Value::Null)],
            vec![text_cell("bob"), text_cell("007"), text_cell("bad"), text_cell("maybe")],
            vec![text_cell(""), text_cell("1.5"), text_cell("2026-03-04"), cell(json!(0))],
        ],
    };
    let mapping = |name: &str, target: &str, ty: &str| XlsxColumnMapping {
        source_index: None,
        source_name: Some(name.into()),
        target: target.into(),
        target_type: ty.into(),
        nullable: true,
        keep_empty_string: true,
        null_token: "NULL".into(),
    };
    let result = map_xlsx_import(&sheet, 1, &[
        mapping("name", "name", "text"),
        mapping("age", "age", "number"),
        mapping("born", "born", "date"),
        mapping("flag", "flag", "bool"),
    ]).unwrap();
    assert_eq!(result.skipped_empty, 1);
    assert_eq!(result.rows.len(), 2);
    assert_eq!(result.errors.len(), 3);
    assert_eq!(result.rows[0][1], json!(30));
    assert_eq!(result.rows[1][0], json!("")); // keep_empty_string
    // 无表头 + source_index
    let mut m = mapping("", "name", "text");
    m.source_name = None;
    m.source_index = Some(0);
    let result = map_xlsx_import(&sheet, 0, &[m]).unwrap();
    assert!(!result.rows.is_empty());
    // 错误：空映射/找不到表头/未指定源列
    assert!(map_xlsx_import(&sheet, 1, &[]).is_err());
    assert!(map_xlsx_import(&sheet, 1, &[mapping("nope", "x", "text")]).is_err());
    let mut m = mapping("", "x", "text");
    m.source_name = None;
    m.source_index = None;
    assert!(map_xlsx_import(&sheet, 1, &[m]).is_err());
    // 必填为空 / NULL 标记 / 长 ID / 不支持类型
    let sheet2 = XlsxReadSheet {
        name: "s".into(),
        rows: vec![
            vec![text_cell("a")],
            vec![cell(Value::Null)],
            vec![text_cell("NULL")],
            vec![cell(json!(1234567890123456789i64))],
            vec![text_cell("x")],
        ],
    };
    let mut req = mapping("a", "a", "text");
    req.nullable = false;
    req.keep_empty_string = false;
    let result = map_xlsx_import(&sheet2, 1, &[req]).unwrap();
    assert_eq!(result.errors.len(), 2);
    assert_eq!(result.rows.len(), 1);
    let bad_ty = mapping("a", "a", "blob");
    let result = map_xlsx_import(&sheet2, 1, &[bad_ty]).unwrap();
    assert!(!result.errors.is_empty());
    // date 型单元格直通 / bool 数字 / text 布尔与对象
    let sheet3 = XlsxReadSheet {
        name: "s".into(),
        rows: vec![
            vec![text_cell("d"), text_cell("b"), text_cell("t")],
            vec![
                XlsxCell { value: json!("2026-01-01"), is_text: false, is_date: true },
                cell(json!(true)),
                cell(json!({"a": 1})),
            ],
        ],
    };
    let result = map_xlsx_import(&sheet3, 1, &[
        mapping("d", "d", "date"),
        mapping("b", "b", "text"),
        mapping("t", "t", "text"),
    ]).unwrap();
    assert_eq!(result.rows.len(), 1);
    // XlsxColumnMapping serde 缺省
    let m: XlsxColumnMapping = serde_json::from_str(r#"{"target":"x"}"#).unwrap();
    assert_eq!(m.target_type, "text");
    assert!(m.nullable);
}
