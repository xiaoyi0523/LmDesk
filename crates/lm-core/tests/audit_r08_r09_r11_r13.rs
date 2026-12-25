//! 第五轮审计 R08/R09/R11/R13 回归：
//! - R08 备份校验读真实文件流式验长度+哈希，缺失 unknown，
//!   用户填写的 exists/checksum 不再是证据（核心层见
//!   automation_backup 单测，此处验命令层共用的清单解析形状）。
//! - R09 Worker 两模式/心跳/未验证不宣称冷启动（核心层单测）。
//! - R11 运行记录 SQL 分页下推：高频任务刷满窗口后低频任务
//!   仍能按 schedule_id 查到，每目标行按 run_id+target_id。
//! - R13 模型草稿 schema 校验：未知动作/编造目标/预授权剥离/
//!   危险强制审批/失败保留草稿形状。
use lm_core::automation_agent::*;
use lm_core::automation_run::*;
use lm_core::task_center::*;
use lm_core::*;
use serde_json::json;

fn run_record(id: &str, schedule_id: &str, started_at: i64, status: TaskStatus)
    -> TaskRecord {
    let mut r = TaskRecord::new("schedule", "t");
    r.id = id.into();
    r.schedule_id = schedule_id.into();
    r.source = "schedule".into();
    r.started_at = started_at;
    r.status = status;
    r
}

#[test]
fn r11_pagination_low_freq_not_crowded_out() {
    let path = std::env::temp_dir().join(format!(
        "lm-core-r11-{}-{}.db", std::process::id(), uuid::Uuid::new_v4()));
    let store = AssetStore::open(&path, "pw").unwrap();
    // 低频任务一条旧记录 + 高频任务 1200 条同状态新记录
    // （直插 SQL 播种，避免 1200 次 upsert 拖慢测试）
    store.task_upsert(run_record("low-1", "low", 100, TaskStatus::Completed))
        .unwrap();
    {
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO task_records(id,kind,source,status,started_at,schedule_id) \
                 VALUES(?1,'schedule','schedule','completed',?2,'hot')").unwrap();
            for i in 0..1200 {
                stmt.execute(rusqlite::params![format!("hot-{i}"), 1000 + i])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
    }
    // 按 schedule_id 下推：低频记录仍在（旧每状态取 1000 过滤会丢）
    let (rows, total) = store.schedule_runs_page(Some("low"), None, 10, 0).unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows[0].id, "low-1");
    // 分页聚合：总数真实、翻页不重不漏
    let (page1, total) = store.schedule_runs_page(None, Some("completed"), 100, 0)
        .unwrap();
    assert_eq!(total, 1201);
    assert_eq!(page1.len(), 100);
    let (last, _) = store.schedule_runs_page(None, Some("completed"), 100, 1200)
        .unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].id, "low-1", "最旧一条在最后一页");
    // 状态过滤下推
    let (_, failed_total) = store.schedule_runs_page(None, Some("failed"), 10, 0)
        .unwrap();
    assert_eq!(failed_total, 0);
    drop(store);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[test]
fn r13_model_draft_schema_gate() {
    let targets = vec![KnownTarget {
        asset_id: "asset-a".into(), name: "生产库".into(), kind: "db".into(),
    }];
    // 合法草稿：危险动作强制审批、预授权剥离、enabled 恒 false
    let ok = validate_model_draft(&json!({
        "name": "每晚备份", "cron": "0 3 * * *", "enabled": true,
        "preauthorized": true,
        "nodes": [
            {"id": "n1", "action": "backup_db", "target_asset_id": "asset-a",
             "config": {"dir": "~/lmdesk-backups", "preauthorized": true}},
            {"id": "n2", "action": "cleanup_data", "target_asset_id": "asset-a",
             "config": {"table": "logs", "where": "id<1"}, "approval": false},
        ],
        "edges": [{"from": "n1", "to": "n2", "condition": "success"}],
    }), &targets).unwrap();
    assert_eq!(ok.nodes.len(), 2);
    assert!(ok.nodes[1].approval, "危险动作模型说不审批也要强制审批");
    let text = serde_json::to_string(&ok).unwrap();
    assert!(!text.contains("preauthorized"), "预授权字段必须剥离: {text}");
    // 编造目标连接：拒绝（不跨连接自行推断）
    let err = validate_model_draft(&json!({
        "nodes": [{"id": "n1", "action": "backup_db",
                   "target_asset_id": "asset-invented", "config": {}}],
        "edges": [],
    }), &targets).unwrap_err();
    assert!(err.iter().any(|e| e.contains("不存在")), "{err:?}");
    // 未知动作 / 非数组 nodes / 悬空边 / 坏 cron：全部拒绝并列因
    for bad in [
        json!({"nodes": [{"id": "n1", "action": "rm_rf_everything"}], "edges": []}),
        json!({"nodes": {"n1": {}}, "edges": []}),
        json!({"nodes": [{"id": "n1", "action": "health"}],
               "edges": [{"from": "n1", "to": "ghost"}]}),
        json!({"cron": "不是 cron",
               "nodes": [{"id": "n1", "action": "health"}], "edges": []}),
        json!({"nodes": [], "edges": []}),
    ] {
        assert!(validate_model_draft(&bad, &targets).is_err(), "{bad}");
    }
    // 失败保留草稿：骨架停用未授权、带原文与错误
    let kept = preserved_failed_draft("每晚备份生产库", "模型请求失败：超时");
    assert_eq!(kept["draft"]["enabled"], json!(false));
    assert_eq!(kept["authorized"], json!(false));
    assert_eq!(kept["preserved"], json!(true));
    assert_eq!(kept["source"], json!("model"));
    assert!(kept["error"].as_str().unwrap().contains("超时"));
    assert_eq!(kept["draft"]["original_text"], json!("每晚备份生产库"));
}

