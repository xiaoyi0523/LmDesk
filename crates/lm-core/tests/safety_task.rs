//! SAFE01-06 + TASK01-04 集成测试。
use lm_core::audit::{redact_text, AuditEntry, AuditFilter, AuditResult};
use lm_core::safety::*;
use lm_core::task_center::*;
use lm_core::{AssetStore, Schedule, TaskRecord, TaskStatus};
use std::collections::BTreeMap;

fn temp_store() -> (AssetStore, std::path::PathBuf) {
    let p = std::env::temp_dir().join(format!("lm-safety-{}.db", uuid::Uuid::new_v4()));
    (AssetStore::open(&p, "pw").unwrap(), p)
}

#[test]
fn safe01_production_grant_expiry_and_same_name_targets() {
    let policy = ProtectionPolicy::default();
    // 生产默认只读；测试同名连接可写；显式只读授权也绕不过
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, None, "a", 100),
        WriteDecision::BlockedReadonly);
    assert_eq!(evaluate_write(EnvKind::Test, false, &policy, None, "b", 100),
        WriteDecision::Allowed);
    let grant = WriteGrant::new("a", 100, 10, &policy, "修数据").unwrap();
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "a", 200),
        WriteDecision::AllowedByGrant);
    // 到期回收 + 授权不串到同名另一连接 + 显式只读优先
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "a", 100 + 601),
        WriteDecision::BlockedGrantExpired);
    assert_eq!(evaluate_write(EnvKind::Production, false, &policy, Some(&grant), "b", 200),
        WriteDecision::BlockedReadonly);
    assert_eq!(evaluate_write(EnvKind::Production, true, &policy, Some(&grant), "a", 200),
        WriteDecision::BlockedReadonly);
    assert!(WriteGrant::new("a", 0, 999, &policy, "").is_err());
    assert_ne!(target_label(EnvKind::Production, "订单库", Some("10.0.0.1"), Some("app")),
        target_label(EnvKind::Test, "订单库", Some("10.0.0.2"), Some("app")));
    assert_eq!(env_of_extra(&serde_json::json!({"config":{"env":"生产"}})), EnvKind::Production);
}

#[test]
fn safe02_preview_unknown_rows_stale_and_threshold() {
    let base = ChangePreview { asset_id: "a".into(), asset_name: "订单库".into(),
        env: EnvKind::Production, database: "app".into(), schema: String::new(),
        table: "orders".into(),
        changes: vec![FieldChange { field: "status".into(),
            before: Some("待支付".into()), after: Some("已取消".into()) }],
        delete_count: 3, estimated_rows: None, filter: "id>10".into(), created_at: 1, ..Default::default() };
    assert_eq!(base.estimated_rows_label(), "预计影响行数未知"); // 未知不显示为零
    assert!(base.needs_reconfirm(&ProtectionPolicy::default()));
    let mut changed = base.clone(); changed.filter = "id>20".into();
    assert!(base.is_stale_against(&changed)); // 改筛选旧预览失效
    let mut big = base.clone(); big.estimated_rows = Some(5000); big.delete_count = 0;
    assert!(big.needs_reconfirm(&ProtectionPolicy::default()));
    let mut small = base.clone(); small.estimated_rows = Some(5); small.delete_count = 0;
    assert!(!small.needs_reconfirm(&ProtectionPolicy::default()));
}

#[test]
fn safe03_unified_confirm_defaults() {
    for action in [RiskAction::SqlWrite, RiskAction::TableEdit, RiskAction::Sync,
        RiskAction::RedisOverwrite, RiskAction::FileReplace, RiskAction::ContainerDelete,
        RiskAction::AiTool] {
        let spec = confirm_spec(action, EnvKind::Production, "[生产] 订单库");
        assert!(!spec.default_checked, "{action:?} 默认不得勾选");
        assert!(spec.cancel_means_no_write);
    }
    assert!(confirm_spec(RiskAction::ContainerDelete, EnvKind::Production, "x")
        .require_typed_confirm);
    assert!(!confirm_spec(RiskAction::SqlWrite, EnvKind::Test, "x").require_typed_confirm);
}

