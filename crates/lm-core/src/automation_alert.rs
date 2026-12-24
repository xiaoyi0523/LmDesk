//! 自动化告警：多资产指标阈值、持续阈值（连续 N 次/持续时长）、
//! 恢复通知、重复告警静默窗口、告警->任务运行证据链。纯状态机，
//! 采样与通知发送由上层负责。
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Gt,
    Ge,
    Lt,
    Le,
}
impl CompareOp {
    pub fn test(self, value: f64, threshold: f64) -> bool {
        match self {
            Self::Gt => value > threshold,
            Self::Ge => value >= threshold,
            Self::Lt => value < threshold,
            Self::Le => value <= threshold,
        }
    }
    /// 回滞后的恢复线：Gt/Ge 向下让 hysteresis，Lt/Le 向上让。
    fn recovery_threshold(self, threshold: f64, hysteresis: f64) -> f64 {
        match self {
            Self::Gt | Self::Ge => threshold - hysteresis,
            Self::Lt | Self::Le => threshold + hysteresis,
        }
    }
    fn recovered(self, value: f64, threshold: f64, hysteresis: f64) -> bool {
        let line = self.recovery_threshold(threshold, hysteresis);
        match self {
            Self::Gt | Self::Ge => value <= line,
            Self::Lt | Self::Le => value >= line,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertRule {
    pub id: String,
    /// 资产 id；"*" 表示全部资产（多资产规则）
    pub asset_id: String,
    pub metric: String,
    pub op: CompareOp,
    pub threshold: f64,
    /// 回滞带，防阈值附近抖动反复告警/恢复
    #[serde(default)]
    pub hysteresis: f64,
    /// 连续越界次数达标才触发（1=立即）
    #[serde(default = "one")]
    pub consecutive: usize,
    /// 持续越界时长秒达标才触发（0=不看时长）；与 consecutive 同时满足
    #[serde(default)]
    pub duration_secs: i64,
    /// 触发后重复提醒的静默窗口秒（0=不重复提醒）
    #[serde(default)]
    pub silence_secs: i64,
    /// 触发时联动的自动化任务 id（证据链用）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_schedule_id: Option<String>,
}
fn one() -> usize {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricSample {
    pub asset_id: String,
    pub metric: String,
    pub value: f64,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertEventKind {
    /// 首次触发
    Firing,
    /// 静默窗口过后仍在告警的重复提醒
    Reminder,
    /// 恢复正常
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertEvent {
    pub kind: AlertEventKind,
    pub rule_id: String,
    pub asset_id: String,
    pub metric: String,
    pub value: f64,
    pub threshold: f64,
    pub at: i64,
    /// 本次触发的持续越界证据（连续次数/持续秒）
    pub breach_count: usize,
    pub breach_secs: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct KeyState {
    breach_count: usize,
    breach_since: i64,
    firing: bool,
    last_notified_at: i64,
    last_value: f64,
}

/// 告警引擎：按 (rule, asset, metric) 独立状态，多资产互不干扰。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlertEngine {
    states: BTreeMap<String, KeyState>,
    /// 每个 key 最近保留的采样（证据链，封顶 50）
    #[serde(default)]
    recent_samples: BTreeMap<String, Vec<MetricSample>>,
}

impl AlertEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(rule_id: &str, asset_id: &str, metric: &str) -> String {
        format!("{rule_id}\u{1}{asset_id}\u{1}{metric}")
    }

    pub fn is_firing(&self, rule_id: &str, asset_id: &str, metric: &str) -> bool {
        self.states
            .get(&Self::key(rule_id, asset_id, metric))
            .map(|s| s.firing)
            .unwrap_or(false)
    }

    pub fn firing_keys(&self) -> Vec<String> {
        self.states
            .iter()
            .filter(|(_, s)| s.firing)
            .map(|(k, _)| k.replace('\u{1}', "/"))
            .collect()
    }

    /// 喂一个采样，返回需要发出的告警事件（可能为空：
    /// 未达持续条件、或在静默窗口内）。
    pub fn ingest(&mut self, rule: &AlertRule, sample: &MetricSample) -> Option<AlertEvent> {
        if rule.asset_id != "*" && rule.asset_id != sample.asset_id {
            return None;
        }
        if rule.metric != sample.metric {
            return None;
        }
        let key = Self::key(&rule.id, &sample.asset_id, &sample.metric);
        let samples = self.recent_samples.entry(key.clone()).or_default();
        samples.push(sample.clone());
        if samples.len() > 50 {
            samples.drain(..samples.len() - 50);
        }
        let state = self.states.entry(key).or_default();
        state.last_value = sample.value;
        let breaching = rule.op.test(sample.value, rule.threshold);

        if state.firing {
            if rule.op.recovered(sample.value, rule.threshold, rule.hysteresis) {
                let event = AlertEvent {
                    kind: AlertEventKind::Recovered,
                    rule_id: rule.id.clone(),
                    asset_id: sample.asset_id.clone(),
                    metric: sample.metric.clone(),
                    value: sample.value,
                    threshold: rule.threshold,
                    at: sample.at,
                    breach_count: state.breach_count,
                    breach_secs: (sample.at - state.breach_since).max(0),
                };
                state.firing = false;
                state.breach_count = 0;
                state.breach_since = 0;
                return Some(event);
            }
            // 仍在告警：静默窗口过后才重复提醒
            if rule.silence_secs > 0 && sample.at - state.last_notified_at >= rule.silence_secs {
                state.last_notified_at = sample.at;
                return Some(AlertEvent {
                    kind: AlertEventKind::Reminder,
                    rule_id: rule.id.clone(),
                    asset_id: sample.asset_id.clone(),
                    metric: sample.metric.clone(),
                    value: sample.value,
                    threshold: rule.threshold,
                    at: sample.at,
                    breach_count: state.breach_count,
                    breach_secs: (sample.at - state.breach_since).max(0),
                });
            }
            return None;
        }

        if !breaching {
            state.breach_count = 0;
            state.breach_since = 0;
            return None;
        }
        if state.breach_count == 0 {
            state.breach_since = sample.at;
        }
        state.breach_count += 1;
        let breach_secs = (sample.at - state.breach_since).max(0);
        let count_ok = state.breach_count >= rule.consecutive.max(1);
        let duration_ok = rule.duration_secs <= 0 || breach_secs >= rule.duration_secs;
        if count_ok && duration_ok {
            state.firing = true;
            state.last_notified_at = sample.at;
            return Some(AlertEvent {
                kind: AlertEventKind::Firing,
                rule_id: rule.id.clone(),
                asset_id: sample.asset_id.clone(),
                metric: sample.metric.clone(),
                value: sample.value,
                threshold: rule.threshold,
                at: sample.at,
                breach_count: state.breach_count,
                breach_secs,
            });
        }
        None
    }

    /// 一批采样对多条规则求值，收集全部事件。
    pub fn ingest_many(
        &mut self,
        rules: &[AlertRule],
        samples: &[MetricSample],
    ) -> Vec<AlertEvent> {
        let mut out = Vec::new();
        for sample in samples {
            for rule in rules {
                if let Some(e) = self.ingest(rule, sample) {
                    out.push(e);
                }
            }
        }
        out
    }
}

/// 告警 -> 任务运行证据链：一次告警触发联动任务后，把规则、采样
/// 证据、触发的运行 id 串起来可审计回溯。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertEvidence {
    pub alert_id: String,
    pub rule_id: String,
    pub asset_id: String,
    pub metric: String,
    pub threshold: f64,
    pub fired_at: i64,
    pub breach_count: usize,
    pub breach_secs: i64,
    /// 触发前后的采样窗口（证据原文）
    pub samples: Vec<MetricSample>,
    /// 联动触发的自动化任务与运行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_schedule_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggered_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_at: Option<i64>,
}

impl AlertEngine {
    /// 为一次 Firing 事件生成证据链（含该 key 最近采样窗口）。
    pub fn evidence_for(
        &self,
        alert_id: &str,
        rule: &AlertRule,
        event: &AlertEvent,
        triggered_run_id: Option<String>,
    ) -> AlertEvidence {
        let key = Self::key(&rule.id, &event.asset_id, &event.metric);
        AlertEvidence {
            alert_id: alert_id.to_string(),
            rule_id: rule.id.clone(),
            asset_id: event.asset_id.clone(),
            metric: event.metric.clone(),
            threshold: rule.threshold,
            fired_at: event.at,
            breach_count: event.breach_count,
            breach_secs: event.breach_secs,
            samples: self.recent_samples.get(&key).cloned().unwrap_or_default(),
            linked_schedule_id: rule.linked_schedule_id.clone(),
            triggered_run_id,
            recovered_at: None,
        }
    }
}


/// 自动化指标触发器单步评估（场景链阶段 1 统一引擎）：触发器不再
/// 自带第二套状态机，状态以 JSON 往返进同一个 AlertEngine 求值。
/// entry 形状与 schedule_state 存量兼容 {active,since,fired,value}，
/// 另带 breach_count/last_notified_at 供引擎状态还原。
/// 返回 (新 entry, 是否触发, 是否恢复)。
pub fn metric_trigger_step(
    entry: &serde_json::Value,
    metric: &str,
    value: f64,
    threshold: f64,
    hysteresis: f64,
    op: &str,
    duration_secs: i64,
    now: i64,
) -> (serde_json::Value, bool, bool) {
    let rule = AlertRule {
        id: "metric-trigger".into(),
        asset_id: "local".into(),
        metric: metric.into(),
        op: match op {
            "<" | "lt" => CompareOp::Lt,
            "<=" | "le" => CompareOp::Le,
            ">=" | "ge" => CompareOp::Ge,
            _ => CompareOp::Gt,
        },
        threshold,
        hysteresis: hysteresis.abs(),
        consecutive: 1,
        duration_secs,
        silence_secs: 0,
        linked_schedule_id: None,
    };
    let fired = entry["fired"].as_bool().unwrap_or(false);
    let since = entry["since"].as_i64().unwrap_or(0);
    let key = AlertEngine::key(&rule.id, "local", metric);
    let state_json = serde_json::json!({
        "states": { key: {
            "breach_count": entry["breach_count"].as_u64().unwrap_or(if since > 0 || fired { 1 } else { 0 }),
            "breach_since": since,
            "firing": fired,
            "last_notified_at": entry["last_notified_at"].as_i64().unwrap_or(0),
            "last_value": entry["value"].as_f64().unwrap_or(0.0),
        }},
        "recent_samples": {},
    });
    let mut engine: AlertEngine =
        serde_json::from_value(state_json).unwrap_or_default();
    let sample = MetricSample {
        asset_id: "local".into(),
        metric: metric.into(),
        value,
        at: now,
    };
    let event = engine.ingest(&rule, &sample);
    let key = AlertEngine::key(&rule.id, "local", metric);
    let st = engine.states.get(&key).cloned().unwrap_or_default();
    let fire = matches!(event.as_ref().map(|e| e.kind), Some(AlertEventKind::Firing));
    let recovered =
        matches!(event.as_ref().map(|e| e.kind), Some(AlertEventKind::Recovered));
    let active = st.firing || st.breach_count > 0;
    (
        serde_json::json!({
            "active": active,
            "since": st.breach_since,
            "fired": st.firing,
            "value": value,
            "breach_count": st.breach_count,
            "last_notified_at": st.last_notified_at,
        }),
        fire,
        recovered,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> AlertRule {
        AlertRule {
            id: "disk-high".into(),
            asset_id: "*".into(),
            metric: "disk_percent".into(),
            op: CompareOp::Gt,
            threshold: 90.0,
            hysteresis: 5.0,
            consecutive: 3,
            duration_secs: 0,
            silence_secs: 3600,
            linked_schedule_id: Some("cleanup-task".into()),
        }
    }
    fn sample(asset: &str, value: f64, at: i64) -> MetricSample {
        MetricSample { asset_id: asset.into(), metric: "disk_percent".into(), value, at }
    }

    #[test]
    fn consecutive_duration_and_recovery() {
        let mut engine = AlertEngine::new();
        let r = rule();
        assert!(engine.ingest(&r, &sample("a", 95.0, 0)).is_none());
        assert!(engine.ingest(&r, &sample("a", 96.0, 60)).is_none());
        // 中间恢复清零连续计数
        assert!(engine.ingest(&r, &sample("a", 50.0, 120)).is_none());
        assert!(engine.ingest(&r, &sample("a", 95.0, 180)).is_none());
        assert!(engine.ingest(&r, &sample("a", 95.0, 240)).is_none());
        let fired = engine.ingest(&r, &sample("a", 97.0, 300)).unwrap();
        assert_eq!(fired.kind, AlertEventKind::Firing);
        assert_eq!(fired.breach_count, 3);
        assert!(engine.is_firing("disk-high", "a", "disk_percent"));
        // 回滞带内（88 > 90-5）不算恢复
        assert!(engine.ingest(&r, &sample("a", 88.0, 360)).is_none());
        assert!(engine.is_firing("disk-high", "a", "disk_percent"));
        // 静默窗口内不重复提醒，窗口过后提醒
        assert!(engine.ingest(&r, &sample("a", 99.0, 600)).is_none());
        let reminder = engine.ingest(&r, &sample("a", 99.0, 300 + 3600)).unwrap();
        assert_eq!(reminder.kind, AlertEventKind::Reminder);
        // 降到回滞线以下恢复
        let recovered = engine.ingest(&r, &sample("a", 80.0, 4000)).unwrap();
        assert_eq!(recovered.kind, AlertEventKind::Recovered);
        assert!(!engine.is_firing("disk-high", "a", "disk_percent"));
    }

    #[test]
    fn duration_gate_and_multi_asset_isolation() {
        let mut r = rule();
        r.consecutive = 1;
        r.duration_secs = 600;
        let mut engine = AlertEngine::new();
        assert!(engine.ingest(&r, &sample("a", 95.0, 0)).is_none(), "持续时长未达");
        assert!(engine.ingest(&r, &sample("b", 95.0, 0)).is_none());
        // b 的采样不推进 a 的持续时长判定（各自状态）
        assert!(engine.ingest(&r, &sample("a", 95.0, 599)).is_none());
        assert_eq!(
            engine.ingest(&r, &sample("a", 95.0, 600)).unwrap().kind,
            AlertEventKind::Firing
        );
        assert!(!engine.is_firing("disk-high", "b", "disk_percent"));
        // 资产不匹配的规则不触发
        let mut r2 = rule();
        r2.asset_id = "only-this".into();
        r2.consecutive = 1;
        assert!(engine.ingest(&r2, &sample("other", 99.0, 0)).is_none());
    }

    #[test]
    fn evidence_chain() {
        let mut r = rule();
        r.consecutive = 2;
        let mut engine = AlertEngine::new();
        engine.ingest(&r, &sample("a", 95.0, 0));
        let fired = engine.ingest(&r, &sample("a", 96.0, 60)).unwrap();
        let ev = engine.evidence_for("alert-1", &r, &fired, Some("run-9".into()));
        assert_eq!(ev.linked_schedule_id.as_deref(), Some("cleanup-task"));
        assert_eq!(ev.triggered_run_id.as_deref(), Some("run-9"));
        assert_eq!(ev.samples.len(), 2);
        assert_eq!(ev.breach_count, 2);
    }

    #[test]
    fn metric_trigger_step_shares_engine_semantics() {
        // 与 schedule 指标触发器同口径：持续满时长才触发、只触发一次、
        // 回滞带外恢复后可再触发（统一引擎，非第二套状态机）
        let (e, fire, _) = metric_trigger_step(
            &serde_json::json!({}), "cpu", 95.0, 90.0, 5.0, ">", 60, 1000);
        assert!(!fire);
        let (e, fire, _) = metric_trigger_step(&e, "cpu", 96.0, 90.0, 5.0, ">", 60, 1030);
        assert!(!fire);
        let (e, fire, _) = metric_trigger_step(&e, "cpu", 96.0, 90.0, 5.0, ">", 60, 1060);
        assert!(fire);
        let (e, fire, _) = metric_trigger_step(&e, "cpu", 97.0, 90.0, 5.0, ">", 60, 1120);
        assert!(!fire);
        let (e, fire, recovered) =
            metric_trigger_step(&e, "cpu", 80.0, 90.0, 5.0, ">", 60, 1180);
        assert!(!fire && recovered);
        assert_eq!(e["fired"], serde_json::json!(false));
        let (_e, fire, _) = metric_trigger_step(&e, "cpu", 95.0, 90.0, 5.0, ">", 0, 1240);
        assert!(fire);
    }
}
