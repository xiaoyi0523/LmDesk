use super::*;

// ---------- feed_learn / feed_tune ----------

#[test]
pub(super) fn feed_learn_branches() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    // 无表时 series 返回空、record 静默失败不 panic（表不存在 insert 失败被吞）
    assert!(series(&conn, "k", 0).is_empty());
    record(&conn, "k", 1.0, 1000);
    ensure_series_table(&conn);
    record(&conn, "k", f64::NAN, 1000);
    record(&conn, "k", f64::INFINITY, 1000);
    assert!(series(&conn, "k", 0).is_empty());
    record(&conn, "k", 10.0, 1_000_000);
    record(&conn, "k", 11.0, 1_000_000 + 60_000); // 10 分钟内节流
    assert_eq!(series(&conn, "k", 0).len(), 1);
    record(&conn, "k", 12.0, 1_000_000 + 11 * 60_000);
    assert_eq!(series(&conn, "k", 0).len(), 2);
    assert_eq!(series(&conn, "k", 1_000_001).len(), 1);
    // 过期清理：91 天后记录清掉旧点
    record(&conn, "k", 13.0, 1_000_000 + 91 * 86400_000);
    assert_eq!(series(&conn, "k", 0).len(), 1);

    // forecast 边界
    assert!(forecast(&[(0, 1.0); 4], 100.0).is_none());
    let short: Vec<(i64, f64)> = (0..6).map(|i| (i * 60_000, i as f64)).collect();
    assert!(forecast(&short, 100.0).is_none()); // 跨度 <1h
    let flat: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 50.0)).collect();
    let f = forecast(&flat, 100.0).unwrap();
    assert!(f.days_to.is_none() && f.slope_per_day.abs() < 1e-9);
    let down: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 100.0 - i as f64 * 5.0)).collect();
    let f = forecast(&down, 10.0).unwrap();
    assert!(f.slope_per_day < 0.0 && f.days_to.is_some());
    let up: Vec<(i64, f64)> = (0..10).map(|i| (i * 86400_000, 10.0 + i as f64)).collect();
    assert!(forecast(&up, 5.0).unwrap().days_to.is_none()); // 已越过
    assert!(forecast(&up, 1e9).unwrap().days_to.is_none()); // 太远

    assert!(eta_text(0.5, 1_700_000_000_000).contains("小时后"));
    assert!(eta_text(10.0, 1_700_000_000_000).contains("天后"));
    assert!(eta_text(200.0, 1_700_000_000_000).contains("个月后"));
    // ymd 年初/年末/闰年
    assert!(eta_text(1.0, 0).contains("1970-01-02")); // UTC+8
    assert!(eta_text(0.0, 1_709_164_800_000).contains("2024-02-29"));

    assert!(pearson(&[1.0; 7], &[1.0; 7]).is_none());
    assert!(pearson(&[1.0; 10], &(0..10).map(|i| i as f64).collect::<Vec<_>>()).is_none());
    let a: Vec<f64> = (0..10).map(|i| i as f64).collect();
    let b: Vec<f64> = (0..12).map(|i| (11 - i) as f64).collect();
    assert!(pearson(&a, &b).unwrap() < -0.99);

    let fp = sql_fingerprint("SELECT * FROM app.orders o JOIN users u ON o.uid=u.id WHERE o.id=123 AND o.name='a\\'b' AND x=\"y\"");
    assert_eq!(fp.verb, "select");
    assert_eq!(fp.tables, vec!["orders", "users"]);
    assert_eq!(fp.hash.len(), 16);
    let fp2 = sql_fingerprint("UPDATE t SET a=1.5 WHERE id IN (1,2,3)");
    assert_eq!(fp2.verb, "update");
    assert_eq!(fp2.tables, vec!["t"]);
    let fp3 = sql_fingerprint("");
    assert_eq!(fp3.verb, "");
    assert!(fp3.tables.is_empty());
    // 表名上限 4 + 去重
    let fp4 = sql_fingerprint("select * from a join b on 1 join c on 1 join d on 1 join e on 1 join a on 1");
    assert_eq!(fp4.tables.len(), 4);
    // 相同结构不同字面量指纹一致
    assert_eq!(
        sql_fingerprint("select * from t where id=1").hash,
        sql_fingerprint("SELECT  *  FROM t WHERE id=999").hash
    );
    assert_eq!(confidence_text(0.856), "置信度 86%");
}

