use super::*;
fn ts(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    chrono::NaiveDate::from_ymd_opt(y as i32, mo, d).unwrap()
        .and_hms_opt(h, mi, s).unwrap().and_utc().timestamp() }
#[test]
fn cron_basic_and_steps() {
    // 每天 03:00
    assert_eq!(cron_next_runs_naive("0 3 * * *", ts(2026, 1, 1, 2, 0, 0), 1).unwrap(),
        vec![ts(2026, 1, 1, 3, 0, 0)]);
    // 每 15 分钟，严格晚于
    assert_eq!(cron_next_runs_naive("*/15 * * * *", ts(2026, 1, 1, 0, 15, 0), 2).unwrap(),
        vec![ts(2026, 1, 1, 0, 30, 0), ts(2026, 1, 1, 0, 45, 0)]);
    // 6 段含秒
    assert_eq!(cron_next_runs_naive("30 * * * * *", ts(2026, 1, 1, 0, 0, 30), 1).unwrap(),
        vec![ts(2026, 1, 1, 0, 1, 30)]);
    // 范围+步长+列表+名称
    assert_eq!(cron_next_runs_naive("0 9-17/2 * * MON-FRI", ts(2026, 1, 2, 17, 0, 0), 1).unwrap(),
        vec![ts(2026, 1, 5, 9, 0, 0)]); // 2026-01-02 周五 -> 下周一
    assert!(parse_cron("0 0 * JAN *").is_ok());
    assert!(parse_cron("61 * * * *").is_err());
    assert!(parse_cron("* * * *").is_err());
    assert!(parse_cron("*/0 * * * *").is_err()); }
#[test]
fn cron_month_leap_weekday() {
    // 跨月：1 月 31 日 23:00 后每月 1 日
    assert_eq!(cron_next_runs_naive("0 0 1 * *", ts(2026, 1, 31, 23, 0, 0), 1).unwrap(),
        vec![ts(2026, 2, 1, 0, 0, 0)]);
    // 闰年：2027 非闰，2/29 下次在 2028
    assert_eq!(cron_next_runs_naive("0 0 29 2 *", ts(2027, 3, 1, 0, 0, 0), 1).unwrap(),
        vec![ts(2028, 2, 29, 0, 0, 0)]);
    // dom+dow 都受限取或：每月 1 日或周一（2026-01-01 周四）
    let runs = cron_next_runs_naive("0 0 1 * 1", ts(2026, 1, 1, 0, 0, 0), 2).unwrap();
    assert_eq!(runs, vec![ts(2026, 1, 5, 0, 0, 0), ts(2026, 1, 12, 0, 0, 0)]);
    // dow=7 同周日（2026-01-04 周日）
    assert_eq!(cron_next_runs_naive("0 0 * * 7", ts(2026, 1, 3, 0, 0, 0), 1).unwrap(),
        vec![ts(2026, 1, 4, 0, 0, 0)]);
    // 无解（2 月 30 日）不死循环
    assert!(cron_next_runs_naive("0 0 30 2 *", ts(2026, 1, 1, 0, 0, 0), 1).unwrap().is_empty()); }
#[test]
fn vars_and_expr() {
    let mut vars = Map::new();
    vars.insert("disk".into(), json!({ "percent": 93 }));
    vars.insert("name".into(), json!("备份"));
    vars.insert("steps".into(), json!({ "备份": { "path": "/tmp/a.sql" } }));
    assert_eq!(eval_expr("disk.percent > 90", &vars).unwrap(), json!(true));
    assert_eq!(eval_expr("disk.percent + 7", &vars).unwrap(), json!(100.0));
    assert_eq!(render_template("{{name}}到 {{steps.备份.path}}", &vars).unwrap(), "备份到 /tmp/a.sql");
    assert_eq!(render_template("{{missing | default('x')}}", &vars).unwrap(), "x");
    assert!(render_template("{{missing}}", &vars).is_err());
    assert_eq!(template_vars("{{a.b}} {{c + 1}}"), vec!["a.b", "c"]); }
#[test]
fn health_cluster_heat() {
    let runs = vec![
        RunStat { status: "failed".into(), started_at: 300, finished_at: 310, error: "连接被拒绝".into() },
        RunStat { status: "failed".into(), started_at: 200, finished_at: 210, error: "执行超时".into() },
        RunStat { status: "completed".into(), started_at: 100, finished_at: 110, error: String::new() }, ];
    let h = health_score(&runs);
    assert_eq!(h["consecutive_failures"], 2);
    assert_eq!(h["success_rate"], 33.3);
    let c = failure_clusters(&runs);
    assert_eq!(c.len(), 2);
    let heat = heatmap(&[0, 1800, 3600, 3700], 0, 7200, 3600);
    assert_eq!(heat["peak"], 2);
    assert_eq!(heat["total"], 4); }
#[test]
fn cycle_strip_crontab() {
    let mut edges = HashMap::new();
    edges.insert("a".into(), vec!["b".into()]);
    edges.insert("b".into(), vec!["a".into()]);
    assert!(find_cycle(&edges).is_some());
    edges.insert("b".into(), vec![]);
    assert!(find_cycle(&edges).is_none());
    let (clean, stripped) = strip_secrets(&json!({
        "url": "https://x", "headers": { "Authorization": "Bearer abc" }, "nested": [{ "api_key": "k" }] }));
    assert_eq!(clean["headers"]["Authorization"], "");
    assert_eq!(stripped.len(), 2);
    let lines = parse_crontab("# LmDesk: 备份\nPATH=/usr/bin\n0 3 * * * /bin/backup.sh\n@daily echo hi\n");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].2, "备份");
    assert_eq!(lines[1].0, "@daily"); }
