//! lm-core 纯逻辑补充测试：models/safety/schedule_logic/task_center/
//! error_i18n/guard 脱敏与 changeset 的分支覆盖。

use std::collections::{BTreeMap, HashMap};

use lm_core::guard::*;
use lm_core::safety::*;
use lm_core::schedule_logic::*;
use lm_core::task_center::*;
use lm_core::*;
use serde_json::json;

#[test]
fn models_aliases_and_serde_defaults() {
    for kind in AssetKind::ALL {
        assert_eq!(AssetKind::from_str(kind.as_str()), Some(kind));
        assert_eq!(kind.to_string(), kind.as_str());
        let v = serde_json::to_value(kind).unwrap();
        assert_eq!(v, json!(kind.as_str()));
    }
    for (alias, want) in [
        (" MariaDB ", AssetKind::Mysql),
        ("PostgreSQL", AssetKind::Postgres),
        ("pgsql", AssetKind::Postgres),
        ("sqlite3", AssetKind::Sqlite),
        ("SQLServer", AssetKind::SqlServer),
        ("mssql", AssetKind::SqlServer),
        ("mongodb", AssetKind::Mongo),
        ("sftp", AssetKind::Ftp),
        ("local-terminal", AssetKind::LocalTerminal),
        ("本地终端", AssetKind::LocalTerminal),
        ("elastic", AssetKind::Elasticsearch),
        ("es", AssetKind::Elasticsearch),
    ] {
        assert_eq!(AssetKind::from_str(alias), Some(want), "{alias}");
    }
    assert_eq!(AssetKind::from_str("oracle"), None);
    assert_eq!(AssetKind::Mysql.default_port(), Some(3306));
    assert_eq!(AssetKind::Sqlite.default_port(), None);
    assert_eq!(AssetKind::Serial.default_port(), None);
    let tag: Tag = serde_json::from_str(r#"{"name":"生产"}"#).unwrap();
    assert_eq!(tag.color, Tag::DEFAULT_COLOR);
    assert_eq!(Tag::new("x").name, "x");
    let asset: Asset = serde_json::from_str(r#"{"name":"a","kind":"redis"}"#).unwrap();
    assert!(!asset.favorite && asset.tags.is_empty() && asset.extra.is_null());
    let tunnel = TunnelConfig::default();
    assert_eq!(tunnel.kind, "local");
    assert_eq!(tunnel.bind_host, "127.0.0.1");
    let hist = QueryHistory::default();
    assert!(hist.id.is_empty() && !hist.success);
}

#[test]
fn safety_env_grant_evaluate() {
    for (s, want) in [
        ("本地", EnvKind::Local), ("dev", EnvKind::Dev), ("QA", EnvKind::Test),
        ("预发", EnvKind::Staging), ("pre-prod", EnvKind::Staging),
        ("生产", EnvKind::Production), ("live", EnvKind::Production),
        ("whatever", EnvKind::Unknown), ("", EnvKind::Unknown),
    ] {
        assert_eq!(EnvKind::parse(s), want, "{s}");
        assert!(!want.label().is_empty());
    }
    assert!(EnvKind::Production.is_production());
    assert!(EnvKind::Unknown.needs_protection());
    assert!(!EnvKind::Dev.needs_protection());
    assert_eq!(env_of_extra(&json!({"config": {"env": "prod"}})), EnvKind::Production);
    assert_eq!(env_of_extra(&json!({})), EnvKind::Unknown);
    assert_eq!(env_of_extra(&json!({"config": {"env": 3}})), EnvKind::Unknown);

    let policy = ProtectionPolicy::default();
    assert_eq!(policy.grant_max_minutes, 30);
    let p2: ProtectionPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(p2.production_mode, ProtectionMode::DefaultReadonly);
    assert!(WriteGrant::new("a", 0, 0, &policy, "").is_err());
    assert!(WriteGrant::new("a", 0, 31, &policy, "").is_err());
    let no_grant = ProtectionPolicy { grant_max_minutes: 0, ..policy.clone() };
    assert!(WriteGrant::new("a", 0, 5, &no_grant, "").is_err());
    let grant = WriteGrant::new("001", 1000, 10, &policy, "维护").unwrap();
    assert_eq!(grant.expires_at, 1600);
    assert!(grant.active_for("1", 1599));
    assert!(!grant.active_for("1", 1600));
    assert!(!grant.active_for("2", 1000));
    assert!(grant.expired(1600));
    assert_eq!(normalize_id(" 000 "), "0");
    assert_eq!(normalize_id(" abc "), "abc");
    assert_eq!(normalize_id(""), "");
    assert!(validate_grant_minutes(-1, &policy).is_err());
    assert!(validate_grant_minutes(0, &policy).is_err());
    assert!(validate_grant_minutes(31, &policy).is_err());
    assert_eq!(validate_grant_minutes(30, &policy).unwrap(), 30);
    let kept = prune_expired_grants(vec![grant.clone()], 2000);
    assert!(kept.is_empty());

    // evaluate_write 全决策
    let confirm = ProtectionPolicy { production_mode: ProtectionMode::ConfirmWrite, ..policy.clone() };
    let off = ProtectionPolicy { production_mode: ProtectionMode::Off, ..policy.clone() };
    assert_eq!(evaluate_write(EnvKind::Dev, true, &policy, None, "1", 0), WriteDecision::BlockedReadonly);
    assert_eq!(evaluate_write(EnvKind::Unknown, false, &policy, Some(&grant), "1", 1000), WriteDecision::AllowedByGrant);
    assert_eq!(evaluate_write(EnvKind::Unknown, false, &policy, None, "1", 0), WriteDecision::NeedsConfirm);
    assert_eq!(evaluate_write(EnvKind::Dev, false, &policy, None, "1", 0), WriteDecision::Allowed);
    assert_eq!(evaluate_write(EnvKind::Production, false, &off, None, "1", 0), WriteDecision::Allowed);
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "1", 1000), WriteDecision::AllowedByGrant);
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "1", 9999), WriteDecision::BlockedGrantExpired);
    assert_eq!(evaluate_write(EnvKind::Production, false, &confirm, Some(&grant), "1", 9999), WriteDecision::NeedsConfirm);
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "2", 9999), WriteDecision::BlockedReadonly);
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, None, "1", 0), WriteDecision::BlockedReadonly);
    assert_eq!(evaluate_write(EnvKind::Production, false, &confirm, None, "1", 0), WriteDecision::NeedsConfirm);

    assert_eq!(target_label(EnvKind::Production, "订单库", Some("db1"), Some("app")), "[生产] 订单库 · db1 / app");
    assert_eq!(target_label(EnvKind::Dev, "x", Some(" "), None), "[开发] x");
    assert_eq!(target_label(EnvKind::Dev, "x", None, Some("")), "[开发] x");
}

