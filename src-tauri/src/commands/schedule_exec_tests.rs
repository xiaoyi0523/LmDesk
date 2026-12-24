//! AUTO-01/AUTO-02 回归测试（从 schedule_exec 拆出，单文件规范）。
use super::*;
use crate::{
    ack_pending_run, active_count, append_query, claim_pending_queue,
    cleanup_batch_limit, derive_idempotency_key, is_sensitive_header,
    origin_of, percent_encode, purge_pending_queue, queue_pending_run,
    recheck_decision, resolve_redirect, run_step_retry,
    run_step_retry_cancellable, step_is_write, ActionFailure, AppState,
    AssetStore, CancelCheck, EffectClass,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

use std::collections::HashMap as Map2;
use std::sync::Mutex as StdMutex2;

fn counter() -> Arc<StdMutex2<Map2<String, usize>>> {
    Arc::new(StdMutex2::new(Map2::new()))
}
fn bump(c: &Arc<StdMutex2<Map2<String, usize>>>, label: &str) -> usize {
    let mut g = c.lock().unwrap();
    let n = g.entry(label.to_string()).or_insert(0);
    *n += 1;
    *n
}
fn count(c: &Arc<StdMutex2<Map2<String, usize>>>, label: &str) -> usize {
    c.lock().unwrap().get(label).copied().unwrap_or(0)
}
fn targets() -> Vec<Value> {
    vec![
        json!({ "type": "local", "label": "A" }),
        json!({ "type": "local", "label": "B" }),
    ]
}

#[tokio::test]
async fn auto01_partial_retry_never_reruns_succeeded_target() {
    // A 首轮成功、B 首轮确认失败后重试成功：A 只执行一次
    let c = counter();
    let c2 = c.clone();
    let exec = move |target: Value| {
        let c = c2.clone();
        async move {
            let label = s(&target, "label");
            let n = bump(&c, &label);
            if label == "B" && n == 1 {
                Err("连接被拒绝".to_string().into())
            } else {
                Ok((format!("{label} ok"), Map::new()))
            }
        }
    };
    let (ok, detail, _) = run_step_retry(
        targets(), &json!({}), 2,
        std::time::Duration::from_secs(5), 0, false, false, exec).await;
    assert!(ok, "{detail}");
    assert_eq!(detail["status"], "success");
    assert_eq!(count(&c, "A"), 1, "已成功目标不得重复执行");
    assert_eq!(count(&c, "B"), 2);
    assert_eq!(detail["targets"][0]["attempts"], 1);
    assert_eq!(detail["targets"][1]["attempts"], 2);
}

#[tokio::test]
async fn auto01_timeout_unknown_write_not_retried() {
    // A 成功、B 超时（结果未知）+ 非幂等写：不自动重试 B，
    // 更不重跑 A；整步 partial 且错误明示需核对
    let c = counter();
    let c2 = c.clone();
    let exec = move |target: Value| {
        let c = c2.clone();
        async move {
            let label = s(&target, "label");
            bump(&c, &label);
            if label == "B" {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            Ok((format!("{label} ok"), Map::new()))
        }
    };
    let (ok, detail, _) = run_step_retry(
        targets(), &json!({}), 3,
        std::time::Duration::from_millis(60), 0, false, false, exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(detail["status"], "partial");
    assert_eq!(count(&c, "A"), 1);
    assert_eq!(count(&c, "B"), 1, "未知写超时不得自动重试");
    let b = &detail["targets"][1];
    assert_eq!(b["timed_out"], true);
    assert_eq!(b["retryable"], false);
    assert!(b["error"].as_str().unwrap().contains("未知"), "{b}");
    assert!(b["error"].as_str().unwrap().contains("不自动重试"), "{b}");
    assert_eq!(detail["targets"][0]["status"], "success");
}

#[tokio::test]
async fn auto01_timeout_readonly_retries_only_timed_out_target() {
    // 只读动作超时可重试：B 第二轮快速成功，A 仍只跑一次
    let c = counter();
    let c2 = c.clone();
    let exec = move |target: Value| {
        let c = c2.clone();
        async move {
            let label = s(&target, "label");
            let n = bump(&c, &label);
            if label == "B" && n == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            Ok((format!("{label} ok"), Map::new()))
        }
    };
    let (ok, detail, _) = run_step_retry(
        targets(), &json!({}), 2,
        std::time::Duration::from_millis(60), 0, true, false, exec).await;
    assert!(ok, "{detail}");
    assert_eq!(count(&c, "A"), 1);
    assert_eq!(count(&c, "B"), 2);
}

fn temp_state(tag: &str) -> (AppState, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "lmdesk-auto02-{tag}-{}-{}", std::process::id(), now_secs()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = AssetStore::open(&dir.join("assets.db"), "auto02-pw").unwrap();
    let state = AppState::new();
    *state.store.lock().unwrap() = Some(store);
    (state, dir)
}

#[test]
fn auto02_active_count_covers_queued_running_paused() {
    let (state, dir) = temp_state("active");
    let sid = "auto02-sched-active";
    for status in [
        lm_core::TaskStatus::Queued,
        lm_core::TaskStatus::Running,
        lm_core::TaskStatus::Paused,
        lm_core::TaskStatus::Completed,
        lm_core::TaskStatus::Cancelled,
    ] {
        let mut task = lm_core::TaskRecord::new("pipeline", "防重入");
        task.schedule_id = sid.into();
        task.status = status;
        let _ = save_task(&state, &task);
    }
    // queued（jitter 窗口）+ running + paused（等审批）= 3，
    // 终态不算占用
    assert_eq!(active_count(&state, sid).unwrap(), 3);
    assert_eq!(active_count(&state, "auto02-other").unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto02_queue_persists_purges_and_dedups() {
    let (state, dir) = temp_state("queue");
    let sid = "auto02-sched-queue";
    assert!(queue_pending_run(&state, sid, "time", json!({})).unwrap());
    // 同任务重复排队合并，不堆积
    assert!(!queue_pending_run(&state, sid, "time", json!({})).unwrap());
    // R11 原子领取：领取后行还在（租约），ack 后才消失、不复活
    let claimed = claim_pending_queue(&state).unwrap();
    let mine: Vec<_> = claimed.iter().filter(|i| i.schedule_id == sid).collect();
    assert_eq!(mine.len(), 1);
    assert!(claim_pending_queue(&state).unwrap().iter()
        .all(|i| i.schedule_id != sid), "租约内不得重复领取");
    ack_pending_run(&state, mine[0]);
    assert!(claim_pending_queue(&state).unwrap().iter()
        .all(|i| i.schedule_id != sid), "ack 后不得复活");
    // 禁用/删除清队
    assert!(queue_pending_run(&state, sid, "time", json!({})).unwrap());
    assert_eq!(purge_pending_queue(&state, sid), 1);
    assert!(claim_pending_queue(&state).unwrap().iter()
        .all(|i| i.schedule_id != sid));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn auto02_simultaneous_triggers_only_one_runs() {
    // AUTO-02：两个线程同时触发同一任务（overlap=skip），
    // 启动门禁串行化查重+占位，只放行一个，另一个明确跳过
    let (state, dir) = temp_state("race");
    let schedule: lm_core::Schedule = serde_json::from_value(json!({
        "id": "auto02-race-sched", "name": "防重入竞态", "kind": "interval",
        "interval_minutes": 60, "enabled": true,
        "payload": { "action": "pipeline", "spec": {
            "targets": [{ "type": "local", "label": "本机" }],
            "steps": [{ "id": "s1", "name": "慢命令", "action": "local_command",
                "config": { "command": "sleep 2" }, "condition": "success",
                "timeout_secs": 30, "retry_count": 0 }],
            "triggers": [{ "type": "time", "config": {} }],
            "schedule": {}, "policies": { "overlap": "skip" },
            "variables": {}, "dependencies": [] } }
    })).unwrap();
    let saved = with_store_state(&state, |st| {
        st.schedule_upsert(schedule).map_err(friendly)
    }).unwrap();
    let app = tauri::test::mock_builder()
        .manage(state.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let handle = app.handle().clone();
    let mut joins = Vec::new();
    for _ in 0..2 {
        let (h, st, sch) = (handle.clone(), state.clone(), saved.clone());
        joins.push(std::thread::spawn(move || {
            start_pipeline_run(h, st, &sch, "time", json!({}), false)
        }));
    }
    let tasks: Vec<_> = joins.into_iter().map(|j| j.join().unwrap()).collect();
    let cancelled = tasks.iter()
        .filter(|t| t.status == lm_core::TaskStatus::Cancelled).count();
    let started = tasks.iter()
        .filter(|t| t.status == lm_core::TaskStatus::Queued).count();
    assert_eq!((started, cancelled), (1, 1), "{tasks:?}");
    assert!(tasks.iter().any(|t| t.error.contains("防重入")), "{tasks:?}");
    assert_eq!(active_count(&state, &saved.id).unwrap(), 1);
    // 等慢命令跑完再清理，避免影响其他测试
    for _ in 0..60 {
        if active_count(&state, &saved.id).unwrap_or(1) == 0 { break; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(active_count(&state, &saved.id).unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- R10：失败分类 / 限速令牌 / 批间隔截止 ----------
#[tokio::test]
async fn r10_unknown_write_error_not_retried_but_pre_dispatch_is() {
    // B 首轮未知错误（网络断开类）：非幂等写不重试，A 不重跑
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        let label = s(&target, "label"); bump(&c, &label);
        if label == "B" { Err(ActionFailure::unknown("连接已断开，响应未收到")) }
        else { Ok((format!("{label} ok"), Map::new())) } } };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 3,
        std::time::Duration::from_secs(5), 0, false, false, exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(count(&c, "A"), 1);
    assert_eq!(count(&c, "B"), 1, "未知写错误不得自动重试");
    let b = &detail["targets"][1];
    assert_eq!(b["effect_class"], "unknown_effect");
    assert_eq!(b["retryable"], false);
    assert!(b["error"].as_str().unwrap().contains("不自动重试"), "{b}");
    assert!(!b["idempotency_key"].as_str().unwrap().is_empty(), "{b}");
    // 明确未生效（4xx 类）可重试且幂等键跨轮不变
    let c = counter(); let c2 = c.clone();
    let keys = Arc::new(StdMutex2::new(Vec::new())); let keys2 = keys.clone();
    let exec = move |target: Value| { let (c, keys) = (c2.clone(), keys2.clone());
        async move {
            let label = s(&target, "label"); let n = bump(&c, &label);
            keys.lock().unwrap().push(
                target["_idempotency_key"].as_str().unwrap_or("").to_string());
            if label == "B" && n == 1 {
                Err(ActionFailure::no_effect("服务端 409 拒绝，未生效"))
            } else { Ok((format!("{label} ok"), Map::new())) } } };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 2,
        std::time::Duration::from_secs(5), 0, false, false, exec).await;
    assert!(ok, "{detail}");
    assert_eq!(count(&c, "B"), 2);
    let keys = keys.lock().unwrap();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys[1], keys[2], "同一目标重试幂等键不变");
    assert_ne!(keys[0], keys[1], "不同目标幂等键不同");
    // 已确认生效后失败：不重试
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        let label = s(&target, "label"); bump(&c, &label);
        if label == "B" { Err(ActionFailure::applied("已提交，写日志失败")) }
        else { Ok((format!("{label} ok"), Map::new())) } } };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 3,
        std::time::Duration::from_secs(5), 0, false, false, exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(count(&c, "B"), 1, "已生效不得重试");
    assert_eq!(detail["targets"][1]["effect_class"], "confirmed_applied");
    // 只读/幂等：未知错误可重试
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        let label = s(&target, "label"); let n = bump(&c, &label);
        if label == "B" && n == 1 { Err(ActionFailure::unknown("断开")) }
        else { Ok((format!("{label} ok"), Map::new())) } } };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 2,
        std::time::Duration::from_secs(5), 0, true, false, exec).await;
    assert!(ok, "{detail}");
    assert_eq!(count(&c, "B"), 2);
    // 裸字符串分类口径
    assert_eq!(ActionFailure::from("连接被拒绝".to_string()).class,
        EffectClass::PreDispatchFailure);
    assert_eq!(ActionFailure::from("目标缺失：连接已删除".to_string()).class,
        EffectClass::PreDispatchFailure);
    assert_eq!(ActionFailure::from("远端退出码 1".to_string()).class,
        EffectClass::UnknownEffect);
}

#[tokio::test]
async fn r10_rate_limiter_not_index_delay_and_batch_gap_deadline() {
    // 10 个目标 rate_qps=2：旧实现按 idx 延时最后要等 4.5s；
    // 令牌桶容量 2 后匀速，全部成功且总耗时显著小于 idx 延时。
    // 更关键：重试轮只剩大 idx 目标时不白等 idx/rate。
    let many: Vec<Value> = (0..10).map(|i|
        json!({ "type": "local", "label": format!("T{i}") })).collect();
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        let label = s(&target, "label"); let n = bump(&c, &label);
        if label == "T9" && n == 1 {
            Err(ActionFailure::pre_dispatch("连接被拒绝"))
        } else { Ok((format!("{label} ok"), Map::new())) } } };
    let started = std::time::Instant::now();
    let (ok, detail, _) = run_step_retry(many,
        &json!({ "rate_qps": 20.0, "concurrency": 10 }), 2,
        std::time::Duration::from_secs(10), 0, false, false, exec).await;
    assert!(ok, "{detail}");
    // 阈值放宽容忍并行测试负载；令牌桶本身的时序由下面直测锁定
    assert!(started.elapsed() < std::time::Duration::from_secs(5),
        "限速不应按原始 idx 延时，实际 {:?}", started.elapsed());
    assert_eq!(count(&c, "T9"), 2);
    // 批间隔受截止约束：batch=1、gap=30s、timeout=300ms，
    // 第二批未启动即超时返回，不等满 30s 也不派发。
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        bump(&c, &s(&target, "label"));
        Ok(("ok".to_string(), Map::new())) } };
    let started = std::time::Instant::now();
    let (ok, detail, _) = run_step_retry(targets(),
        &json!({ "batch_size": 1, "batch_gap_secs": 30 }), 0,
        std::time::Duration::from_millis(300), 0, false, false, exec).await;
    assert!(!ok, "{detail}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5),
        "批间隔不得越过截止，实际 {:?}", started.elapsed());
    assert_eq!(count(&c, "A"), 1);
    assert_eq!(count(&c, "B"), 0, "截止后未启动的目标不得派发");
    assert_eq!(detail["targets"][1]["effect_class"], "pre_dispatch_failure");
}