#[test]
fn r11_target_rows_stable_identity() {
    let mut r = run_record("run-x", "s1", 100, TaskStatus::Partial);
    r.payload = json!({"run_detail": {"steps": [
        {"step_id": "n1", "action": "backup_db", "targets": [
            {"target": "生产库", "target_id": "asset-a", "status": "success"},
            {"target": "生产库", "target_id": "asset-b", "status": "unknown"},
        ]}]}});
    let rows = run_target_rows(&[r]);
    let summary = summarize_run_targets(&rows);
    assert_eq!(summary.len(), 2);
    assert_eq!(summary.iter().find(|t| t.target_id == "asset-b").unwrap()
        .unknown, 1);
}

#[test]
fn p12_light_grouped_queries_latest_count_and_handling() {
    let store = AssetStore::open(std::path::Path::new(":memory:"), "pw").unwrap();
    // s1 三条（最新带 run_detail/handling）、s2 一条、非 schedule 一条
    for (id, schedule_id, started_at) in
        [("r1", "s1", 100), ("r2", "s1", 200), ("r3", "s1", 300), ("r4", "s2", 150)]
    {
        let mut record = run_record(id, schedule_id, started_at, TaskStatus::Completed);
        record.finished_at = started_at + 10;
        record.log = "x".repeat(10_000);
        if id == "r3" {
            record.payload = json!({
                "run_detail": {
                    "waiting_approval": {"step": 1},
                    "handling": "retry",
                    "handling_secs": 42.5,
                    "steps": []
                },
                "other_wide_field": "y".repeat(10_000)
            });
        }
        store.task_upsert(record).unwrap();
    }
    let mut other = run_record("r5", "s1", 400, TaskStatus::Completed);
    other.source = "query".into();
    store.task_upsert(other).unwrap();

    // latest + count 一次 window 查询；run_detail 带回、宽字段不带
    let latest = store.schedule_latest_runs().unwrap();
    assert_eq!(latest.len(), 2);
    let (s1_latest, s1_total) = latest.iter().find(|(r, _)| r.schedule_id == "s1").unwrap();
    assert_eq!(s1_latest.id, "r3");
    assert_eq!(*s1_total, 3);
    assert_eq!(s1_latest.run_detail["waiting_approval"]["step"], 1);
    assert!(s1_latest.run_detail.get("other_wide_field").is_none());

    // 分组最近 N 条：每任务独立限额，handling 标量抽取
    let grouped = store.schedule_runs_recent_grouped(2).unwrap();
    let s1: Vec<_> = grouped.iter().filter(|r| r.schedule_id == "s1").collect();
    assert_eq!(s1.len(), 2);
    assert_eq!(s1[0].id, "r3");
    assert_eq!(s1[0].handling, "retry");
    assert_eq!(s1[0].handling_secs, 42.5);
    assert_eq!(grouped.iter().filter(|r| r.schedule_id == "s2").count(), 1);

    // 轻量分页总数只数 schedule 来源
    let (page, total) = store.schedule_runs_page_light(2, 0).unwrap();
    assert_eq!(total, 4);
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].id, "r3");
}