#[test]
pub(super) fn feed_learn_prediction_branches() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let now = 1_700_000_000_000i64;
    assert!(calibration(&conn, "m").is_none());
    assert_eq!(accuracy_text(&conn, "m"), "");
    assert_eq!(overall_accuracy_text(&conn), "");
    // tune 无校准不改
    let mut f = Forecast { slope_per_day: 2.0, confidence: 0.8, days_to: Some(10.0), ..Default::default() };
    tune_forecast(&conn, "m", &mut f);
    assert_eq!(f.slope_per_day, 2.0);
    // 提前命中立即验证（正斜率）
    record_prediction(&conn, "p1", "m", 80.0, 1.0, 90.0, 20.0, 0.8, now);
    record_prediction(&conn, "p1", "m", 0.0, 9.0, 90.0, 20.0, 0.8, now); // 同 id 不覆盖
    let mut actuals = std::collections::HashMap::new();
    assert_eq!(verify_due(&conn, &actuals, now + 100 * 86400_000), 0); // 无实际值
    actuals.insert("m".to_string(), 95.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 1); // 提前命中
    assert!(calibration(&conn, "m").is_some());
    // 负斜率提前命中
    record_prediction(&conn, "p2", "m2", 50.0, -2.0, 10.0, 20.0, 0.8, now);
    actuals.insert("m2".to_string(), 5.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 1);
    // 未到期未命中不验证；到期验证
    record_prediction(&conn, "p3", "m3", 0.0, 1.0, 100.0, 3.0, 0.8, now);
    actuals.insert("m3".to_string(), 1.0);
    assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 0);
    assert_eq!(verify_due(&conn, &actuals, now + 4 * 86400_000), 1);
    assert!(overall_accuracy_text(&conn).contains("已回头验证 3 次"));
    // tune：有校准 + 无 days_to / 零斜率
    let mut f2 = Forecast { slope_per_day: 0.0, confidence: 0.9, days_to: None, ..Default::default() };
    tune_forecast(&conn, "m", &mut f2);
    assert!(f2.confidence < 0.9);
    assert_eq!(f2.slope_per_day, 0.0);
}

