//! AUTO-01/AUTO-02 回归测试（从 schedule_exec 拆出，单文件规范）。
use super::*;
use crate::{
    active_count, pending_queue, purge_pending_queue, queue_pending_run,
    run_step_retry, take_pending_queue, AppState, AssetStore,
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
                Err("连接被拒绝".to_string())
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
        save_task(&state, &task);
    }
    // queued（jitter 窗口）+ running + paused（等审批）= 3，
    // 终态不算占用
    assert_eq!(active_count(&state, sid), 3);
    assert_eq!(active_count(&state, "auto02-other"), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto02_queue_persists_purges_and_dedups() {
    let (state, dir) = temp_state("queue");
    let sid = "auto02-sched-queue";
    assert!(queue_pending_run(&state, sid, "time", json!({})));
    // 同任务重复排队合并，不堆积
    assert!(!queue_pending_run(&state, sid, "time", json!({})));
    // 模拟重启：清内存后仍能从 KV 恢复
    pending_queue().lock().unwrap().retain(|(id, _, _, _)| id != sid);
    let taken = take_pending_queue(&state);
    assert_eq!(taken.iter().filter(|(id, _, _, _)| id == sid).count(), 1);
    // 取走后持久化副本已清，不会复活
    let taken2 = take_pending_queue(&state);
    assert_eq!(taken2.iter().filter(|(id, _, _, _)| id == sid).count(), 0);
    // 禁用/删除清队
    assert!(queue_pending_run(&state, sid, "time", json!({})));
    assert_eq!(purge_pending_queue(&state, sid), 1);
    assert_eq!(take_pending_queue(&state).iter()
        .filter(|(id, _, _, _)| id == sid).count(), 0);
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
    assert_eq!(active_count(&state, &saved.id), 1);
    // 等慢命令跑完再清理，避免影响其他测试
    for _ in 0..60 {
        if active_count(&state, &saved.id) == 0 { break; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(active_count(&state, &saved.id), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
