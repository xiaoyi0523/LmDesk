use super::*;

// ---------- check ----------

pub(super) fn item(id: &str) -> CheckItem {
    CheckItem {
        id: id.into(),
        name: format!("检查{id}"),
        project_id: "p1".into(),
        env: "生产".into(),
        target_id: "t1".into(),
        target_name: "主机 password=abc".into(),
        metric: "cpu".into(),
        warn_threshold: 80.0,
        fail_threshold: Some(95.0),
        unit: "%".into(),
        detail_ref: "ref".into(),
    }
}
pub(super) fn cob(id: &str, status: CollectStatus, value: Option<f64>) -> CheckObservation {
    CheckObservation { item_id: id.into(), sampled_at_ms: 100, value, status, detail: "d|etail".into() }
}

#[test]
pub(super) fn check_evaluate_all_statuses() {
    let items: Vec<CheckItem> = (0..10).map(|i| item(&i.to_string())).collect();
    let obs = vec![
        cob("0", CollectStatus::Collected, Some(50.0)),  // ok
        cob("1", CollectStatus::Collected, Some(80.0)),  // warn
        cob("2", CollectStatus::Collected, Some(99.0)),  // fail
        cob("3", CollectStatus::Collected, None),        // 无数值
        cob("4", CollectStatus::NotCollected, None),
        cob("5", CollectStatus::PermissionDenied, None),
        cob("6", CollectStatus::Offline, None),
        cob("7", CollectStatus::Unsupported, None),
        cob("8", CollectStatus::Timeout, None),
        // 9 无观测
    ];
    let report = evaluate(&items, &obs, "r1", "manual", 0, 10);
    let statuses: Vec<&str> = report.conclusions.iter().map(|c| c.status.as_str()).collect();
    assert_eq!(
        statuses,
        ["ok", "warn", "fail", "not_collected", "not_collected", "permission_denied",
         "offline", "unsupported", "timeout", "not_collected"]
    );
    assert_eq!(report.project_id, "p1");
    assert!(report.conclusions[1].is_problem() && !report.conclusions[1].is_unknown());
    assert!(report.conclusions[5].is_unknown() && !report.conclusions[5].is_problem());
    assert!(!report.conclusions[0].is_problem() && !report.conclusions[0].is_unknown());
    // 无 fail_threshold 时超 warn 仍是 warn
    let mut it = item("x");
    it.fail_threshold = None;
    let r = evaluate(&[it], &[cob("x", CollectStatus::Collected, Some(500.0))], "r", "scheduled", 0, 1);
    assert_eq!(r.conclusions[0].status, "warn");
    // 空 items
    let r = evaluate(&[], &[], "r", "manual", 0, 1);
    assert_eq!(r.project_id, "");
    assert!(r.conclusions.is_empty());
    assert!(abnormal_summary(&r).contains("全部通过"));
}