#[test]
fn windows_hysteresis_extract() {
    assert!(in_hm_window(23 * 60 + 30, "23:00", "07:00"));
    assert!(!in_hm_window(12 * 60, "23:00", "07:00"));
    assert!(in_maintenance(&json!([{ "from": 100, "to": 200 }]), 150, 0));
    // 回滞：>90 触发，降到 89 不复位，降到 84 复位
    assert_eq!(threshold_edge(91.0, 90.0, 5.0, ">", false), (true, true));
    assert_eq!(threshold_edge(89.0, 90.0, 5.0, ">", true), (false, true));
    assert_eq!(threshold_edge(84.0, 90.0, 5.0, ">", true), (false, false));
    let parsed = json!({ "data": { "id": 42 } });
    let out = extract_vars(&json!({ "id": { "json_path": "$.data.id" },
        "n": { "regex": "count=(\\d+)" } }), "count=7", &parsed, &HashMap::new());
    assert_eq!(out["id"], 42);
    assert_eq!(out["n"], "7");
    assert_eq!(url_assertions(&json!({ "expect_status": 200 }), 500, "x").len(), 1);
    assert!(ip_is_private(&"127.0.0.1".parse().unwrap()));
    assert!(ip_is_private(&"::ffff:10.0.0.1".parse().unwrap()));
    assert!(!ip_is_private(&"8.8.8.8".parse().unwrap()));
    assert_eq!(backoff_secs(2, 3, 60), 8);
    assert_eq!(jitter_offset("a", 100, 0), 0);
    assert!(jitter_offset("a", 100, 60) <= 60); }
#[test]
fn spec_validation() {
    let ok = json!({ "targets": [{ "type": "local" }], "steps": [{ "id": "s1", "action": "url", "config": {} }],
        "schedule": { "cron": "*/5 * * * *" } });
    assert!(validate_spec(&ok).is_empty());
    let bad = json!({ "targets": [{ "type": "ssh" }], "steps": [{ "action": "nope" }] });
    assert_eq!(validate_spec(&bad).len(), 2);
    let templates = builtin_templates();
    assert_eq!(templates.as_array().unwrap().len(), 14);
    let disk = templates.as_array().unwrap().iter()
        .find(|t| t["name"] == "每晚磁盘清理（SSH）").unwrap();
    assert_eq!(disk["kind"], "daily");
    assert_eq!(disk["hour"], 23);
    assert_eq!(disk["minute"], 30);
    assert_eq!(disk["payload"]["spec"]["steps"][1]["action"],
        "disk_cleanup_safe");
    assert!(validate_spec(&disk["payload"]["spec"]).iter()
        .all(|e| e.contains("未选择连接")));
}

#[test]
fn cron_prev_high_frequency_and_sparse() {
    // W03：10 秒 cron 最近时隙就是当前 10 秒网格，不偏移数天
    let c = parse_cron("*/10 * * * * *").unwrap();
    assert_eq!(cron_prev_naive(&c, ts(2026, 12, 25, 12, 0, 37)),
        Some(ts(2026, 12, 25, 12, 0, 30)));
    assert_eq!(cron_prev_naive(&c, ts(2026, 12, 25, 12, 0, 30)),
        Some(ts(2026, 12, 25, 12, 0, 30)));
    // 每分钟
    let c = parse_cron("* * * * *").unwrap();
    assert_eq!(cron_prev_naive(&c, ts(2026, 12, 25, 12, 34, 56)),
        Some(ts(2026, 12, 25, 12, 34, 0)));
    // 稀疏年计划：2 月 29 日
    let c = parse_cron("0 0 29 2 *").unwrap();
    assert_eq!(cron_prev_naive(&c, ts(2027, 3, 1, 0, 0, 0)),
        Some(ts(2024, 2, 29, 0, 0, 0)));
    // dom/dow 或语义与 next 一致：每月 1 日或周一 00:00
    let c = parse_cron("0 0 1 * 1").unwrap();
    // 2026-01-01 周四且为每月 1 日，往前最近是当天 00:00
    assert_eq!(cron_prev_naive(&c, ts(2026, 1, 1, 12, 0, 0)),
        Some(ts(2026, 1, 1, 0, 0, 0)));
    // 2025-12-31 周三往前最近是 2025-12-29 周一
    assert_eq!(cron_prev_naive(&c, ts(2025, 12, 31, 12, 0, 0)),
        Some(ts(2025, 12, 29, 0, 0, 0)));
    // 工作日时段
    let c = parse_cron("0 9-17/2 * * MON-FRI").unwrap();
    // 2026-01-02 周五 18:00 -> 当天 17:00
    assert_eq!(cron_prev_naive(&c, ts(2026, 1, 2, 18, 0, 0)),
        Some(ts(2026, 1, 2, 17, 0, 0)));
    // 无解表达式不死循环
    let c = parse_cron("0 0 30 2 *").unwrap();
    assert_eq!(cron_prev_naive(&c, ts(2026, 1, 1, 0, 0, 0)), None);
}