#[test]
fn safety_preview_risk_privacy_recovery() {
    let policy = ProtectionPolicy::default();
    let mut preview = ChangePreview {
        asset_id: "a1".into(),
        asset_name: "订单库".into(),
        env: EnvKind::Production,
        table: "orders".into(),
        changes: vec![FieldChange { field: "status".into(), before: Some("a".into()), after: None }],
        estimated_rows: Some(2000),
        created_at: 1,
        ..Default::default()
    };
    assert_eq!(preview.estimated_rows_label(), "预计影响 2000 行");
    assert!(preview.needs_reconfirm(&policy));
    let fp = preview.fingerprint();
    assert_eq!(fp.len(), 16);
    assert!(!preview.is_stale_against(&preview.clone()));
    let mut changed = preview.clone();
    changed.filter = "id>1".into();
    assert!(preview.is_stale_against(&changed));
    preview.estimated_rows = None;
    preview.delete_count = 3;
    assert_eq!(preview.estimated_rows_label(), "预计影响行数未知");
    assert!(preview.needs_reconfirm(&policy));
    preview.delete_count = 0;
    assert!(!preview.needs_reconfirm(&policy));
    let no_threshold = ProtectionPolicy { confirm_row_threshold: 0, ..policy };
    preview.estimated_rows = Some(99999);
    assert!(!preview.needs_reconfirm(&no_threshold));

    for action in [
        RiskAction::SqlWrite, RiskAction::TableEdit, RiskAction::Sync,
        RiskAction::RedisOverwrite, RiskAction::FileReplace, RiskAction::ContainerDelete,
        RiskAction::AiTool, RiskAction::DropObject, RiskAction::Truncate, RiskAction::DeleteRows,
    ] {
        assert!(!action.label().is_empty());
        let spec = confirm_spec(action, EnvKind::Production, "目标");
        assert!(!spec.default_checked && spec.cancel_means_no_write);
        assert_eq!(spec.require_typed_confirm, action.destructive());
    }
    assert!(!confirm_spec(RiskAction::Truncate, EnvKind::Dev, "t").require_typed_confirm);
    assert!(confirm_spec(RiskAction::Truncate, EnvKind::Unknown, "t").require_typed_confirm);

    let privacy = PrivacyPolicy::default();
    assert!(!privacy.masks(DataExit::Screen)); // 屏幕默认关：看自己的数据不脱敏
    for exit in [DataExit::Copy, DataExit::Export, DataExit::Ai] {
        assert!(privacy.masks(exit));
    }
    assert!(!is_sensitive_field("bank_balance")); // 余额不误伤
    assert!(!is_sensitive_field("hotel_name")); // 子串 tel 不误伤
    assert!(is_sensitive_field("bank_card"));
    let open: PrivacyPolicy = serde_json::from_str(r#"{"screen":false}"#).unwrap();
    assert!(!open.masks(DataExit::Screen) && open.masks(DataExit::Ai));
    assert!(is_sensitive_field("user_phone"));
    assert!(is_sensitive_field("身份证号"));
    assert!(!is_sensitive_field("nickname"));
    assert_eq!(mask_value("phone", "13800138000"), "138****8000");
    assert_eq!(mask_value("email", "alice@example.com"), "a***@example.com");
    assert_eq!(mask_value("card", "6222021234567890"), "6222********7890");
    assert_eq!(mask_value("x", "1234567"), "12***67");
    assert_eq!(mask_value("x", "ab"), "**");
    assert_eq!(mask_value("x", "abc"), "a*c");
    assert_eq!(mask_value("x", "  "), "  ");
    assert_eq!(mask_value("x", "a@b"), "a*b"); // 非邮箱形态
    assert_eq!(mask_for_exit("phone", "13800138000", DataExit::Screen, &privacy), "13800138000");
    assert_eq!(mask_for_exit("phone", "13800138000", DataExit::Copy, &privacy), "138****8000");
    assert_eq!(mask_for_exit("note", "13800138000", DataExit::Copy, &privacy), "138****8000");
    assert_eq!(mask_for_exit("note", "hello", DataExit::Screen, &privacy), "hello");
    assert_eq!(mask_for_exit("phone", "13800138000", DataExit::Screen, &open), "13800138000");
    assert!(is_masked_value("13800138000", "138****8000"));
    assert!(!is_masked_value("13800138000", "13800138000"));
    assert!(guard_save_masked("phone", "13800138000", "138****8000").is_err());
    assert!(guard_save_masked("phone", "13800138000", "13900139000").is_ok());

    for support in [RecoverySupport::TransactionRollback, RecoverySupport::SnapshotRestore, RecoverySupport::Unsupported] {
        assert!(!support.pre_execution_note().is_empty());
    }
    let snap = RowSnapshot {
        primary_key: BTreeMap::from([("id".into(), "1".into())]),
        values: BTreeMap::from([
            ("name".into(), Some("旧".into())),
            ("note".into(), None),
        ]),
    };
    let after = BTreeMap::from([("name".into(), Some("新".into())), ("note".into(), Some("x".into()))]);
    // 当前=变更后，无冲突
    let plan = recovery_plan(RecoverySupport::SnapshotRestore, vec![snap.clone()], &after, &after);
    assert!(plan.can_restore());
    // 当前既非新也非旧 -> 冲突
    let current = BTreeMap::from([("name".into(), Some("他人改".into())), ("note".into(), None)]);
    let plan = recovery_plan(RecoverySupport::SnapshotRestore, vec![snap.clone()], &after, &current);
    assert_eq!(plan.conflicts, vec!["name"]);
    assert!(!plan.can_restore());
    // 非快照支持不算冲突但 Unsupported 不可恢复
    let plan = recovery_plan(RecoverySupport::Unsupported, vec![snap], &after, &current);
    assert!(plan.conflicts.is_empty() && !plan.can_restore());
    let plan = recovery_plan(RecoverySupport::TransactionRollback, vec![], &after, &current);
    assert!(plan.can_restore());
}

#[test]
fn schedule_logic_cron_branches() {
    for alias in ["@yearly", "@annually", "@monthly", "@weekly", "@daily", "@midnight", "@hourly", "@minutely"] {
        assert!(parse_cron(alias).is_ok(), "{alias}");
    }
    assert!(parse_cron("").is_err());
    assert!(parse_cron("* * * * * * *").is_err());
    assert!(parse_cron("1,,2 * * * *").is_err());
    assert!(parse_cron("*/x * * * *").is_err());
    assert!(parse_cron("5-2 * * * *").is_err());
    assert!(parse_cron("0 0 0 * *").is_err());
    assert!(parse_cron("0 0 * FOO *").is_err());
    assert!(parse_cron("0 0 ? * MON").is_ok());
    assert!(parse_cron("2/5 * * * *").is_ok());
    let cron = parse_cron("30 5 4 1 JAN *").unwrap();
    assert!(cron.has_seconds);
    // n=0 / 无解
    assert!(cron_next_runs_naive("* * * * *", 0, 0).unwrap().is_empty());
    assert!(cron_next_runs_naive("bad", 0, 1).is_err());
    // 秒级严格晚于
    let runs = cron_next_runs_naive("*/20 * * * * *", 1_700_000_000, 3).unwrap();
    assert_eq!(runs.len(), 3);
    assert!(runs.windows(2).all(|w| w[1] - w[0] == 20));
    // dom 受限 dow 不受限
    let runs = cron_next_runs_naive("0 0 15 * *", 1_700_000_000, 1).unwrap();
    assert_eq!(runs.len(), 1);
}

#[test]
fn schedule_logic_expr_template_extract() {
    let mut vars = serde_json::Map::new();
    vars.insert("a".into(), json!(10));
    vars.insert("b".into(), json!("5"));
    vars.insert("name".into(), json!("Hello"));
    vars.insert("obj".into(), json!({"x": [1, 2, 3]}));
    vars.insert("flag".into(), json!(true));
    assert_eq!(eval_expr("a + b * 2", &vars).unwrap(), json!(20.0));
    assert_eq!(eval_expr("(a - 4) / 3", &vars).unwrap(), json!(2.0));
    assert_eq!(eval_expr("a % 3", &vars).unwrap(), json!(1.0));
    assert_eq!(eval_expr("-a", &vars).unwrap(), json!(-10.0));
    assert_eq!(eval_expr("!flag", &vars).unwrap(), json!(false));
    assert_eq!(eval_expr("flag && a > 5 || false", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("name == 'Hello'", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("name != 'x'", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("name < 'Z'", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("a >= 10", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("a <= 9", &vars).unwrap(), json!(false));
    assert_eq!(eval_expr("'pre' + name", &vars).unwrap(), json!("preHello"));
    assert_eq!(eval_expr("obj.x.1", &vars).unwrap(), json!(2));
    assert_eq!(eval_expr("null", &vars).unwrap(), json!(null));
    assert_eq!(eval_expr(".5 + .5", &vars).unwrap(), json!(1.0));
    assert!(eval_expr("a / 0", &vars).is_err());
    assert!(eval_expr("a % 0", &vars).is_err());
    assert!(eval_expr("missing", &vars).is_err());
    assert!(eval_expr("a +", &vars).is_err());
    assert!(eval_expr("(a", &vars).is_err());
    assert!(eval_expr("a b", &vars).is_err());
    assert!(eval_expr("'unclosed", &vars).is_err());
    assert!(eval_expr("a $ b", &vars).is_err());
    assert!(eval_expr("name - 1", &vars).is_err());
    assert!(eval_expr("name * 2", &vars).is_err());
    assert!(eval_expr("-name", &vars).is_err());
    assert!(eval_expr("1.2.3", &vars).is_err());

    for (v, want) in [
        (json!(null), false), (json!(true), true), (json!(0), false),
        (json!(0.5), true), (json!(""), false), (json!("false"), false),
        (json!("0"), false), (json!("x"), true), (json!([]), false),
        (json!([1]), true), (json!({}), false), (json!({"a": 1}), true),
    ] {
        assert_eq!(truthy(&v), want, "{v}");
    }

    assert_eq!(render_template("{{name | upper}}", &vars).unwrap(), "HELLO");
    assert_eq!(render_template("{{name | lower}}", &vars).unwrap(), "hello");
    assert_eq!(render_template("{{name | len}}", &vars).unwrap(), "5");
    assert_eq!(render_template("{{obj.x | len}}", &vars).unwrap(), "3");
    assert_eq!(render_template("{{a | len}}", &vars).unwrap(), "2");
    assert_eq!(render_template("无模板", &vars).unwrap(), "无模板");
    assert!(render_template("{{name", &vars).is_err());
    assert!(render_template("{{missing | upper}}", &vars).is_err());
    let rendered = render_value(&json!({"s": "{{name}}!", "arr": ["{{a}}", 1, null], "n": 2}), &vars).unwrap();
    assert_eq!(rendered["s"], "Hello!");
    assert_eq!(rendered["arr"][0], "10");
    assert_eq!(template_vars("{{a}} {{true}} {{b.c | upper}} {{a}}"), vec!["a", "b.c"]);
    assert!(template_vars("{{unclosed").is_empty());

    let root = json!({"data": {"items": [{"id": 1}, {"id": 2}]}});
    assert_eq!(json_path(&root, "$.data.items[1].id"), Some(json!(2)));
    assert_eq!(json_path(&root, "data.items[0]"), Some(json!({"id": 1})));
    assert_eq!(json_path(&root, "$.missing"), None);
    assert_eq!(json_path(&root, "$.data.items[9]"), None);
    assert_eq!(json_path(&root, ""), Some(root.clone()));

    let mut headers = HashMap::new();
    headers.insert("x-token".to_string(), "abc".to_string());
    let out = extract_vars(
        &json!({
            "id": {"json_path": "$.data.items[0].id"},
            "n": {"regex": "count=(\\d+)"},
            "whole": {"regex": "count=\\d+"},
            "first": {"first_line": true},
            "tok": {"header": "X-Token"},
            "short_path": "$.data.items[1].id",
            "short_re": "total=(\\d+)",
            "bad_re": {"regex": "("},
            "missing": {"json_path": "$.nope"},
            "other": 42
        }),
        "count=7 total=9\nsecond",
        &root,
        &headers,
    );
    assert_eq!(out["id"], 1);
    assert_eq!(out["n"], "7");
    assert_eq!(out["whole"], "count=7");
    assert_eq!(out["first"], "count=7 total=9");
    assert_eq!(out["tok"], "abc");
    assert_eq!(out["short_path"], 2);
    assert_eq!(out["short_re"], "9");
    assert!(!out.contains_key("bad_re") && !out.contains_key("missing") && !out.contains_key("other"));
    assert!(extract_vars(&json!("nope"), "", &root, &headers).is_empty());

    assert!(url_assertions(&json!({}), 200, "ok").is_empty());
    assert_eq!(url_assertions(&json!({}), 500, "").len(), 1);
    assert!(url_assertions(&json!({"expect_status": 404}), 404, "").is_empty());
    assert_eq!(url_assertions(&json!({"contains": "x"}), 200, "y").len(), 1);
    assert!(url_assertions(&json!({"contains": ""}), 200, "y").is_empty());
    assert_eq!(url_assertions(&json!({"not_contains": "err"}), 200, "err!").len(), 1);
    assert!(url_assertions(&json!({"json_path": "$.a", "equals": 1}), 200, r#"{"a":1}"#).is_empty());
    assert!(url_assertions(&json!({"json_path": "$.a", "equals": "1"}), 200, r#"{"a":1}"#).is_empty());
    assert_eq!(url_assertions(&json!({"json_path": "$.a", "equals": 2}), 200, r#"{"a":1}"#).len(), 1);
    assert_eq!(url_assertions(&json!({"json_path": "$.b", "equals": 2}), 200, "not json").len(), 1);

    for (ip, want) in [
        ("10.0.0.1", true), ("172.16.0.1", true), ("192.168.1.1", true),
        ("127.0.0.1", true), ("169.254.1.1", true), ("0.0.0.0", true),
        ("255.255.255.255", true), ("100.64.0.1", true), ("100.128.0.1", false),
        ("8.8.8.8", false), ("::1", true), ("::", true), ("fd00::1", true),
        ("fe80::1", true), ("::ffff:192.168.0.1", true), ("::ffff:8.8.8.8", false),
        ("2001:db8::1", false),
    ] {
        assert_eq!(ip_is_private(&ip.parse().unwrap()), want, "{ip}");
    }
}

#[test]
fn schedule_logic_windows_health_misc() {
    assert!(in_hm_window(12 * 60, "09:00", "18:00"));
    assert!(!in_hm_window(18 * 60, "09:00", "18:00"));
    assert!(!in_hm_window(0, "09:00", "09:00"));
    assert!(!in_hm_window(0, "bad", "18:00"));
    assert!(!in_hm_window(0, "25:00", "18:00"));
    assert!(in_maintenance(&json!([{"from": "23:00", "to": "07:00"}]), 0, 3 * 60));
    assert!(!in_maintenance(&json!([{"from": 100}]), 150, 0));
    assert!(!in_maintenance(&json!("nope"), 0, 0));
    assert_eq!(threshold_edge(5.0, 10.0, 2.0, "<", false), (true, true));
    assert_eq!(threshold_edge(11.0, 10.0, 2.0, "<", true), (false, true));
    assert_eq!(threshold_edge(13.0, 10.0, 2.0, "<", true), (false, false));
    assert_eq!(threshold_edge(95.0, 90.0, -5.0, ">", false), (true, true));
    assert_eq!(backoff_secs(2, 1, 60), 2);
    assert_eq!(backoff_secs(2, 100, 60), 60);
    assert_eq!(backoff_secs(100, 3, 60), 100); // cap 不小于 base
    assert_eq!(jitter_offset("a", 100, 60), jitter_offset("a", 100, 60));

    assert!(is_write_action("sql"));
    assert!(!is_write_action("health"));
    assert_eq!(danger_of("cleanup_files"), 2);
    assert_eq!(danger_of("sql"), 1);
    assert_eq!(danger_of("local_command"), 1);
    assert_eq!(danger_of("health"), 0);
    assert!(!ACTIONS.is_empty() && !TARGET_TYPES.is_empty() && !TRIGGER_TYPES.is_empty());

    let empty = health_score(&[]);
    assert!(empty["score"].is_null());
    let running = health_score(&[RunStat { status: "running".into(), ..Default::default() }]);
    assert_eq!(running["last_status"], "running");
    let ok_runs: Vec<RunStat> = (0..5)
        .map(|i| RunStat { status: "completed".into(), started_at: i * 100, finished_at: i * 100 + 10, error: String::new() })
        .collect();
    assert_eq!(health_score(&ok_runs)["score"], 100.0);
    let no_dur = health_score(&[RunStat { status: "partial".into(), ..Default::default() }]);
    assert!(no_dur["avg_duration_ms"].is_null());

    for (err, want) in [
        ("执行超时", "超时"), ("timed out", "超时"), ("connection refused", "连接失败"),
        ("主机离线", "连接失败"), ("permission denied", "权限/认证"), ("认证失败", "权限/认证"),
        ("断言未包含", "断言失败"), ("文件不存在", "目标/文件不存在"), ("no such file", "目标/文件不存在"),
        ("只读拦截", "安全拦截"), ("dns 解析失败", "DNS"), ("ssrf 内网", "SSRF 拦截"),
        ("未知错误", "其他"),
    ] {
        assert_eq!(classify_error(err), want, "{err}");
    }
    let clusters = failure_clusters(&[
        RunStat { status: "failed".into(), started_at: 100, error: "超时".into(), ..Default::default() },
        RunStat { status: "failed".into(), started_at: 200, error: "timeout again".into(), ..Default::default() },
        RunStat { status: "completed".into(), started_at: 300, error: "超时".into(), ..Default::default() },
    ]);
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0]["count"], 2);
    assert_eq!(clusters[0]["sample"], "timeout again");

    let heat = heatmap(&[-10, 0, 59, 60, 9999], 0, 120, 1);
    assert_eq!(heat["bucket_secs"], 60);
    assert_eq!(heat["total"], 3);
    let heat = heatmap(&[], 100, 0, 3600);
    assert_eq!(heat["peak"], 0);

    // 环：自环 / 菱形无环 / 链入环
    let mut edges = HashMap::new();
    edges.insert("a".into(), vec!["a".into()]);
    assert!(find_cycle(&edges).is_some());
    let mut edges = HashMap::new();
    edges.insert("a".into(), vec!["b".into(), "c".into()]);
    edges.insert("b".into(), vec!["d".into()]);
    edges.insert("c".into(), vec!["d".into()]);
    assert!(find_cycle(&edges).is_none());
    edges.insert("d".into(), vec!["b".into()]);
    assert!(find_cycle(&edges).is_some());

    let (clean, stripped) = strip_secrets(&json!({
        "password": "x", "empty_token": "", "null_secret": null,
        "auth": "y", "user_auth": "z", "bearer": "b", "basic": "c",
        "nested": {"api_key": 123}, "keep": "v"
    }));
    assert_eq!(clean["password"], "");
    assert_eq!(clean["keep"], "v");
    assert!(stripped.len() >= 6, "{stripped:?}");

    let lines = parse_crontab(
        "# 普通注释\n\nFOO=bar\n@reboot echo no\n@daily\n0 3 * * * /bin/backup.sh --full\nbad line here\n61 * * * * /bin/x\n",
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].1, "/bin/backup.sh --full");
    assert_eq!(to_crontab_line("备\n份", "0 3 * * *", "/bin/x"), "# LmDesk: 备 份\n0 3 * * * /bin/x\n");

    // validate_spec 各错误
    assert!(!validate_spec(&json!({})).is_empty());
    assert!(!validate_spec(&json!({"steps": []})).is_empty());
    let errs = validate_spec(&json!({
        "targets": [{"type": "bogus"}, {"type": "ssh"}],
        "steps": [
            {"id": "s1", "action": "url", "condition": "bogus", "config": []},
            {"id": "s1", "action": "nope"}
        ],
        "triggers": [{"type": "bogus"}],
        "schedule": {"cron": "bad"},
        "dependencies": [{"on": "bogus"}, {"task_id": "t1"}]
    }));
    assert!(errs.len() >= 8, "{errs:?}");
    for tpl in builtin_templates().as_array().unwrap() {
        let errs = validate_spec(&tpl["payload"]["spec"]);
        assert!(errs.iter().all(|e| e.contains("未选择连接")), "{}: {errs:?}", tpl["name"]);
    }
}

#[test]
fn task_center_status_transitions_reconcile() {
    let all = [
        TaskStatus::Queued, TaskStatus::Running, TaskStatus::Paused, TaskStatus::Completed,
        TaskStatus::Partial, TaskStatus::Failed, TaskStatus::Cancelled, TaskStatus::Unknown,
    ];
    for s in all {
        assert_eq!(TaskStatus::parse(s.as_str()), s);
        assert!(!s.label().is_empty());
        assert!(valid_transition(s, s));
    }
    assert_eq!(TaskStatus::parse("bogus"), TaskStatus::Queued);
    assert!(TaskStatus::Completed.is_finished() && !TaskStatus::Unknown.is_finished());
    assert!(valid_transition(TaskStatus::Queued, TaskStatus::Running));
    assert!(valid_transition(TaskStatus::Running, TaskStatus::Unknown));
    assert!(valid_transition(TaskStatus::Unknown, TaskStatus::Queued));
    assert!(!valid_transition(TaskStatus::Completed, TaskStatus::Running));
    assert!(!valid_transition(TaskStatus::Failed, TaskStatus::Running));
    assert!(!valid_transition(TaskStatus::Queued, TaskStatus::Completed));

    let mut task = TaskRecord::new("query", "查询");
    assert_eq!(task.duration_ms(1000), 0);
    task.started_at = 100;
    assert_eq!(task.duration_ms(160), 60_000);
    task.finished_at = 130;
    assert_eq!(task.duration_ms(999), 30_000);
    task.finished_at = 50;
    assert_eq!(task.duration_ms(999), 0);
    // available_actions / retry
    task.status = TaskStatus::Running;
    task.supports_pause = true;
    assert_eq!(task.available_actions(), vec!["detail", "pause", "cancel"]);
    task.supports_cancel = false;
    assert_eq!(task.available_actions(), vec!["detail", "pause"]);
    task.status = TaskStatus::Failed;
    assert!(!task.can_retry());
    assert_eq!(task.retry_block_reason(), Some("该任务不支持重试"));
    task.supports_retry = true;
    assert!(task.can_retry());
    assert_eq!(task.retry_block_reason(), None);
    task.status = TaskStatus::Unknown;
    task.is_write = true;
    assert!(!task.can_retry());
    assert!(task.retry_block_reason().unwrap().contains("核对"));
    task.is_write = false;
    assert!(!task.can_retry()); // Unknown 非写也不在可重试状态集

    // reconcile 各分支
    let mut t = TaskRecord::new("transfer", "传输");
    t.status = TaskStatus::Running;
    t.resume_offset = Some(1234);
    let t = reconcile_task(t, 500);
    assert_eq!(t.status, TaskStatus::Paused);
    assert_eq!(t.finished_at, 500);
    let mut t = TaskRecord::new("sql", "写入");
    t.status = TaskStatus::Queued;
    t.is_write = true;
    assert_eq!(reconcile_task(t, 500).status, TaskStatus::Unknown);
    let mut t = TaskRecord::new("query", "查询");
    t.status = TaskStatus::Running;
    assert_eq!(reconcile_task(t, 500).status, TaskStatus::Cancelled);
    let mut t = TaskRecord::new("query", "完成");
    t.status = TaskStatus::Completed;
    let t = reconcile_task(t, 500);
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.finished_at, 0);
    // serde 默认值
    let t: TaskRecord = serde_json::from_str(r#"{"kind":"query"}"#).unwrap();
    assert_eq!(t.status, TaskStatus::Queued);
    assert_eq!(t.progress, -1.0);
    assert_eq!(t.attempt, 1);
    assert!(t.supports_cancel);
}

fn sched(kind: &str) -> Schedule {
    Schedule {
        id: "s1".into(),
        name: "计划".into(),
        kind: kind.into(),
        payload: json!({"action": "remind"}),
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn task_center_schedule_validate_next() {
    assert!(system_tz_offset_minutes().abs() <= 14 * 60);
    assert!(!Schedule::EXIT_NOTE.is_empty());
    // validate 各错误
    assert!(sched("interval").validate().is_err());
    let mut s = sched("interval");
    s.interval_minutes = 5;
    assert!(s.validate().is_ok());
    let mut s = sched("daily");
    s.hour = 24;
    assert!(s.validate().is_err());
    let mut s = sched("weekly");
    s.weekday = 7;
    assert!(s.validate().is_err());
    assert!(sched("cron").validate().is_err());
    let mut s = sched("cron");
    s.cron_expr = "bad".into();
    assert!(s.validate().is_err());
    s.cron_expr = "0 3 * * *".into();
    assert!(s.validate().is_ok());
    assert!(sched("once").validate().is_err());
    let mut s = sched("once");
    s.run_at = 100;
    assert!(s.validate().is_ok());
    assert!(sched("bogus").validate().is_err());
    let mut s = sched("interval");
    s.interval_minutes = 5;
    s.payload = json!({});
    assert!(s.validate().is_err());
    s.payload = json!({"action": "sql", "body": " "});
    assert!(s.validate().is_err());
    s.payload = json!({"action": "sql", "body": "select 1"});
    assert!(s.validate().is_ok());
    s.tz_name = "Mars/Olympus".into();
    assert!(s.validate().is_err());
    s.tz_name = "Asia/Shanghai".into();
    assert!(s.validate().is_ok());
    // pipeline spec / 自依赖
    let mut s = sched("cron");
    s.payload = json!({"action": "pipeline"});
    assert!(s.validate().is_err());
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "url"}],
        "schedule": {"cron": "0 3 * * *", "timezone": "Asia/Shanghai"},
        "dependencies": [{"task_id": "s1"}]
    }});
    assert!(s.validate().unwrap_err().contains("依赖自己"));
    assert_eq!(s.cron_expr(), "0 3 * * *");
    assert_eq!(s.tz_name_eff(), "Asia/Shanghai");
    assert!(s.spec().is_some());
    assert_eq!(sched("interval").spec(), None);
    let mut s = sched("once");
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "url"}],
        "schedule": {"run_at": 12345}
    }});
    assert_eq!(s.run_at(), 12345);
    assert!(s.validate().is_ok());

    // next_run interval 锚点网格
    let mut s = sched("interval");
    s.interval_minutes = 10;
    s.anchor_at = 1000;
    assert_eq!(s.next_run(1000), Some(1600));
    assert_eq!(s.next_run(1599), Some(1600));
    // S16 审计修复：锚点前查询返回锚点本身，不跳到 anchor+step
    assert_eq!(s.next_run(0), Some(1000));
    assert_eq!(s.next_run(999), Some(1000));
    s.anchor_at = 0;
    assert_eq!(s.next_run(1000), Some(1600));
    s.interval_minutes = 0;
    assert_eq!(s.next_run(1000), None);
    s.enabled = false;
    s.interval_minutes = 10;
    assert_eq!(s.next_run(1000), None);
    // once
    let mut s = sched("once");
    s.run_at = 5000;
    assert_eq!(s.next_run(4999), Some(5000));
    assert_eq!(s.next_run(5000), None);
    // daily/weekly 固定偏移（东八区 03:00 = UTC 前日 19:00）
    let mut s = sched("daily");
    s.hour = 3;
    s.tz_offset_minutes = 480;
    let after = 1_700_000_000; // 2023-11-14 22:13 UTC = 北京 11-15 06:13
    let next = s.next_run(after).unwrap();
    assert_eq!((next + 480 * 60) % 86400, 3 * 3600);
    assert!(next > after && next - after <= 86400);
    let mut s = sched("weekly");
    s.weekday = 3; // 周三
    s.hour = 3;
    s.tz_offset_minutes = 480;
    let next = s.next_run(after).unwrap();
    let local = next + 480 * 60;
    assert_eq!((local.div_euclid(86400) + 4).rem_euclid(7), 3);
    let mut s = sched("daily");
    s.hour = 25;
    assert_eq!(s.next_run(after), None);
    assert_eq!(sched("bogus").next_run(after), None);
    // cron 固定偏移
    let mut s = sched("cron");
    s.cron_expr = "0 3 * * *".into();
    s.tz_offset_minutes = 480;
    let next = s.next_run(after).unwrap();
    assert_eq!((next + 480 * 60) % 86400, 3 * 3600);
    s.cron_expr = "bad".into();
    assert_eq!(s.next_run(after), None);

    // active window / weekdays 过滤（pipeline spec）
    let mut s = sched("interval");
    s.interval_minutes = 60;
    s.anchor_at = after;
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "url"}],
        "schedule": {"active_from": after + 7200, "active_to": after + 7200}
    }});
    assert_eq!(s.next_run(after), Some(after + 7200));
    s.payload["spec"]["schedule"]["active_to"] = json!(after + 3600);
    assert_eq!(s.next_run(after), None);
    let mut s = sched("daily");
    s.hour = 3;
    s.tz_offset_minutes = 480;
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "url"}],
        "schedule": {"weekdays": [1]}
    }});
    let next = s.next_run(after).unwrap();
    let local = next + 480 * 60;
    assert_eq!((local.div_euclid(86400) + 4).rem_euclid(7), 1);

    // missed / catchup / concurrency
    let mut s = sched("interval");
    s.interval_minutes = 60;
    s.anchor_at = 0;
    // anchor=0 时 next=after+step，迭代计数
    assert_eq!(s.missed_count(0, 3 * 3600), 3);
    s.missed = MissedPolicy::Skip;
    assert_eq!(s.catchup_runs(0, 3 * 3600), 0);
    s.missed = MissedPolicy::RunOnce;
    assert_eq!(s.catchup_runs(0, 3 * 3600), 1);
    s.missed = MissedPolicy::RunAll;
    assert_eq!(s.catchup_runs(0, 3 * 3600), 3);
    s.concurrency = ConcurrencyPolicy::AllowParallel;
    assert!(s.should_start(5));
    s.concurrency = ConcurrencyPolicy::SkipIfRunning;
    assert!(s.should_start(0) && !s.should_start(1));
    s.concurrency = ConcurrencyPolicy::Queue;
    assert!(s.should_start(0) && !s.should_start(1));
}

