//! 智能动态学习后台运行（无密钥层）：采本机指标、写 learn-status.json，
//! 并尝试打开同目录 feed.db 用 lm-monitor FeedStore 以最小 FeedInput
//! 生成动态（仅本机信号，不解锁连接库）。学习租约防 GUI/Worker 双写：
//! 他人持有未过期租约时本轮只采样写状态、不写 feed.db。

use lm_core::worker_unattended::{lease_decision, make_lease, LeaseDecision};
use lm_monitor::feed::{FeedInput, FeedLocal, FeedStore};
use serde_json::{json, Value};

use crate::store::{load_learn_lease, now_ms, save_learn_lease, write_json_atomic, Paths};

pub const LEASE_TTL_MS: i64 = 10 * 60 * 1000;
pub const LEARN_INTERVAL_MS: i64 = 5 * 60 * 1000;

#[derive(Debug)]
pub struct LearnOutcome {
    pub status: Value,
}

/// 跑一轮学习。`owner` 为租约持有者标识（lm-worker-<pid>）。
pub fn learn_once(paths: &Paths, owner: &str) -> LearnOutcome {
    let now = now_ms();
    let mut collector = lm_monitor::LocalCollector::new();
    let sample = collector.sample(lm_monitor::SampleOptions {
        include_processes: false, process_limit: 0,
        sort: lm_monitor::ProcessSort::Cpu,
    });
    // 主磁盘：优先根挂载，否则容量最大的一块（避开 bind mount 的 100% 假象）。
    let disk = sample.disks.iter().find(|d| d.mount_point == "/")
        .or_else(|| sample.disks.iter().max_by_key(|d| d.total_bytes));
    let local = FeedLocal {
        cpu_percent: sample.cpu_usage_percent,
        memory_percent: sample.memory.used_percent,
        disk_mount: disk.map(|d| d.mount_point.clone()).unwrap_or_default(),
        disk_used_percent: disk.map(|d| d.used_percent).unwrap_or(0.0),
        disk_available_bytes: disk.map(|d| d.available_bytes).unwrap_or(0),
    };

    // 租约判定：他人持有未过期则不写 feed.db（防双写基线）。
    let existing = load_learn_lease(paths);
    let decision = lease_decision(existing.as_ref(), owner, now);
    let (lease_note, may_write) = match &decision {
        LeaseDecision::Acquire => ("已获取学习租约".to_string(), true),
        LeaseDecision::Renew => ("续租".to_string(), true),
        LeaseDecision::TakeoverExpired { previous_owner } => {
            (format!("接管过期租约（原持有者 {previous_owner}）"), true)
        }
        LeaseDecision::HeldByOther { owner: other, expires_at_ms } => {
            (format!("租约由 {other} 持有至 {expires_at_ms}，本轮不写 feed.db"), false)
        }
    };
    if may_write {
        let _ = save_learn_lease(paths, &make_lease(owner, now, LEASE_TTL_MS));
    }

    // 最小 FeedInput：只有本机信号层。连接/任务/审计信号需 GUI 解锁
    // 同步快照或 Worker 自产结果汇聚，当前如实标注未接入，不编造。
    let feed = if may_write {
        match FeedStore::open(&paths.feed_db()) {
            Ok(store) => {
                let input = FeedInput {
                    now_ms: now,
                    local: Some(local.clone()),
                    ..Default::default()
                };
                let result = store.generate(&input);
                json!({
                    "connected": true,
                    "db": paths.feed_db().display().to_string(),
                    "items": result.items.len(),
                    "learned_metrics": result.summary.learned_metrics,
                    "headline": result.summary.headline,
                    "signal_layers": ["local"],
                    "note": "仅本机无密钥层；连接/任务信号待 GUI 快照与 Worker 结果汇聚接入",
                })
            }
            Err(e) => json!({
                "connected": false,
                "db": paths.feed_db().display().to_string(),
                "error": e,
                "note": "feed.db 打开失败，本轮只写 learn-status.json",
            }),
        }
    } else {
        json!({"connected": false, "note": "租约他人持有，未写 feed.db"})
    };

    let status = json!({
        "owner": owner,
        "learned_at_ms": now,
        "lease": lease_note,
        "local": {
            "cpu_percent": local.cpu_percent,
            "memory_percent": local.memory_percent,
            "disk_mount": local.disk_mount,
            "disk_used_percent": local.disk_used_percent,
            "disk_available_bytes": local.disk_available_bytes,
            "load_average": sample.load_average,
            "uptime_secs": sample.uptime_secs,
        },
        "feed": feed,
    });
    let _ = write_json_atomic(&paths.learn_status_file(), &status);
    LearnOutcome { status }
}
