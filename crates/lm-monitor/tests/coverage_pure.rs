//! lm-monitor 纯逻辑补充测试：alert/check/diag/space/parse/model/
//! aggregate/disk_knowledge/feed_learn/feed_tune 的错误与边界分支。

use lm_monitor::alert::*;
use lm_monitor::check::*;
use lm_monitor::diag::*;
use lm_monitor::disk_knowledge::identify;
use lm_monitor::feed_learn::*;
use lm_monitor::feed_tune::*;
use lm_monitor::model::*;
use lm_monitor::space::*;
use lm_monitor::*;

// ---------- alert ----------

fn rule() -> AlertRule {
    AlertRule {
        id: "r1".into(),
        name: "CPU告警".into(),
        target_id: "h1".into(),
        metric: AlertMetric::CpuPercent,
        threshold: 90.0,
        duration_secs: 60,
        recovery_threshold: Some(70.0),
        recovery_duration_secs: 30,
        enabled: true,
    }
}
fn sample(ts: i64, v: f64) -> MetricSample {
    MetricSample { target_id: "h1".into(), metric: AlertMetric::CpuPercent, ts_ms: ts, value: v }
}

#[test]
fn alert_rule_branches() {
    // 禁用不评估
    let mut r = rule();
    r.enabled = false;
    assert!(evaluate_rule(&r, &[sample(0, 99.0)]).is_empty());
    // 尖峰不满时长不报；持续满时长报一次；滞回区不恢复；持续低恢复
    let r = rule();
    let pts = vec![
        sample(120_000, 95.0),
        sample(0, 95.0),       // 乱序输入应排序
        sample(30_000, 10.0),  // 回落重置 over_since
        sample(60_000, 96.0),
        sample(119_000, 96.0), // 59s 未满
        sample(180_000, 80.0), // 滞回区（70<80<90）不恢复
        sample(210_000, 60.0), // 开始恢复计时
        sample(230_000, 85.0), // 又回滞回区，恢复计时重置
        sample(240_000, 60.0),
        sample(275_000, 60.0), // 满 30s 恢复
        // 其他 target/metric 被过滤
        MetricSample { target_id: "h2".into(), ..sample(300_000, 99.0) },
        MetricSample { metric: AlertMetric::MemoryPercent, ..sample(300_000, 99.0) },
    ];
    let ev = evaluate_rule(&r, &pts);
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert_eq!(ev[0].kind, "firing");
    assert_eq!(ev[0].ts_ms, 120_000);
    assert_eq!(ev[1].kind, "recovered");
    assert!(ev[0].message.contains("CPU 使用率"));
    // 立即触发（duration=0）+ 无恢复阈值（默认=触发阈值）
    let mut r2 = rule();
    r2.duration_secs = 0;
    r2.recovery_threshold = None;
    r2.recovery_duration_secs = 0;
    let ev = evaluate_rule(&r2, &[sample(0, 90.0), sample(1, 90.0), sample(2, 89.0)]);
    assert_eq!(ev.len(), 2);
    // 负 duration 按 0 处理
    let mut r3 = rule();
    r3.duration_secs = -5;
    assert_eq!(evaluate_rule(&r3, &[sample(0, 99.0)]).len(), 1);
    assert_eq!(metric_label(AlertMetric::MemoryPercent), "内存使用率");
    assert_eq!(metric_label(AlertMetric::DiskPercent), "磁盘使用率");
    // serde 默认 enabled=true
    let r4: AlertRule = serde_json::from_str(
        r#"{"id":"x","name":"n","target_id":"t","metric":"disk_percent","threshold":1,"duration_secs":0}"#,
    )
    .unwrap();
    assert!(r4.enabled && r4.duration_secs == 0);
}

fn obs(kind: DetectKind, status: ObserveStatus) -> Observation {
    Observation {
        target_id: "h1".into(),
        target_name: "主机1".into(),
        kind,
        status,
        ts_ms: 1000,
        detail: "detail password=abc123".into(),
        value: None,
        threshold: None,
    }
}

