//! lm-monitor feed/history/disk/local 补充测试：规则触发、深层分析、
//! 历史存储、磁盘扫描聚合、进程排序/树/kill。

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use lm_monitor::disk::*;
use lm_monitor::feed::*;
use lm_monitor::feed_learn::record;
use lm_monitor::history::*;
use lm_monitor::local::*;
use lm_monitor::model::*;

const NOW: i64 = 1_700_000_000_000;
const NOW_S: i64 = NOW / 1000;
const DAY: i64 = 86400;

fn store() -> FeedStore {
    FeedStore::open(Path::new(":memory:")).unwrap()
}
fn asset(id: &str, env: &str) -> FeedAsset {
    FeedAsset { id: id.into(), name: format!("连接{id}"), kind: "mysql".into(), env: env.into(), ..Default::default() }
}
fn ids(result: &FeedResult) -> Vec<&str> {
    result.items.iter().map(|i| i.id.as_str()).collect()
}

#[test]
fn feed_local_thresholds_and_trend() {
    let s = store();
    // 磁盘 critical + 内存 warning
    let input = FeedInput {
        now_ms: NOW,
        local: Some(FeedLocal {
            cpu_percent: 10.0,
            memory_percent: 95.0,
            disk_mount: "/".into(),
            disk_used_percent: 92.0,
            disk_available_bytes: 1024,
        }),
        ..Default::default()
    };
    let r = s.generate(&input);
    assert!(ids(&r).contains(&"disk:/"));
    assert!(ids(&r).contains(&"memory:local"));
    assert_eq!(r.items.iter().find(|i| i.id == "disk:/").unwrap().level, "critical");
    assert!(r.summary.critical >= 1 && r.summary.headline.contains("要紧"));
    // 磁盘 warning + 内存趋势
    let history: Vec<FeedHistPoint> = (0..20)
        .map(|i| FeedHistPoint {
            ts_ms: NOW - (20 - i) * 60_000,
            memory_percent: 60.0 + i as f64,
            cpu_percent: 10.0,
            ..Default::default()
        })
        .collect();
    let input = FeedInput {
        now_ms: NOW + 3600_000,
        local: Some(FeedLocal {
            cpu_percent: 10.0,
            memory_percent: 80.0,
            disk_mount: "/data".into(),
            disk_used_percent: 85.0,
            disk_available_bytes: 5 * 1024 * 1024 * 1024,
        }),
        history,
        ..Default::default()
    };
    let r = s.generate(&input);
    assert_eq!(r.items.iter().find(|i| i.id == "disk:/data").unwrap().level, "warning");
    assert!(ids(&r).contains(&"trend:memory"), "{:?}", ids(&r));
}