#[test]
pub(super) fn feed_tune_branches() {
    use lm_monitor::feed::{FeedInput, FeedItem};
    let mk = |id: &str, kind: &str| FeedItem {
        id: id.into(),
        kind: kind.into(),
        asset_id: "a1".into(),
        ..Default::default()
    };
    let mut items = vec![
        mk("offline:a1", "offline"),
        mk("latency:a1", "latency"),
        mk("disk:/", "disk"),
        mk("predict:disk-full:/", "predict"),
        mk("predict:latency:a1", "predict"),
        mk("predict:memory-top", "predict"),
        mk("predict:conn-full", "predict"),
        mk("task-failed:t9", "backup"),
        mk("task-failed:t8", "task"),
        mk("task-unknown:t7", "task"),
        mk("slow-query:week", "slow"),
        mk("query-fail:a1", "db"),
        mk("growth:queries", "growth"),
        mk("redis-bigkey:a1:1", "redis"),
        mk("docker-restart:a1:1", "docker"),
        mk("cert:a1", "cert"),
        mk("habit:a1", "habit"),
        mk("memory:local", "memory"),
        mk("cpu:anomaly", "cpu"),
        mk("corr:x", "insight"),
        mk("audit-fail:a1", "audit"),
        mk("weird", "whatever"),
    ];
    assign_quick(&mut items);
    let q = |id: &str| items.iter().find(|i| i.id == id).unwrap().quick.clone();
    assert_eq!(q("offline:a1").kind, "recheck");
    assert_eq!(q("disk:/").kind, "disk-scan");
    assert_eq!(q("predict:disk-full:/").kind, "disk-scan");
    assert_eq!(q("predict:latency:a1").kind, "recheck");
    assert_eq!(q("predict:memory-top").kind, "open");
    assert_eq!(q("predict:conn-full").kind, "open");
    assert!(q("task-failed:t9").danger);
    assert_eq!(q("task-failed:t9").payload, "t9");
    assert!(!q("task-unknown:t7").danger);
    assert_eq!(q("slow-query:week").payload, "a1");
    assert_eq!(q("memory:local").payload, "");
    assert_eq!(q("weird").kind, "open");

    // FeedQuiet serde 默认
    let quiet: FeedQuiet = serde_json::from_str("{}").unwrap();
    assert!(!quiet.enabled && quiet.start_min == 23 * 60 && quiet.end_min == 7 * 60 && quiet.learn);
    assert!(!FeedQuiet::default().enabled);

    // quiet_state：禁用 / 设置窗口跨午夜 / 同起止 / 白天窗口 / 学习
    let beijing = |h: i64, m: i64| -> i64 {
        // 某日 UTC 00:00 + (h-8) 小时 = 北京时间 h:m
        1_700_006_400_000 + (h - 8) * 3600_000 + m * 60_000
    };
    let cfg = FeedQuiet { enabled: true, start_min: 23 * 60, end_min: 7 * 60, learn: false };
    assert!(quiet_state(&cfg, &[], beijing(3, 0)).active);
    assert!(quiet_state(&cfg, &[], beijing(23, 30)).active);
    assert!(!quiet_state(&cfg, &[], beijing(12, 0)).active);
    assert!(!quiet_state(&FeedQuiet::default(), &[], beijing(3, 0)).active);
    let same = FeedQuiet { enabled: true, start_min: 600, end_min: 600, learn: false };
    assert!(!quiet_state(&same, &[], beijing(10, 0)).active);
    let day = FeedQuiet { enabled: true, start_min: 12 * 60, end_min: 14 * 60, learn: false };
    assert!(quiet_state(&day, &[], beijing(13, 0)).active);
    assert!(!quiet_state(&day, &[], beijing(14, 0)).active);

    // learn_quiet_window：样本不足 / 全天活跃 / 学到夜间
    assert!(learn_quiet_window(&[0; 49]).is_none());
    let base = 1_700_006_400i64; // UTC 00:00 = 北京 08:00
    let all_day: Vec<i64> = (0..240).map(|i| base + (i % 24) * 3600).collect();
    assert!(learn_quiet_window(&all_day).is_none());
    // 活动集中在北京 9-23 点，0-8 点安静
    let mut activity = Vec::new();
    for d in 0..10 {
        for h in 9..24 {
            activity.push(base + d * 86400 + (h - 8) * 3600);
        }
    }
    let learned = learn_quiet_window(&activity).unwrap();
    assert_eq!(learned.0, 0); // 0 点起
    let cfg_learn = FeedQuiet { enabled: true, start_min: 0, end_min: 0, learn: true };
    let st = quiet_state(&cfg_learn, &activity, beijing(3, 0));
    assert!(st.active && st.learned);
    assert!(st.text.contains("作息"));
    // 学习样本不足回退设置窗口
    let st = quiet_state(&cfg, &[1, 2, 3], beijing(3, 0));
    assert!(st.active && !st.learned);

    // apply_quiet 非安静期不暂缓
    let mut items2 = vec![FeedItem { level: "info".into(), ..Default::default() }];
    let input = FeedInput { now_ms: beijing(12, 0), quiet: cfg.clone(), ..Default::default() };
    let (state, held) = apply_quiet(&mut items2, &input, beijing(12, 0));
    assert!(!state.active && held == 0 && items2.len() == 1);
}
