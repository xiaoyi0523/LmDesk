//! 告警（路线图 ALERT01-04）：阈值规则状态机（持续时长+恢复滞回，
//! 短时尖峰不报警、不重复报警）、目标故障/采集失败/权限不足区分、
//! 确认/静默/合并/回溯、通知载荷脱敏预览、证书到期与磁盘耗尽预测
//! （历史不足不输出确定预测）、多主机自定义看板配置。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

// ---- ALERT01 阈值规则 ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertMetric {
    CpuPercent,
    MemoryPercent,
    DiskPercent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlertRule {
    pub id: String,
    pub name: String,
    pub target_id: String,
    pub metric: AlertMetric,
    /// 触发阈值（>= 触发）
    pub threshold: f64,
    /// 持续时长秒：连续超阈达到该时长才报警（0=立即）
    pub duration_secs: i64,
    /// 恢复阈值（<= 恢复）；应低于触发阈值形成滞回，缺省=触发阈值
    #[serde(default)]
    pub recovery_threshold: Option<f64>,
    /// 恢复持续时长秒
    #[serde(default)]
    pub recovery_duration_secs: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetricSample {
    pub target_id: String,
    pub metric: AlertMetric,
    pub ts_ms: i64,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlertEvent {
    pub rule_id: String,
    pub target_id: String,
    /// firing | recovered
    pub kind: String,
    pub ts_ms: i64,
    pub value: f64,
    pub message: String,
}

/// 对一条规则按时间序评估采样：只在状态翻转时产事件（首次异常与
/// 恢复各一条），持续超阈不重复报警，短时尖峰（<duration）不报警。
pub fn evaluate_rule(rule: &AlertRule, samples: &[MetricSample]) -> Vec<AlertEvent> {
    if !rule.enabled {
        return Vec::new();
    }
    let recovery = rule.recovery_threshold.unwrap_or(rule.threshold);
    let mut pts: Vec<&MetricSample> = samples
        .iter()
        .filter(|s| s.target_id == rule.target_id && s.metric == rule.metric)
        .collect();
    pts.sort_by_key(|s| s.ts_ms);
    let mut events = Vec::new();
    let mut firing = false;
    let mut over_since: Option<i64> = None;
    let mut under_since: Option<i64> = None;
    for p in pts {
        if !firing {
            if p.value >= rule.threshold {
                let since = *over_since.get_or_insert(p.ts_ms);
                if p.ts_ms - since >= rule.duration_secs.max(0) * 1000 {
                    firing = true;
                    under_since = None;
                    events.push(AlertEvent {
                        rule_id: rule.id.clone(),
                        target_id: rule.target_id.clone(),
                        kind: "firing".into(),
                        ts_ms: p.ts_ms,
                        value: p.value,
                        message: format!(
                            "{}：{} 持续 {} 秒达到 {:.1}（阈值 {:.1}）",
                            rule.name,
                            metric_label(rule.metric),
                            rule.duration_secs,
                            p.value,
                            rule.threshold
                        ),
                    });
                }
            } else {
                over_since = None;
            }
        } else if p.value <= recovery {
            let since = *under_since.get_or_insert(p.ts_ms);
            if p.ts_ms - since >= rule.recovery_duration_secs.max(0) * 1000 {
                firing = false;
                over_since = None;
                events.push(AlertEvent {
                    rule_id: rule.id.clone(),
                    target_id: rule.target_id.clone(),
                    kind: "recovered".into(),
                    ts_ms: p.ts_ms,
                    value: p.value,
                    message: format!(
                        "{}：{} 已恢复到 {:.1}（恢复阈值 {:.1}）",
                        rule.name,
                        metric_label(rule.metric),
                        p.value,
                        recovery
                    ),
                });
            }
        } else {
            under_since = None;
        }
    }
    events
}

pub fn metric_label(m: AlertMetric) -> &'static str {
    match m {
        AlertMetric::CpuPercent => "CPU 使用率",
        AlertMetric::MemoryPercent => "内存使用率",
        AlertMetric::DiskPercent => "磁盘使用率",
    }
}

// ---- ALERT02 故障检测分类 ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectKind {
    ServerOffline,
    ContainerExited,
    ContainerRestartFrequent,
    DatabaseUnavailable,
    SlowQuery,
    BackupOverdue,
}

