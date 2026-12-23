//! lm-monitor 纯逻辑补充测试：alert/check/diag/space/parse/model/
//! aggregate/disk_knowledge/feed_learn/feed_tune 的错误与边界分支。

use lm_monitor::alert::*;
use lm_monitor::check::*;
use lm_monitor::diag::*;
use lm_monitor::disk_knowledge::identify;
use lm_monitor::feed_learn::*;
use lm_monitor::feed_tune::*;
use lm_monitor::model::*;
use lm_monitor::space::*;
use lm_monitor::*;

// ---------- alert ----------

fn rule() -> AlertRule {
    AlertRule {
        id: "r1".into(),
        name: "CPU告警".into(),
        target_id: "h1".into(),
        metric: AlertMetric::CpuPercent,
        threshold: 90.0,
        duration_secs: 60,
        recovery_threshold: Some(70.0),
        recovery_duration_secs: 30,
        enabled: true,
    }
}
fn sample(ts: i64, v: f64) -> MetricSample {
    MetricSample { target_id: "h1".into(), metric: AlertMetric::CpuPercent, ts_ms: ts, value: v }
}

#[test]
fn alert_rule_branches() {
    // 禁用不评估
    let mut r = rule();
    r.enabled = false;
    assert!(evaluate_rule(&r, &[sample(0, 99.0)]).is_empty());
    // 尖峰不满时长不报；持续满时长报一次；滞回区不恢复；持续低恢复
    let r = rule();
    let pts = vec![
        sample(120_000, 95.0),
        sample(0, 95.0),       // 乱序输入应排序
        sample(30_000, 10.0),  // 回落重置 over_since
        sample(60_000, 96.0),
        sample(119_000, 96.0), // 59s 未满
        sample(180_000, 80.0), // 滞回区（70<80<90）不恢复
        sample(210_000, 60.0), // 开始恢复计时
        sample(230_000, 85.0), // 又回滞回区，恢复计时重置
        sample(240_000, 60.0),
        sample(275_000, 60.0), // 满 30s 恢复
        // 其他 target/metric 被过滤
        MetricSample { target_id: "h2".into(), ..sample(300_000, 99.0) },
        MetricSample { metric: AlertMetric::MemoryPercent, ..sample(300_000, 99.0) },
    ];
    let ev = evaluate_rule(&r, &pts);
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert_eq!(ev[0].kind, "firing");
    assert_eq!(ev[0].ts_ms, 120_000);
    assert_eq!(ev[1].kind, "recovered");
    assert!(ev[0].message.contains("CPU 使用率"));
    // 立即触发（duration=0）+ 无恢复阈值（默认=触发阈值）
    let mut r2 = rule();
    r2.duration_secs = 0;
    r2.recovery_threshold = None;
    r2.recovery_duration_secs = 0;
    let ev = evaluate_rule(&r2, &[sample(0, 90.0), sample(1, 90.0), sample(2, 89.0)]);
    assert_eq!(ev.len(), 2);
    // 负 duration 按 0 处理
    let mut r3 = rule();
    r3.duration_secs = -5;
    assert_eq!(evaluate_rule(&r3, &[sample(0, 99.0)]).len(), 1);
    assert_eq!(metric_label(AlertMetric::MemoryPercent), "内存使用率");
    assert_eq!(metric_label(AlertMetric::DiskPercent), "磁盘使用率");
    // serde 默认 enabled=true
    let r4: AlertRule = serde_json::from_str(
        r#"{"id":"x","name":"n","target_id":"t","metric":"disk_percent","threshold":1,"duration_secs":0}"#,
    )
    .unwrap();
    assert!(r4.enabled && r4.duration_secs == 0);
}

fn obs(kind: DetectKind, status: ObserveStatus) -> Observation {
    Observation {
        target_id: "h1".into(),
        target_name: "主机1".into(),
        kind,
        status,
        ts_ms: 1000,
        detail: "detail password=abc123".into(),
        value: None,
        threshold: None,
    }
}