#[test]
pub(super) fn check_run_diff_export_history_schedule() {
    // run_checks：正常 + 超时隔离 + 并发 0 按 1
    let items = vec![item("fast"), item("slow")];
    let got = run_checks(&items, 0, 300, |it| {
        if it.id == "slow" {
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        cob(&it.id, CollectStatus::Collected, Some(1.0))
    });
    assert_eq!(got.len(), 2);
    assert!(got.iter().any(|o| o.item_id == "fast" && o.status == CollectStatus::Collected));
    assert!(got.iter().any(|o| o.item_id == "slow" && o.status == CollectStatus::Timeout));
    assert!(run_checks(&[], 2, 100, |it| cob(&it.id, CollectStatus::Collected, None)).is_empty());

    // diff 全变化种类
    let mk = |pairs: &[(&str, &str)]| CheckReport {
        id: "r".into(),
        project_id: "p1".into(),
        env: "".into(),
        started_at_ms: 0,
        finished_at_ms: 1,
        trigger: "scheduled".into(),
        conclusions: pairs
            .iter()
            .map(|(id, st)| CheckConclusion {
                item_id: id.to_string(),
                name: id.to_string(),
                project_id: "p1".into(),
                env: "".into(),
                target_id: "t".into(),
                target_name: "主机".into(),
                sampled_at_ms: Some(1),
                actual: Some(1.0),
                warn_threshold: 80.0,
                fail_threshold: None,
                unit: "%".into(),
                status: st.to_string(),
                detail: "x".into(),
                detail_ref: "".into(),
            })
            .collect(),
    };
    let prev = mk(&[("a", "ok"), ("b", "warn"), ("c", "fail"), ("d", "ok"), ("e", "offline")]);
    let curr = mk(&[("a", "warn"), ("b", "fail"), ("c", "ok"), ("d", "ok"), ("e", "timeout"), ("f", "ok"), ("g", "fail"), ("h", "offline")]);
    let diff = diff_reports(Some(&prev), &curr);
    let change = |id: &str| diff.iter().find(|d| d.item_id == id).unwrap().change.as_str();
    assert_eq!(change("a"), "new");
    assert_eq!(change("b"), "persistent");
    assert_eq!(change("c"), "recovered");
    assert_eq!(change("d"), "unchanged_ok");
    assert_eq!(change("e"), "unknown");
    assert_eq!(change("f"), "unchanged_ok");
    assert_eq!(change("g"), "new");
    assert_eq!(change("h"), "unknown");
    let diff_none = diff_reports(None, &curr);
    assert!(diff_none.iter().all(|d| d.prev_status.is_none()));

    // 导出 Markdown：计划巡检/空环境/脱敏/管道转义/各变化与状态标签
    let mut report = curr.clone();
    report.conclusions[0].target_name = "host password=abc123".into();
    report.conclusions[0].detail = "a|b".into();
    report.conclusions[0].actual = None;
    report.conclusions.push(CheckConclusion {
        status: "weird".into(),
        ..report.conclusions[0].clone()
    });
    report.conclusions.last_mut().unwrap().item_id = "z".into();
    let md = export_markdown(&report, &diff);
    assert!(md.contains("计划巡检"));
    assert!(md.contains("- 环境：-"));
    assert!(!md.contains("abc123"), "{md}");
    assert!(md.contains("a\\|b"));
    for label in ["新增", "持续", "已恢复", "未知", "警告", "异常", "正常", "离线", "超时"] {
        assert!(md.contains(label), "缺 {label}: {md}");
    }
    // 手动巡检 + 有环境 + 无 diff
    let mut r2 = mk(&[("a", "ok")]);
    r2.trigger = "manual".into();
    r2.env = "生产".into();
    let md2 = export_markdown(&r2, &[]);
    assert!(md2.contains("手动巡检") && md2.contains("生产"));

    // 历史保留与查找
    let mut hist = CheckHistory::default();
    for i in 0..5 {
        let mut r = mk(&[]);
        r.id = format!("r{i}");
        hist.push(r, 3);
    }
    assert_eq!(hist.reports.len(), 3);
    assert_eq!(hist.latest_for("p1", "").unwrap().id, "r4");
    assert!(hist.latest_for("nope", "").is_none());
    hist.push(mk(&[]), 0); // keep 按 1
    assert_eq!(hist.reports.len(), 1);

    // 计划
    let mut sched = CheckSchedule {
        project_id: "p".into(),
        env: "".into(),
        interval_secs: 60,
        enabled: true,
        last_run_ms: None,
    };
    assert_eq!(sched.next_due_ms(), Some(0));
    assert!(sched.is_due(0));
    sched.last_run_ms = Some(1000);
    assert_eq!(sched.next_due_ms(), Some(61_000));
    assert!(!sched.is_due(60_999) && sched.is_due(61_000));
    sched.enabled = false;
    assert_eq!(sched.next_due_ms(), None);
    assert!(!sched.is_due(i64::MAX));
    sched.enabled = true;
    sched.interval_secs = 0;
    assert_eq!(sched.next_due_ms(), None);
    let s2: CheckSchedule = serde_json::from_str(r#"{"project_id":"p","interval_secs":5}"#).unwrap();
    assert!(s2.enabled);

    // 异常摘要：问题+未知 / 全正常
    let summary = abnormal_summary(&curr);
    assert!(summary.contains("个问题") && summary.contains("项未知"), "{summary}");
    let ok_report = mk(&[("a", "ok"), ("b", "ok")]);
    assert!(abnormal_summary(&ok_report).contains("2 项全部通过"));
}

// ---------- diag ----------

#[test]
pub(super) fn diag_queries_versions() {
    for kind in ["mysql", " MariaDB ", "postgres", "PostgreSQL", "pgsql"] {
        assert!(DiagEngine::from_kind(kind).is_some(), "{kind}");
    }
    assert!(DiagEngine::from_kind("oracle").is_none());
    for engine in [DiagEngine::Mysql, DiagEngine::Postgres] {
        for section in ["slow", "sessions", "metrics", "space", "replication", "config"] {
            let qs = diag_queries(engine, section);
            assert!(!qs.is_empty(), "{engine:?} {section}");
            assert!(qs.iter().all(|q| !q.sql.is_empty() && !q.required_privilege.is_empty()));
        }
        assert!(diag_queries(engine, "bogus").is_empty());
        assert!(diag_queries(engine, "all").len() > 5);
    }
    // 版本分发
    let qs = diag_queries_versioned(DiagEngine::Mysql, "all", "8.0.36");
    assert!(qs.iter().any(|q| q.sql.contains("data_lock_waits")));
    assert!(qs.iter().any(|q| q.sql == "SHOW REPLICA STATUS"));
    let qs = diag_queries_versioned(DiagEngine::Mysql, "all", "5.7.44");
    assert!(qs.iter().any(|q| q.sql == "SHOW SLAVE STATUS"));
    assert!(qs.iter().any(|q| q.sql == "SHOW GLOBAL VARIABLES"));
    assert!(qs.iter().any(|q| q.sql.contains("INNODB_LOCK_WAITS")));
    let qs = diag_queries_versioned(DiagEngine::Mysql, "replication", "8.0.21");
    assert!(qs.iter().any(|q| q.sql == "SHOW SLAVE STATUS"));
    let qs = diag_queries_versioned(DiagEngine::Mysql, "all", "");
    assert!(qs.iter().any(|q| q.sql == "SHOW REPLICA STATUS")); // 未知按现代版
    let qs = diag_queries_versioned(DiagEngine::Postgres, "slow", "12.4");
    assert!(qs[0].sql.contains("total_time"));
    let qs = diag_queries_versioned(DiagEngine::Postgres, "slow", "16.1");
    assert!(qs[0].sql.contains("total_exec_time"));
    assert_eq!(parse_version("8.0.36-log"), (8, 0, 36));
    assert_eq!(parse_version(""), (0, 0, 0));
    assert_eq!(parse_version("v15"), (15, 0, 0));
    assert!(!redact_diag_text("password=abc123").contains("abc123"));
}

#[test]
pub(super) fn diag_rank_sessions_chains_kill_align() {
    let slow = |digest: &str, total: f64, avg: f64, exec: u64, rows: u64, last: Option<i64>| SlowQuery {
        digest: digest.into(),
        sample_sql: "select".into(),
        exec_count: exec,
        total_ms: total,
        avg_ms: avg,
        rows_examined: rows,
        rows_sent: 0,
        first_seen_ms: None,
        last_seen_ms: last,
    };
    let rows = vec![
        slow("a", 100.0, 10.0, 5, 1000, Some(50)),
        slow("b", 300.0, 5.0, 50, 10, Some(5000)),
        slow("c", f64::NAN, 99.0, 1, 5, None),
    ];
    assert_eq!(rank_slow(rows.clone(), SlowSort::TotalMs, None, 10)[0].digest, "b");
    assert_eq!(rank_slow(rows.clone(), SlowSort::AvgMs, None, 10)[0].digest, "c");
    assert_eq!(rank_slow(rows.clone(), SlowSort::ExecCount, None, 10)[0].digest, "b");
    assert_eq!(rank_slow(rows.clone(), SlowSort::RowsExamined, None, 10)[0].digest, "a");
    // 窗口过滤保留无 last_seen
    let w = rank_slow(rows.clone(), SlowSort::TotalMs, Some((0, 100)), 10);
    assert_eq!(w.len(), 2);
    assert_eq!(rank_slow(rows, SlowSort::TotalMs, None, 0).len(), 1); // limit 按 1

    let sess = |id: &str, state: &str, txn: Option<u64>, blocked: &[&str]| DbSession {
        session_id: id.into(),
        user_name: "u".into(),
        state: state.into(),
        txn_secs: txn,
        blocked_by: blocked.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let sessions = vec![
        sess("1", "active", Some(3600), &[]),
        sess("2", "QUERY", None, &["1"]),
        sess("3", "executing", Some(10), &["2"]),
        sess("4", "idle in transaction", Some(7200), &["1"]),
        sess("5", "idle_in_transaction", None, &[]),
        sess("6", "idle", None, &[]),
        sess("7", "Sleep", None, &[]),
        sess("8", "weird", None, &[]),
    ];
    let sum = summarize_sessions(&sessions, 1800);
    assert_eq!((sum.total, sum.active, sum.idle, sum.idle_in_transaction), (8, 3, 4, 2));
    assert_eq!(sum.long_transactions, vec!["1", "4"]);
    assert_eq!(sum.blocked, vec!["2", "3", "4"]);
    let chains = blocking_chains(&sessions);
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].root_session, "1");
    assert_eq!(chains[0].waiting_sessions, vec!["2", "3", "4"]);
    assert_eq!(chains[0].max_depth, 2);
    assert!(!chains[0].has_cycle);
    // 纯环
    let cyc = vec![sess("a", "active", None, &["b"]), sess("b", "active", None, &["a"])];
    let chains = blocking_chains(&cyc);
    assert_eq!(chains.len(), 1);
    assert!(chains[0].has_cycle);
    // 自阻塞 + 无阻塞
    assert!(blocking_chains(&[sess("x", "active", None, &[])]).is_empty());
    let selfb = blocking_chains(&[sess("x", "active", None, &["x"])]);
    assert!(selfb[0].has_cycle);

    for (engine, mode, frag) in [
        (DiagEngine::Mysql, KillMode::Query, "KILL QUERY 42"),
        (DiagEngine::Mysql, KillMode::Connection, "KILL CONNECTION 42"),
        (DiagEngine::Postgres, KillMode::Query, "pg_cancel_backend(42)"),
        (DiagEngine::Postgres, KillMode::Connection, "pg_terminate_backend(42)"),
    ] {
        let plan = kill_plan(engine, " 42 ", mode).unwrap();
        assert_eq!(plan.session_id, "42");
        assert!(plan.kill_sql.contains(frag));
        assert!(plan.recheck_sql.contains("42"));
        assert!(!plan.warning.is_empty());
    }
    for bad in ["", " ", "42; DROP TABLE t", "4a2", "-1"] {
        assert!(kill_plan(DiagEngine::Mysql, bad, KillMode::Query).is_err(), "{bad}");
    }

    // 时间对齐
    assert!(align_metrics(&[], 0, 100, 0).is_empty());
    assert!(align_metrics(&[], 100, 0, 10).is_empty());
    let pts = vec![
        MetricPoint { ts_ms: 0, qps: Some(10.0), ..Default::default() },
        MetricPoint { ts_ms: 5, qps: Some(20.0), tps: Some(2.0), ..Default::default() },
        MetricPoint { ts_ms: 25, qps: Some(30.0), ..Default::default() },
        MetricPoint { ts_ms: 999, qps: Some(1.0), ..Default::default() }, // 窗外
        MetricPoint { ts_ms: -5, qps: Some(1.0), ..Default::default() },
    ];
    let aligned = align_metrics(&pts, 0, 30, 10);
    assert_eq!(aligned.len(), 4);
    assert_eq!(aligned[0].qps, Some(15.0));
    assert_eq!(aligned[0].tps, Some(2.0));
    assert_eq!(aligned[1].qps, None); // 空桶保留空白
    assert_eq!(aligned[2].qps, Some(30.0));
}

#[test]
pub(super) fn diag_space_config_health() {
    let table = |name: &str, data: u64, idx: u64, free: u64, dead: u64, rows: u64| TableSpace {
        schema_name: "app".into(),
        table_name: name.into(),
        data_bytes: data,
        index_bytes: idx,
        free_bytes: free,
        dead_rows: dead,
        approx_rows: rows,
    };
    let index = |name: &str, cols: &[&str], scans: Option<u64>, pk: bool, uniq: bool| IndexInfo {
        schema_name: "app".into(),
        table_name: "t".into(),
        index_name: name.into(),
        columns: cols.iter().map(|s| s.to_string()).collect(),
        scans,
        index_bytes: 0,
        is_primary: pk,
        is_unique: uniq,
    };
    let tables = vec![
        table("frag", 100, 0, 100 * 1024 * 1024, 0, 0), // 碎片
        table("dead", 100, 0, 0, 50, 100),               // 死行
        table("ok", 100, 0, 0, 0, 100),
        table("empty", 0, 0, 0, 0, 0),
    ];
    let indexes = vec![
        index("idx_a", &["a"], Some(10), false, false),
        index("idx_ab", &["a", "b"], Some(10), false, false),
        index("idx_a2", &["a"], Some(0), false, false),   // 重复 + 低使用
        index("pk", &["id"], Some(0), true, true),        // 主键跳过
        index("uniq", &["u"], Some(0), false, true),      // 唯一不算重复但低使用
        index("nocols", &[], Some(0), false, false),
        index("used", &["z"], Some(5), false, false),
        index("unknown_scans", &["w"], None, false, false),
    ];
    let now = 10_000_000_000i64;
    let findings = analyze_space(&tables, &indexes, Some(now - 100 * 86400_000), now, 7 * 86400);
    let kinds: Vec<&str> = findings.iter().map(|f| f.kind.as_str()).collect();
    assert_eq!(kinds.iter().filter(|k| **k == "fragmentation").count(), 2, "{kinds:?}");
    assert!(kinds.contains(&"duplicate_index"));
    assert!(kinds.contains(&"low_use_index"));
    // 窗口不足 -> unknown；重置时间未知 -> unknown
    let f2 = analyze_space(&[], &indexes, Some(now - 1000), now, 7 * 86400);
    assert!(f2.iter().any(|f| f.kind == "unknown" && f.basis.contains("观察窗口仅")));
    let f3 = analyze_space(&[], &indexes, None, now, 7 * 86400);
    assert!(f3.iter().any(|f| f.kind == "unknown" && f.basis.contains("未知")));
    assert!(analyze_space(&[], &[], None, now, 0).is_empty());

    let param = |name: &str, value: &str| ConfigParam {
        name: name.into(),
        value: value.into(),
        scope: "global".into(),
        needs_restart: true,
        pending_restart: true,
        ..Default::default()
    };
    let changes = diff_config(
        &[param("a", "1"), param("b", "2"), param("c", "3")],
        &[param("a", "1"), param("b", "20"), param("d", "4")],
    );
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].name, "b");
    assert_eq!(changes[0].old_value.as_deref(), Some("2"));
    assert_eq!(changes[1].name, "c");
    assert_eq!(changes[1].new_value, None);
    assert!(!changes[1].pending_restart);
    assert_eq!(changes[2].old_value, None);
    assert!(diff_config(&[], &[]).is_empty());

    let finding = |sev: &str, ded: f64, status: FindingStatus| HealthFinding {
        title: "t".into(),
        severity: sev.into(),
        evidence: "e".into(),
        impact: "i".into(),
        suggestion: "s".into(),
        deduction: ded,
        status,
    };
    let r = health_report(vec![]);
    assert_eq!(r.grade, "not_diagnosed");
    assert!(r.score.is_none() && !r.diagnosed);
    assert_eq!(health_report(vec![finding("info", 0.0, FindingStatus::Known)]).grade, "healthy");
    assert_eq!(health_report(vec![finding("warn", 20.0, FindingStatus::Known)]).grade, "attention");
    assert_eq!(health_report(vec![finding("critical", 1.0, FindingStatus::Known)]).grade, "critical");
    assert_eq!(health_report(vec![finding("warn", 50.0, FindingStatus::Known)]).grade, "critical");
    let r = health_report(vec![finding("info", 0.0, FindingStatus::Unknown)]);
    assert_eq!(r.grade, "unknown");
    assert_eq!(r.unknown_count, 1);
    // 未知 + 大扣分 -> attention/critical 优先于 unknown
    let r = health_report(vec![
        finding("warn", 20.0, FindingStatus::Known),
        finding("info", 0.0, FindingStatus::Unknown),
    ]);
    assert_eq!(r.grade, "attention");
    // 扣分夹底 0
    assert_eq!(health_report(vec![finding("warn", 500.0, FindingStatus::Known)]).score, Some(0.0));
    // serde 默认 status=known
    let f: HealthFinding = serde_json::from_str(
        r#"{"title":"t","severity":"warn","evidence":"e","impact":"i","suggestion":"s","deduction":1}"#,
    )
    .unwrap();
    assert_eq!(f.status, FindingStatus::Known);
    let rep = ReplicationStatus::default();
    assert!(!rep.is_replica && rep.lag_secs.is_none());
}