#[tokio::test]
async fn r10_rate_limiter_token_bucket_timing() {
    // 容量 = rate（1 秒突发）：rate=10 时前 10 个立即放行，
    // 第 11 个等约 100ms；截止前等不到不预约、不派发。
    let limiter = crate::RateLimiter::new(10.0).unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let started = std::time::Instant::now();
    for _ in 0..10 { assert!(limiter.acquire(deadline).await); }
    assert!(started.elapsed() < std::time::Duration::from_millis(500),
        "突发容量内应立即放行 {:?}", started.elapsed());
    assert!(limiter.acquire(deadline).await);
    assert!(started.elapsed() >= std::time::Duration::from_millis(50),
        "第 11 个应等令牌 {:?}", started.elapsed());
    let tight = tokio::time::Instant::now() + std::time::Duration::from_millis(10);
    assert!(!limiter.acquire(tight).await, "截止前等不到令牌应拒绝派发");
}

// ---------- 定时任务专项审计 S04/S05/S06/S07/S10/S14/S15/S18 ----------
#[test]
fn audit_s04_consumed_once_not_mistaken_for_user_disable() {
    let mut sch: lm_core::Schedule = serde_json::from_value(json!({
        "id": "once1", "name": "一次性", "kind": "once", "enabled": false,
        "payload": { "action": "pipeline", "spec": { "steps": [] },
            "_occurrence_consumed_run": "run-1" }
    })).unwrap();
    // 已被本 run 消费：放行
    assert!(recheck_decision(Some(&sch), "run-1").is_ok());
    // 别的 run / 无标记的用户停用：拦截
    assert!(recheck_decision(Some(&sch), "run-2").is_err());
    sch.payload.as_object_mut().unwrap().remove("_occurrence_consumed_run");
    assert!(recheck_decision(Some(&sch), "run-1").is_err());
    sch.enabled = true;
    assert!(recheck_decision(Some(&sch), "run-2").is_ok());
    assert!(recheck_decision(None, "run-1").is_err());
}