/// 观测结论：区分目标真故障 / 采集失败 / 权限不足（后两者不报目标故障）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObserveStatus {
    Ok,
    TargetFault,
    CollectFailed,
    PermissionDenied,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Observation {
    pub target_id: String,
    pub target_name: String,
    pub kind: DetectKind,
    pub status: ObserveStatus,
    pub ts_ms: i64,
    #[serde(default)]
    pub detail: String,
    /// 容器重启次数 / 慢查询条数 / 备份逾期小时等量化值
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub threshold: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Incident {
    pub id: String,
    pub fingerprint: String,
    pub target_id: String,
    pub title: String,
    /// critical | warn | unknown
    pub severity: String,
    /// active | acked | silenced | resolved
    pub state: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub count: u64,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub silenced_until_ms: Option<i64>,
    #[serde(default)]
    pub merged_ids: Vec<String>,
    /// 回溯轨迹：created/acked/silenced/merged/resolved/recurred
    #[serde(default)]
    pub history: Vec<String>,
}

fn detect_label(k: DetectKind) -> &'static str {
    match k {
        DetectKind::ServerOffline => "服务器离线",
        DetectKind::ContainerExited => "容器异常退出",
        DetectKind::ContainerRestartFrequent => "容器频繁重启",
        DetectKind::DatabaseUnavailable => "数据库不可用",
        DetectKind::SlowQuery => "慢查询",
        DetectKind::BackupOverdue => "备份逾期",
    }
}

/// 把观测转成事件：Ok 不产生；TargetFault 按种类定级；采集失败/权限
/// 不足产生 severity=unknown 的「无法判断」事件，不冒充目标故障。
/// 量化型（重启次数/慢查询/备份逾期）未达阈值不产生。
pub fn classify_observations(obs: &[Observation]) -> Vec<Incident> {
    let mut out = Vec::new();
    for o in obs {
        if o.status == ObserveStatus::Ok {
            continue;
        }
        if o.status == ObserveStatus::TargetFault {
            if let (Some(v), Some(t)) = (o.value, o.threshold) {
                if v < t {
                    continue;
                }
            }
        }
        let (severity, title) = match o.status {
            ObserveStatus::TargetFault => {
                let sev = match o.kind {
                    DetectKind::ServerOffline
                    | DetectKind::DatabaseUnavailable
                    | DetectKind::ContainerExited => "critical",
                    _ => "warn",
                };
                (sev, format!("{}：{}", o.target_name, detect_label(o.kind)))
            }
            ObserveStatus::CollectFailed => {
                ("unknown", format!("{}：{} 采集失败，无法判断", o.target_name, detect_label(o.kind)))
            }
            ObserveStatus::PermissionDenied => {
                ("unknown", format!("{}：{} 权限不足，无法判断", o.target_name, detect_label(o.kind)))
            }
            ObserveStatus::Ok => unreachable!(),
        };
        out.push(Incident {
            id: format!("{}-{:?}-{}", o.target_id, o.kind, o.ts_ms),
            fingerprint: format!("{}:{:?}:{:?}", o.target_id, o.kind, o.status),
            target_id: o.target_id.clone(),
            title,
            severity: severity.into(),
            state: "active".into(),
            first_seen_ms: o.ts_ms,
            last_seen_ms: o.ts_ms,
            count: 1,
            detail: o.detail.clone(),
            silenced_until_ms: None,
            merged_ids: Vec::new(),
            history: vec![format!("created@{}", o.ts_ms)],
        });
    }
    out
}

// ---- ALERT03 确认 / 静默 / 合并 / 回溯 ----
pub fn ack_incident(inc: &mut Incident, now_ms: i64) {
    if inc.state == "active" {
        inc.state = "acked".into();
        inc.history.push(format!("acked@{now_ms}"));
    }
}

pub fn silence_incident(inc: &mut Incident, until_ms: i64, now_ms: i64) {
    inc.state = "silenced".into();
    inc.silenced_until_ms = Some(until_ms);
    inc.history.push(format!("silenced_until@{until_ms} by@{now_ms}"));
}

/// 静默到期自动回到 active（仍未恢复时）；返回是否发生了变化。
pub fn refresh_silence(inc: &mut Incident, now_ms: i64) -> bool {
    if inc.state == "silenced" && inc.silenced_until_ms.map_or(false, |u| now_ms >= u) {
        inc.state = "active".into();
        inc.silenced_until_ms = None;
        inc.history.push(format!("silence_expired@{now_ms}"));
        return true;
    }
    false
}

