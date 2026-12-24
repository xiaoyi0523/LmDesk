//! 第五轮审计 R03/R04/R10 回归：
//! - R03 任务密钥明文落库（schedule variables secret:true、
//!   task run_detail.resume.vars 普通名）-> SecretRef 分离存储，
//!   raw payload 无原值、审批恢复可取回、轮换/空值保留、
//!   历史/导出脱敏、旧明文迁移。
//! - R04 guard_state 跨连接 CAS：同 expected_version 只有一个成功。
//! - R10 occurrence 原子登记与取消竞态：slot+stub 同事务、
//!   状态转移带条件、崩溃恢复区分未派发/未知/已结束。
use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use lm_core::task_center::*;
use lm_core::*;
use serde_json::json;

struct TempDb(PathBuf);
impl TempDb {
    fn new(tag: &str) -> Self {
        TempDb(std::env::temp_dir().join(format!(
            "lm-core-r03r04r10-{tag}-{}-{}.db",
            std::process::id(), uuid::Uuid::new_v4())))
    }
    fn open(&self) -> AssetStore {
        AssetStore::open(&self.0, "pw").unwrap()
    }
    fn raw_payload(&self, table: &str, id: &str) -> String {
        let conn = rusqlite::Connection::open(&self.0).unwrap();
        conn.query_row(
            &format!("SELECT payload FROM {table} WHERE id=?1"),
            rusqlite::params![id], |r| r.get(0)).unwrap()
    }
    fn raw_file_contains(&self, needle: &str) -> bool {
        // WAL 未合并时原值可能在 -wal 里，一并查
        for suffix in ["", "-wal", "-journal"] {
            let path = format!("{}{suffix}", self.0.display());
            if let Ok(bytes) = std::fs::read(&path) {
                if String::from_utf8_lossy(&bytes).contains(needle) {
                    return true;
                }
            }
        }
        false
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(
                format!("{}{suffix}", self.0.display()));
        }
    }
}

fn pipeline_schedule(secret_value: &str) -> Schedule {
    Schedule {
        id: "sched-secret".into(),
        name: "密钥任务".into(),
        kind: "interval".into(),
        interval_minutes: 60,
        enabled: false,
        payload: json!({ "action": "pipeline", "spec": {
            "targets": [{ "type": "local" }],
            "steps": [{ "id": "a1", "name": "审批", "action": "approval",
                        "config": {} }],
            "variables": {
                "fixture": { "value": secret_value, "secret": true },
                "plain": { "value": "visible", "secret": false } },
            "dependencies": [] } }),
        ..Default::default()
    }
}

#[test]
fn r03_schedule_secret_not_in_raw_payload_and_resolvable() {
    let db = TempDb::new("sched");
    let store = db.open();
    let saved = store.schedule_upsert(
        pipeline_schedule("fixture-secret-value-1")).unwrap();
    // raw bytes 不含原值，只留 SecretRef
    let raw = db.raw_payload("schedules", &saved.id);
    assert!(!raw.contains("fixture-secret-value-1"), "{raw}");
    assert!(raw.contains("secret_ref"), "{raw}");
    assert!(raw.contains("visible"), "非密钥变量应保留: {raw}");
    assert!(!db.raw_file_contains("fixture-secret-value-1"),
        "库文件/WAL 不得含密钥原值");
    // 列表是引用形态，执行取回原值
    let listed = store.schedule_list().unwrap();
    assert!(!listed[0].payload.to_string()
        .contains("fixture-secret-value-1"));
    let resolved = store.schedule_get_resolved(&saved.id)
        .unwrap().unwrap();
    assert_eq!(resolved.payload
        .pointer("/spec/variables/fixture/value").unwrap(),
        "fixture-secret-value-1");
    // 空值回存（前端不回显）保留已有密钥
    let mut edit = listed[0].clone();
    edit.name = "改名".into();
    store.schedule_upsert(edit).unwrap();
    let resolved = store.schedule_get_resolved(&saved.id)
        .unwrap().unwrap();
    assert_eq!(resolved.payload
        .pointer("/spec/variables/fixture/value").unwrap(),
        "fixture-secret-value-1");
    // 轮换：新值更新同一引用，raw 仍无明文
    store.schedule_upsert(
        pipeline_schedule("fixture-secret-value-2")).unwrap();
    let raw = db.raw_payload("schedules", &saved.id);
    assert!(!raw.contains("fixture-secret-value-2"), "{raw}");
    let resolved = store.schedule_get_resolved(&saved.id)
        .unwrap().unwrap();
    assert_eq!(resolved.payload
        .pointer("/spec/variables/fixture/value").unwrap(),
        "fixture-secret-value-2");
    // 导出/历史剥离：无原值也无引用
    let (clean, _) = lm_core::schedule_logic::strip_secrets(
        &serde_json::to_value(&resolved).unwrap());
    let text = clean.to_string();
    assert!(!text.contains("fixture-secret-value-2"), "{text}");
    assert!(!text.contains("secret_ref"), "{text}");
}