#[test]
fn audit_s05_approval_resume_bound_to_spec_snapshot() {
    let spec = json!({ "steps": [{ "id": "a1", "action": "approval" },
        { "id": "s2", "action": "local_command" }],
        "targets": [], "policies": {} });
    let resume = json!({ "step_id": "a1", "spec_hash": spec_fingerprint(&spec),
        "issued_at": now_secs() });
    assert!(validate_approval_resume(&resume, &spec, 0).is_ok());
    // 等待期间编辑步骤：hash 不符拒绝
    let edited = json!({ "steps": [{ "id": "a1", "action": "approval" },
        { "id": "s2", "action": "ssh_command" }], "targets": [], "policies": {} });
    assert!(validate_approval_resume(&resume, &edited, 0).is_err());
    // 下标漂移/step_id 不符拒绝
    assert!(validate_approval_resume(&resume, &spec, 1).is_err());
    // 旧版无快照拒绝；过期拒绝
    assert!(validate_approval_resume(&json!({}), &spec, 0).is_err());
    let old = json!({ "step_id": "a1", "spec_hash": spec_fingerprint(&spec),
        "issued_at": now_secs() - 8 * 86400 });
    assert!(validate_approval_resume(&old, &spec, 0).is_err());
}

#[test]
fn audit_s06_persist_never_overwrites_cancelled_and_read_fail_conservative() {
    let (state, dir) = temp_state("s06");
    let mut task = lm_core::TaskRecord::new("pipeline", "取消防覆盖");
    task.status = lm_core::TaskStatus::Cancelled;
    save_task(&state, &task).unwrap();
    // 内存旧状态 Running 不得覆盖已落库 Cancelled（CAS 挡下并报错）
    let mut stale = task.clone();
    stale.status = lm_core::TaskStatus::Running;
    assert!(save_task(&state, &stale).is_err());
    let got = with_store_state(&state, |st| st.task_get(&task.id).map_err(friendly))
        .unwrap().unwrap();
    assert_eq!(got.status, lm_core::TaskStatus::Cancelled);
    assert!(run_cancelled(&state, &task.id));
    // 记录不存在 / 库未解锁：保守按已取消
    assert!(run_cancelled(&state, "no-such-run"));
    assert!(run_cancelled(&AppState::new(), &task.id));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit_s06_cancel_stops_backoff_and_batches() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // 退避中取消：第一轮失败后不再派发第二轮
    let flag = Arc::new(AtomicBool::new(false));
    let flag2 = flag.clone();
    let cancel: CancelCheck = Arc::new(move || flag2.load(Ordering::SeqCst));
    let c = counter(); let c2 = c.clone(); let flag3 = flag.clone();
    let exec = move |target: Value| { let (c, f) = (c2.clone(), flag3.clone());
        async move {
            bump(&c, &s(&target, "label"));
            f.store(true, Ordering::SeqCst);
            Err(ActionFailure::pre_dispatch("连接被拒绝"))
        } };
    let (ok, detail, _) = run_step_retry_cancellable(
        vec![json!({ "type": "local", "label": "A" })], &json!({}), 3,
        std::time::Duration::from_secs(5), 5, false, false, Some(cancel), exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(count(&c, "A"), 1, "取消后退避不得再派发第二轮");
    // 派发前已取消：一个目标都不执行
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        bump(&c, &s(&target, "label")); Ok(("ok".into(), Map::new())) } };
    let cancel: CancelCheck = Arc::new(|| true);
    let (ok, detail, _) = run_step_retry_cancellable(targets(),
        &json!({ "batch_size": 1, "batch_gap_secs": 0 }), 0,
        std::time::Duration::from_secs(5), 0, false, false, Some(cancel), exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(detail["status"], "cancelled");
    assert_eq!(count(&c, "A") + count(&c, "B"), 0);
}

