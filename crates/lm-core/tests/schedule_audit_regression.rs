//! 定时任务专项审计（cc9fabd）core 相关回归：audit_s02..audit_s10
//! 对应审计表 + S07/S08/S12/S17/S19 的 core 层补充断言。

use lm_core::schedule_logic::*;
use lm_core::task_center::*;
use lm_core::*;
use serde_json::json;

fn sched(kind: &str) -> Schedule {
    Schedule {
        id: "s1".into(),
        name: "计划".into(),
        kind: kind.into(),
        payload: json!({"action": "remind"}),
        enabled: true,
        tz_offset_minutes: 0,
        ..Default::default()
    }
}

/// audit_s02 / S16：每分钟 cron 限定周一，从周日出发应返回周一 00:00，
/// 不是 400 次迭代耗尽的 None。2026-01-04 周日、01-05 周一（UTC）。
#[test]
fn audit_s02_weekday_filter_jumps_to_monday() {
    let sunday = 1_767_484_800i64; // 2026-01-04 00:00 UTC
    let monday = 1_767_571_200i64; // 2026-01-05 00:00 UTC
    let mut s = sched("cron");
    s.cron_expr = "* * * * *".into();
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "health"}],
        "schedule": {"weekdays": [1]}}});
    assert_eq!(s.next_run(sunday), Some(monday));
    // interval 每分钟同口径
    let mut s = sched("interval");
    s.interval_minutes = 1;
    s.anchor_at = sunday;
    s.payload = json!({"action": "pipeline", "spec": {
        "steps": [{"id": "a", "action": "health"}],
        "schedule": {"weekdays": [1]}}});
    assert_eq!(s.next_run(sunday), Some(monday));
}

/// audit_s03 / S12：维护窗口前端 object 形态在维护时段返回 true，
/// enabled=false 不生效；后端 array 形态保持可用。
#[test]
fn audit_s03_maintenance_object_and_array() {
    let obj = json!({"enabled": true, "from": "02:00", "to": "04:00"});
    assert!(in_maintenance(&obj, 0, 3 * 60));
    assert!(!in_maintenance(&obj, 0, 5 * 60));
    let off = json!({"enabled": false, "from": "02:00", "to": "04:00"});
    assert!(!in_maintenance(&off, 0, 3 * 60));
    let arr = json!([{"from": "02:00", "to": "04:00"}]);
    assert!(in_maintenance(&arr, 0, 3 * 60));
    // 跨午夜 object
    let night = json!({"enabled": true, "from": "23:00", "to": "07:00"});
    assert!(in_maintenance(&night, 0, 30));
}

/// audit_s04 / S07：loop/subtask/url 非 GET/report/notify/未知一律按写；
/// 递归看嵌套，url GET 只读，已知只读保持只读。
#[test]
fn audit_s04_write_classification_conservative_recursive() {
    for a in ["loop", "subtask", "url", "report", "notify", "remind", "unknown_x"] {
        assert!(is_write_action(a), "{a} 应按写处理");
    }
    for a in ["health", "cert_check", "port_probe", "dns", "condition", "approval"] {
        assert!(!is_write_action(a), "{a} 应只读");
    }
    // url 方法判定
    assert!(!is_write_step(&json!({"action": "url", "config": {"method": "GET"}})));
    assert!(is_write_step(&json!({"action": "url", "config": {"method": "POST"}})));
    assert!(is_write_step(&json!({"action": "url", "config": {}})));
    // loop 嵌套只读 -> 只读；嵌套写 -> 写；无嵌套信息 -> 写
    assert!(!is_write_step(&json!({"action": "loop", "config": {
        "steps": [{"action": "health"}]}})));
    assert!(is_write_step(&json!({"action": "loop", "config": {
        "items": [{"action": "local_command"}]}})));
    assert!(is_write_step(&json!({"action": "loop", "config": {}})));
    assert!(is_write_step(&json!({"action": "subtask", "config": {
        "spec": {"steps": [{"action": "notify"}]}}})));
    assert!(!is_write_step(&json!({"action": "condition", "config": {}})));
    assert!(spec_is_write(&json!({"steps": [{"action": "health"},
        {"action": "url", "config": {"method": "DELETE"}}]})));
    assert!(!spec_is_write(&json!({"steps": [{"action": "health"}]})));
}