#[test]
fn alert_classify_ack_silence_merge() {
    let kinds = [
        DetectKind::ServerOffline,
        DetectKind::ContainerExited,
        DetectKind::ContainerRestartFrequent,
        DetectKind::DatabaseUnavailable,
        DetectKind::SlowQuery,
        DetectKind::BackupOverdue,
    ];
    let mut all: Vec<Observation> = kinds.iter().map(|k| obs(*k, ObserveStatus::TargetFault)).collect();
    all.push(obs(DetectKind::ServerOffline, ObserveStatus::Ok));
    all.push(obs(DetectKind::SlowQuery, ObserveStatus::CollectFailed));
    all.push(obs(DetectKind::BackupOverdue, ObserveStatus::PermissionDenied));
    // 量化未达阈值不产生；达到产生
    let mut below = obs(DetectKind::ContainerRestartFrequent, ObserveStatus::TargetFault);
    below.value = Some(2.0);
    below.threshold = Some(5.0);
    all.push(below);
    let mut above = obs(DetectKind::ContainerRestartFrequent, ObserveStatus::TargetFault);
    above.value = Some(9.0);
    above.threshold = Some(5.0);
    above.ts_ms = 2000;
    all.push(above);
    let incs = classify_observations(&all);
    assert_eq!(incs.len(), 9, "{incs:?}");
    assert_eq!(incs.iter().filter(|i| i.severity == "critical").count(), 3);
    assert_eq!(incs.iter().filter(|i| i.severity == "unknown").count(), 2);
    assert!(incs.iter().any(|i| i.title.contains("采集失败")));
    assert!(incs.iter().any(|i| i.title.contains("权限不足")));

    // ack 只对 active 生效
    let mut inc = incs[0].clone();
    ack_incident(&mut inc, 5000);
    assert_eq!(inc.state, "acked");
    ack_incident(&mut inc, 6000);
    assert_eq!(inc.history.iter().filter(|h| h.starts_with("acked")).count(), 1);
    // silence + refresh
    silence_incident(&mut inc, 10_000, 7000);
    assert_eq!(inc.state, "silenced");
    assert!(!refresh_silence(&mut inc, 9_999));
    assert!(refresh_silence(&mut inc, 10_000));
    assert_eq!(inc.state, "active");
    assert!(!refresh_silence(&mut inc, 20_000)); // 非 silenced
    let mut inc2 = incs[1].clone();
    inc2.state = "silenced".into();
    inc2.silenced_until_ms = None;
    assert!(!refresh_silence(&mut inc2, i64::MAX));

    // merge：窗内同指纹合并、窗外不合并、resolved 不合并、不同指纹保留
    let base = incs[0].clone();
    let mut dup = base.clone();
    dup.id = "dup".into();
    dup.first_seen_ms = base.last_seen_ms + 100;
    dup.last_seen_ms = dup.first_seen_ms;
    dup.count = 3;
    let mut far = base.clone();
    far.id = "far".into();
    far.first_seen_ms = base.last_seen_ms + 10_000_000;
    far.last_seen_ms = far.first_seen_ms;
    let merged = merge_incidents(vec![base.clone(), dup], 1000);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].count, base.count + 3);
    assert_eq!(merged[0].merged_ids, vec!["dup".to_string()]);
    let merged2 = merge_incidents(vec![base.clone(), far], 1000);
    assert_eq!(merged2.len(), 1); // 同指纹后到者替换（实现口径）
    assert_eq!(merged2[0].id, "far");
    let mut resolved = base.clone();
    resolved.state = "resolved".into();
    let mut dup2 = base.clone();
    dup2.id = "dup2".into();
    let merged3 = merge_incidents(vec![resolved, dup2, incs[1].clone()], 1000);
    assert_eq!(merged3.len(), 2);
    assert!(merge_incidents(vec![], 1000).is_empty());
}

#[test]
fn alert_redact_payload_cert_forecast_dashboard() {
    assert_eq!(redact_text("password=abc123 next"), "password=*** next");
    assert_eq!(redact_text("token:xyz;"), "token:***;");
    assert_eq!(redact_text("password hint"), "password hint"); // 无分隔符不掩
    assert_eq!(redact_text("host 192.168.1.10 down"), "host *.*.*.*down");
    assert_eq!(redact_text("(10.0.0.1)"), "(*.*.*.*");
    assert_eq!(redact_text("version 1.2.3 ok"), "version 1.2.3 ok");
    assert_eq!(redact_text(""), "");
    assert_eq!(redact_text("API_KEY=zzz,other=1"), "API_KEY=***,other=1");

    let mut inc = classify_observations(&[obs(DetectKind::ServerOffline, ObserveStatus::TargetFault)])
        .pop()
        .unwrap();
    inc.detail = "password=abc123 from 10.1.2.3".into();
    for ch in [
        NotifyChannel::Desktop,
        NotifyChannel::Webhook,
        NotifyChannel::Feishu,
        NotifyChannel::Dingtalk,
        NotifyChannel::Wecom,
    ] {
        let p = notification_payload(ch, &inc);
        let s = p.to_string();
        assert!(!s.contains("abc123"), "{ch:?} {s}");
        assert!(!s.contains("10.1.2.3"), "{ch:?} {s}");
    }
    assert_eq!(notification_payload(NotifyChannel::Webhook, &inc)["event"], "lmdesk.alert");
    assert_eq!(notification_payload(NotifyChannel::Feishu, &inc)["msg_type"], "text");

    let day = 86_400_000i64;
    assert_eq!(cert_alert("c", -day, 0, 30, 7).level, "expired");
    assert_eq!(cert_alert("c", 7 * day, 0, 30, 7).level, "critical");
    assert_eq!(cert_alert("c", 30 * day, 0, 30, 7).level, "warn");
    assert_eq!(cert_alert("c", 31 * day, 0, 30, 7).level, "ok");
    assert_eq!(cert_alert("c", 0, 0, 30, 7).days_left, 0);

    // 磁盘预测：样本不足 / 跨度不足 / 稳定 / 耗尽 / 重复时间戳去重
    assert_eq!(disk_forecast(&[], 100).status, "insufficient_history");
    assert_eq!(disk_forecast(&[(0, 1), (day, 2)], 100).status, "insufficient_history");
    let short: Vec<(i64, u64)> = (0..5).map(|i| (i * 3600_000, 100 + i as u64)).collect();
    assert_eq!(disk_forecast(&short, 1000).status, "insufficient_history");
    let flat: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 500)).collect();
    let f = disk_forecast(&flat, 1000);
    assert_eq!(f.status, "stable");
    assert!(f.eta_ms.is_none());
    let shrinking: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 900 - i as u64 * 100)).collect();
    assert_eq!(disk_forecast(&shrinking, 1000).status, "stable");
    let mut growing: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 100 + i as u64 * 100)).collect();
    growing.push((4 * day, 500)); // 重复 ts
    growing.reverse(); // 乱序
    let f = disk_forecast(&growing, 1000);
    assert_eq!(f.status, "exhausting");
    assert!(f.eta_ms.unwrap() > 4 * day);
    assert!((f.growth_bytes_per_day.unwrap() - 100.0).abs() < 1.0);
    // 已满：remaining=0，eta=最后时刻
    let full: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 600 + i as u64 * 100)).collect();
    assert_eq!(disk_forecast(&full, 1000).eta_ms, Some(4 * day));

    // 看板规范化
    assert!(normalize_dashboard(Dashboard { id: "d".into(), name: " ".into(), widgets: vec![] }).is_err());
    let d = normalize_dashboard(Dashboard {
        id: "d".into(),
        name: "看板".into(),
        widgets: vec![
            DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 0 },
            DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 2 },
            DashboardWidget { host_id: " ".into(), metric: "cpu".into(), span: 1 },
            DashboardWidget { host_id: "h2".into(), metric: "".into(), span: 1 },
            DashboardWidget { host_id: "h2".into(), metric: "mem".into(), span: 99 },
        ],
    })
    .unwrap();
    assert_eq!(d.widgets.len(), 2);
    assert_eq!(d.widgets[0].span, 1);
    assert_eq!(d.widgets[1].span, 4);
    let w: DashboardWidget = serde_json::from_str(r#"{"host_id":"h","metric":"cpu"}"#).unwrap();
    assert_eq!(w.span, 1);
}