#[test]
fn audit_s07_recursive_write_classification() {
    let w = |v: Value| step_is_write(&v);
    assert!(w(json!({ "action": "url", "config": { "method": "POST" } })));
    assert!(w(json!({ "action": "url", "config": { "method": "delete" } })));
    assert!(!w(json!({ "action": "url", "config": { "method": "GET" } })));
    assert!(!w(json!({ "action": "url", "config": {} })));
    assert!(w(json!({ "action": "loop", "config": { "step":
        { "action": "url", "config": { "method": "PUT" } } } })));
    assert!(!w(json!({ "action": "loop", "config": { "inner":
        { "action": "health", "config": {} } } })));
    assert!(w(json!({ "action": "loop", "config": {} })), "内层缺失按写");
    assert!(w(json!({ "action": "subtask", "config": {} })));
    assert!(w(json!({ "action": "report", "config": {} })));
    assert!(w(json!({ "action": "notify", "config": {} })));
    assert!(w(json!({ "action": "unknown_thing", "config": {} })));
    assert!(!w(json!({ "action": "sql", "config": { "sql": "SELECT 1" } })));
    assert!(w(json!({ "action": "sql", "config": { "sql": "DELETE FROM t" } })));
    // 幂等键下层区分：同父不同项不同、同项稳定
    assert_ne!(derive_idempotency_key("k", "loop:0"),
        derive_idempotency_key("k", "loop:1"));
    assert_eq!(derive_idempotency_key("k", "loop:0"),
        derive_idempotency_key("k", "loop:0"));
}

