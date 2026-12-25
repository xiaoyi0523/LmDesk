//! 工作台测试 DB01–DB09：任务状态/事务/筛选/草稿/参数化。

use super::*;
use serde_json::json;

#[test]
fn task_registry_isolates_tabs_and_stop_only_selected() {
    let reg = QueryTaskRegistry::new();
    reg.register("t1", "tab-a", "asset1").unwrap();
    reg.register("t2", "tab-b", "asset1").unwrap();
    assert!(reg.register("t3", "tab-a", "asset1").is_err());
    reg.mark_running("t1", Some("101".into()));
    reg.mark_running("t2", Some("102".into()));
    assert_eq!(reg.request_stop("t1").unwrap().state, QueryTaskState::StopRequested);
    assert_eq!(reg.get("t2").unwrap().state, QueryTaskState::Running);
    reg.finish("t1", QueryTaskState::ServerTerminated, "已终止", vec![]);
    assert!(reg.request_stop("t1").is_err());
    reg.register("t4", "tab-a", "asset1").unwrap();
    assert_eq!(reg.active_for_asset("asset1").len(), 2);
}

#[test]
fn classify_finish_never_calls_timeout_terminated() {
    assert_eq!(classify_finish(true, true, true, Some("killed")), QueryTaskState::Unknown);
    assert_eq!(
        classify_finish(true, true, false, Some("Query execution was interrupted")),
        QueryTaskState::ServerTerminated
    );
    assert_eq!(
        classify_finish(true, true, false, Some("canceling statement due to user request")),
        QueryTaskState::ServerTerminated
    );
    assert_eq!(
        classify_finish(true, false, false, Some("connection closed")),
        QueryTaskState::Unknown
    );
    assert_eq!(classify_finish(false, false, false, Some("syntax error")), QueryTaskState::Failed);
    assert_eq!(classify_finish(false, false, false, None), QueryTaskState::Completed);
}

#[test]
fn outcomes_split_per_statement_with_error_position() {
    let sql = "SELECT 1; UPDATE t SET a=1; SELECT 2";
    let results = vec![
        QueryResult::new(vec!["1".into()], vec![vec![json!(1)]]),
        QueryResult::affected(3),
        QueryResult::new(vec!["2".into()], vec![vec![json!(2)]]),
    ];
    let outcomes = outcomes_from_batch(sql, Ok(results), 90);
    assert_eq!(outcomes.len(), 3);
    assert_eq!(outcomes[1].result.as_ref().unwrap().affected, 3);
    assert!(outcome_to_csv(&outcomes[0]).unwrap().contains('1'));
    let failed = outcomes_from_batch(sql, Err("syntax error at position: 12".into()), 10);
    assert_eq!(failed[0].error_position, Some(12));
    assert!(failed[1].error.as_deref().unwrap().contains("未确认"));
}

#[test]
fn tx_state_machine_and_statements() {
    let mut state = TxState::new();
    assert!(tx_statements("mysql", &state, &TxAction::Commit).is_err());
    assert_eq!(
        tx_statements("mysql", &state, &TxAction::SetAutocommit { enabled: false }).unwrap(),
        vec!["SET autocommit = 0"]
    );
    assert!(tx_statements("postgres", &state, &TxAction::SetAutocommit { enabled: false })
        .unwrap()
        .is_empty());
    tx_apply(&mut state, &TxAction::SetAutocommit { enabled: false });
    assert_eq!(tx_before_execute("postgres", &state).unwrap(), vec!["BEGIN"]);
    tx_apply(&mut state, &TxAction::Begin);
    tx_note_executed(&mut state, "UPDATE t SET a=1");
    assert!(state.has_uncommitted());
    assert!(state.uncommitted_warning().unwrap().contains("1 条"));
    let sp = TxAction::Savepoint { name: "s1".into() };
    assert_eq!(tx_statements("mysql", &state, &sp).unwrap(), vec!["SAVEPOINT `s1`"]);
    tx_apply(&mut state, &sp);
    tx_apply(&mut state, &TxAction::Savepoint { name: "s2".into() });
    tx_apply(&mut state, &TxAction::RollbackToSavepoint { name: "s1".into() });
    assert_eq!(state.savepoints, vec!["s1"]);
    assert!(tx_statements("mysql", &state, &TxAction::SetAutocommit { enabled: true }).is_err());
    assert!(tx_statements(
        "mysql",
        &state,
        &TxAction::Savepoint { name: "1bad-name".into() }
    )
    .is_err());
    tx_apply(&mut state, &TxAction::Commit);
    assert!(!state.in_transaction);
    tx_note_executed(&mut state, "BEGIN; UPDATE t SET a=2; COMMIT");
    assert!(!state.in_transaction);
}