/// audit_s05 / S08：secret:true 变量值被 strip_secrets 掩码；
/// 导出 crontab 不含原始 command 敏感内容。
#[test]
fn audit_s05_strip_secrets_variable_array_and_crontab() {
    let (clean, stripped) = strip_secrets(&json!({
        "variables": [
            {"key": "api_token", "value": "fake-secret-value", "secret": true},
            {"key": "plain", "value": "visible", "secret": false},
            {"key": "password", "value": "fake-pw", "secret": false},
        ]}));
    let text = clean.to_string();
    assert!(!text.contains("fake-secret-value"), "secret 变量明文泄漏: {text}");
    assert!(!text.contains("fake-pw"));
    assert!(text.contains("visible"));
    assert_eq!(stripped.len(), 2);
    let line = to_crontab_line("备份", "0 3 * * *",
        "curl -H 'Authorization: Bearer fake-token-123' https://example.com");
    assert!(!line.contains("fake-token-123"), "crontab 含敏感内容: {line}");
}

/// audit_s06 / S16：模板 `||` 不被 filter split 截断。
#[test]
fn audit_s06_template_or_not_truncated() {
    let vars = serde_json::Map::new();
    assert_eq!(render_template("{{false || true}}", &vars).unwrap(), "true");
    assert_eq!(render_template("{{false || false | default('x')}}", &vars).unwrap(), "false");
    let mut vars = serde_json::Map::new();
    vars.insert("name".into(), json!("abc"));
    assert_eq!(render_template("{{name | upper}}", &vars).unwrap(), "ABC");
    assert_eq!(render_template("{{missing | default('a|b')}}", &vars).unwrap(), "a|b");
    assert_eq!(template_vars("{{a || b}}"), vec!["a", "b"]);
}

/// audit_s07 / S16：interval anchor 前查询返回 anchor 本身。
#[test]
fn audit_s07_interval_anchor_before() {
    let mut s = sched("interval");
    s.interval_minutes = 5;
    s.anchor_at = 1000;
    assert_eq!(s.next_run(999), Some(1000));
    assert_eq!(s.next_run(0), Some(1000));
    assert_eq!(s.next_run(1000), Some(1300));
    assert_eq!(s.next_run(1299), Some(1300));
}

/// audit_s08 / S05：审批步骤在并行组被 validate_spec 拒绝；
/// 审批单独成组/无组通过。
#[test]
fn audit_s08_approval_in_parallel_group_rejected() {
    let bad = json!({"targets": [{"type": "local"}], "steps": [
        {"id": "a", "action": "approval", "config": {}, "parallel_group": "A"},
        {"id": "b", "action": "health", "config": {}, "parallel_group": "A"}]});
    let errs = validate_spec(&bad);
    assert!(errs.iter().any(|e| e.contains("审批")), "{errs:?}");
    let ok = json!({"targets": [{"type": "local"}], "steps": [
        {"id": "a", "action": "approval", "config": {}},
        {"id": "b", "action": "health", "config": {}, "parallel_group": "A"},
        {"id": "c", "action": "health", "config": {}, "parallel_group": "A"}]});
    assert!(validate_spec(&ok).is_empty());
}

/// audit_s09 / S19：大中文日志截断 UTF-8 边界安全不 panic；
/// task_upsert 落库同样安全且 payload 秘密被剥离。
#[test]
fn audit_s09_utf8_log_truncation() {
    let log = "中文日志".repeat(75_000); // 900KB
    let cut = truncate_utf8_tail(&log, 256 * 1024);
    assert!(cut.len() <= 256 * 1024);
    assert!(cut.chars().all(|c| "中文日志".contains(c)));
    let store = AssetStore::open(std::path::Path::new(":memory:"), "pw").unwrap();
    let mut t = TaskRecord::new("pipeline", "大日志");
    t.log = log;
    t.payload = json!({"variables": [
        {"key": "k", "value": "fake-secret", "secret": true}]});
    let saved = store.task_upsert(t).unwrap();
    assert!(saved.log.len() <= 256 * 1024);
    assert!(!saved.payload.to_string().contains("fake-secret"));
}