#[test]
fn safe04_audit_filter_and_redaction() {
    let (store, path) = temp_store();
    for (result, entry, task) in [(AuditResult::Completed, "sql", "t1"),
        (AuditResult::Partial, "sync", "t2"), (AuditResult::Failed, "sql", "t3"),
        (AuditResult::Cancelled, "file", "t4"), (AuditResult::Unknown, "ai", "t5")] {
        store.audit_append(AuditEntry { project: "灵萌".into(), asset_name: "订单库".into(),
            env: "生产".into(), target: "[生产] 订单库 / app".into(),
            entrypoint: entry.into(), action: "UPDATE orders".into(), result,
            task_id: task.into(),
            detail: "password=hunter2 token: abc123 Bearer xyz789 手机 13812345678".into(),
            ..Default::default() }).unwrap();
    }
    let all = store.audit_list(&AuditFilter::default()).unwrap();
    assert_eq!(all.len(), 5);
    for e in &all {
        assert!(!e.detail.contains("hunter2") && !e.detail.contains("abc123")
            && !e.detail.contains("xyz789"), "{}", e.detail);
    }
    assert_eq!(store.audit_list(&AuditFilter { result: "unknown".into(),
        ..Default::default() }).unwrap().len(), 1);
    assert_eq!(store.audit_list(&AuditFilter { task_id: "t2".into(),
        ..Default::default() }).unwrap()[0].result, AuditResult::Partial);
    assert_eq!(store.audit_list(&AuditFilter { project: "灵萌".into(),
        entrypoint: "sql".into(), ..Default::default() }).unwrap().len(), 2);
    assert!(redact_text("api_key=sk-live-123").contains("***"));
    drop(store); let _ = std::fs::remove_file(path);
}

#[test]
fn safe05_masking_per_exit_and_save_guard() {
    let policy = PrivacyPolicy::default(); // 屏幕默认关（看自己的数据不脱敏），复制/导出/AI 默认开
    let phone = "13812345678";
    assert_eq!(mask_for_exit("phone", phone, DataExit::Screen, &policy), phone);
    let screen_on = PrivacyPolicy { screen: true, ..policy };
    assert_eq!(mask_for_exit("phone", phone, DataExit::Screen, &screen_on), "138****5678");
    assert_eq!(mask_for_exit("phone", phone, DataExit::Copy, &policy), "138****5678");
    assert_eq!(mask_for_exit("phone", phone, DataExit::Ai, &policy), "138****5678");
    assert_eq!(mask_for_exit("phone", phone, DataExit::Export, &policy), "138****5678");
    assert_eq!(mask_value("email", "alice@example.com"), "a***@example.com");
    assert_eq!(mask_for_exit("name", "张三", DataExit::Screen, &policy), "张三");
    assert!(guard_save_masked("phone", phone, "138****5678").is_err());
    assert!(guard_save_masked("phone", phone, "13900001111").is_ok());
}

#[test]
fn safe06_recovery_conflict_and_unsupported() {
    let snap = vec![RowSnapshot {
        primary_key: BTreeMap::from([("id".into(), "1".into())]),
        values: BTreeMap::from([("status".into(), Some("待支付".into()))]) }];
    let after = BTreeMap::from([("status".into(), Some("已取消".into()))]);
    let ok = recovery_plan(RecoverySupport::SnapshotRestore, snap.clone(), &after, &after);
    assert!(ok.can_restore());
    let later = BTreeMap::from([("status".into(), Some("已退款".into()))]);
    let conflict = recovery_plan(RecoverySupport::SnapshotRestore, snap.clone(), &after, &later);
    assert!(!conflict.can_restore() && conflict.conflicts == ["status"]);
    let unsupported = recovery_plan(RecoverySupport::Unsupported, snap, &after, &after);
    assert!(!unsupported.can_restore());
    assert!(RecoverySupport::Unsupported.pre_execution_note().contains("不支持回滚"));
}

#[test]
fn task01_02_records_actions_and_isolation() {
    let (store, path) = temp_store();
    let mut a = TaskRecord::new("query", "慢查询");
    a.project = "灵萌".into(); a.status = TaskStatus::Running; a.started_at = 100;
    a.supports_pause = true; a.supports_retry = true;
    let mut b = TaskRecord::new("transfer", "上传文件");
    b.project = "其他".into(); b.status = TaskStatus::Failed; b.supports_retry = true;
    let a = store.task_upsert(a).unwrap();
    let b = store.task_upsert(b).unwrap();
    assert_ne!(a.id, b.id);
    assert!(a.available_actions().contains(&"cancel"));
    assert!(b.can_retry() && !b.available_actions().contains(&"pause"));
    assert_eq!(store.task_list(Some("灵萌"), None, 0).unwrap().len(), 1);
    assert_eq!(store.task_clear_finished().unwrap(), 1); // 只清已结束，运行中保留
    assert_eq!(store.task_list(None, None, 0).unwrap().len(), 1);
    drop(store); let _ = std::fs::remove_file(path);
}