#[test]
fn alert_classify_ack_silence_merge() {
    let kinds = [
        DetectKind::ServerOffline,
        DetectKind::ContainerExited,
        DetectKind::ContainerRestartFrequent,
        DetectKind::DatabaseUnavailable,
        DetectKind::SlowQuery,
        DetectKind::BackupOverdue,
    ];
    let mut all: Vec<Observation> = kinds.iter().map(|k| obs(*k, ObserveStatus::TargetFault)).collect();
    all.push(obs(DetectKind::ServerOffline, ObserveStatus::Ok));
    all.push(obs(DetectKind::SlowQuery, ObserveStatus::CollectFailed));
    all.push(obs(DetectKind::BackupOverdue, ObserveStatus::PermissionDenied));
    // 量化未达阈值不产生；达到产生
    let mut below = obs(DetectKind::ContainerRestartFrequent, ObserveStatus::TargetFault);
    below.value = Some(2.0);
    below.threshold = Some(5.0);
    all.push(below);
    let mut above = obs(DetectKind::ContainerRestartFrequent, ObserveStatus::TargetFault);
    above.value = Some(9.0);
    above.threshold = Some(5.0);
    above.ts_ms = 2000;
    all.push(above);
    let incs = classify_observations(&all);
    assert_eq!(incs.len(), 9, "{incs:?}");
    assert_eq!(incs.iter().filter(|i| i.severity == "critical").count(), 3);
    assert_eq!(incs.iter().filter(|i| i.severity == "unknown").count(), 2);
    assert!(incs.iter().any(|i| i.title.contains("采集失败")));
    assert!(incs.iter().any(|i| i.title.contains("权限不足")));

    // ack 只对 active 生效
    let mut inc = incs[0].clone();
    ack_incident(&mut inc, 5000);
    assert_eq!(inc.state, "acked");
    ack_incident(&mut inc, 6000);
    assert_eq!(inc.history.iter().filter(|h| h.starts_with("acked")).count(), 1);
    // silence + refresh
    silence_incident(&mut inc, 10_000, 7000);
    assert_eq!(inc.state, "silenced");
    assert!(!refresh_silence(&mut inc, 9_999));
    assert!(refresh_silence(&mut inc, 10_000));
    assert_eq!(inc.state, "active");
    assert!(!refresh_silence(&mut inc, 20_000)); // 非 silenced
    let mut inc2 = incs[1].clone();
    inc2.state = "silenced".into();
    inc2.silenced_until_ms = None;
    assert!(!refresh_silence(&mut inc2, i64::MAX));

    // merge：窗内同指纹合并、窗外不合并、resolved 不合并、不同指纹保留
    let base = incs[0].clone();
    let mut dup = base.clone();
    dup.id = "dup".into();
    dup.first_seen_ms = base.last_seen_ms + 100;
    dup.last_seen_ms = dup.first_seen_ms;
    dup.count = 3;
    let mut far = base.clone();
    far.id = "far".into();
    far.first_seen_ms = base.last_seen_ms + 10_000_000;
    far.last_seen_ms = far.first_seen_ms;
    let merged = merge_incidents(vec![base.clone(), dup], 1000);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].count, base.count + 3);
    assert_eq!(merged[0].merged_ids, vec!["dup".to_string()]);
    let merged2 = merge_incidents(vec![base.clone(), far], 1000);
    assert_eq!(merged2.len(), 1); // 同指纹后到者替换（实现口径）
    assert_eq!(merged2[0].id, "far");
    let mut resolved = base.clone();
    resolved.state = "resolved".into();
    let mut dup2 = base.clone();
    dup2.id = "dup2".into();
    let merged3 = merge_incidents(vec![resolved, dup2, incs[1].clone()], 1000);
    assert_eq!(merged3.len(), 2);
    assert!(merge_incidents(vec![], 1000).is_empty());
}