#[test]
fn task_center_schedule_dst() {
    // America/New_York 2026-03-08 02:30 不存在（春跳）-> 顺延 03:30 EDT
    let mut s = sched("daily");
    s.hour = 2;
    s.minute = 30;
    s.tz_name = "America/New_York".into();
    // 2026-03-08 00:00 EST = 05:00 UTC；02:30 不存在顺延 03:30 EDT = 07:30 UTC
    assert_eq!(s.next_run(1_772_946_000), Some(1_772_953_200));
    // 2026-11-01 01:30 重复（秋退）取第一次（EDT, UTC-4）
    s.hour = 1;
    s.minute = 30;
    // 2026-11-01 00:00 EDT = 04:00 UTC；01:30 第一次 = 05:30 UTC
    assert_eq!(s.next_run(1_793_505_600), Some(1_793_511_000));
    // cron + IANA
    let mut s = sched("cron");
    s.cron_expr = "30 2 * * *".into();
    s.tz_name = "America/New_York".into();
    assert_eq!(s.next_run(1_772_946_000), Some(1_772_953_200));
    // weekly + IANA
    let mut s = sched("weekly");
    s.weekday = 0;
    s.hour = 9;
    s.tz_name = "Asia/Shanghai".into();
    assert!(s.next_run(1_700_000_000).is_some());
}