#[test]
fn r03_resume_vars_plain_name_not_in_raw_payload_and_resolvable() {
    let db = TempDb::new("resume");
    let store = db.open();
    let mut task = TaskRecord::new("pipeline", "等审批");
    task.status = TaskStatus::Paused;
    task.schedule_id = "sched-secret".into();
    task.payload = json!({ "action": "pipeline", "run_detail": {
        "variables": { "fixture": "resume-secret-value", "ok": "1" },
        "resume": { "step_index": 0, "step_id": "a1",
            "vars": { "fixture": "resume-secret-value",
                      "count": 3 } },
        "waiting_approval": { "step_index": 0 } } });
    let saved = store.task_upsert(task).unwrap();
    let raw = db.raw_payload("task_records", &saved.id);
    assert!(!raw.contains("resume-secret-value"), "{raw}");
    assert!(raw.contains("secret_ref"), "{raw}");
    assert!(!db.raw_file_contains("resume-secret-value"));
    // 历史展示形态无原值，展示变量同名掩码
    let listed = store.task_get(&saved.id).unwrap().unwrap();
    assert!(!listed.payload.to_string().contains("resume-secret-value"));
    assert_eq!(listed.payload
        .pointer("/run_detail/variables/fixture").unwrap(), "***");
    // 审批恢复取回原值（含非字符串变量）
    let resolved = store.task_get_resolved(&saved.id).unwrap().unwrap();
    assert_eq!(resolved.payload
        .pointer("/run_detail/resume/vars/fixture").unwrap(),
        "resume-secret-value");
    assert_eq!(resolved.payload
        .pointer("/run_detail/resume/vars/count").unwrap(), 3);
}

#[test]
fn r03_legacy_plaintext_migrated_on_read() {
    let db = TempDb::new("legacy");
    {
        let store = db.open();
        store.schedule_upsert(pipeline_schedule("x")).unwrap();
        // 模拟旧版明文 payload 直接落库
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        let legacy = serde_json::to_string(
            &pipeline_schedule("legacy-plain-secret")).unwrap();
        conn.execute("UPDATE schedules SET payload=?1 WHERE id='sched-secret'",
            rusqlite::params![legacy]).unwrap();
        conn.execute("DELETE FROM meta WHERE key='secret_ref_migration_v1'",
            []).unwrap();
    }
    let store = db.open();
    let _ = store.schedule_list().unwrap();
    let raw = db.raw_payload("schedules", "sched-secret");
    assert!(!raw.contains("legacy-plain-secret"), "{raw}");
    let resolved = store.schedule_get_resolved("sched-secret")
        .unwrap().unwrap();
    assert_eq!(resolved.payload
        .pointer("/spec/variables/fixture/value").unwrap(),
        "legacy-plain-secret");
}

