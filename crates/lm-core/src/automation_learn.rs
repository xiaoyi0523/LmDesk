//! 自动化动态学习：复用智能动态首页的纯后端统计机制（趋势外推 +
//! 依据/置信度 + 预测回头验证校准），学每个自动化任务的成功率、
//! 耗时、失败模式与处理习惯，预测下次运行风险/耗时/可能失败点，
//! 并提出可一键采纳的优化建议（不擅自改任务）。
//! 纯逻辑无 IO：样本由命令层从运行记录组装，校准状态由调用方持久化。
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSample {
    pub schedule_id: String,
    pub started_at: i64,
    pub duration_secs: f64,
    /// completed/partial/failed/cancelled/unknown/timeout
    pub status: String,
    #[serde(default)]
    pub target: String,
    /// 失败分类（timeout/auth/network/sql/disk/unknown…），成功为空
    #[serde(default)]
    pub error_kind: String,
    /// 人工处理：approved/rejected/retried/ignored/空
    #[serde(default)]
    pub handling: String,
    /// 人工响应耗时秒（审批/处理），未知为 -1
    #[serde(default = "neg_one")]
    pub handling_secs: f64,
}
fn neg_one() -> f64 { -1.0 }
impl RunSample {
    pub fn succeeded(&self) -> bool { self.status == "completed" }
    pub fn failed(&self) -> bool {
        matches!(self.status.as_str(), "failed" | "partial" | "timeout" | "unknown")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureMode {
    pub kind: String,
    pub count: usize,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskLearning {
    pub schedule_id: String,
    pub runs: usize,
    pub success_rate: f64,
    pub avg_duration_secs: f64,
    pub p95_duration_secs: f64,
    /// 耗时线性趋势（秒/天），正=越来越慢
    pub duration_trend_per_day: f64,
    /// 成功率趋势（百分点/天）
    pub success_trend_per_day: f64,
    pub failure_modes: Vec<FailureMode>,
    pub best_hour: Option<u32>,
    pub worst_hour: Option<u32>,
    /// 处理习惯：审批通过率/平均响应/重试采纳
    pub habit_note: String,
    pub approval_rate: Option<f64>,
    pub avg_handling_secs: Option<f64>,
    /// 学习置信度 0..=1（样本量×跨度）
    pub confidence: f64,
}

fn linregress(points: &[(f64, f64)]) -> (f64, f64) {
    // 返回 (slope, r2)
    let n = points.len() as f64;
    if points.len() < 2 { return (0.0, 0.0); }
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= 0.0 { return (0.0, 0.0); }
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let slope = sxy / sxx;
    let ss_tot: f64 = points.iter().map(|p| (p.1 - my).powi(2)).sum();
    let ss_res: f64 = points.iter()
        .map(|p| (p.1 - (my + slope * (p.0 - mx))).powi(2)).sum();
    let r2 = if ss_tot > 0.0 { (1.0 - ss_res / ss_tot).clamp(0.0, 1.0) } else { 0.0 };
    (slope, r2)
}

fn hour_of(ts: i64, tz_offset_minutes: i32) -> u32 {
    let local = ts + i64::from(tz_offset_minutes) * 60;
    ((local.rem_euclid(86400)) / 3600) as u32
}

/// 从运行样本学习单个任务。样本不足时结论照样给，但置信度低并明说。
pub fn learn_task(schedule_id: &str, samples: &[RunSample], tz_offset_minutes: i32)
    -> TaskLearning {
    let runs = samples.len();
    let ok = samples.iter().filter(|s| s.succeeded()).count();
    let success_rate = if runs > 0 { ok as f64 / runs as f64 } else { 0.0 };
    let mut durations: Vec<f64> = samples.iter()
        .map(|s| s.duration_secs).filter(|d| *d >= 0.0).collect();
    durations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let avg = if durations.is_empty() { 0.0 }
        else { durations.iter().sum::<f64>() / durations.len() as f64 };
    let p95 = if durations.is_empty() { 0.0 } else {
        let idx = ((durations.len() as f64 * 0.95).ceil() as usize)
            .saturating_sub(1).min(durations.len() - 1);
        durations[idx]
    };
    let day = |ts: i64| ts as f64 / 86400.0;
    let dur_points: Vec<(f64, f64)> = samples.iter()
        .filter(|s| s.duration_secs >= 0.0)
        .map(|s| (day(s.started_at), s.duration_secs)).collect();
    let (dur_slope, _) = linregress(&dur_points);
    let ok_points: Vec<(f64, f64)> = samples.iter()
        .map(|s| (day(s.started_at), if s.succeeded() { 100.0 } else { 0.0 })).collect();
    let (ok_slope, _) = linregress(&ok_points);
    // 失败模式聚类
    let mut modes: BTreeMap<String, usize> = BTreeMap::new();
    for s in samples.iter().filter(|s| s.failed()) {
        let kind = if s.error_kind.trim().is_empty() { "unknown" } else { s.error_kind.trim() };
        *modes.entry(kind.to_string()).or_default() += 1;
    }
    let failed_total: usize = modes.values().sum();
    let mut failure_modes: Vec<FailureMode> = modes.into_iter().map(|(kind, count)| {
        FailureMode { kind, count,
            share: if failed_total > 0 { count as f64 / failed_total as f64 } else { 0.0 } }
    }).collect();
    failure_modes.sort_by(|a, b| b.count.cmp(&a.count));
    // 时段成功率（样本>=2 的小时才参与评选）
    let mut by_hour: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for s in samples {
        let e = by_hour.entry(hour_of(s.started_at, tz_offset_minutes)).or_default();
        e.1 += 1;
        if s.succeeded() { e.0 += 1; }
    }
    let rated: Vec<(u32, f64)> = by_hour.iter()
        .filter(|(_, (_, total))| *total >= 2)
        .map(|(h, (ok, total))| (*h, *ok as f64 / *total as f64)).collect();
    let best_hour = rated.iter().max_by(|a, b| a.1.partial_cmp(&b.1)
        .unwrap_or(std::cmp::Ordering::Equal)).map(|r| r.0);
    let worst_hour = rated.iter().min_by(|a, b| a.1.partial_cmp(&b.1)
        .unwrap_or(std::cmp::Ordering::Equal)).map(|r| r.0);
    // 处理习惯
    let approvals: Vec<&RunSample> = samples.iter()
        .filter(|s| matches!(s.handling.as_str(), "approved" | "rejected")).collect();
    let approval_rate = if approvals.is_empty() { None } else {
        Some(approvals.iter().filter(|s| s.handling == "approved").count() as f64
            / approvals.len() as f64)
    };
    let handling: Vec<f64> = samples.iter().map(|s| s.handling_secs)
        .filter(|v| *v >= 0.0).collect();
    let avg_handling = if handling.is_empty() { None }
        else { Some(handling.iter().sum::<f64>() / handling.len() as f64) };
    let retries = samples.iter().filter(|s| s.handling == "retried").count();
    let habit_note = match (approval_rate, avg_handling) {
        (Some(rate), Some(secs)) => format!(
            "审批通过率 {:.0}%，平均处理 {:.0} 分钟{}", rate * 100.0, secs / 60.0,
            if retries > 0 { format!("，失败后重试过 {retries} 次") } else { String::new() }),
        _ if retries > 0 => format!("失败后重试过 {retries} 次"),
        _ => "暂无人工处理记录".to_string(),
    };
    let span_days = match (samples.iter().map(|s| s.started_at).min(),
        samples.iter().map(|s| s.started_at).max()) {
        (Some(a), Some(b)) => (b - a) as f64 / 86400.0,
        _ => 0.0,
    };
    let confidence = ((runs as f64 / 20.0).min(1.0) * 0.7
        + (span_days / 14.0).min(1.0) * 0.3).clamp(0.0, 1.0);
    TaskLearning {
        schedule_id: schedule_id.to_string(), runs, success_rate,
        avg_duration_secs: avg, p95_duration_secs: p95,
        duration_trend_per_day: dur_slope, success_trend_per_day: ok_slope,
        failure_modes, best_hour, worst_hour, habit_note,
        approval_rate, avg_handling_secs: avg_handling, confidence,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prediction {
    pub schedule_id: String,
    pub predicted_at: i64,
    pub next_run_at: i64,
    /// 0..=1 失败风险
    pub risk_score: f64,
    pub risk_level: String,
    pub est_duration_secs: f64,
    pub likely_failure: Option<String>,
    pub basis: Vec<String>,
    pub confidence: f64,
}

/// 预测下次运行：风险=历史失败率按趋势与时段修正，耗时=均值+趋势外推。
pub fn predict_next(learning: &TaskLearning, now: i64, next_run_at: i64,
    tz_offset_minutes: i32) -> Prediction {
    let mut basis = Vec::new();
    let base_fail = 1.0 - learning.success_rate;
    basis.push(format!("历史 {} 次运行成功率 {:.0}%",
        learning.runs, learning.success_rate * 100.0));
    let days_ahead = ((next_run_at - now).max(0) as f64) / 86400.0;
    let trend_adj = (-learning.success_trend_per_day * days_ahead / 100.0).clamp(-0.2, 0.2);
    if learning.success_trend_per_day.abs() >= 0.5 {
        basis.push(format!("成功率趋势 {:+.1} 百分点/天", learning.success_trend_per_day));
    }
    let next_hour = hour_of(next_run_at, tz_offset_minutes);
    let mut hour_adj = 0.0;
    if Some(next_hour) == learning.worst_hour && learning.best_hour != learning.worst_hour {
        hour_adj = 0.1;
        basis.push(format!("下次在 {next_hour} 点运行，是历史失败率最高的时段"));
    } else if Some(next_hour) == learning.best_hour {
        hour_adj = -0.05;
        basis.push(format!("下次在 {next_hour} 点运行，是历史成功率最高的时段"));
    }
    let risk = (base_fail + trend_adj + hour_adj).clamp(0.0, 0.98);
    let est_duration = (learning.avg_duration_secs
        + learning.duration_trend_per_day * days_ahead).max(0.0);
    if learning.duration_trend_per_day.abs() >= 1.0 {
        basis.push(format!("耗时趋势 {:+.0} 秒/天，预计本次约 {:.0} 秒（p95 {:.0} 秒）",
            learning.duration_trend_per_day, est_duration, learning.p95_duration_secs));
    }
    let likely_failure = learning.failure_modes.first()
        .filter(|m| m.share >= 0.3)
        .map(|m| {
            basis.push(format!("最常见失败模式 {} 占失败 {:.0}%（{} 次）",
                m.kind, m.share * 100.0, m.count));
            m.kind.clone()
        });
    if learning.runs < 5 {
        basis.push("样本不足 5 次，预测仅供参考".to_string());
    }
    Prediction {
        schedule_id: learning.schedule_id.clone(), predicted_at: now, next_run_at,
        risk_score: risk,
        risk_level: if risk >= 0.5 { "高" } else if risk >= 0.25 { "中" } else { "低" }.into(),
        est_duration_secs: est_duration, likely_failure, basis,
        confidence: learning.confidence,
    }
}

/// 预测验证校准状态（调用方持久化，事后回头验证）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub verified: usize,
    pub hits: usize,
    /// 风险预测的平均绝对误差
    pub risk_mae: f64,
    /// 耗时预测的平均相对误差
    pub duration_rel_err: f64,
}
impl Calibration {
    pub fn accuracy(&self) -> Option<f64> {
        if self.verified == 0 { None }
        else { Some(self.hits as f64 / self.verified as f64) }
    }
    /// 用实际结果验证一条预测并更新校准：风险高低判断对了算命中
    /// （预测风险>=0.5 且真失败，或 <0.5 且真成功）。
    pub fn verify(&mut self, pred: &Prediction, actual: &RunSample) {
        let failed = actual.failed();
        let hit = (pred.risk_score >= 0.5) == failed;
        let n = self.verified as f64;
        self.risk_mae = (self.risk_mae * n
            + (pred.risk_score - if failed { 1.0 } else { 0.0 }).abs()) / (n + 1.0);
        if actual.duration_secs > 0.0 && pred.est_duration_secs > 0.0 {
            let rel = ((pred.est_duration_secs - actual.duration_secs).abs()
                / actual.duration_secs).min(3.0);
            self.duration_rel_err = (self.duration_rel_err * n + rel) / (n + 1.0);
        }
        self.verified += 1;
        if hit { self.hits += 1; }
    }
    /// 校准后置信度：原始置信度按历史命中率打折/加成。
    pub fn adjusted_confidence(&self, raw: f64) -> f64 {
        match self.accuracy() {
            Some(acc) if self.verified >= 5 => (raw * (0.5 + acc)).clamp(0.0, 1.0),
            _ => raw,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: String,
    /// reschedule/add_retry/split_target/adjust_threshold/raise_timeout/review
    pub kind: String,
    pub title: String,
    pub reason: String,
    pub basis: Vec<String>,
    pub confidence: f64,
    /// 一键采纳补丁（只描述改动，采纳由用户确认后应用，不擅自改任务）
    pub patch: Value,
}

/// 基于学习结果提优化建议。只提议不执行；patch 供一键采纳。
pub fn suggestions(learning: &TaskLearning, current_hour: Option<u32>) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let conf = learning.confidence;
    if learning.runs >= 5 && learning.success_rate < 0.8 {
        out.push(Suggestion {
            id: format!("{}-retry", learning.schedule_id), kind: "add_retry".into(),
            title: "给失败步骤加安全重试".into(),
            reason: format!("成功率只有 {:.0}%，失败后自动重试可挽回偶发失败",
                learning.success_rate * 100.0),
            basis: vec![format!("{} 次运行失败 {} 次", learning.runs,
                learning.runs - (learning.success_rate * learning.runs as f64).round() as usize)],
            confidence: conf,
            patch: json!({"field": "retry", "value": {"max_attempts": 2, "backoff_secs": 60},
                "desc": "失败自动重试 2 次（间隔 60 秒），写动作未知结果不重试"}),
        });
    }
    if let (Some(best), Some(worst), Some(cur)) =
        (learning.best_hour, learning.worst_hour, current_hour) {
        if cur == worst && best != worst && learning.runs >= 8 {
            out.push(Suggestion {
                id: format!("{}-reschedule", learning.schedule_id),
                kind: "reschedule".into(),
                title: format!("改到 {best} 点运行"),
                reason: format!("现在 {cur} 点是历史失败率最高时段，{best} 点成功率最高"),
                basis: vec!["按小时统计的历史成功率".into()],
                confidence: conf,
                patch: json!({"field": "hour", "value": best,
                    "desc": format!("运行时间改到每天 {best} 点")}),
            });
        }
    }
    if learning.p95_duration_secs > 0.0
        && learning.avg_duration_secs > 0.0
        && learning.p95_duration_secs > learning.avg_duration_secs * 3.0 {
        out.push(Suggestion {
            id: format!("{}-split", learning.schedule_id), kind: "split_target".into(),
            title: "拆分目标或分批执行".into(),
            reason: format!("p95 耗时 {:.0} 秒是平均 {:.0} 秒的 3 倍以上，个别目标拖慢整批",
                learning.p95_duration_secs, learning.avg_duration_secs),
            basis: vec!["耗时分布长尾".into()],
            confidence: conf,
            patch: json!({"field": "split_targets", "value": true,
                "desc": "按目标拆成多个自动化或分批并行"}),
        });
    }
    if learning.duration_trend_per_day >= 5.0 && learning.runs >= 8 {
        out.push(Suggestion {
            id: format!("{}-timeout", learning.schedule_id),
            kind: "raise_timeout".into(),
            title: "调高超时或查耗时增长".into(),
            reason: format!("耗时每天涨约 {:.0} 秒，照此下去会撞超时",
                learning.duration_trend_per_day),
            basis: vec![format!("平均耗时 {:.0} 秒，p95 {:.0} 秒",
                learning.avg_duration_secs, learning.p95_duration_secs)],
            confidence: conf,
            patch: json!({"field": "timeout_secs",
                "value": (learning.p95_duration_secs * 1.5).ceil() as i64,
                "desc": "超时调到 p95 的 1.5 倍"}),
        });
    }
    if let Some(mode) = learning.failure_modes.first() {
        if mode.share >= 0.5 && mode.count >= 3 {
            let (title, patch) = match mode.kind.as_str() {
                "timeout" => ("失败多为超时，调高超时或拆小任务",
                    json!({"field": "timeout_secs",
                        "value": (learning.p95_duration_secs * 2.0).ceil() as i64,
                        "desc": "超时翻倍"})),
                "auth" => ("失败多为认证问题，检查连接凭据",
                    json!({"field": "review_credentials", "value": true,
                        "desc": "打开连接检查凭据有效期"})),
                "network" => ("失败多为网络问题，加重试并错开高峰",
                    json!({"field": "retry",
                        "value": {"max_attempts": 3, "backoff_secs": 120},
                        "desc": "网络失败重试 3 次"})),
                _ => ("主要失败模式需人工复核",
                    json!({"field": "review", "value": mode.kind,
                        "desc": "查看失败记录定位根因"})),
            };
            out.push(Suggestion {
                id: format!("{}-mode-{}", learning.schedule_id, mode.kind),
                kind: "adjust_threshold".into(), title: title.into(),
                reason: format!("{} 占失败 {:.0}%（{} 次）",
                    mode.kind, mode.share * 100.0, mode.count),
                basis: vec!["失败模式聚类".into()], confidence: conf, patch,
            });
        }
    }
    out
}

/// 安静时段判定（作息）：start/end 为本地小时，支持跨夜（如 23→7）。
pub fn in_quiet_hours(now: i64, tz_offset_minutes: i32,
    start_hour: u32, end_hour: u32) -> bool {
    if start_hour == end_hour { return false; }
    let h = hour_of(now, tz_offset_minutes);
    if start_hour < end_hour { h >= start_hour && h < end_hour }
    else { h >= start_hour || h < end_hour }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(at: i64, dur: f64, status: &str, kind: &str) -> RunSample {
        RunSample { schedule_id: "s1".into(), started_at: at, duration_secs: dur,
            status: status.into(), target: "db".into(), error_kind: kind.into(),
            handling: String::new(), handling_secs: -1.0 }
    }
    #[test]
    fn learns_rate_modes_and_predicts() {
        let base = 1_700_000_000;
        let mut samples = Vec::new();
        for i in 0..10 {
            let fail = i % 3 == 0;
            samples.push(sample(base + i * 86400, 60.0 + i as f64 * 10.0,
                if fail { "failed" } else { "completed" },
                if fail { "network" } else { "" }));
        }
        let l = learn_task("s1", &samples, 480);
        assert_eq!(l.runs, 10);
        assert!(l.success_rate > 0.5 && l.success_rate < 0.8);
        assert_eq!(l.failure_modes[0].kind, "network");
        assert!(l.duration_trend_per_day > 5.0);
        let p = predict_next(&l, base + 10 * 86400, base + 11 * 86400, 480);
        assert!(p.risk_score > 0.0 && p.est_duration_secs > 60.0);
        assert!(!p.basis.is_empty());
        let sug = suggestions(&l, None);
        assert!(sug.iter().any(|s| s.kind == "add_retry"));
    }
    #[test]
    fn calibration_verifies_and_adjusts() {
        let pred = Prediction { schedule_id: "s1".into(), predicted_at: 0,
            next_run_at: 86400, risk_score: 0.8, risk_level: "高".into(),
            est_duration_secs: 100.0, likely_failure: None, basis: vec![],
            confidence: 0.9 };
        let mut cal = Calibration::default();
        for _ in 0..6 {
            cal.verify(&pred, &sample(86400, 110.0, "failed", "network"));
        }
        assert_eq!(cal.accuracy(), Some(1.0));
        assert!(cal.adjusted_confidence(0.5) > 0.5);
    }
    #[test]
    fn quiet_hours_cross_night() {
        // 2023-11-14T16:00:00Z = 东八区次日 0:00，在 23-7 安静时段内
        let ts = 1_699_977_600;
        assert!(in_quiet_hours(ts, 480, 23, 7));
        // 东八区 12:00 不在安静时段
        assert!(!in_quiet_hours(ts + 12 * 3600, 480, 23, 7));
        assert!(!in_quiet_hours(ts, 480, 0, 0));
    }
}