#[test]
fn error_i18n_all_variants() {
    let sqlite_err = rusqlite::Connection::open_in_memory()
        .unwrap()
        .execute_batch("SELECT * FROM missing_table_xyz")
        .unwrap_err();
    let json_err = serde_json::from_str::<serde_json::Value>("{bad").unwrap_err();
    let cases: Vec<(CoreError, &str)> = vec![
        (CoreError::Sqlite(sqlite_err), "core.database"),
        (CoreError::Json(json_err), "core.json"),
        (CoreError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "gone")), "core.io"),
        (CoreError::WrongPassword, "core.wrong_master_password"),
        (CoreError::DecryptionFailed, "core.decryption_failed"),
        (CoreError::Encryption("x".into()), "core.encryption_failed"),
        (CoreError::NotFound("a".into()), "core.not_found"),
        (CoreError::ExportPasswordRequired, "core.export_password_required"),
        (CoreError::WrongExportPassword, "core.wrong_export_password"),
        (CoreError::Invalid("p".into()), "core.invalid_params"),
    ];
    for (err, code) in cases {
        let b = err.bilingual();
        assert_eq!(b.code, code);
        assert_eq!(b.message_zh, err.to_string());
        assert!(!b.message_en.is_empty());
        assert_eq!(err.code(), code);
    }
    // translate 前缀表抽样 + 全角冒号 + 括号详情
    assert_eq!(translate_message("参数无效：字段 x").message_en, "Invalid parameters: 字段 x");
    assert_eq!(translate_message("连接不存在（id=1）").message_en, "Connection not found（id=1）");
    assert_eq!(translate_message("已取消").code, "cancelled");
    assert_eq!(translate_message("FTP 错误: x").code, "transfer.ftp");
    assert_eq!(translate_message("").code, "unknown");
}