/// 合并同 fingerprint 且时间窗内的重复事件：保留最早一条，
/// count 累加、last_seen 取最大、被合并 id 记入 merged_ids 可回溯。
pub fn merge_incidents(incidents: Vec<Incident>, window_ms: i64) -> Vec<Incident> {
    let mut by_fp: HashMap<String, Incident> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for inc in incidents {
        match by_fp.get_mut(&inc.fingerprint) {
            Some(existing)
                if inc.first_seen_ms - existing.last_seen_ms <= window_ms
                    && existing.state != "resolved" =>
            {
                existing.count += inc.count;
                existing.last_seen_ms = existing.last_seen_ms.max(inc.last_seen_ms);
                existing.merged_ids.push(inc.id.clone());
                existing.history.push(format!("merged:{}@{}", inc.id, inc.first_seen_ms));
            }
            _ => {
                order.push(inc.fingerprint.clone());
                by_fp.insert(inc.fingerprint.clone(), inc);
            }
        }
    }
    order.into_iter().filter_map(|fp| by_fp.remove(&fp)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyChannel {
    Desktop,
    Webhook,
    Feishu,
    Dingtalk,
    Wecom,
}

/// 脱敏：密码/令牌键值、Bearer、IPv4 地址打码（通知外发前预览同口径）。
pub fn redact_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in text.split_inclusive(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let lower = token.to_ascii_lowercase();
        let sensitive_key = ["password", "passwd", "token", "secret", "api_key", "apikey", "authorization"]
            .iter()
            .any(|k| lower.contains(k));
        if sensitive_key && (token.contains('=') || token.contains(':')) {
            let sep = token.find(['=', ':']).unwrap();
            out.push_str(&token[..=sep]);
            out.push_str("***");
            // 保留尾部分隔符
            if let Some(last) = token.chars().last() {
                if last.is_whitespace() || last == ',' || last == ';' {
                    out.push(last);
                }
            }
            continue;
        }
        out.push_str(&mask_ipv4(token));
    }
    out
}

fn mask_ipv4(s: &str) -> String {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() == 4
        && parts.iter().all(|p| {
            let t = p.trim_matches(|c: char| !c.is_ascii_digit());
            !t.is_empty() && t.len() <= 3 && t.chars().all(|c| c.is_ascii_digit())
        })
    {
        // 保留首尾非数字字符（如括号/端口冒号后的部分由调用方 token 决定）
        let first_digit = s.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        format!("{}*.*.*.*", &s[..first_digit])
    } else {
        s.to_string()
    }
}

/// 生成各渠道通知载荷（脱敏后）。发送动作由应用层执行（桌面通知/
/// Webhook POST）；本函数即「发送前预览」看到的最终内容。
pub fn notification_payload(channel: NotifyChannel, inc: &Incident) -> serde_json::Value {
    let title = redact_text(&inc.title);
    let body = redact_text(&format!(
        "{}\n目标：{}\n级别：{}\n首次：{} 最近：{} 次数：{}",
        inc.detail, inc.target_id, inc.severity, inc.first_seen_ms, inc.last_seen_ms, inc.count
    ));
    match channel {
        NotifyChannel::Desktop => serde_json::json!({"title": title, "body": body}),
        NotifyChannel::Webhook => serde_json::json!({
            "event": "lmdesk.alert", "title": title, "body": body,
            "severity": inc.severity, "target_id": inc.target_id,
            "fingerprint": inc.fingerprint, "count": inc.count,
        }),
        NotifyChannel::Feishu => serde_json::json!({
            "msg_type": "text", "content": {"text": format!("{title}\n{body}")}
        }),
        NotifyChannel::Dingtalk => serde_json::json!({
            "msgtype": "markdown",
            "markdown": {"title": title, "text": format!("### {title}\n\n{body}")}
        }),
        NotifyChannel::Wecom => serde_json::json!({
            "msgtype": "markdown",
            "markdown": {"content": format!("**{title}**\n{body}")}
        }),
    }
}

// ---- ALERT04 证书 / 磁盘预测 / 看板 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CertAlert {
    pub name: String,
    pub days_left: i64,
    /// ok | warn | critical | expired
    pub level: String,
}