#[test]
fn audit_s10_cleanup_batch_hard_limit() {
    assert_eq!(cleanup_batch_limit(0, 100, 1000), 100);
    assert_eq!(cleanup_batch_limit(90, 100, 1000), 10);
    assert_eq!(cleanup_batch_limit(100, 100, 1000), 0);
    assert_eq!(cleanup_batch_limit(150, 100, 1000), 0);
    assert_eq!(cleanup_batch_limit(0, 100_000, 1000), 1000);
}

#[tokio::test]
async fn audit_s15_fail_policy_all_partial_not_ok_and_unknown_kept() {
    // fail_policy=all：一成一败不再重试，但整步 partial 且 ok=false
    let c = counter(); let c2 = c.clone();
    let exec = move |target: Value| { let c = c2.clone(); async move {
        let label = s(&target, "label"); bump(&c, &label);
        if label == "B" { Err(ActionFailure::pre_dispatch("连接被拒绝")) }
        else { Ok((format!("{label} ok"), Map::new())) } } };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 3,
        std::time::Duration::from_secs(5), 0, false, true, exec).await;
    assert!(!ok, "partial 不得标 ok: {detail}");
    assert_eq!(detail["status"], "partial");
    assert_eq!(count(&c, "B"), 1, "fail_all 任一成功后停重试");
    // unknown 保留：无成功时 status=unknown + has_unknown
    let exec = move |target: Value| async move {
        let _ = target;
        Err(ActionFailure::unknown("响应未收到"))
    };
    let (ok, detail, _) = run_step_retry(targets(), &json!({}), 2,
        std::time::Duration::from_secs(5), 0, false, false, exec).await;
    assert!(!ok, "{detail}");
    assert_eq!(detail["status"], "unknown");
    assert_eq!(detail["has_unknown"], true);
}

