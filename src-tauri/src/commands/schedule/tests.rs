use super::*;
#[test]
fn mail_config_global_default_and_task_override() {
    let global = json!({ "host": "smtp.example.com", "port": 465,
        "encryption": "ssl", "username": "ops@example.com",
        "password": "global-pw", "from": "ops@example.com",
        "to": "default@example.com" });
    // 任务只覆盖收件人：其余全用全局（旧默认 port=25 不顶全局）
    let r = resolve_mail_config(&json!({ "to": "task@example.com",
        "host": "", "port": 25, "from": "" }), &global);
    assert_eq!(s(&r, "host"), "smtp.example.com");
    assert_eq!(r["port"], json!(465));
    assert_eq!(s(&r, "to"), "task@example.com");
    assert_eq!(s(&r, "password"), "global-pw");
    // 旧任务自带 SMTP：字段非空回退旧配置，不被全局覆盖
    let legacy = resolve_mail_config(&json!({ "host": "mail.old.com",
        "port": 587, "to": "old@example.com", "username": "old",
        "password": "old-pw", "tls": true }), &global);
    assert_eq!(s(&legacy, "host"), "mail.old.com");
    assert_eq!(legacy["port"], json!(587));
    assert_eq!(s(&legacy, "password"), "old-pw");
    // 全局未配 + 任务未配：host 为空，发送时明确报错引导设置页
    let empty = resolve_mail_config(&json!({ "to": "a@b.c" }), &json!({}));
    assert!(s(&empty, "host").is_empty());
}
#[test]
fn mail_encryption_inference() {
    assert_eq!(mail_encryption(&json!({ "encryption": "ssl" }), 25), "ssl");
    assert_eq!(mail_encryption(&json!({ "encryption": "starttls" }), 465),
        "starttls");
    assert_eq!(mail_encryption(&json!({ "encryption": "none" }), 465), "none");
    assert_eq!(mail_encryption(&json!({ "tls": true }), 587), "starttls");
    assert_eq!(mail_encryption(&json!({ "tls": true }), 465), "ssl");
    assert_eq!(mail_encryption(&json!({}), 465), "ssl");
    assert_eq!(mail_encryption(&json!({}), 587), "starttls");
    assert_eq!(mail_encryption(&json!({}), 25), "none");
}
#[test]
fn b64_and_run_shape() {
    assert_eq!(b64_encode(b"user"), "dXNlcg==");
    assert_eq!(b64_encode(b"a"), "YQ==");
    let mut r = lm_core::TaskRecord::new("pipeline", "每晚磁盘清理（SSH）");
    r.schedule_id = "s1".into();
    r.status = lm_core::TaskStatus::Paused;
    r.started_at = 100;
    r.payload = json!({ "run_detail": { "trigger": "time",
        "waiting_approval": { "step_index": 1 },
        "steps": [{ "step_id": "s2", "name": "清理", "action": "disk_cleanup_safe",
            "status": "success", "duration_ms": 5,
            "targets": [{ "target": "服务器A", "status": "success",
                "output": "ok", "error": "" }] }] } });
    let shape = run_shape(&r);
    assert_eq!(shape["status"], "awaiting_approval");
    assert_eq!(shape["started_at"], 100_000);
    assert_eq!(shape["steps"][0]["target_label"], "服务器A");
}
fn test_schedule(kind: &str) -> lm_core::Schedule {
    serde_json::from_value(json!({ "id": "s1", "name": "测试",
        "kind": kind, "interval_minutes": 1, "anchor_at": 1000,
        "enabled": true,
        "payload": { "action": "remind" } })).unwrap()
}
#[test]
fn s09_import_sanitized_to_disabled_draft() {
    let mut sch = test_schedule("interval");
    sch.enabled = true;
    sch.last_run_at = 123;
    sch.payload = json!({ "action": "pipeline", "preauthorized": true,
        "spec": { "preauthorized": true, "steps": [
            { "action": "sql", "config": { "preauthorized": true } }] } });
    let clean = sanitize_imported(sch);
    assert!(!clean.enabled);
    assert_eq!(clean.last_run_at, 0);
    assert!(clean.payload.get("preauthorized").is_none());
    assert!(clean.payload.pointer("/spec/preauthorized").is_none());
    assert!(clean.payload
        .pointer("/spec/steps/0/config/preauthorized").is_none());
}
#[test]
fn s11_enumerate_and_select_slots() {
    let sch = test_schedule("interval");
    let (slots, truncated) = enumerate_slots(&sch, 1000, 1300, 1000);
    assert!(!truncated);
    assert_eq!(slots, vec![1060, 1120, 1180, 1240, 1300]);
    // 正常 tick 全跑；missed 按策略 skip/latest/all
    assert_eq!(select_slots(slots.clone(), false, "skip").0.len(), 5);
    let (run, skip) = select_slots(slots.clone(), true, "skip");
    assert!(run.is_empty() && skip.len() == 5);
    let (run, skip) = select_slots(slots.clone(), true, "latest");
    assert_eq!(run, vec![1300]);
    assert_eq!(skip.len(), 4);
    let (run, skip) = select_slots(slots, true, "all");
    assert_eq!(run.len(), 5);
    assert!(skip.is_empty());
}
#[test]
fn retry_failed_only_keeps_failed_step_targets() {
    let payload = json!({ "run_detail": { "steps": [
        { "targets": [
            { "target_index": 0, "status": "completed" },
            { "target_index": 1, "status": "failed" } ] },
        { "targets": [ { "target_index": 0, "status": "completed" } ] },
        { "targets": [ { "target_index": 2, "status": "timeout" } ] },
    ] } });
    let failed = failed_step_targets(&payload);
    assert_eq!(failed, vec![(0, vec![1]), (2, vec![2])]);
    let spec = json!({
        "targets": [ { "type": "local" }, { "type": "ssh", "asset_id": "a" },
                     { "type": "ssh", "asset_id": "b" } ],
        "steps": [
            { "id": "s1", "action": "backup_db", "config": {} },
            { "id": "s2", "action": "notify", "config": {} },
            { "id": "s3", "action": "shell", "config": {} },
        ] });
    let retry = retry_spec_of(&spec, &failed).expect("retry spec");
    let steps = retry["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "成功步骤不重跑");
    assert_eq!(steps[0]["id"], "s1");
    assert_eq!(steps[0]["config"]["targets"].as_array().unwrap().len(), 1);
    assert_eq!(steps[0]["config"]["targets"][0]["asset_id"], "a");
    assert_eq!(steps[1]["config"]["targets"][0]["asset_id"], "b");
    // 旧记录无详情：识别为空，命令层报错不整任务重跑
    assert!(failed_step_targets(&json!({})).is_empty());
    // 目标下标对不上当前定义：拒绝
    assert!(retry_spec_of(&spec, &[(0, vec![9])]).is_none());
}
#[test]
fn s13_metric_sustained_threshold_fires_once() {
    // 持续越界满 60 秒才触发（旧实现永不触发）
    let (e, fire) = metric_step(&json!({}), 95.0, 90.0, 5.0,
        ">", 60, 1000);
    assert!(!fire);
    let (e, fire) = metric_step(&e, 96.0, 90.0, 5.0, ">", 60, 1030);
    assert!(!fire);
    let (e, fire) = metric_step(&e, 96.0, 90.0, 5.0, ">", 60, 1060);
    assert!(fire);
    // 同一 episode 不重复触发
    let (e, fire) = metric_step(&e, 97.0, 90.0, 5.0, ">", 60, 1120);
    assert!(!fire);
    // 回落到迟滞带外恢复，再越界重新计时
    let (e, fire) = metric_step(&e, 80.0, 90.0, 5.0, ">", 60, 1180);
    assert!(!fire);
    assert_eq!(e["fired"], json!(false));
    let (_e, fire) = metric_step(&e, 95.0, 90.0, 5.0, ">", 0, 1240);
    assert!(fire);
}
#[test]
fn notify_template_renders_known_vars_only() {
    let vars = vec![("task.name", "备份".to_string()),
        ("status", "失败".to_string()), ("error", "超时".to_string())];
    assert_eq!(render_notify_template(
        "「{{task.name}}」{{status}}：{{error}} {{unknown}}", &vars),
        "「备份」失败：超时 {{unknown}}");
}
#[test]
fn s13_heartbeat_first_registration_then_timeout() {
    // last_ping=0 首次登记起始点，不立即触发
    let (hb, fire) = heartbeat_step(&json!({}), 1000, 3600);
    assert!(!fire);
    let hb = hb.expect("registered");
    assert_eq!(hb["registered_at"], json!(1000));
    // interval 内不触发，超过后触发一次
    let (none, fire) = heartbeat_step(&hb, 2000, 3600);
    assert!(none.is_none() && !fire);
    let (hb, fire) = heartbeat_step(&hb, 5000, 3600);
    assert!(fire);
    let hb = hb.expect("alerted");
    let (_none, fire) = heartbeat_step(&hb, 6000, 3600);
    assert!(!fire);
    // 有 ping 后按 last_ping 判超时
    let hb = json!({ "last_ping": 10000, "alerted_for": 0,
        "registered_at": 1000 });
    let (_hb, fire) = heartbeat_step(&hb, 14000, 3600);
    assert!(fire);
}
#[test]
fn s13_conn_fanout_same_prev_for_all_tasks() {
    // 同 asset 两个任务共用同一 prev，都能看到迁移
    for _ in 0..2 {
        assert!(conn_transition_fires("online", "offline",
            "offline"));
    }
    assert!(!conn_transition_fires("", "offline", "offline"));
    assert!(!conn_transition_fires("offline", "offline",
        "offline"));
}
#[test]
fn s13_set_path_preserves_cooldown() {
    let mut root = json!({ "cooldown": { "s1": 999 },
        "metric": { "s1:0": { "active": true } } });
    set_path_value(&mut root, &["metric", "s1:0"],
        json!({ "active": false }));
    // 按键更新不整体覆盖，cooldown 保留
    assert_eq!(root.pointer("/cooldown/s1")
        .and_then(|v| v.as_i64()), Some(999));
    assert_eq!(root.pointer("/metric/s1:0/active"),
        Some(&json!(false)));
}
#[test]
fn s17_queue_outcome_classification() {
    use lm_core::TaskStatus;
    assert_eq!(queue_start_outcome(TaskStatus::Queued, "", 0),
        QueueOutcome::Ack);
    assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
        "任务已禁用，取消本次运行", 1), QueueOutcome::Ack);
    assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
        "上次未结束，已排队等待", 99), QueueOutcome::Release);
    assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
        "启动占位持久化失败，拒绝启动：x", 1),
        QueueOutcome::Release);
    assert_eq!(queue_start_outcome(TaskStatus::Cancelled,
        "启动占位持久化失败，拒绝启动：x", QUEUE_MAX_FAILURES),
        QueueOutcome::DeadLetter);
}
#[test]
fn s18_webhook_parse_full_body_and_limits() {
    // body 未读满 Content-Length -> NeedMore，不当完整请求
    let partial = b"POST /hook/s1 HTTP/1.1\r\nContent-Length: 10\r\n\r\n{\"a\":";
    assert_eq!(parse_webhook_request(partial), WebhookParse::NeedMore);
    let full = b"POST /hook/s1?token=t HTTP/1.1\r\nContent-Length: 7\r\nX-LmDesk-Event-Id: e1\r\n\r\n{\"a\":1}";
    match parse_webhook_request(full) {
        WebhookParse::Ok(req) => {
            assert_eq!(req.path, "/hook/s1");
            assert_eq!(req.body, b"{\"a\":1}");
            assert_eq!(webhook_event_id(&req, &json!({})),
                Some("e1".to_string()));
        }
        other => panic!("expected Ok, got {other:?}"),
    }
    // 超上限直接 413，不等读完
    let big = format!("POST /hook/s1 HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        WEBHOOK_MAX_BODY + 1);
    assert!(matches!(parse_webhook_request(big.as_bytes()),
        WebhookParse::Error(413, _)));
    // POST 无 Content-Length -> 411
    let no_cl = b"POST /hook/s1 HTTP/1.1\r\nHost: x\r\n\r\n";
    assert!(matches!(parse_webhook_request(no_cl),
        WebhookParse::Error(411, _)));
    // chunked 完整解码
    let chunked = b"POST /hook/s1 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
    match parse_webhook_request(chunked) {
        WebhookParse::Ok(req) => assert_eq!(req.body, b"hello"),
        other => panic!("expected Ok, got {other:?}"),
    }
}
#[test]
fn s18_webhook_event_dedupe() {
    let mut root = json!({});
    assert!(claim_webhook_event_value(&mut root, "s1", "e1", 100));
    assert!(!claim_webhook_event_value(&mut root, "s1", "e1", 101));
    assert!(claim_webhook_event_value(&mut root, "s2", "e1", 101));
}
#[test]
fn s03_s20_runs_filter_empty_task_id_means_all() {
    let mk = |id: &str, sid: &str| {
        let mut r = lm_core::TaskRecord::new("pipeline", "t");
        r.id = id.into();
        r.source = "schedule".into();
        r.schedule_id = sid.into();
        r
    };
    let runs = vec![mk("a", "s1"), mk("b", "s2"), mk("c", "s1")];
    assert_eq!(filter_schedule_runs(runs.clone(), "", 10).len(), 3);
    let only = filter_schedule_runs(runs, "s1", 10);
    assert_eq!(only.len(), 2);
    assert!(only.iter().all(|r| r.schedule_id == "s1"));
}