// ---------- check ----------

fn item(id: &str) -> CheckItem {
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
fn cob(id: &str, status: CollectStatus, value: Option<f64>) -> CheckObservation {
    CheckObservation { item_id: id.into(), sampled_at_ms: 100, value, status, detail: "d|etail".into() }
}

#[test]
fn check_evaluate_all_statuses() {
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
fn check_run_diff_export_history_schedule() {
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
fn diag_queries_versions() {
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
fn diag_rank_sessions_chains_kill_align() {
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
fn diag_space_config_health() {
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

// ---------- space ----------

#[test]
fn space_store_branches() {
    let mut store = SpaceStore::default();
    assert!(store.add_project(Project { id: "p1".into(), name: " ".into(), created_at_ms: 0 }).is_err());
    store.add_project(Project { id: "p1".into(), name: "项目一".into(), created_at_ms: 1 }).unwrap();
    assert!(store.add_project(Project { id: "p1".into(), name: "重".into(), created_at_ms: 0 }).is_err());
    store.add_project(Project { id: "p2".into(), name: "项目二".into(), created_at_ms: 0 }).unwrap();

    let link = |pid: &str, aid: &str, env: &str, role: &str| ProjectRef {
        project_id: pid.into(),
        asset_id: aid.into(),
        env: env.into(),
        role: role.into(),
    };
    assert!(store.link_asset(link("nope", "a1", "生产", "主库")).is_err());
    store.link_asset(link("p1", "a1", "生产", "主库")).unwrap();
    store.link_asset(link("p1", "a1", "生产", "从库")).unwrap(); // 同项目同环境更新角色
    assert_eq!(store.refs.len(), 1);
    assert_eq!(store.refs[0].role, "从库");
    store.link_asset(link("p1", "a1", "测试", "主库")).unwrap();
    store.link_asset(link("p2", "a1", "生产", "主库")).unwrap(); // 多项目引用同一连接
    store.link_asset(link("p1", "gone", "生产", "")).unwrap();
    store.link_asset(link("p1", "a2", "生产", "")).unwrap();

    let assets = vec![
        AssetSummary {
            id: "a1".into(),
            name: "订单库".into(),
            kind: "mysql".into(),
            host: Some("db1".into()),
            port: Some(3306),
            database: Some("app".into()),
        },
        AssetSummary { id: "a2".into(), name: "本地终端".into(), kind: "local_terminal".into(), ..Default::default() },
    ];
    let resolved = store.resolve_refs("p1", &assets);
    assert_eq!(resolved.len(), 4);
    assert!(resolved.iter().any(|r| r.target_label == "mysql://db1:3306/app"));
    assert!(resolved.iter().any(|r| r.target_label.contains("本地终端")));
    assert!(resolved.iter().any(|r| r.asset.is_none() && r.target_label.contains("已删除")));
    assert!(store.resolve_refs("nope", &assets).is_empty());

    store.unlink_asset("p1", "a1", "测试");
    assert_eq!(store.refs.len(), 4);

    // 会话恢复
    assert!(store.restore_plan("p1", &assets).is_none());
    store.save_session(SavedSession {
        project_id: "p1".into(),
        tabs: vec![
            SavedTab { id: "t1".into(), kind: "sql".into(), title: "查询".into(), asset_id: "a1".into(), sql_draft: "select".into(), filter: "".into() },
            SavedTab { id: "t2".into(), kind: "terminal".into(), title: "终端".into(), asset_id: "gone".into(), ..Default::default() },
            SavedTab { id: "t3".into(), kind: "monitor".into(), title: "监控".into(), asset_id: "".into(), ..Default::default() },
        ],
        active_tab_id: "t1".into(),
        terminal_layout: "{}".into(),
        saved_at_ms: 1,
    });
    let plan = store.restore_plan("p1", &assets).unwrap();
    assert!(plan.tabs.iter().all(|t| !t.auto_run));
    assert!(plan.tabs[0].reconnect_available);
    assert!(!plan.tabs[1].reconnect_available);
    assert!(plan.tabs[2].reconnect_available);

    // 关联与跳转（容器关联在数据库关联之前也要补齐）
    let rel = |kind: RelationKind, from: &str, to: &str| Relation {
        kind,
        from_id: from.into(),
        to_id: to.into(),
        note: "".into(),
    };
    store.add_relation(rel(RelationKind::ContainerService, "c1", "host1"));
    store.add_relation(rel(RelationKind::DatabaseHost, "db1", "host1"));
    store.add_relation(rel(RelationKind::DatabaseHost, "db1", "host1")); // 去重
    store.add_relation(rel(RelationKind::ContainerService, "c2", "db1"));
    store.add_relation(rel(RelationKind::BackupTarget, "db1", "nas"));
    store.add_relation(rel(RelationKind::DatabaseHost, "other", "host2"));
    assert_eq!(store.relations.len(), 5);
    let jump = store.jump_from_slow_query("db1", 10_000, 5_000);
    assert_eq!(jump.host_asset_ids, vec!["host1"]);
    assert_eq!(jump.container_ids, vec!["c1", "c2"]);
    assert_eq!((jump.window_from_ms, jump.window_to_ms), (5_000, 15_000));
    let jump2 = store.jump_from_slow_query("none", 100, -50);
    assert!(jump2.host_asset_ids.is_empty() && jump2.window_from_ms == 100);

    // 收藏与搜索
    assert!(store.toggle_favorite("i2"));
    assert!(!store.toggle_favorite("i2"));
    assert!(store.toggle_favorite("i2"));
    let sitem = |id: &str, title: &str, pid: &str, env: &str, kw: &str| SearchItem {
        id: id.into(),
        kind: SearchKind::Connection,
        title: title.into(),
        project_id: pid.into(),
        project_name: "项目一".into(),
        env: env.into(),
        asset_id: "a1".into(),
        keywords: kw.into(),
    };
    let items = vec![
        sitem("i1", "订单库", "p1", "生产", ""),
        sitem("i2", "订单库从库", "p1", "生产", ""),
        sitem("i3", "用户订单表", "p1", "测试", "orders"),
        sitem("i4", "缓存", "p2", "生产", "订单"),
        sitem("i5", "无关", "p1", "开发", ""),
    ];
    let hits = store.search(&items, "订单库", None);
    assert_eq!(hits[0].item.id, "i1"); // 精确命中最高
    assert!(hits.iter().any(|h| h.item.id == "i2" && h.favorite));
    let hits = store.search(&items, "orders", Some("p1"));
    assert_eq!(hits.len(), 1);
    assert_eq!(store.search(&items, "生产", Some("p1")).len(), 2); // env 命中
    assert_eq!(store.search(&items, "  ", None).len(), 5); // 空查询全列
    assert!(store.search(&items, "不存在的词", None).is_empty());
    assert_eq!(store.search(&items, "缓存", Some("p1")).len(), 0); // 项目过滤

    // 删项目只移除关联与会话
    store.delete_project("p1");
    assert_eq!(store.projects.len(), 1);
    assert!(store.refs.iter().all(|r| r.project_id == "p2"));
    assert!(store.restore_plan("p1", &assets).is_none());
    store.delete_project("nope"); // 不存在不报错
}

// ---------- parse / model / aggregate ----------

#[test]
fn parse_branches() {
    assert_eq!(split_addr_port("[::1]:22"), ("::1".into(), Some(22)));
    assert_eq!(split_addr_port("[::1]"), ("[::1]".into(), None));
    assert_eq!(split_addr_port("*:22"), ("*".into(), Some(22)));
    assert_eq!(split_addr_port("127.0.0.1:*"), ("127.0.0.1".into(), None));
    assert_eq!(split_addr_port("127.0.0.1.22"), ("127.0.0.1".into(), Some(22)));
    assert_eq!(split_addr_port("::1"), ("::1".into(), None));
    assert_eq!(split_addr_port("host"), ("host".into(), None));
    assert_eq!(split_addr_port("host:abc"), ("host:abc".into(), None));
    assert_eq!(split_addr_port(" 10.0.0.1:80 "), ("10.0.0.1".into(), Some(80)));

    let ss = "Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n\
        tcp ESTAB 0 0 10.0.0.1:22 10.0.0.2:5000 users:((\"sshd\",pid=123,fd=3))\n\
        udp UNCONN 0 0 *:53 *:*\n\
        tcp LISTEN 0 128 [::]:80\n\
        raw UNCONN 0 0 0.0.0.0:1 0.0.0.0:*\n\
        bogus ESTAB 0 0 1.1.1.1:1 2.2.2.2:2\n\
        short line\n";
    let conns = parse_ss(ss);
    assert_eq!(conns.len(), 4);
    assert_eq!(conns[0].pid, Some(123));
    assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
    assert_eq!(conns[1].remote_port, None);
    assert_eq!(conns[2].remote_addr, None);
    assert_eq!(conns[2].local_port, 80);

    let lsof = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n\
        sshd 123 root 3u IPv4 0x1 0t0 TCP *:22 (LISTEN)\n\
        app 456 u 4u IPv6 0x2 0t0 TCP [::1]:8080->[::1]:9000 (ESTABLISHED)\n\
        named 7 u 5u IPv4 0x3 0t0 UDP *:53\n\
        app 8 u 6u IPv4 0x4 0t0 TCP 1.2.3.4:80\n\
        weird 9 u 7u IPv4 0x5 0t0 SCTP *:9 (LISTEN)\n\
        short\n";
    let conns = parse_lsof_connections(lsof);
    assert_eq!(conns.len(), 4);
    assert_eq!(conns[0].state, "LISTEN");
    assert_eq!(conns[1].protocol, "tcp6");
    assert_eq!(conns[1].remote_port, Some(9000));
    assert_eq!(conns[2].state, "UNCONN");
    assert_eq!(conns[3].state, "");

    let netstat = "Active Internet connections\n\
        tcp 0 0 10.0.0.1:22 10.0.0.2:5000 ESTABLISHED 123/sshd\n\
        tcp6 0 0 :::80 :::* LISTEN -\n\
        TCP 10.0.0.1:443 10.0.0.9:6000 TIME_WAIT 456\n\
        UDP 0.0.0.0:53 *:* 789\n\
        UDP [::]:53 [::]:* 790\n\
        bogus a b c d\n\
        tcp x\n";
    let conns = parse_netstat(netstat);
    assert_eq!(conns.len(), 5, "{conns:?}");
    assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
    assert_eq!(conns[1].pid, None);
    assert_eq!(conns[2].state, "TIME_WAIT");
    assert_eq!(conns[3].state, "UNCONN");
    assert_eq!(conns[3].pid, Some(789));

    let gpus = parse_nvidia_smi(
        "NVIDIA RTX 4090, 55, 8000, 24564, 65, 320.5\n\
         Tesla, [N/A], [N/A], [N/A], [N/A], [N/A]\n\
         short, line\n\
         , 1, 2, 3, 4, 5\n",
    );
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].memory_used_bytes, Some(8000 * 1024 * 1024));
    assert_eq!(gpus[1].usage_percent, None);

    assert!(parse_smartctl_json("/dev/sda", "not json").is_none());
    let nvme = parse_smartctl_json(
        "/dev/nvme0",
        r#"{"model_name":"SSD","serial_number":"S1","smart_status":{"passed":true},
            "nvme_smart_health_information_log":{"percentage_used":12,"available_spare":98,
            "media_errors":0,"temperature":41,"power_on_hours":1000}}"#,
    )
    .unwrap();
    assert_eq!(nvme.device, "/dev/nvme0");
    assert_eq!(nvme.temperature_celsius, Some(41.0));
    assert_eq!(nvme.power_on_hours, Some(1000));
    assert_eq!(nvme.percentage_used, Some(12));
    let ata = parse_smartctl_json(
        "/dev/sdb",
        r#"{"device":{"name":"/dev/sdb"},"temperature":{"current":35},
            "power_on_time":{"hours":5000},
            "ata_smart_attributes":{"table":[
              {"id":5,"raw":{"value":2}},{"id":187,"raw":{"value":1}},
              {"id":197,"raw":{"value":3}},{"id":198,"raw":{"value":4}},
              {"id":9,"raw":{"value":99}}]}}"#,
    )
    .unwrap();
    assert_eq!(
        (ata.reallocated_sectors, ata.reported_uncorrectable, ata.pending_sectors, ata.offline_uncorrectable),
        (Some(2), Some(1), Some(3), Some(4))
    );
    assert_eq!(parse_smartctl_scan("bad").len(), 0);
    assert_eq!(parse_smartctl_scan("{}").len(), 0);
    let devs = parse_smartctl_scan(
        r#"{"devices":[{"name":"/dev/sda","type":"sat"},{"name":"/dev/nvme0"},{"type":"x"}]}"#,
    );
    assert_eq!(devs, vec![("/dev/sda".into(), Some("sat".into())), ("/dev/nvme0".into(), None)]);

    let holders = parse_lsof_holders(
        "p123\ncsshd\nu0\nf3\na r\nf4\naw\nn/path\np0\ncghost\np456\ncapp\n",
    );
    assert_eq!(holders.len(), 2);
    assert_eq!(holders[0].fd.as_deref(), Some("3")); // 保留首个 fd
    assert_eq!(holders[0].access.as_deref(), Some(" r"));
    assert_eq!(holders[0].user.as_deref(), Some("0"));
    assert!(parse_lsof_holders("").is_empty());
    assert!(parse_lsof_holders("cnope\nu1\n").is_empty()); // 无 p 开头

    let f = parse_fuser("/data/file: 1234 5678c 1234 0 abc\nno colon here\n/other: 99f\n");
    assert_eq!(f.iter().map(|h| h.pid).collect::<Vec<_>>(), vec![1234, 5678, 99]);
}

#[test]
fn model_aggregate_branches() {
    assert_eq!(percent(0, 0), 0.0);
    assert_eq!(percent(50, 100), 50.0);
    assert_eq!(percent(200, 100), 100.0);
    assert_eq!(heat_level(95.0, 70.0, 90.0), "critical");
    assert_eq!(heat_level(70.0, 70.0, 90.0), "high");
    assert_eq!(heat_level(10.0, 70.0, 90.0), "normal");
    for (s, want) in [
        ("memory", ProcessSort::Memory),
        (" MEM ", ProcessSort::Memory),
        ("disk_read", ProcessSort::DiskRead),
        ("read", ProcessSort::DiskRead),
        ("disk_write", ProcessSort::DiskWrite),
        ("write", ProcessSort::DiskWrite),
        ("name", ProcessSort::Name),
        ("pid", ProcessSort::Pid),
        ("cpu", ProcessSort::Cpu),
        ("bogus", ProcessSort::Cpu),
    ] {
        assert_eq!(ProcessSort::parse(s), want, "{s}");
    }
    assert!(Support::default().supported);
    assert!(now_ms() > 0);
    // serde 往返 + skip_serializing_if
    let s = serde_json::to_string(&Support::yes()).unwrap();
    assert!(!s.contains("reason"));
    let back: Support = serde_json::from_str(&s).unwrap();
    assert!(back.supported);

    let entry = |id: &str, online: bool, cpu: Option<f64>, mem: Option<f64>| OverviewEntry {
        source_id: id.into(),
        name: id.into(),
        kind: "ssh".into(),
        online,
        cpu_percent: cpu,
        memory_percent: mem,
        net_rx_bytes_per_sec: Some(10.0),
        net_tx_bytes_per_sec: Some(5.0),
        ..Default::default()
    };
    let sum = summarize(&[]);
    assert_eq!(sum.total, 0);
    assert!(sum.avg_cpu_percent.is_none() && sum.max_cpu_source_id.is_none());
    let sum = summarize(&[
        entry("a", true, Some(80.0), Some(60.0)),
        entry("b", true, Some(40.0), None),
        entry("c", false, Some(100.0), Some(100.0)),
        entry("d", true, None, None),
    ]);
    assert_eq!((sum.total, sum.online, sum.offline), (4, 3, 1));
    assert_eq!(sum.avg_cpu_percent, Some(60.0));
    assert_eq!(sum.max_cpu_source_id.as_deref(), Some("a"));
    assert_eq!(sum.max_memory_percent, Some(60.0));
    assert_eq!(sum.total_net_rx_bytes_per_sec, 30.0);
    let ov = overview(vec![entry("a", true, Some(1.0), Some(2.0))]);
    assert_eq!(ov.entries.len(), 1);
    assert!(ov.sampled_at_ms > 0);

    let mut sample = LocalSample::default();
    sample.cpu_usage_percent = 33.4;
    sample.memory.used_percent = 55.6;
    sample.memory.used_bytes = 2 * 1073741824;
    sample.memory.total_bytes = 4 * 1073741824;
    sample.cpu_cores = vec![CpuCore::default(), CpuCore::default()];
    sample.net_rx_bytes_per_sec = 2048.0;
    sample.sampled_at_ms = 42;
    let tray = tray_metrics(&sample);
    assert!(tray.text.contains("CPU 33%"));
    assert!(tray.tooltip.contains("2 核"));
    assert_eq!(tray.sampled_at_ms, 42);
}

#[test]
fn disk_knowledge_all_rules() {
    let cases: &[(&str, &str)] = &[
        ("C:\\pagefile.sys", "forbidden"),
        ("C:\\hiberfil.sys", "forbidden"),
        ("/System Volume Information/x", "forbidden"),
        ("/.Spotlight-V100/x", "forbidden"),
        ("C:\\Windows\\WinSxS\\x", "forbidden"),
        ("C:\\Windows\\System32\\x.dll", "forbidden"),
        ("/usr/bin/ls", "forbidden"),
        ("/etc/hosts", "forbidden"),
        ("/var/lib/docker/volumes/v/_data", "forbidden"),
        ("/var/lib/containerd/x", "forbidden"),
        ("/var/lib/postgresql/data", "forbidden"),
        ("/data/db/collection-1.wt", "forbidden"),
        ("/home/u/docker.raw", "caution"),
        ("/home/u/.docker/config.json", "caution"),
        ("/srv/docker/compose.yml", "caution"),
        ("/vm/win.vhdx", "caution"),
        ("/backup.backupdb/x", "caution"),
        ("C:\\Windows.old", "caution"),
        ("/home/u/db.sql", "caution"),
        ("/home/u/backups/x.bin", "caution"),
        ("/home/u/.config/google-chrome/Default/Cache/x", "safe"),
        ("/home/u/.config/google-chrome/Default/Bookmarks", "caution"),
        ("/home/u/.mozilla/firefox/p/Cache2/x", "safe"),
        ("/Users/u/Library/Safari/History.db", "caution"), // 浏览器优先于 .db
        ("/home/u/proj/node_modules/x", "safe"),
        ("/Users/u/Library/Developer/Xcode/DerivedData/x", "safe"),
        ("/home/u/.gradle/caches/x", "safe"),
        ("/home/u/proj/target/debug/app", "safe"),
        ("/home/u/proj/target", "safe"),
        ("/home/u/.cargo/registry/cache/x", "safe"),
        ("/home/u/.npm/_cacache/x", "safe"),
        ("/home/u/.cache/pip/x", "safe"),
        ("/home/u/proj/__pycache__/x.pyc", "safe"),
        ("/Users/u/Library/Developer/CoreSimulator/Devices/x", "caution"),
        ("/home/u/proj/Pods/x", "caution"),
        ("/home/u/proj/.venv/x", "caution"),
        ("/home/u/proj/dist/x.js", "caution"),
        ("/home/u/proj/.git/objects/x", "caution"),
        ("C:\\Windows\\SoftwareDistribution\\Download\\x", "safe"),
        ("/var/cache/apt/archives/x.deb", "safe"),
        ("/Users/u/Library/Caches/x", "safe"),
        ("/home/u/.cache/fontconfig/x", "safe"),
        ("/var/log/syslog", "safe"),
        ("/home/u/app.log.1", "safe"),
        ("/home/u/logs/x.txt", "safe"),
        ("/home/u/crashpad/x", "safe"),
        ("/home/u/core.1234", "safe"),
        ("/home/u/.Trash/x", "safe"),
        ("/home/u/.local/share/Trash/files/x", "safe"),
        ("/tmp/x.bin", "safe"),
        ("/home/u/Downloads/x.crdownload", "safe"),
        ("/home/u/setup.exe", "caution"),
        ("/home/u/archive.tar.gz", "caution"),
        ("/home/u/Downloads/readme.txt", "caution"),
        ("/home/u/movie.mkv", "caution"),
        ("/home/u/photo.heic", "caution"),
        ("/home/u/app.sqlite", "caution"),
        ("/Users/u/Library/Application Support/App/x", "caution"),
        ("/home/u/Documents/report.docx", "caution"),
        ("/home/u/Desktop/x.txt", "caution"),
        ("/home/u/app/cache/x.bin", "safe"),
        ("/home/u/whatever.xyz", "unknown"),
        ("", "unknown"),
    ];
    for (path, level) in cases {
        let k = identify(path);
        assert_eq!(k.level, *level, "{path} -> {} {}", k.category, k.title);
        assert!(!k.what.is_empty() && !k.advice.is_empty());
    }
    // 浏览器来源名
    assert_eq!(identify("/x/microsoft/edge/Default/Cache/y").source, "Edge");
    assert_eq!(identify("/x/firefox/p/y").source, "Firefox");
    assert_eq!(identify("/x/safari/y").source, "Safari");
}

// ---------- feed_learn / feed_tune ----------

#[test]
fn feed_learn_branches() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    // 无表时 series 返回空、record 静默失败不 panic（表不存在 insert 失败被吞）
    assert!(series(&conn, "k", 0).is_empty());
    record(&conn, "k", 1.0, 1000);
    ensure_series_table(&conn);
    record(&conn, "k", f64::NAN, 1000);
    record(&conn, "k", f64::INFINITY, 1000);
    assert!(series(&conn, "k", 0).is_empty());
    record(&conn, "k", 10.0, 1_000_000);
    record(&conn, "k", 11.0, 1_000_000 + 60_000); // 10 分钟内节流
    assert_eq!(series(&conn, "k", 0).len(), 1);
    record(&conn, "k", 12.0, 1_000_000 + 11 * 60_000);
    assert_eq!(series(&conn, "k", 0).len(), 2);
    assert_eq!(series(&conn, "k", 1_000_001).len(), 1);
    // 过期清理：91 天后记录清掉旧点
    record(&conn, "k", 13.0, 1_000_000 + 91 * 86400_000);
    assert_eq!(series(&conn, "k", 0).len(), 1);

    // forecast 边界
    assert!(forecast(&[(0, 1.0); 4], 100.0).is_none());
    let short: Vec<(i64, f64)> = (0..6).map(|i| (i * 60_000, i as f64)).collect();
    assert!(forecast(&short, 100.0).is_none()); // 跨度 <1h
    let flat: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 50.0)).collect();
    let f = forecast(&flat, 100.0).unwrap();
    assert!(f.days_to.is_none() && f.slope_per_day.abs() < 1e-9);
    let down: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 100.0 - i as f64 * 5.0)).collect();
    let f = forecast(&down, 10.0).unwrap();
    assert!(f.slope_per_day < 0.0 && f.days_to.is_some());
    let up: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 10.0 + i as f64)).collect();
    assert!(forecast(&up, 5.0).unwrap().days_to.is_none()); // 已越过
    assert!(forecast(&up, 1e9).unwrap().days_to.is_none()); // 太远

    assert!(eta_text(0.5, 1_700_000_000_000).contains("小时后"));
    assert!(eta_text(10.0, 1_700_000_000_000).contains("天后"));
    assert!(eta_text(200.0, 1_700_000_000_000).contains("个月后"));
    // ymd 年初/年末/闰年
    assert!(eta_text(1.0, 0).contains("1970-01-02")); // UTC+8
    assert!(eta_text(0.0, 1_709_164_800_000).contains("2024-02-29"));

    assert!(pearson(&[1.0; 7], &[1.0; 7]).is_none());
    assert!(pearson(&[1.0; 10], &(0..10).map(|i| i as f64).collect::<Vec<_>>()).is_none());
    let a: Vec<f64> = (0..10).map(|i| i as f64).collect();
    let b: Vec<f64> = (0..12).map(|i| (11 - i) as f64).collect();
    assert!(pearson(&a, &b).unwrap() < -0.99);

    let fp = sql_fingerprint("SELECT * FROM app.orders o JOIN users u ON o.uid=u.id WHERE o.id=123 AND o.name='a\\'b' AND x=\"y\"");
    assert_eq!(fp.verb, "select");
    assert_eq!(fp.tables, vec!["orders", "users"]);
    assert_eq!(fp.hash.len(), 16);
    let fp2 = sql_fingerprint("UPDATE t SET a=1.5 WHERE id IN (1,2,3)");
    assert_eq!(fp2.verb, "update");
    assert_eq!(fp2.tables, vec!["t"]);
    let fp3 = sql_fingerprint("");
    assert_eq!(fp3.verb, "");
    assert!(fp3.tables.is_empty());
    // 表名上限 4 + 去重
    let fp4 = sql_fingerprint("select * from a join b on 1 join c on 1 join d on 1 join e on 1 join a on 1");
    assert_eq!(fp4.tables.len(), 4);
    // 相同结构不同字面量指纹一致
    assert_eq!(
        sql_fingerprint("select * from t where id=1").hash,
        sql_fingerprint("SELECT  *  FROM t WHERE id=999").hash
    );
    assert_eq!(confidence_text(0.856), "置信度 86%");
}