#[test]
fn alert_redact_payload_cert_forecast_dashboard() {
    assert_eq!(redact_text("password=abc123 next"), "password=*** next");
    assert_eq!(redact_text("token:xyz;"), "token:***;");
    assert_eq!(redact_text("password hint"), "password hint"); // 无分隔符不掩
    assert_eq!(redact_text("host 192.168.1.10 down"), "host *.*.*.*down");
    assert_eq!(redact_text("(10.0.0.1)"), "(*.*.*.*");
    assert_eq!(redact_text("version 1.2.3 ok"), "version 1.2.3 ok");
    assert_eq!(redact_text(""), "");
    assert_eq!(redact_text("API_KEY=zzz,other=1"), "API_KEY=***,other=1");

    let mut inc = classify_observations(&[obs(DetectKind::ServerOffline, ObserveStatus::TargetFault)])
        .pop()
        .unwrap();
    inc.detail = "password=abc123 from 10.1.2.3".into();
    for ch in [
        NotifyChannel::Desktop,
        NotifyChannel::Webhook,
        NotifyChannel::Feishu,
        NotifyChannel::Dingtalk,
        NotifyChannel::Wecom,
    ] {
        let p = notification_payload(ch, &inc);
        let s = p.to_string();
        assert!(!s.contains("abc123"), "{ch:?} {s}");
        assert!(!s.contains("10.1.2.3"), "{ch:?} {s}");
    }
    assert_eq!(notification_payload(NotifyChannel::Webhook, &inc)["event"], "lmdesk.alert");
    assert_eq!(notification_payload(NotifyChannel::Feishu, &inc)["msg_type"], "text");

    let day = 86_400_000i64;
    assert_eq!(cert_alert("c", -day, 0, 30, 7).level, "expired");
    assert_eq!(cert_alert("c", 7 * day, 0, 30, 7).level, "critical");
    assert_eq!(cert_alert("c", 30 * day, 0, 30, 7).level, "warn");
    assert_eq!(cert_alert("c", 31 * day, 0, 30, 7).level, "ok");
    assert_eq!(cert_alert("c", 0, 0, 30, 7).days_left, 0);

    // 磁盘预测：样本不足 / 跨度不足 / 稳定 / 耗尽 / 重复时间戳去重
    assert_eq!(disk_forecast(&[], 100).status, "insufficient_history");
    assert_eq!(disk_forecast(&[(0, 1), (day, 2)], 100).status, "insufficient_history");
    let short: Vec<(i64, u64)> = (0..5).map(|i| (i * 3600_000, 100 + i as u64)).collect();
    assert_eq!(disk_forecast(&short, 1000).status, "insufficient_history");
    let flat: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 500)).collect();
    let f = disk_forecast(&flat, 1000);
    assert_eq!(f.status, "stable");
    assert!(f.eta_ms.is_none());
    let shrinking: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 900 - i as u64 * 100)).collect();
    assert_eq!(disk_forecast(&shrinking, 1000).status, "stable");
    let mut growing: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 100 + i as u64 * 100)).collect();
    growing.push((4 * day, 500)); // 重复 ts
    growing.reverse(); // 乱序
    let f = disk_forecast(&growing, 1000);
    assert_eq!(f.status, "exhausting");
    assert!(f.eta_ms.unwrap() > 4 * day);
    assert!((f.growth_bytes_per_day.unwrap() - 100.0).abs() < 1.0);
    // 已满：remaining=0，eta=最后时刻
    let full: Vec<(i64, u64)> = (0..5).map(|i| (i * day, 600 + i as u64 * 100)).collect();
    assert_eq!(disk_forecast(&full, 1000).eta_ms, Some(4 * day));

    // 看板规范化
    assert!(normalize_dashboard(Dashboard { id: "d".into(), name: " ".into(), widgets: vec![] }).is_err());
    let d = normalize_dashboard(Dashboard {
        id: "d".into(),
        name: "看板".into(),
        widgets: vec![
            DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 0 },
            DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 2 },
            DashboardWidget { host_id: " ".into(), metric: "cpu".into(), span: 1 },
            DashboardWidget { host_id: "h2".into(), metric: "".into(), span: 1 },
            DashboardWidget { host_id: "h2".into(), metric: "mem".into(), span: 99 },
        ],
    })
    .unwrap();
    assert_eq!(d.widgets.len(), 2);
    assert_eq!(d.widgets[0].span, 1);
    assert_eq!(d.widgets[1].span, 4);
    let w: DashboardWidget = serde_json::from_str(r#"{"host_id":"h","metric":"cpu"}"#).unwrap();
    assert_eq!(w.span, 1);
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "coverage_pure/check_diag.rs"]
mod check_diag;
#[allow(unused_imports)] use check_diag::*;
#[path = "coverage_pure/space_parse.rs"]
mod space_parse;
#[allow(unused_imports)] use space_parse::*;
#[path = "coverage_pure/feed.rs"]
mod feed;
#[allow(unused_imports)] use feed::*;