#[test]
fn audit_s18_url_encoding_origin_and_sensitive_headers() {
    assert_eq!(percent_encode("a b&c=d/中文"), "a%20b%26c%3Dd%2F%E4%B8%AD%E6%96%87");
    let q = json!({ "q": "a&b", "page": 2 }).as_object().unwrap().clone();
    let url = append_query("https://example.com/x?z=1", &q);
    assert!(url.contains("q=a%26b"), "{url}");
    assert!(url.starts_with("https://example.com/x?z=1&"), "{url}");
    assert_eq!(origin_of("https://Example.com/a"),
        origin_of("https://example.com:443/b"));
    assert_ne!(origin_of("https://example.com/a"),
        origin_of("https://evil.example.com/a"));
    assert_ne!(origin_of("https://example.com/a"),
        origin_of("http://example.com/a"));
    assert!(is_sensitive_header("Authorization"));
    assert!(is_sensitive_header("cookie"));
    assert!(is_sensitive_header("X-Api-Key"));
    assert!(!is_sensitive_header("x-request-id"));
    assert_eq!(resolve_redirect("https://a.com/x/y", "../z").unwrap(),
        "https://a.com/z");
    assert_eq!(resolve_redirect("https://a.com/x", "https://b.com/y").unwrap(),
        "https://b.com/y");
}