#[test]
fn feed_learn_prediction_branches() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let now = 1_700_000_000_000i64;
    assert!(calibration(&conn, "m").is_none());
    assert_eq!(accuracy_text(&conn, "m"), "");
    assert_eq!(overall_accuracy_text(&conn), "");
    // tune 无校准不改
    let mut f = Forecast { slope_per_day: 2.0, confidence: 0.8, days_to: Some(10.0), ..Default::default() };
    tune_forecast(&conn, "m", &mut f);
    assert_eq!(f.slope_per_day, 2.0);
    // 提前命中立即验证（正斜率）
    record_prediction(&conn, "p1", "m", 80.0, 1.0, 90.0, 20.0, 0.8, now);
    record_prediction(&conn, "p1", "m", 0.0, 9.0, 90.0, 20.0, 0.8, now); // 同 id 不覆盖
    let mut actuals = std::collections::HashMap::new();
    assert_eq!(verify_due(&conn, &actuals, now + 100 * 86400_000), 0); // 无实际值
    actuals.insert("m".to_string(), 95.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 1); // 提前命中
    assert!(calibration(&conn, "m").is_some());
    // 负斜率提前命中
    record_prediction(&conn, "p2", "m2", 50.0, -2.0, 10.0, 20.0, 0.8, now);
    actuals.insert("m2".to_string(), 5.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 1);
    // 未到期未命中不验证；到期验证
    record_prediction(&conn, "p3", "m3", 0.0, 1.0, 100.0, 3.0, 0.8, now);
    actuals.insert("m3".to_string(), 1.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 0);
    assert_eq!(verify_due(&conn, &actuals, now + 4 * 86400_000), 1);
    assert!(overall_accuracy_text(&conn).contains("已回头验证 3 次"));
    // tune：有校准 + 无 days_to / 零斜率
    let mut f2 = Forecast { slope_per_day: 0.0, confidence: 0.9, days_to: None, ..Default::default() };
    tune_forecast(&conn, "m", &mut f2);
    assert!(f2.confidence < 0.9);
    assert_eq!(f2.slope_per_day, 0.0);
}