#[test]
fn r04_guard_cas_two_connections_only_one_wins() {
    let db = TempDb::new("cas");
    let a = db.open();
    let v1 = a.guard_state_set("schedule_state",
        json!({ "n": 1 }), None).unwrap();
    assert_eq!(v1.version, 1);
    // 两个独立连接同 expected_version 并发提交，只有一个成功
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for tag in ["a", "b"] {
        let path = db.0.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let store = AssetStore::open(&path, "pw").unwrap();
            barrier.wait();
            store.guard_state_set("schedule_state",
                json!({ "winner": tag }), Some(1))
                .map(|s| s.version)
                .map_err(|e| format!("{e:?}"))
        }));
    }
    let results: Vec<_> = handles.into_iter()
        .map(|h| h.join().unwrap()).collect();
    let wins = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(wins, 1, "同 expected_version 只能一个成功: {results:?}");
    let loser = results.iter().find(|r| r.is_err()).unwrap();
    assert!(loser.as_ref().unwrap_err().contains("Conflict"),
        "失败须是真冲突类型: {loser:?}");
    let current = a.guard_state_get("schedule_state").unwrap().unwrap();
    assert_eq!(current.version, 2);
    // 原子读-改-写并发递增不丢更新
    let mut handles = Vec::new();
    for _ in 0..2 {
        let path = db.0.clone();
        handles.push(std::thread::spawn(move || {
            let store = AssetStore::open(&path, "pw").unwrap();
            for _ in 0..10 {
                store.guard_state_update("schedule_state", |root| {
                    let n = root.get("counter")
                        .and_then(|v| v.as_i64()).unwrap_or(0);
                    root["counter"] = json!(n + 1);
                }).unwrap();
            }
        }));
    }
    for h in handles { h.join().unwrap(); }
    let current = a.guard_state_get("schedule_state").unwrap().unwrap();
    assert_eq!(current.value["counter"], 20);
}

fn run_stub(schedule_id: &str) -> TaskRecord {
    let mut t = TaskRecord::new("pipeline", "occurrence");
    t.source = "schedule".into();
    t.schedule_id = schedule_id.into();
    t.status = TaskStatus::Queued;
    t.is_write = true;
    t
}

#[test]
fn r10_occurrence_atomic_register_and_duplicate() {
    let db = TempDb::new("occ");
    let store = db.open();
    let stub = run_stub("s1");
    let now = 1_800_000_000;
    // slot + stub 同事务登记
    assert_eq!(store.occurrence_register("s1", 1000, "claimed",
        Some(&stub), None, "proc-a", 120, false, now).unwrap(),
        OccurrenceRegister::Claimed);
    assert!(store.task_get(&stub.id).unwrap().is_some());
    assert_eq!(store.occurrence_cursor("s1").unwrap(), 1000);
    // 同 slot 重复登记被唯一键挡住，不产生第二个 stub
    let stub2 = run_stub("s1");
    match store.occurrence_register("s1", 1000, "claimed",
        Some(&stub2), None, "proc-b", 120, false, now).unwrap() {
        OccurrenceRegister::AlreadyExists { run_id, .. } =>
            assert_eq!(run_id, stub.id),
        other => panic!("应 AlreadyExists，实际 {other:?}"),
    }
    assert!(store.task_get(&stub2.id).unwrap().is_none());
    // 活跃运行存在时新 slot 领取被挡（未登记，可改登记 queued）
    let stub3 = run_stub("s1");
    assert!(matches!(store.occurrence_register("s1", 2000, "claimed",
        Some(&stub3), None, "proc-a", 120, false, now).unwrap(),
        OccurrenceRegister::ActiveExists(_)));
    let mut queued_stub = run_stub("s1");
    queued_stub.status = TaskStatus::Cancelled;
    assert_eq!(store.occurrence_register("s1", 2000, "queued",
        Some(&queued_stub), Some(("time", &json!({ "scheduled_at": 2000 }))),
        "proc-a", 120, false, now).unwrap(),
        OccurrenceRegister::Claimed);
    // queue 行与 occurrence 同事务落库
    let claimed = store.schedule_queue_claim(10, 60, now).unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].extra["scheduled_at"], 2000);
    // 排队消费推进 queued -> claimed（新 stub）
    let stub4 = run_stub("s1");
    // 先结束第一个运行释放活跃占用
    store.task_transition_status(&stub.id, TaskStatus::Queued,
        TaskStatus::Completed).unwrap();
    assert_eq!(store.occurrence_register("s1", 2000, "claimed",
        Some(&stub4), None, "proc-a", 120, false, now).unwrap(),
        OccurrenceRegister::Claimed);
}