#[test]
fn guard_redact_and_changeset() {
    assert!(!REDACT_EXITS.is_empty());
    assert!(GUARD_STATE_KEYS.contains(&"safety_policy"));
    // 自定义规则校验
    assert!(CustomRedactRule::default().validate("x").is_err());
    let field_only = CustomRedactRule { name: "n".into(), field: "emp_id".into(), pattern: String::new() };
    assert_eq!(field_only.validate("anything").unwrap(), 0);
    let long = CustomRedactRule { pattern: "a".repeat(513), ..Default::default() };
    assert!(long.validate("x").is_err());
    // 自定义字段脱敏（JSON + 键值）
    let (out, hits) = redact_full(
        r#"{"emp_id": "E123", "name": "x"} emp_id=E456"#,
        &[field_only],
    );
    assert!(!out.contains("E123") && !out.contains("E456"), "{out}");
    assert!(hits.iter().any(|(c, _)| c == "自定义字段"));
    // 坏正则自定义规则被忽略不 panic
    let bad = CustomRedactRule { name: String::new(), field: String::new(), pattern: "(".into() };
    let (out, _) = redact_full("hello", &[bad]);
    assert_eq!(out, "hello");
    // 无名 pattern 规则类别
    let unnamed = CustomRedactRule { name: String::new(), field: String::new(), pattern: r"EMP-\d+".into() };
    let (out, hits) = redact_full("EMP-42", &[unnamed]);
    assert!(!out.contains("EMP-42"));
    assert!(hits.iter().any(|(c, _)| c == "自定义"));
    // 各种形态
    let s = "id 110101199001011237 card 6222021234567894 ghp_abcdefgh12345678 \
             xoxb-12345678-abcd glpat-abcdefgh1234 ASIA1234567890AB \
             DB_PASSWORD=hunter2 {\"TAURI_SIGNING_PRIVATE_KEY\": \"abc\"} Basic dXNlcjpwYXNz";
    let out = redact_str(s);
    for leak in ["110101199001011237", "6222021234567894", "ghp_abcdefgh12345678",
                 "hunter2", "dXNlcjpwYXNz"] {
        assert!(!out.contains(leak), "残留 {leak}: {out}");
    }
    assert_eq!(fnv_hex(b"abc").len(), 32);
    assert_ne!(fnv_hex(b"abc"), fnv_hex(b"abd"));

    // changeset 冲突全形态
    let pk = |v: &str| BTreeMap::from([("id".into(), v.into())]);
    let row = |v: &str| BTreeMap::from([("name".into(), Some(v.into()))]);
    let key = |v: &str| format!("t|{}", serde_json::to_string(&pk(v)).unwrap());
    let changes = vec![
        RowChange { kind: ChangeKind::Insert, table: "t".into(), pk: pk("1"), pk_after: None, before: None, after: Some(row("a")) },
        RowChange { kind: ChangeKind::Delete, table: "t".into(), pk: pk("2"), pk_after: None, before: Some(row("b")), after: None },
        RowChange { kind: ChangeKind::Update, table: "t".into(), pk: pk("3"), pk_after: None, before: Some(row("c")), after: Some(row("d")) },
        RowChange { kind: ChangeKind::Update, table: "t".into(), pk: pk("4"), pk_after: None, before: Some(row("e")), after: Some(row("f")) },
    ];
    let mut current = BTreeMap::new();
    current.insert(key("1"), Some(row("a"))); // 未改，无冲突
    current.insert(key("2"), Some(row("重现"))); // 冲突
    current.insert(key("3"), None); // 更新行不存在，冲突
    current.insert(key("4"), Some(row("e"))); // 已是 before，无冲突
    let plan = changeset_restore_plan(&changes, &current);
    assert_eq!(plan.conflicts.len(), 2, "{:?}", plan.conflicts);
    assert_eq!(plan.ops.len(), 4);
    let empty = changeset_restore_plan(&[], &BTreeMap::new());
    assert!(empty.ops.is_empty() && empty.conflicts.is_empty());
}