#[test]
fn feed_health_cert_latency() {
    let s = store();
    let mut prod = asset("a1", "生产");
    prod.cert_expires_at = NOW_S + 3 * DAY; // critical
    let mut test = asset("a2", "测试");
    test.cert_expires_at = NOW_S + 20 * DAY; // warning
    let mut expired = asset("a3", "prod");
    expired.cert_expires_at = NOW_S - DAY; // 已过期
    let mut far = asset("a4", "");
    far.cert_expires_at = NOW_S + 90 * DAY; // 不报
    let input = FeedInput {
        now_ms: NOW,
        assets: vec![prod, test, expired, far, asset("a5", "")],
        health: vec![
            FeedHealth { asset_id: "a1".into(), status: "offline".into(), error: "超时".into(), last_success_at: NOW_S - 7200, ..Default::default() },
            FeedHealth { asset_id: "a2".into(), status: "offline".into(), ..Default::default() },
            FeedHealth { asset_id: "a3".into(), status: "online".into(), latency_ms: Some(800), ..Default::default() },
            FeedHealth { asset_id: "a4".into(), status: "online".into(), latency_ms: Some(10), ..Default::default() },
            FeedHealth { asset_id: "ghost".into(), status: "offline".into(), ..Default::default() },
            FeedHealth { asset_id: "a5".into(), status: "checking".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    let r = s.generate(&input);
    let got = ids(&r);
    for want in ["offline:a1", "offline:a2", "latency:a3", "cert:a1", "cert:a2", "cert:a3"] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
    assert!(!got.contains(&"cert:a4"));
    assert_eq!(r.items.iter().find(|i| i.id == "offline:a1").unwrap().level, "critical");
    assert_eq!(r.items.iter().find(|i| i.id == "offline:a2").unwrap().level, "warning");
    assert!(r.items.iter().find(|i| i.id == "offline:a1").unwrap().body.contains("上次成功"));
    assert_eq!((r.summary.online, r.summary.offline), (2, 2));
}

#[test]
fn feed_tasks_audits_queries_habit() {
    let s = store();
    let task = |id: &str, kind: &str, title: &str, status: &str, started: i64, finished: i64, err: &str| FeedTask {
        id: id.into(),
        kind: kind.into(),
        title: title.into(),
        status: status.into(),
        asset_id: "a1".into(),
        started_at: started,
        finished_at: finished,
        error: err.into(),
    };
    let audit = |age: i64, entry: &str, action: &str, failed: bool| FeedAudit {
        created_at: NOW_S - age,
        asset_id: "a1".into(),
        asset_name: "连接a1".into(),
        entrypoint: entry.into(),
        action: action.into(),
        failed,
        detail: String::new(),
    };
    let mut audits = vec![
        audit(60, "docker", "restart container", false),
        audit(60, "redis", "big key analysis", false),
        audit(2 * DAY, "docker", "restart old", false), // 超 1 天忽略
        audit(60, "sql", "drop", true),
        audit(120, "sql", "drop", true),
        audit(180, "sql", "update", true),
        audit(240, "sql", "select", false),
    ];
    // 审计失败不足 3 次的另一资产
    audits.push(FeedAudit { asset_id: "a2".into(), failed: true, created_at: NOW_S - 60, ..Default::default() });
    let mut queries: Vec<FeedQuery> = (0..20)
        .map(|i| FeedQuery {
            asset_id: "a1".into(),
            asset_name: "连接a1".into(),
            duration_ms: if i == 0 { 5000 } else { 100 },
            success: true,
            created_at: NOW_S - 3600,
            ..Default::default()
        })
        .collect();
    // 前一周 10 条 -> 查询量增长
    queries.extend((0..10).map(|_| FeedQuery {
        asset_id: "a1".into(),
        duration_ms: 50,
        success: true,
        created_at: NOW_S - 10 * DAY,
        ..Default::default()
    }));
    let mut fav = asset("a1", "生产");
    fav.favorite = true;
    fav.last_connected_at = NOW_S - 3600;
    let input = FeedInput {
        now_ms: NOW,
        assets: vec![fav, asset("a2", "")],
        tasks: vec![
            task("t1", "query", "查询任务", "unknown", NOW_S - 60, 0, ""),
            task("t2", "backup", "每日备份", "failed", NOW_S - 120, NOW_S - 60, "磁盘满"),
            task("t3", "sync", "同步", "partial", NOW_S - 120, NOW_S - 60, ""),
            task("t4", "backup", "旧备份", "failed", NOW_S - 30 * DAY, NOW_S - 30 * DAY, "x"), // 太旧
            task("t5", "query", "长任务", "running", NOW_S - 3 * 3600, 0, ""),
            task("t6", "query", "短任务", "running", NOW_S - 60, 0, ""),
            task("t7", "backup", "备份完成", "completed", NOW_S - 600, NOW_S - 60, ""),
            task("t8", "query", "普通完成", "completed", NOW_S - 600, NOW_S - 60, ""),
            task("t9", "script", "取消", "cancelled", NOW_S - 60, NOW_S - 60, ""),
        ],
        audits,
        queries,
        ..Default::default()
    };
    let r = s.generate(&input);
    let got = ids(&r);
    for want in [
        "task-unknown:t1", "task-failed:t2", "task-failed:t3", "task-long:t5", "task-done:t7",
        "slow-query:week", "growth:queries", "audit-fail:a1", "habit:a1",
    ] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
    assert!(!got.contains(&"task-failed:t4"));
    assert!(!got.contains(&"task-long:t6"));
    assert!(!got.contains(&"task-done:t8"));
    assert!(got.iter().any(|i| i.starts_with("docker-restart:a1:")));
    assert!(got.iter().any(|i| i.starts_with("redis-bigkey:a1:")));
    assert_eq!(r.items.iter().find(|i| i.id == "task-failed:t2").unwrap().kind, "backup");
}

#[test]
fn feed_baseline_anomalies() {
    let s = store();
    // 预训练基线：内存 ~50、CPU ~20、延迟 ~50、查询均值 100
    for i in 0..40 {
        let now = NOW + i * 11 * 60_000;
        let wobble = if i % 2 == 0 { 1.0 } else { -1.0 };
        let input = FeedInput {
            now_ms: now,
            assets: vec![asset("a1", "")],
            health: vec![FeedHealth {
                asset_id: "a1".into(),
                status: "online".into(),
                latency_ms: Some(50 + wobble as i64),
                ..Default::default()
            }],
            queries: vec![FeedQuery {
                asset_id: "a1".into(),
                duration_ms: 100 + wobble as i64 * 5,
                success: true,
                created_at: now / 1000 - 60,
                ..Default::default()
            }],
            local: Some(FeedLocal {
                cpu_percent: 20.0 + wobble,
                memory_percent: 50.0 + wobble,
                disk_mount: "/".into(),
                disk_used_percent: 50.0,
                disk_available_bytes: 1 << 30,
            }),
            ..Default::default()
        };
        s.generate(&input);
    }
    let now = NOW + 41 * 11 * 60_000;
    let input = FeedInput {
        now_ms: now,
        assets: vec![asset("a1", "")],
        health: vec![FeedHealth {
            asset_id: "a1".into(),
            status: "online".into(),
            latency_ms: Some(300),
            ..Default::default()
        }],
        queries: (0..5)
            .map(|_| FeedQuery {
                asset_id: "a1".into(),
                duration_ms: 900,
                success: true,
                created_at: now / 1000 - 60,
                ..Default::default()
            })
            .collect(),
        local: Some(FeedLocal {
            cpu_percent: 85.0,
            memory_percent: 85.0,
            disk_mount: "/".into(),
            disk_used_percent: 50.0,
            disk_available_bytes: 1 << 30,
        }),
        ..Default::default()
    };
    let r = s.generate(&input);
    let got = ids(&r);
    for want in ["memory:anomaly", "cpu:anomaly", "latency-anomaly:a1", "slow:anomaly"] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
    assert!(r.summary.learned_metrics >= 4);
}

#[test]
fn feed_feedback_cooldown_headlines() {
    let s = store();
    let mk_input = |now: i64, disk: f64| FeedInput {
        now_ms: now,
        local: Some(FeedLocal {
            disk_mount: "/".into(),
            disk_used_percent: disk,
            disk_available_bytes: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let r1 = s.generate(&mk_input(NOW, 85.0));
    let created1 = r1.items[0].created_at_ms;
    // 冷却期内保留首次创建时间
    let r2 = s.generate(&mk_input(NOW + 3600_000, 86.0));
    assert_eq!(r2.items[0].created_at_ms, created1);
    // 超冷却更新创建时间
    let r3 = s.generate(&mk_input(NOW + 7 * 3600_000, 86.0));
    assert_eq!(r3.items[0].created_at_ms, NOW + 7 * 3600_000);
    // dismiss 后冷却内不再推
    s.feedback("disk:/", "disk", "dismiss", NOW + 7 * 3600_000).unwrap();
    let r4 = s.generate(&mk_input(NOW + 8 * 3600_000, 86.0));
    assert!(!ids(&r4).contains(&"disk:/"));
    // click 提升权重、未知动作报错、权重夹取
    s.feedback("disk:/", "disk", "click", NOW).unwrap();
    assert!(s.feedback("x", "y", "bogus", NOW).is_err());
    for _ in 0..20 {
        s.feedback("disk:/", "disk", "click", NOW).unwrap();
    }
    // 空输入 headline
    let empty = store().generate(&FeedInput { now_ms: NOW, ..Default::default() });
    assert!(empty.items.is_empty());
    assert!(!empty.summary.headline.is_empty());
    // 只有离线
    let s2 = store();
    let r = s2.generate(&FeedInput {
        now_ms: NOW,
        assets: vec![asset("a1", "测试")],
        health: vec![FeedHealth { asset_id: "a1".into(), status: "offline".into(), ..Default::default() }],
        ..Default::default()
    });
    assert_eq!(r.summary.offline, 1);
    // 文件打开 + 打开错误（父路径是文件）
    let dir = std::env::temp_dir().join(format!("lmfeed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("sub/feed.db");
    let s3 = FeedStore::open(&path).unwrap();
    s3.generate(&FeedInput { now_ms: NOW, ..Default::default() });
    drop(s3);
    assert!(path.exists());
    let file_parent = dir.join("afile");
    std::fs::write(&file_parent, b"x").unwrap();
    assert!(FeedStore::open(&file_parent.join("feed.db")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn feed_deep_predicts() {
    let s = store();
    for d in 0..15 {
        let ts = NOW - (14 - d) * DAY * 1000;
        record(s.conn(), "local:disk_pct", 70.0 + d as f64, ts);
        record(s.conn(), "conn:online_count", 1.0 + d as f64 * 0.2, ts);
        record(s.conn(), "latency:a1", 100.0 + d as f64 * 20.0, ts);
    }
    let history: Vec<FeedHistPoint> = (0..24)
        .map(|i| FeedHistPoint {
            ts_ms: NOW - (24 - i) * 3600_000,
            cpu_percent: 10.0 + i as f64 * 3.0,
            memory_percent: 40.0 + i as f64 * 2.0,
            load1: 0.5 + i as f64 * 0.15,
            ..Default::default()
        })
        .collect();
    let input = FeedInput {
        now_ms: NOW,
        assets: (0..6).map(|i| asset(&format!("a{i}"), "")).collect(),
        health: (0..4)
            .map(|i| FeedHealth {
                asset_id: format!("a{i}"),
                status: "online".into(),
                latency_ms: if i == 1 { Some(380) } else { None },
                ..Default::default()
            })
            .collect(),
        local: Some(FeedLocal {
            cpu_percent: 50.0,
            memory_percent: 86.0,
            disk_mount: "/".into(),
            disk_used_percent: 84.0,
            disk_available_bytes: 1 << 30,
        }),
        history,
        ..Default::default()
    };
    let r = s.generate(&input);
    let got = ids(&r);
    for want in ["predict:disk-full:/", "predict:memory-top", "predict:conn-full", "predict:latency:a1"] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
    assert!(got.iter().any(|i| i.starts_with("corr:")), "{got:?}");
}

#[test]
fn feed_deep_db() {
    let s = store();
    let mut queries = Vec::new();
    for _ in 0..3 {
        queries.push(FeedQuery {
            asset_id: "a0".into(), asset_name: "订单库".into(), duration_ms: 6000,
            success: true, created_at: NOW_S - DAY, fingerprint: "abcdef1234567890".into(),
            verb: "select".into(), tables: vec!["orders".into()],
        });
        queries.push(FeedQuery {
            asset_id: "a0".into(), asset_name: "订单库".into(), duration_ms: 3000,
            success: true, created_at: NOW_S - 10 * DAY, fingerprint: "abcdef1234567890".into(),
            verb: "select".into(), tables: vec!["orders".into()],
        });
    }
    for _ in 0..25 {
        queries.push(FeedQuery {
            asset_id: "a0".into(), duration_ms: 10, success: false,
            created_at: NOW_S - 3600, tables: vec!["orders".into()], ..Default::default()
        });
    }
    for _ in 0..10 {
        queries.push(FeedQuery {
            asset_id: "a0".into(), duration_ms: 10, success: true,
            created_at: NOW_S - 10 * DAY, tables: vec!["orders".into()], ..Default::default()
        });
    }
    let mut a0 = asset("a0", "");
    a0.name = "订单库".into();
    let r = s.generate(&FeedInput { now_ms: NOW, assets: vec![a0], queries, ..Default::default() });
    let got = ids(&r);
    for want in ["slow-fp:abcdef1234567890", "table-growth:orders", "query-fail:a0"] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
}

#[test]
fn feed_deep_ops() {
    let s = store();
    let mut audits = Vec::new();
    for i in 0..20 {
        audits.push(FeedAudit {
            created_at: NOW_S - 3600 - i, asset_id: "a0".into(), asset_name: "订单库".into(),
            entrypoint: "terminal".into(), action: "exec".into(), failed: i < 10, detail: String::new(),
        });
    }
    for d in 1..7 {
        for _ in 0..2 {
            audits.push(FeedAudit {
                created_at: NOW_S - d * DAY, asset_id: "a0".into(),
                entrypoint: "terminal".into(), action: "exec".into(), ..Default::default()
            });
        }
    }
    for i in 0..4 {
        audits.push(FeedAudit {
            created_at: NOW_S - 3600 - i * 60, asset_id: "a0".into(), asset_name: "订单库".into(),
            entrypoint: "docker".into(), action: "restart".into(), ..Default::default()
        });
    }
    audits.push(FeedAudit {
        created_at: NOW_S - 10 * DAY, asset_id: "a0".into(),
        entrypoint: "docker".into(), action: "restart".into(), ..Default::default()
    });
    let mut tasks = Vec::new();
    for i in 0..8 {
        let started = NOW_S - (8 - i) * DAY;
        tasks.push(FeedTask {
            id: format!("b{i}"), kind: "backup".into(), title: "备份".into(),
            status: if i < 3 { "completed".into() } else { "failed".into() },
            asset_id: "a0".into(), started_at: started,
            finished_at: started + 1000 + i * 80, error: String::new(),
        });
    }
    for kind in ["transfer", "sync", "docker_build", "query", "script", "custom"] {
        for i in 0..6 {
            tasks.push(FeedTask {
                id: format!("{kind}{i}"), kind: kind.into(), title: kind.into(),
                status: "failed".into(), asset_id: "a0".into(),
                started_at: NOW_S - 30 * DAY, finished_at: NOW_S - 30 * DAY + 100,
                error: String::new(),
            });
        }
    }
    let r = s.generate(&FeedInput {
        now_ms: NOW,
        assets: vec![asset("a0", "")],
        tasks,
        audits,
        ..Default::default()
    });
    let got = ids(&r);
    for want in [
        "module-surge:terminal", "module-fail:terminal", "docker-restart-trend",
        "task-rate:backup", "predict:task-duration:backup", "task-rate:transfer",
        "task-rate:sync", "task-rate:docker_build", "task-rate:query",
        "task-rate:script", "task-rate:custom",
    ] {
        assert!(got.contains(&want), "缺 {want}: {got:?}");
    }
    let titles: Vec<&str> = r.items.iter().map(|i| i.title.as_str()).collect();
    for label in ["备份成功率", "文件传输成功率", "数据同步成功率", "Docker 构建成功率", "查询任务成功率", "脚本任务成功率", "custom任务成功率"] {
        assert!(titles.iter().any(|t| t.contains(label)), "缺 {label}: {titles:?}");
    }
}

// ---------- history ----------

fn hpoint(source: &str, ts: i64, cpu: f64) -> HistoryPoint {
    HistoryPoint { source: source.into(), ts_ms: ts, cpu_percent: cpu, ..Default::default() }
}

#[test]
fn history_events_and_ring() {
    let th = EventThresholds { min_duration_secs: 60, max_gap_ms: 30_000, ..Default::default() };
    let mut points = Vec::new();
    for i in 0..20 {
        let mut p = hpoint("local", i * 10_000, 95.0);
        p.memory_percent = 95.0;
        p.disk_read_bytes_per_sec = 60.0 * 1024.0 * 1024.0;
        p.disk_write_bytes_per_sec = 60.0 * 1024.0 * 1024.0;
        p.net_rx_bytes_per_sec = 200.0 * 1024.0 * 1024.0;
        points.push(p);
    }
    // gap 断开后短事件不计
    points.push(hpoint("local", 500_000, 99.0));
    points.push(hpoint("local", 510_000, 99.0));
    points.push(hpoint("local", 520_000, 10.0));
    let events = detect_events(&points, &th);
    assert_eq!(events.len(), 4, "{events:?}");
    assert!(events.iter().all(|e| e.end_ms - e.start_ms >= 60_000));
    assert!(detect_events(&[], &th).is_empty());

    let mut ring = RingBuffer::new(0);
    assert!(ring.is_empty());
    ring.push(hpoint("local", 1, 1.0));
    assert_eq!(ring.len(), 1); // capacity 0 按 1
    ring.push(hpoint("local", 2, 2.0));
    assert_eq!(ring.points()[0].ts_ms, 2);

    // from_local 截断 top 8
    let mut sample = LocalSample::default();
    sample.sampled_at_ms = 42;
    sample.cpu_usage_percent = 55.0;
    sample.memory.used_percent = 66.0;
    sample.memory.used_bytes = 123;
    sample.load_average = [1.5, 1.0, 0.5];
    sample.gpu_percent = Some(33.0);
    sample.processes = (0..12)
        .map(|i| ProcessInfo { pid: i, name: format!("p{i}"), ..Default::default() })
        .collect();
    let p = HistoryPoint::from_local("local", &sample);
    assert_eq!(p.top_processes.len(), 8);
    assert_eq!(p.load1, 1.5);
    assert_eq!(p.gpu_percent, Some(33.0));
}

#[test]
fn history_store_branches() {
    let mut store = HistoryStore::open_in_memory().unwrap();
    assert_eq!(store.stats().unwrap().rows, 0);
    assert!(store.nearest("local", 0).unwrap().is_none());
    for i in 0..100 {
        let mut p = hpoint("local", i * 1000, i as f64);
        p.top_processes = vec![TopProcess { pid: 1, name: "x".into(), cpu_percent: 1.0, memory_bytes: 2 }];
        p.gpu_percent = Some(10.0);
        store.insert(&p).unwrap();
    }
    // replace 同主键
    store.insert(&hpoint("local", 0, 999.0)).unwrap();
    assert_eq!(store.stats().unwrap().rows, 100);
    let q = store.query("local", 0, 99_000, 1000).unwrap();
    assert_eq!(q.len(), 100);
    assert_eq!(q[0].cpu_percent, 999.0);
    assert_eq!(q[1].top_processes.len(), 1);
    // 降采样
    let q = store.query("local", 0, 99_000, 10).unwrap();
    assert!(q.len() <= 11 && q.len() > 1, "{}", q.len());
    assert!(q[0].top_processes.is_empty());
    // max_points clamp
    assert!(store.query("local", 0, 99_000, 0).unwrap().len() <= 2);
    assert!(store.query("nope", 0, 99_000, 10).unwrap().is_empty());
    assert_eq!(store.nearest("local", 50_400).unwrap().unwrap().ts_ms, 50_000);
    let events = store.events("local", 0, 99_000, &EventThresholds {
        cpu_percent: 95.0,
        min_duration_secs: 1,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(events.len(), 1);
    // prune 预览与执行
    assert!(store.prune_preview(-1, NOW).is_err());
    assert_eq!(store.prune_preview(0, NOW).unwrap(), 0);
    assert_eq!(store.prune_preview(1, 99_000 + DAY * 1000).unwrap(), 99);
    assert!(store.prune(-1, 0, NOW).is_err());
    assert_eq!(store.prune(0, 10, NOW).unwrap(), 90); // 只做行数上限
    assert_eq!(store.stats().unwrap().rows, 10);
    assert_eq!(store.prune(1, 0, 99_000 + DAY * 1000).unwrap(), 9);
    assert_eq!(store.stats().unwrap().rows, 1);

    // 文件打开：父目录自动建、stats 文件大小
    let dir = std::env::temp_dir().join(format!("lmhist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("a/b/history.db");
    let mut fs_store = HistoryStore::open(&path).unwrap();
    fs_store.insert(&hpoint("s1", 1, 1.0)).unwrap();
    fs_store.insert(&hpoint("s2", 2, 2.0)).unwrap();
    let stats = fs_store.stats().unwrap();
    assert_eq!(stats.sources, vec!["s1", "s2"]);
    assert!(stats.db_bytes > 0);
    assert_eq!(stats.oldest_ms, Some(1));
    drop(fs_store);
    // 父路径是文件 -> 打开错误
    let file_parent = dir.join("afile");
    std::fs::write(&file_parent, b"x").unwrap();
    assert!(HistoryStore::open(&file_parent.join("h.db")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- disk ----------

#[test]
fn disk_scan_and_aggregate() {
    assert_eq!(entry(Path::new("/"), true, 0, 0, 0, 1).name, "/");
    let (cat, cleanable, forbidden) = category_of("/tmp/x.bin");
    assert!(!cat.is_empty() && cleanable && !forbidden);
    let (_, _, forbidden) = category_of("/etc/hosts");
    assert!(forbidden);

    let root = std::env::temp_dir().join(format!("lmdisk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sub/deep")).unwrap();
    std::fs::write(root.join("big.bin"), vec![0u8; 100_000]).unwrap();
    std::fs::write(root.join("sub/small.txt"), b"hi").unwrap();
    std::fs::write(root.join("sub/deep/x.log"), vec![0u8; 5000]).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("big.bin"), root.join("link.bin")).unwrap();
        std::os::unix::fs::symlink(root.join("sub"), root.join("linkdir")).unwrap();
        std::fs::hard_link(root.join("big.bin"), root.join("hard.bin")).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let progress = |_files: u64, _bytes: u64| {};
    let scan = scan_local(&root.to_string_lossy(), &cancel, &progress).unwrap();
    assert!(!scan.cancelled);
    assert!(scan.total_apparent >= 105_000);
    assert!(scan.largest.iter().any(|e| e.name == "big.bin" || e.name == "hard.bin"));
    assert!(scan.children.iter().any(|e| e.name == "sub" && e.is_dir));
    assert!(!scan.categories.is_empty());
    // 预置取消
    let cancelled = AtomicBool::new(true);
    let scan = scan_local(&root.to_string_lossy(), &cancelled, &progress).unwrap();
    assert!(scan.cancelled);
    // 不存在
    assert!(scan_local("/definitely/not/here-lmdesk", &cancel, &progress).is_err());
    let _ = std::fs::remove_dir_all(&root);

    // 远程聚合：坏行/目录行/嵌套/根文件/坏数字
    let lines = "d\t4096\t4096\t1700000000\t/data\n\
        d\t4096\t4096\t1700000000\t/data/sub\n\
        f\t8192\t8000\t1700000000\t/data/sub/a.bin\n\
        f\t4096\t100\t1700000000\t/data/root.txt\n\
        f\tbad\t100\t1700000000\t/data/bad.bin\n\
        x\t1\t1\t1\t/data/unknown\n\
        short\n\
        \n\
        f\t4096\t50\tbadts\t/data/sub/b.log\n";
    let scan = aggregate_remote("/data", lines, std::time::Instant::now());
    assert_eq!(scan.root, "/data");
    assert!(scan.largest.iter().any(|e| e.name == "a.bin"));
    assert!(scan.children.iter().any(|e| e.name == "sub"));
    assert!(scan.children.iter().any(|e| e.name == "root.txt"));
    let empty = aggregate_remote("/data", "", std::time::Instant::now());
    assert_eq!(empty.scanned, 0);
}

// ---------- local ----------

#[test]
fn local_sort_tree_kill() {
    let proc = |pid: u32, parent: Option<u32>, name: &str, cpu: f64, mem: u64, rd: f64, wr: f64| ProcessInfo {
        pid,
        parent_pid: parent,
        name: name.into(),
        cpu_percent: cpu,
        memory_bytes: mem,
        disk_read_bytes_per_sec: rd,
        disk_write_bytes_per_sec: wr,
        ..Default::default()
    };
    let base = vec![
        proc(3, None, "c", 30.0, 100, 1.0, 9.0),
        proc(1, None, "a", 10.0, 300, 9.0, 1.0),
        proc(2, None, "b", 20.0, 200, 5.0, 5.0),
    ];
    for (sort, first) in [
        (ProcessSort::Cpu, 3),
        (ProcessSort::Memory, 1),
        (ProcessSort::DiskRead, 1),
        (ProcessSort::DiskWrite, 3),
        (ProcessSort::Name, 1),
        (ProcessSort::Pid, 1),
    ] {
        let mut list = base.clone();
        sort_processes(&mut list, sort);
        assert_eq!(list[0].pid, first, "{sort:?}");
    }
    // 树：环（互为父）不作根也不无限递归；深链截断 64
    let cyc = vec![proc(1, Some(2), "a", 0.0, 0, 0.0, 0.0), proc(2, Some(1), "b", 0.0, 0, 0.0, 0.0)];
    assert!(build_process_tree(&cyc).is_empty());
    let deep: Vec<ProcessInfo> = (1..=80u32)
        .map(|i| proc(i, if i == 1 { None } else { Some(i - 1) }, "x", 0.0, 0, 0.0, 0.0))
        .collect();
    let tree = build_process_tree(&deep);
    assert_eq!(tree.len(), 1);
    let mut depth = 0;
    let mut node = &tree[0];
    while let Some(child) = node.children.first() {
        depth += 1;
        node = child;
    }
    assert_eq!(depth, 64);

    let mut collector = LocalCollector::new();
    assert!(collector.kill_process(0, true).is_err());
    assert!(collector.kill_process(1, false).is_err());
    assert!(collector.kill_process(std::process::id(), true).is_err());
    assert!(collector.kill_process(4_000_000_000, true).is_err());
    assert!(collector.kill_process_verified(4_000_000_000, true, Some(123)).is_err());
    // 真子进程：TERM 与 force
    for force in [false, true] {
        let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        // start_time 不匹配拒绝
        assert!(collector.kill_process_verified(pid, force, Some(1)).is_err());
        collector.kill_process(pid, force).unwrap();
        let status = child.wait().unwrap();
        assert!(!status.success());
    }
    // 采样：不带进程 / 限条数 / 排序
    let light = collector.sample(SampleOptions { include_processes: false, ..Default::default() });
    assert!(light.processes.is_empty());
    assert!(light.memory.total_bytes > 0);
    let limited = collector.sample(SampleOptions {
        process_limit: 2,
        sort: ProcessSort::Memory,
        ..Default::default()
    });
    assert!(limited.processes.len() <= 2);
    assert!(limited.process_count >= limited.processes.len());
    let _ = PathBuf::new();
}