#[test]
fn r10_occurrence_crash_recovery_classification() {
    let db = TempDb::new("recover");
    let store = db.open();
    let now = 1_800_000_000;
    // 未派发 + 租约过期 -> recoverable 可重派
    let stub = run_stub("s-undispatched");
    store.occurrence_register("s-undispatched", 1000, "claimed",
        Some(&stub), None, "dead-proc", 30, false, now - 1000).unwrap();
    // 已派发 + 租约过期 -> unknown，禁止自动重跑
    let stub2 = run_stub("s-dispatched");
    store.occurrence_register("s-dispatched", 1000, "claimed",
        Some(&stub2), None, "dead-proc", 30, false, now - 1000).unwrap();
    assert!(store.occurrence_mark_dispatched(&stub2.id, "dead-proc")
        .unwrap());
    // 已结束 -> finished 收尾
    let stub3 = run_stub("s-done");
    store.occurrence_register("s-done", 1000, "claimed",
        Some(&stub3), None, "dead-proc", 30, false, now - 1000).unwrap();
    store.task_transition_status(&stub3.id, TaskStatus::Queued,
        TaskStatus::Completed).unwrap();
    // 租约未过期 -> 不动
    let stub4 = run_stub("s-alive");
    store.occurrence_register("s-alive", 1000, "claimed",
        Some(&stub4), None, "alive-proc", 3600, false, now).unwrap();

    let recovery = store.occurrence_recover(now).unwrap();
    let action = |id: &str| recovery.iter()
        .find(|r| r.schedule_id == id).map(|r| r.action.as_str());
    assert_eq!(action("s-undispatched"), Some("redispatch"));
    assert_eq!(action("s-dispatched"), Some("unknown"));
    assert_eq!(action("s-done"), Some("finished"));
    assert_eq!(action("s-alive"), None);
    // 已派发写任务 stub 落 unknown
    assert_eq!(store.task_get(&stub2.id).unwrap().unwrap().status,
        TaskStatus::Unknown);
    // 未派发可同 stub 重新 claim 重派
    assert_eq!(store.occurrence_register("s-undispatched", 1000,
        "claimed", Some(&stub), None, "new-proc", 120, false, now)
        .unwrap(), OccurrenceRegister::Claimed);
    // 重派后再次恢复不再重复报告（租约有效）
    let recovery = store.occurrence_recover(now).unwrap();
    assert!(!recovery.iter().any(|r| r.schedule_id == "s-undispatched"));
}

#[test]
fn r10_guarded_write_never_overwrites_cancelled_or_other_owner() {
    let db = TempDb::new("guarded");
    let store = db.open();
    let stub = run_stub("s1");
    let now = 1_800_000_000;
    store.occurrence_register("s1", 1000, "claimed", Some(&stub),
        None, "proc-a", 3600, false, now).unwrap();
    // 旧 worker（owner 不符且租约活跃）写被挡
    let mut stale = stub.clone();
    stale.status = TaskStatus::Running;
    assert!(store.task_upsert_guarded(stale.clone(), Some("proc-b"))
        .unwrap().is_none());
    // 持有者可写
    assert!(store.task_upsert_guarded(stale, Some("proc-a"))
        .unwrap().is_some());
    // 取消后旧状态不得覆盖
    assert!(store.task_transition_status_owned(&stub.id,
        TaskStatus::Running, TaskStatus::Cancelled, "proc-b", now)
        .unwrap());
    let mut stale = stub.clone();
    stale.status = TaskStatus::Running;
    assert!(store.task_upsert_guarded(stale, Some("proc-a"))
        .unwrap().is_none());
    assert_eq!(store.task_get(&stub.id).unwrap().unwrap().status,
        TaskStatus::Cancelled);
    // 条件转移：from 状态不符不生效；owner 不符不生效
    assert!(!store.occurrence_transition("s1", 1000,
        &["queued"], "cancelled", Some("finished"), None).unwrap());
    assert!(!store.occurrence_transition("s1", 1000,
        &["claimed"], "cancelled", Some("finished"),
        Some("proc-b")).unwrap());
    assert!(store.occurrence_transition("s1", 1000,
        &["claimed"], "cancelled", Some("finished"),
        Some("proc-a")).unwrap());
}