pub fn cert_alert(name: &str, not_after_ms: i64, now_ms: i64, warn_days: i64, critical_days: i64) -> CertAlert {
    let days_left = (not_after_ms - now_ms).div_euclid(86_400_000);
    let level = if days_left < 0 {
        "expired"
    } else if days_left <= critical_days {
        "critical"
    } else if days_left <= warn_days {
        "warn"
    } else {
        "ok"
    };
    CertAlert { name: name.into(), days_left, level: level.into() }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiskForecast {
    /// insufficient_history | stable | exhausting
    pub status: String,
    pub eta_ms: Option<i64>,
    pub growth_bytes_per_day: Option<f64>,
    pub basis: String,
}

/// 线性回归预测磁盘耗尽：样本 <4 或跨度 <3 天不输出确定预测；
/// 斜率 <=0 判 stable。points: (ts_ms, used_bytes)，total 为容量。
pub fn disk_forecast(points: &[(i64, u64)], total_bytes: u64) -> DiskForecast {
    let mut pts: Vec<(i64, u64)> = points.to_vec();
    pts.sort_by_key(|p| p.0);
    pts.dedup_by_key(|p| p.0);
    let span_ms = match (pts.first(), pts.last()) {
        (Some(a), Some(b)) => b.0 - a.0,
        _ => 0,
    };
    if pts.len() < 4 || span_ms < 3 * 86_400_000 {
        return DiskForecast {
            status: "insufficient_history".into(),
            eta_ms: None,
            growth_bytes_per_day: None,
            basis: format!(
                "历史样本 {} 个、跨度 {:.1} 天，不足 4 个样本/3 天，不输出确定预测",
                pts.len(),
                span_ms as f64 / 86_400_000.0
            ),
        };
    }
    let n = pts.len() as f64;
    let xs: Vec<f64> = pts.iter().map(|p| p.0 as f64 / 86_400_000.0).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.1 as f64).collect();
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let denom: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    let slope = if denom == 0.0 {
        0.0
    } else {
        xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / denom
    };
    if slope <= 0.0 {
        return DiskForecast {
            status: "stable".into(),
            eta_ms: None,
            growth_bytes_per_day: Some(slope),
            basis: format!("近 {:.1} 天用量无增长趋势（{slope:.0} 字节/天）", span_ms as f64 / 86_400_000.0),
        };
    }
    let last = pts.last().unwrap();
    let remaining = total_bytes.saturating_sub(last.1) as f64;
    let days = remaining / slope;
    DiskForecast {
        status: "exhausting".into(),
        eta_ms: Some(last.0 + (days * 86_400_000.0) as i64),
        growth_bytes_per_day: Some(slope),
        basis: format!(
            "{} 个样本、跨度 {:.1} 天线性回归：增长 {:.0} 字节/天，剩余 {:.0} 字节",
            pts.len(),
            span_ms as f64 / 86_400_000.0,
            slope,
            remaining
        ),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DashboardWidget {
    pub host_id: String,
    pub metric: String,
    #[serde(default = "one")]
    pub span: u32,
}
fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Dashboard {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub widgets: Vec<DashboardWidget>,
}

/// 校验并规范化看板：去重同主机同指标、span 夹 1..=4、空主机/指标剔除。
pub fn normalize_dashboard(mut d: Dashboard) -> Result<Dashboard, String> {
    if d.name.trim().is_empty() {
        return Err("看板名称不能为空".into());
    }
    let mut seen = std::collections::HashSet::new();
    d.widgets.retain(|w| {
        !w.host_id.trim().is_empty()
            && !w.metric.trim().is_empty()
            && seen.insert((w.host_id.clone(), w.metric.clone()))
    });
    for w in &mut d.widgets {
        w.span = w.span.clamp(1, 4);
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> AlertRule {
        AlertRule {
            id: "r1".into(), name: "CPU高".into(), target_id: "h1".into(),
            metric: AlertMetric::CpuPercent, threshold: 90.0, duration_secs: 60,
            recovery_threshold: Some(80.0), recovery_duration_secs: 30, enabled: true,
        }
    }
    fn sample(ts: i64, v: f64) -> MetricSample {
        MetricSample { target_id: "h1".into(), metric: AlertMetric::CpuPercent, ts_ms: ts, value: v }
    }

    #[test]
    fn alert01_spike_no_fire_sustained_once_then_recover() {
        // 尖峰 30 秒 < 60 秒持续要求：不报警
        let spike = vec![sample(0, 95.0), sample(30_000, 95.0), sample(40_000, 10.0)];
        assert!(evaluate_rule(&rule(), &spike).is_empty());
        // 持续超阈：只报一次；滞回区 85 不恢复；降到 70 持续 30 秒恢复一次
        let pts = vec![
            sample(0, 95.0), sample(60_000, 96.0), sample(120_000, 97.0),
            sample(180_000, 85.0), sample(240_000, 70.0), sample(270_000, 70.0),
            sample(300_000, 70.0),
        ];
        let ev = evaluate_rule(&rule(), &pts);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].kind, "firing");
        assert_eq!(ev[0].ts_ms, 60_000);
        assert_eq!(ev[1].kind, "recovered");
        assert_eq!(ev[1].ts_ms, 270_000);
    }

    #[test]
    fn alert02_distinguish_fault_collect_permission() {
        let o = |kind, status, value, threshold| Observation {
            target_id: "h1".into(), target_name: "生产机".into(), kind, status,
            ts_ms: 1000, detail: "d".into(), value, threshold,
        };
        let inc = classify_observations(&[
            o(DetectKind::ServerOffline, ObserveStatus::TargetFault, None, None),
            o(DetectKind::DatabaseUnavailable, ObserveStatus::CollectFailed, None, None),
            o(DetectKind::SlowQuery, ObserveStatus::PermissionDenied, None, None),
            o(DetectKind::ContainerRestartFrequent, ObserveStatus::TargetFault, Some(2.0), Some(5.0)),
            o(DetectKind::BackupOverdue, ObserveStatus::TargetFault, Some(48.0), Some(24.0)),
            o(DetectKind::ContainerExited, ObserveStatus::Ok, None, None),
        ]);
        assert_eq!(inc.len(), 4);
        assert_eq!(inc[0].severity, "critical");
        assert_eq!(inc[1].severity, "unknown");
        assert!(inc[1].title.contains("采集失败"));
        assert!(inc[2].title.contains("权限不足"));
        assert!(inc[3].title.contains("备份逾期"));
    }

    #[test]
    fn alert03_ack_silence_merge_and_redacted_payload() {
        let o = Observation {
            target_id: "h1".into(), target_name: "机".into(), kind: DetectKind::ServerOffline,
            status: ObserveStatus::TargetFault, ts_ms: 0,
            detail: "host 192.168.1.10 password=hunter2 token: abc".into(),
            value: None, threshold: None,
        };
        let mut incs = classify_observations(&[o.clone(), Observation { ts_ms: 60_000, ..o.clone() }]);
        let merged = merge_incidents(incs.clone(), 300_000);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].count, 2);
        assert_eq!(merged[0].merged_ids.len(), 1);
        let inc = &mut incs[0];
        ack_incident(inc, 1000);
        assert_eq!(inc.state, "acked");
        silence_incident(inc, 10_000, 2000);
        assert_eq!(inc.state, "silenced");
        assert!(!refresh_silence(inc, 5_000));
        assert!(refresh_silence(inc, 10_000));
        assert_eq!(inc.state, "active");
        assert!(inc.history.len() >= 4, "回溯轨迹保留");
        for ch in [NotifyChannel::Desktop, NotifyChannel::Webhook, NotifyChannel::Feishu,
                   NotifyChannel::Dingtalk, NotifyChannel::Wecom] {
            let payload = notification_payload(ch, inc).to_string();
            assert!(!payload.contains("hunter2"), "{ch:?} 泄漏密码");
            assert!(!payload.contains("192.168.1.10"), "{ch:?} 泄漏 IP");
        }
        assert!(redact_text("password=x ok").contains("password=***"));
    }

    #[test]
    fn alert04_cert_forecast_dashboard() {
        let day = 86_400_000i64;
        assert_eq!(cert_alert("a", 10 * day, 0, 30, 7).level, "warn");
        assert_eq!(cert_alert("a", 3 * day, 0, 30, 7).level, "critical");
        assert_eq!(cert_alert("a", -day, 0, 30, 7).level, "expired");
        assert_eq!(cert_alert("a", 90 * day, 0, 30, 7).level, "ok");
        // 历史不足不预测
        let f = disk_forecast(&[(0, 100), (day, 200)], 1000);
        assert_eq!(f.status, "insufficient_history");
        assert_eq!(f.eta_ms, None);
        // 每天涨 100，容量 1000，末值 400 -> 约 6 天后耗尽
        let pts: Vec<(i64, u64)> = (0..5).map(|d| (d * day, 100 + d as u64 * 100)).collect();
        let f = disk_forecast(&pts, 1000);
        assert_eq!(f.status, "exhausting");
        let eta_days = (f.eta_ms.unwrap() - 4 * day) / day;
        assert!((5..=6).contains(&eta_days), "eta {eta_days}");
        let flat: Vec<(i64, u64)> = (0..5).map(|d| (d * day, 500)).collect();
        assert_eq!(disk_forecast(&flat, 1000).status, "stable");
        let d = normalize_dashboard(Dashboard {
            id: "d1".into(), name: "多主机".into(),
            widgets: vec![
                DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 9 },
                DashboardWidget { host_id: "h1".into(), metric: "cpu".into(), span: 1 },
                DashboardWidget { host_id: "".into(), metric: "mem".into(), span: 1 },
            ],
        }).unwrap();
        assert_eq!(d.widgets.len(), 1);
        assert_eq!(d.widgets[0].span, 4);
    }
}