#[test]
fn feed_tune_branches() {
    use lm_monitor::feed::{FeedInput, FeedItem};
    let mk = |id: &str, kind: &str| FeedItem {
        id: id.into(),
        kind: kind.into(),
        asset_id: "a1".into(),
        ..Default::default()
    };
    let mut items = vec![
        mk("offline:a1", "offline"),
        mk("latency:a1", "latency"),
        mk("disk:/", "disk"),
        mk("predict:disk-full:/", "predict"),
        mk("predict:latency:a1", "predict"),
        mk("predict:memory-top", "predict"),
        mk("predict:conn-full", "predict"),
        mk("task-failed:t9", "backup"),
        mk("task-failed:t8", "task"),
        mk("task-unknown:t7", "task"),
        mk("slow-query:week", "slow"),
        mk("query-fail:a1", "db"),
        mk("growth:queries", "growth"),
        mk("redis-bigkey:a1:1", "redis"),
        mk("docker-restart:a1:1", "docker"),
        mk("cert:a1", "cert"),
        mk("habit:a1", "habit"),
        mk("memory:local", "memory"),
        mk("cpu:anomaly", "cpu"),
        mk("corr:x", "insight"),
        mk("audit-fail:a1", "audit"),
        mk("weird", "whatever"),
    ];
    assign_quick(&mut items);
    let q = |id: &str| items.iter().find(|i| i.id == id).unwrap().quick.clone();
    assert_eq!(q("offline:a1").kind, "recheck");
    assert_eq!(q("disk:/").kind, "disk-scan");
    assert_eq!(q("predict:disk-full:/").kind, "disk-scan");
    assert_eq!(q("predict:latency:a1").kind, "recheck");
    assert_eq!(q("predict:memory-top").kind, "open");
    assert_eq!(q("predict:conn-full").kind, "open");
    assert!(q("task-failed:t9").danger);
    assert_eq!(q("task-failed:t9").payload, "t9");
    assert!(!q("task-unknown:t7").danger);
    assert_eq!(q("slow-query:week").payload, "a1");
    assert_eq!(q("memory:local").payload, "");
    assert_eq!(q("weird").kind, "open");

    // FeedQuiet serde 默认
    let quiet: FeedQuiet = serde_json::from_str("{}").unwrap();
    assert!(!quiet.enabled && quiet.start_min == 23 * 60 && quiet.end_min == 7 * 60 && quiet.learn);
    assert!(!FeedQuiet::default().enabled);

    // quiet_state：禁用 / 设置窗口跨午夜 / 同起止 / 白天窗口 / 学习
    let beijing = |h: i64, m: i64| -> i64 {
        // 某日 UTC 00:00 + (h-8) 小时 = 北京时间 h:m
        1_700_006_400_000 + (h - 8) * 3600_000 + m * 60_000
    };
    let cfg = FeedQuiet { enabled: true, start_min: 23 * 60, end_min: 7 * 60, learn: false };
    assert!(quiet_state(&cfg, &[], beijing(3, 0)).active);
    assert!(quiet_state(&cfg, &[], beijing(23, 30)).active);
    assert!(!quiet_state(&cfg, &[], beijing(12, 0)).active);
    assert!(!quiet_state(&FeedQuiet::default(), &[], beijing(3, 0)).active);
    let same = FeedQuiet { enabled: true, start_min: 600, end_min: 600, learn: false };
    assert!(!quiet_state(&same, &[], beijing(10, 0)).active);
    let day = FeedQuiet { enabled: true, start_min: 12 * 60, end_min: 14 * 60, learn: false };
    assert!(quiet_state(&day, &[], beijing(13, 0)).active);
    assert!(!quiet_state(&day, &[], beijing(14, 0)).active);

    // learn_quiet_window：样本不足 / 全天活跃 / 学到夜间
    assert!(learn_quiet_window(&[0; 49]).is_none());
    let base = 1_700_006_400i64; // UTC 00:00 = 北京 08:00
    let all_day: Vec<i64> = (0..240).map(|i| base + (i % 24) * 3600).collect();
    assert!(learn_quiet_window(&all_day).is_none());
    // 活动集中在北京 9-23 点，0-8 点安静
    let mut activity = Vec::new();
    for d in 0..10 {
        for h in 9..24 {
            activity.push(base + d * 86400 + (h - 8) * 3600);
        }
    }
    let learned = learn_quiet_window(&activity).unwrap();
    assert_eq!(learned.0, 0); // 0 点起
    let cfg_learn = FeedQuiet { enabled: true, start_min: 0, end_min: 0, learn: true };
    let st = quiet_state(&cfg_learn, &activity, beijing(3, 0));
    assert!(st.active && st.learned);
    assert!(st.text.contains("作息"));
    // 学习样本不足回退设置窗口
    let st = quiet_state(&cfg, &[1, 2, 3], beijing(3, 0));
    assert!(st.active && !st.learned);

    // apply_quiet 非安静期不暂缓
    let mut items2 = vec![FeedItem { level: "info".into(), ..Default::default() }];
    let input = FeedInput { now_ms: beijing(12, 0), quiet: cfg.clone(), ..Default::default() };
    let (state, held) = apply_quiet(&mut items2, &input, beijing(12, 0));
    assert!(!state.active && held == 0 && items2.len() == 1);
}