#[test]
fn task03_restart_reconcile() {
    let (store, path) = temp_store();
    let mut write = TaskRecord::new("sync", "同步订单");
    write.status = TaskStatus::Running; write.is_write = true; write.supports_retry = true;
    let mut transfer = TaskRecord::new("transfer", "下载备份");
    transfer.status = TaskStatus::Running; transfer.resume_offset = Some(4096);
    transfer.supports_retry = true;
    let mut query = TaskRecord::new("query", "查订单");
    query.status = TaskStatus::Running;
    for t in [write, transfer, query] { store.task_upsert(t).unwrap(); }
    let changed = store.task_reconcile_on_startup().unwrap();
    assert_eq!(changed.len(), 3);
    let by_kind = |k: &str| changed.iter().find(|t| t.kind == k).unwrap().clone();
    assert_eq!(by_kind("sync").status, TaskStatus::Unknown);
    assert!(!by_kind("sync").can_retry()); // 写入未知禁止直接重试
    assert!(by_kind("sync").retry_block_reason().unwrap().contains("核对"));
    assert_eq!(by_kind("transfer").status, TaskStatus::Paused); // 有偏移可续传
    assert_eq!(by_kind("query").status, TaskStatus::Cancelled);
    drop(store); let _ = std::fs::remove_file(path);
}

#[test]
fn task04_schedule_tz_missed_concurrency() {
    let daily = Schedule { id: String::new(), name: "每日备份".into(), kind: "daily".into(),
        interval_minutes: 0, hour: 2, minute: 30, weekday: 0, tz_offset_minutes: 480,
        missed: MissedPolicy::RunOnce, concurrency: ConcurrencyPolicy::SkipIfRunning,
        notify_on_failure: true, enabled: true, payload: serde_json::json!({"action":"backup"}), ..Default::default() };
    // 2026-12-22 00:00 东八区 = 2026-12-21 16:00 UTC
    let after = 1_767_225_600; // 2026-01-01? 用相对校验：下一次须为东八区 02:30
    let next = daily.next_run(after).unwrap();
    assert_eq!((next + 480 * 60).rem_euclid(86400), 2 * 3600 + 30 * 60);
    assert!(next > after && next - after <= 86400);
    assert_eq!(daily.missed_count(after, after + 3 * 86400), 3);
    assert_eq!(daily.catchup_runs(after, after + 3 * 86400), 1);
    let mut skip = daily.clone(); skip.missed = MissedPolicy::Skip;
    assert_eq!(skip.catchup_runs(after, after + 3 * 86400), 0);
    assert!(!daily.should_start(1) && daily.should_start(0));
    let mut parallel = daily.clone(); parallel.concurrency = ConcurrencyPolicy::AllowParallel;
    assert!(parallel.should_start(2));
    assert!(Schedule::EXIT_NOTE.contains("退出后不会执行"));
    // 持久化往返
    let (store, path) = temp_store();
    let saved = store.schedule_upsert(daily).unwrap();
    assert_eq!(store.schedule_list().unwrap()[0].id, saved.id);
    assert!(store.schedule_delete(&saved.id).unwrap());
    drop(store); let _ = std::fs::remove_file(path);
}

#[test]
fn audit_source_filter_and_chain() {
    // 阶段 3 意图审计：confirm-execute 落审计带 source，可按 source 查，
    // 链式哈希含 source 且校验通过；无 source 旧公式记录混排不误报。
    let (store, _p) = temp_store();
    store.audit_append(AuditEntry { entrypoint: "sql".into(),
        action: "UPDATE".into(), result: AuditResult::Completed,
        ..Default::default() }).unwrap();
    store.audit_append(AuditEntry { entrypoint: "scene".into(),
        action: "retry-run".into(), result: AuditResult::Unknown,
        source: "automation-failure:失败下一步".into(),
        detail: "confirm-execute 已派发".into(),
        ..Default::default() }).unwrap();
    store.audit_append(AuditEntry { entrypoint: "scene".into(),
        action: "open-terminal".into(), result: AuditResult::Unknown,
        source: "monitor-alert:监控告警".into(),
        ..Default::default() }).unwrap();
    let f = AuditFilter { source: "automation-failure:失败下一步".into(),
        ..Default::default() };
    let rows = store.audit_list(&f).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, "retry-run");
    assert_eq!(store.audit_count(&f).unwrap(), 1);
    assert_eq!(store.audit_verify_chain().unwrap(), None);
}
