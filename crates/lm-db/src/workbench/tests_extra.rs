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


// —— 以下为按主题拆分出的子模块 ——
mod filter_backup;
#[allow(unused_imports)] use filter_backup::*;
mod dictionary_explain;
#[allow(unused_imports)] use dictionary_explain::*;
mod testdata_xlsx;
#[allow(unused_imports)] use testdata_xlsx::*;