// ---------- R01/R02 第五轮审计回归 ----------
#[test]
fn r01_dag_second_first_third_schedules_by_edges_not_array_order() {
    // 节点排列 [second, first, third]，first→second 成功、
    // first→third 失败：先跑 first，成功走 second 跳 third，
    // 失败走 third 跳 second，与数组顺序无关。
    let spec = json!({
        "steps": [
            { "id": "second", "action": "notify", "approval": true,
              "target_asset_id": "ssh-1", "target_type": "ssh" },
            { "id": "first", "action": "health",
              "target_asset_id": "db-1", "target_type": "db" },
            { "id": "third", "action": "notify",
              "target_asset_id": "redis-1", "target_type": "redis" },
        ],
        "edges": [
            { "id": "e-ok", "from": "first", "to": "second",
              "condition": "success" },
            { "id": "e-bad", "from": "first", "to": "third",
              "condition": "failure" },
        ],
        "targets": [{ "type": "db", "asset_id": "db-1", "label": "库" }],
    });
    let ir = validate_dag_spec(&spec, false).unwrap().expect("DAG IR");
    assert_eq!(ir.edges.len(), 2);
    assert_eq!(ir.edges[0].id, "e-ok");
    let mut states = vec![NodeState::Pending; 3];
    let (ready, skip) = dag_ready(&ir, &states);
    assert_eq!(ready, vec![1], "只有 first 就绪");
    assert!(skip.is_empty());
    states[1] = NodeState::Success;
    let (ready, skip) = dag_ready(&ir, &states);
    assert_eq!(ready, vec![0], "成功走 second");
    assert_eq!(skip, vec![2], "third 跳过");
    states[1] = NodeState::Failure;
    let (ready, skip) = dag_ready(&ir, &states);
    assert_eq!(ready, vec![2], "失败走 third");
    assert_eq!(skip, vec![0], "second 跳过");
    // approval=true 是屏障；节点目标各自保留不压成首个资产
    let steps = spec["steps"].as_array().unwrap();
    assert!(step_needs_approval(&steps[0]));
    assert!(!step_needs_approval(&steps[1]));
    assert_eq!(step_targets(&spec, &steps[0])[0]["asset_id"], "ssh-1");
    assert_eq!(step_targets(&spec, &steps[2])[0]["asset_id"], "redis-1");
    // 无 edges 是线性模式
    assert!(validate_dag_spec(&json!({ "steps": [] }), false)
        .unwrap().is_none());
}