#[test]
fn filter_sql_server_side_conditions_and_stable_order() {
    let conditions = vec![
        FilterCondition { column: "status".into(), op: FilterOp::Eq, value: Some(json!("paid")), values: vec![] },
        FilterCondition { column: "deleted_at".into(), op: FilterOp::IsNull, value: None, values: vec![] },
        FilterCondition {
            column: "created_at".into(),
            op: FilterOp::Between,
            value: None,
            values: vec![json!("2026-01-01"), json!("2026-01-31")],
        },
        FilterCondition { column: "name".into(), op: FilterOp::Contains, value: Some(json!("a%b_c")), values: vec![] },
        FilterCondition { column: "id".into(), op: FilterOp::In, value: None, values: vec![json!(1), json!(2)] },
    ];
    let sorts = vec![SortKey { column: "created_at".into(), descending: true, nulls_first: None }];
    let sql = build_filtered_page_sql("mysql", Some("shop"), "orders", &conditions, &sorts, &["id".to_string()], 3, 50).unwrap();
    assert!(sql.count_sql.starts_with("SELECT COUNT(*) FROM `shop`.`orders` WHERE"));
    assert!(sql.where_sql.contains("`status` = 'paid'"));
    assert!(sql.where_sql.contains("`deleted_at` IS NULL"));
    assert!(sql.where_sql.contains("BETWEEN '2026-01-01' AND '2026-01-31'"));
    assert!(sql.where_sql.contains("a\\\\%b\\\\_c"), "{}", sql.where_sql);
    assert!(sql.where_sql.contains("`id` IN (1, 2)"));
    assert!(sql.order_sql.contains("`created_at` DESC, `id` ASC"));
    assert!(sql.page_sql.ends_with("LIMIT 50 OFFSET 100"));

    let eq_null = build_filtered_page_sql(
        "postgres",
        Some("public"),
        "t",
        &[FilterCondition { column: "a".into(), op: FilterOp::Eq, value: Some(Value::Null), values: vec![] }],
        &[],
        &[],
        1,
        10,
    )
    .unwrap();
    assert!(eq_null.where_sql.contains("\"a\" IS NULL"));
    assert!(build_filtered_page_sql(
        "postgres",
        None,
        "t",
        &[FilterCondition { column: "a".into(), op: FilterOp::In, value: None, values: vec![json!(1), Value::Null] }],
        &[],
        &[],
        1,
        10,
    )
    .is_err());
}

#[test]
fn filtered_scan_keyset_sql_and_fallbacks() {
    let key = vec!["tenant".to_string(), "id".to_string()];
    // 首批：无游标、无 COUNT、LIMIT page_size+1 探 has_more
    let first = build_filtered_scan_sql("mysql", Some("shop"), "orders", &[], &[], &key, None, 50)
        .unwrap();
    assert!(!first.keyset_applied);
    assert!(!first.page_sql.contains("COUNT"));
    assert!(first.page_sql.ends_with("ORDER BY `tenant` ASC, `id` ASC LIMIT 51"), "{}", first.page_sql);
    // 复合键续读：元组谓词与排序同构
    let next = build_filtered_scan_sql(
        "mysql", Some("shop"), "orders", &[], &[], &key,
        Some(&[json!("t1"), json!(42)]), 50,
    )
    .unwrap();
    assert!(next.keyset_applied);
    assert!(next.where_sql.contains("(`tenant`, `id`) > ('t1', 42)"), "{}", next.where_sql);
    // 反向排序：键列全 DESC 时谓词取 <
    let desc_sorts = vec![
        SortKey { column: "tenant".into(), descending: true, nulls_first: None },
        SortKey { column: "id".into(), descending: true, nulls_first: None },
    ];
    let desc = build_filtered_scan_sql(
        "postgres", Some("public"), "orders", &[], &desc_sorts, &key,
        Some(&[json!("t1"), json!(42)]), 50,
    )
    .unwrap();
    assert!(desc.where_sql.contains("(\"tenant\", \"id\") < ('t1', 42)"), "{}", desc.where_sql);
    // 排序与键列不一致（多出排序列）→ 明确报错回退 OFFSET，不生成错谓词
    let other_sorts = vec![SortKey { column: "created_at".into(), descending: true, nulls_first: None }];
    assert!(build_filtered_scan_sql(
        "mysql", Some("shop"), "orders", &[], &other_sorts, &key,
        Some(&[json!("t1"), json!(42)]), 50,
    )
    .is_err());
    // 游标含 NULL → 报错回退（元组比较会漏行）
    assert!(build_filtered_scan_sql(
        "mysql", Some("shop"), "orders", &[], &[], &key,
        Some(&[json!("t1"), Value::Null]), 50,
    )
    .is_err());
    // 无键列带游标 → 报错回退
    assert!(build_filtered_scan_sql(
        "mysql", Some("shop"), "orders", &[], &[], &[],
        Some(&[json!(1)]), 50,
    )
    .is_err());
    // 筛选条件与 keyset 谓词 AND 组合
    let conds = vec![FilterCondition {
        column: "status".into(),
        op: FilterOp::Eq,
        value: Some(json!("paid")),
        values: vec![],
    }];
    let combo = build_filtered_scan_sql(
        "mysql", Some("shop"), "orders", &conds, &[], &key,
        Some(&[json!("t1"), json!(42)]), 50,
    )
    .unwrap();
    assert!(combo.where_sql.contains("`status` = 'paid' AND (`tenant`, `id`) >"), "{}", combo.where_sql);
}