/// audit_s10 / S16：超大 cron 步长不 overflow panic。
#[test]
fn audit_s10_cron_huge_step_no_overflow() {
    assert!(parse_cron("*/4294967295 * * * *").is_ok());
    assert!(parse_cron("0-59/4294967295 * * * *").is_ok());
    let runs = cron_next_runs_naive("*/4294967295 * * * *", 0, 1).unwrap();
    assert_eq!(runs.len(), 1);
}

/// S12：任务变量 array/object 双形态解析。
#[test]
fn s12_variables_array_and_object() {
    let from_array = parse_variables(&json!([
        {"key": "a", "value": 1, "secret": false},
        {"key": "b", "value": "x", "secret": true},
        {"key": "", "value": "skip"}]));
    assert_eq!(from_array["a"], 1);
    assert_eq!(from_array["b"], "x");
    assert_eq!(from_array.len(), 2);
    let from_object = parse_variables(&json!({"a": 1, "b": "x"}));
    assert_eq!(from_object, from_array);
    assert_eq!(secret_variable_keys(&json!([
        {"key": "b", "value": "x", "secret": true},
        {"key": "a", "value": 1}])), vec!["b"]);
}

/// S17：队列逐 occurrence 保留不同 payload；ack/release 返回值可感知。
#[test]
fn s17_queue_keeps_distinct_payloads() {
    let store = AssetStore::open(std::path::Path::new(":memory:"), "pw").unwrap();
    let now = 1_800_000_000i64;
    assert!(store.schedule_queue_enqueue("s1", "webhook",
        &json!({"event": 1})).unwrap());
    assert!(store.schedule_queue_enqueue("s1", "webhook",
        &json!({"event": 2})).unwrap());
    // 完全相同才合并
    assert!(!store.schedule_queue_enqueue("s1", "webhook",
        &json!({"event": 1})).unwrap());
    let claimed = store.schedule_queue_claim(10, 60, now).unwrap();
    assert_eq!(claimed.len(), 2);
    let events: Vec<i64> = claimed.iter()
        .map(|q| q.extra["event"].as_i64().unwrap()).collect();
    assert!(events.contains(&1) && events.contains(&2));
    assert_ne!(claimed[0].occurrence_id, claimed[1].occurrence_id);
    // ack 错误令牌返回 false（可感知），正确令牌 true 且只删一行
    assert!(!store.schedule_queue_ack_occurrence(
        &claimed[0].occurrence_id, "wrong-token").unwrap());
    assert!(store.schedule_queue_ack_occurrence(
        &claimed[0].occurrence_id, &claimed[0].claim_token).unwrap());
    assert!(!store.schedule_queue_release_occurrence(
        &claimed[1].occurrence_id, "wrong-token").unwrap());
    assert!(store.schedule_queue_release_occurrence(
        &claimed[1].occurrence_id, &claimed[1].claim_token).unwrap());
    // 租约释放返回值可感知
    assert!(!store.schedule_run_release_lease("nope", "owner").unwrap());
}

/// S19：版本 ID 不重复（裁剪后仍递增）；版本/回收站事务化写入与恢复。
#[test]
fn s19_version_ids_unique_and_trash_tx() {
    // 已有 2..=21（保留 20 条裁剪后），下一个必须是 22 不是 21
    let existing: Vec<_> = (2..=21).map(|v| json!({"version": v})).collect();
    assert_eq!(next_version_number(&existing), 22);
    let mut list = existing;
    let v = push_version_entry(&mut list, json!({"note": "x"}), 20);
    assert_eq!(v, 22);
    assert_eq!(list.len(), 20);
    assert!(list.last().unwrap()["id"].as_str().is_some());

    let store = AssetStore::open(std::path::Path::new(":memory:"), "pw").unwrap();
    let mut old = sched("daily");
    old.hour = 3;
    let mut incoming = old.clone();
    incoming.hour = 4;
    assert_eq!(store.schedule_record_version(&old, &incoming, "保存前版本").unwrap(),
        Some(1));
    assert_eq!(store.schedule_record_version(&old, &old, "相同不记").unwrap(), None);
    // 回收站：记录 -> 事务恢复 -> 再次恢复无条目
    store.schedule_record_trash(&old).unwrap();
    let restored = store.schedule_trash_restore_tx("s1").unwrap().unwrap();
    assert_eq!(restored.id, "s1");
    assert!(store.schedule_trash_restore_tx("s1").unwrap().is_none());
    assert_eq!(store.schedule_list().unwrap().len(), 1);
}