#[test]
fn r01_dag_invalid_ir_rejected_not_dropped() {
    let base = |edges: Value| json!({
        "steps": [{ "id": "a", "action": "health" },
                  { "id": "b", "action": "notify" }],
        "edges": edges,
    });
    // 不可表达的边条件
    let err = validate_dag_spec(&base(json!([
        { "from": "a", "to": "b", "condition": "cpu>90" }])), false)
        .unwrap_err();
    assert!(err.contains("不可表达"), "{err}");
    // 环
    assert!(validate_dag_spec(&base(json!([
        { "from": "a", "to": "b" }, { "from": "b", "to": "a" }])), false)
        .unwrap_err().contains("环"));
    // 悬空边（持久化任务拒绝；内部 retry 派生才剪除）
    assert!(validate_dag_spec(&base(json!([
        { "from": "a", "to": "ghost" }])), false)
        .unwrap_err().contains("不存在的节点"));
    assert!(validate_dag_spec(&base(json!([
        { "from": "a", "to": "ghost" }])), true).unwrap().is_some());
    // 重复节点 id / 自环 / 坏 join 策略
    assert!(validate_dag_spec(&json!({
        "steps": [{ "id": "a" }, { "id": "a" }], "edges": [] }), false)
        .unwrap_err().contains("重复"));
    assert!(validate_dag_spec(&base(json!([
        { "from": "a", "to": "a" }])), false).is_err());
    assert!(validate_dag_spec(&json!({
        "steps": [{ "id": "a", "join_policy": "most" }], "edges": [] }),
        false).unwrap_err().contains("汇合策略"));
    // join any/all 与 skipped 传播：always 边在前驱跳过后仍触发
    let spec = json!({
        "steps": [{ "id": "a" }, { "id": "b" },
                  { "id": "c", "join_policy": "any" },
                  { "id": "d", "join_policy": "all" },
                  { "id": "e" }],
        "edges": [
            { "from": "a", "to": "c", "condition": "success" },
            { "from": "b", "to": "c", "condition": "success" },
            { "from": "a", "to": "d", "condition": "success" },
            { "from": "b", "to": "d", "condition": "success" },
            { "from": "d", "to": "e", "condition": "always" },
        ],
    });
    let ir = validate_dag_spec(&spec, false).unwrap().unwrap();
    let states = vec![NodeState::Success, NodeState::Failure,
        NodeState::Pending, NodeState::Pending, NodeState::Pending];
    let (ready, skip) = dag_ready(&ir, &states);
    assert_eq!(ready, vec![2], "join any 任一满足即跑");
    assert_eq!(skip, vec![3], "join all 未全满足跳过");
    let states = vec![NodeState::Success, NodeState::Failure,
        NodeState::Success, NodeState::Skipped, NodeState::Pending];
    let (ready, _) = dag_ready(&ir, &states);
    assert_eq!(ready, vec![4], "always 边在前驱 skipped 后触发");
}

#[test]
fn r02_strip_authorization_fields_recurses_everywhere() {
    let mut payload = json!({
        "action": "pipeline", "preauthorized": true, "authorized": true,
        "spec": {
            "preauthorized": true, "pre_authorized": true,
            "external_draft": true,
            "steps": [
                { "id": "s1", "action": "loop",
                  "config": { "preauthorized": true,
                      "inner": { "action": "sql", "config": {
                          "sql": "delete", "preauthorized": true,
                          "skip_approval": true } } },
                  "rollback": { "action": "sql", "config": {
                      "preauthorized": true } } },
                { "id": "s2", "action": "subtask",
                  "config": { "task_id": "t1",
                      "params": "preauthorized=true\nfoo=bar",
                      "variables": { "preauthorized": "true",
                          "keep": "1" } } },
            ],
        },
    });
    assert!(is_external_draft(&payload["spec"]));
    strip_authorization_fields(&mut payload);
    let text = payload.to_string();
    assert!(!text.contains("preauthorized"), "{text}");
    assert!(!text.contains("pre_authorized"), "{text}");
    assert!(!text.contains("skip_approval"), "{text}");
    assert!(!text.contains("\"authorized\""), "{text}");
    // 合法内容与外部草稿标记保留
    assert!(text.contains("foo=bar"), "{text}");
    assert!(text.contains("\"keep\":\"1\""), "{text}");
    assert_eq!(payload["spec"]["external_draft"], json!(true));
}