#[test]
fn draft_store_roundtrip_and_corrupt_quarantine() {
    let dir = std::env::temp_dir().join(format!("lm-workbench-draft-{}-{}", std::process::id(), now_secs()));
    let store = DraftStore::new(&dir);
    let draft = QueryDraft {
        id: "tab-1".into(),
        asset_id: "a1".into(),
        asset_name: "生产库".into(),
        kind: "mysql".into(),
        database: Some("shop".into()),
        title: "查询 1".into(),
        sql: "SELECT * FROM orders".into(),
        cursor: 7,
        updated_at: 100,
        dirty: true,
    };
    store.save(&draft).unwrap();
    assert_eq!(store.load("tab-1").unwrap(), Some(draft));
    assert_eq!(store.list().len(), 1);
    std::fs::write(dir.join("broken.json"), "{not json").unwrap();
    assert_eq!(store.list().len(), 1);
    assert!(dir.join("broken.json.bad").exists());
    assert!(store.load("../evil").is_err());
    assert!(store.delete("tab-1").unwrap());
    assert!(store.list().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn template_params_typed_binding_and_injection_safety() {
    let template = "SELECT * FROM orders WHERE name = {{name:text}} AND amount > {{min:number}} \
                    AND created_at >= {{from:date}} AND note = {{note:null}} AND flag = {{flag:bool}} \
                    -- {{ignored:text}}\n AND x = '{{also_ignored}}'";
    assert_eq!(extract_template_params(template).unwrap().len(), 5);
    let bound = bind_template(
        "mysql",
        template,
        &json!({"name": "o'brien\\", "min": "12.5", "from": "2026-01-01", "note": null, "flag": true}),
    )
    .unwrap();
    assert!(bound.contains("'o''brien\\\\'"), "{bound}");
    assert!(bound.contains("amount > 12.5"));
    assert!(bound.contains("created_at >= '2026-01-01'"));
    assert!(bound.contains("note = NULL"));
    assert!(bound.contains("flag = 1"));
    assert!(bind_template("mysql", template, &json!({})).is_err());
    assert!(bind_template("mysql", "SELECT {{n:number}}", &json!({"n": "1 OR 1=1"})).is_err());
    assert!(bind_template("postgres", "SELECT {{d:date}}", &json!({"d": "2026-13-40"})).is_err());
    assert_eq!(bind_template("postgres", "SELECT {{n:number=42}}", &json!({})).unwrap(), "SELECT 42");
    let snippet = SqlSnippet {
        id: "s1".into(),
        name: "查订单".into(),
        category: "常用".into(),
        sql: template.into(),
        updated_at: 1,
    };
    assert_eq!(validate_snippet(&snippet).unwrap().len(), 5);
}

#[test]
fn queued_cancel_is_terminal_and_never_runs() {
    // DB-06：排队中停止直接终局 Cancelled（确知未执行），
    // mark_running 不得把它拉回 Running，同标签可立即开新任务
    let reg = QueryTaskRegistry::new();
    reg.register("q1", "tab-a", "asset1").unwrap();
    let snap = reg.request_stop("q1").unwrap();
    assert_eq!(snap.state, QueryTaskState::Cancelled);
    assert!(snap.state.is_terminal());
    assert!(snap.finished_at.is_some());
    assert_eq!(
        reg.mark_running("q1", Some("101".into())).unwrap().state,
        QueryTaskState::Cancelled
    );
    // 迟到 finish 不覆盖终局
    assert_eq!(
        reg.finish("q1", QueryTaskState::Completed, "done", vec![])
            .unwrap()
            .state,
        QueryTaskState::Cancelled
    );
    assert!(reg.request_stop("q1").is_err());
    reg.register("q2", "tab-a", "asset1").unwrap();
    // 运行中停止仍是 StopRequested，不冒充已取消
    reg.mark_running("q2", Some("102".into()));
    assert_eq!(
        reg.request_stop("q2").unwrap().state,
        QueryTaskState::StopRequested
    );
    // StopRequested 后 mark_running 不回 Running
    assert_eq!(
        reg.mark_running("q2", None).unwrap().state,
        QueryTaskState::StopRequested
    );
}
