//! 一键项目巡检（路线图 CHECK01-04）：按项目/环境选检查项、限制并发、
//! 单台超时不影响整份报告；结论含目标/采样时间/实际值/阈值/状态/详情
//! 入口，未采集/权限不足/离线/不支持各自显示；与上次对比标记新增/持续/
//! 已恢复，导出脱敏 Markdown 并保留历史；计划巡检与手动共用同一规则。

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::alert::redact_text;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckItem {
    pub id: String,
    pub name: String,
    pub project_id: String,
    #[serde(default)]
    pub env: String,
    pub target_id: String,
    pub target_name: String,
    pub metric: String,
    /// 阈值：实际值 >= warn 记警告，>= fail 记异常（fail 缺省=warn）
    pub warn_threshold: f64,
    #[serde(default)]
    pub fail_threshold: Option<f64>,
    #[serde(default)]
    pub unit: String,
    /// 详情入口（前端路由/连接 id 等原样透传）
    #[serde(default)]
    pub detail_ref: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectStatus {
    Collected,
    NotCollected,
    PermissionDenied,
    Offline,
    Unsupported,
    Timeout,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckObservation {
    pub item_id: String,
    pub sampled_at_ms: i64,
    #[serde(default)]
    pub value: Option<f64>,
    pub status: CollectStatus,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckConclusion {
    pub item_id: String,
    pub name: String,
    pub project_id: String,
    pub env: String,
    pub target_id: String,
    pub target_name: String,
    pub sampled_at_ms: Option<i64>,
    pub actual: Option<f64>,
    pub warn_threshold: f64,
    pub fail_threshold: Option<f64>,
    pub unit: String,
    /// ok | warn | fail | not_collected | permission_denied | offline | unsupported | timeout
    pub status: String,
    pub detail: String,
    pub detail_ref: String,
}

impl CheckConclusion {
    pub fn is_problem(&self) -> bool {
        matches!(self.status.as_str(), "warn" | "fail")
    }
    pub fn is_unknown(&self) -> bool {
        !matches!(self.status.as_str(), "ok" | "warn" | "fail")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckReport {
    pub id: String,
    pub project_id: String,
    #[serde(default)]
    pub env: String,
    pub started_at_ms: i64,
    pub finished_at_ms: i64,
    /// manual | scheduled
    pub trigger: String,
    pub conclusions: Vec<CheckConclusion>,
}

/// CHECK02：逐项判定。无观测 = 未采集；采集状态非 Collected 时原样
/// 映射各自状态，不拿阈值硬判。
pub fn evaluate(
    items: &[CheckItem],
    observations: &[CheckObservation],
    report_id: &str,
    trigger: &str,
    started_at_ms: i64,
    finished_at_ms: i64,
) -> CheckReport {
    let conclusions = items
        .iter()
        .map(|item| {
            let obs = observations.iter().find(|o| o.item_id == item.id);
            let (status, actual, sampled, detail) = match obs {
                None => ("not_collected".to_string(), None, None, "未采集".to_string()),
                Some(o) => match o.status {
                    CollectStatus::Collected => match o.value {
                        Some(v) => {
                            let fail = item.fail_threshold.unwrap_or(item.warn_threshold);
                            let st = if v >= fail && item.fail_threshold.is_some() {
                                "fail"
                            } else if v >= item.warn_threshold {
                                if item.fail_threshold.is_none() && v >= fail {
                                    "warn"
                                } else {
                                    "warn"
                                }
                            } else {
                                "ok"
                            };
                            (st.to_string(), Some(v), Some(o.sampled_at_ms), o.detail.clone())
                        }
                        None => (
                            "not_collected".to_string(),
                            None,
                            Some(o.sampled_at_ms),
                            "已采集但无数值".to_string(),
                        ),
                    },
                    CollectStatus::NotCollected => {
                        ("not_collected".into(), None, Some(o.sampled_at_ms), o.detail.clone())
                    }
                    CollectStatus::PermissionDenied => {
                        ("permission_denied".into(), None, Some(o.sampled_at_ms), o.detail.clone())
                    }
                    CollectStatus::Offline => {
                        ("offline".into(), None, Some(o.sampled_at_ms), o.detail.clone())
                    }
                    CollectStatus::Unsupported => {
                        ("unsupported".into(), None, Some(o.sampled_at_ms), o.detail.clone())
                    }
                    CollectStatus::Timeout => {
                        ("timeout".into(), None, Some(o.sampled_at_ms), o.detail.clone())
                    }
                },
            };
            CheckConclusion {
                item_id: item.id.clone(),
                name: item.name.clone(),
                project_id: item.project_id.clone(),
                env: item.env.clone(),
                target_id: item.target_id.clone(),
                target_name: item.target_name.clone(),
                sampled_at_ms: sampled,
                actual,
                warn_threshold: item.warn_threshold,
                fail_threshold: item.fail_threshold,
                unit: item.unit.clone(),
                status,
                detail,
                detail_ref: item.detail_ref.clone(),
            }
        })
        .collect();
    CheckReport {
        id: report_id.into(),
        project_id: items.first().map(|i| i.project_id.clone()).unwrap_or_default(),
        env: items.first().map(|i| i.env.clone()).unwrap_or_default(),
        started_at_ms,
        finished_at_ms,
        trigger: trigger.into(),
        conclusions,
    }
}

/// CHECK01：有界并发执行采集闭包，单项超时只标该项 timeout，
/// 其余照常出报告。collector 在工作线程里跑，超时线程被放弃
/// （采集闭包自身应带连接超时，避免线程长期滞留）。
pub fn run_checks<F>(
    items: &[CheckItem],
    max_concurrency: usize,
    timeout_ms: u64,
    collector: F,
) -> Vec<CheckObservation>
where
    F: Fn(&CheckItem) -> CheckObservation + Send + Sync + 'static,
{
    let collector = Arc::new(collector);
    let semaphore = Arc::new((Mutex::new(max_concurrency.max(1)), Condvar::new()));
    let (tx, rx) = std::sync::mpsc::channel::<CheckObservation>();
    for item in items {
        let item = item.clone();
        let collector = collector.clone();
        let semaphore = semaphore.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            {
                let (lock, cvar) = &*semaphore;
                let mut permits = lock.lock().unwrap();
                while *permits == 0 {
                    permits = cvar.wait(permits).unwrap();
                }
                *permits -= 1;
            }
            let obs = collector(&item);
            {
                let (lock, cvar) = &*semaphore;
                *lock.lock().unwrap() += 1;
                cvar.notify_one();
            }
            let _ = tx.send(obs);
        });
    }
    drop(tx);
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(1));
    let mut got: Vec<CheckObservation> = Vec::new();
    while got.len() < items.len() {
        let remain = deadline.saturating_duration_since(std::time::Instant::now());
        if remain.is_zero() {
            break;
        }
        match rx.recv_timeout(remain) {
            Ok(obs) => got.push(obs),
            Err(_) => break,
        }
    }
    // 未在时限内返回的项标 timeout，不拖垮整份报告
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    for item in items {
        if !got.iter().any(|o| o.item_id == item.id) {
            got.push(CheckObservation {
                item_id: item.id.clone(),
                sampled_at_ms: now_ms,
                value: None,
                status: CollectStatus::Timeout,
                detail: format!("采集超时（>{timeout_ms}ms），其余检查项不受影响"),
            });
        }
    }
    got
}

// ---- CHECK03 对比 / 导出 / 历史 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckDiff {
    pub item_id: String,
    pub name: String,
    /// new | persistent | recovered | unchanged_ok | unknown
    pub change: String,
    pub prev_status: Option<String>,
    pub curr_status: String,
}

pub fn diff_reports(prev: Option<&CheckReport>, curr: &CheckReport) -> Vec<CheckDiff> {
    curr.conclusions
        .iter()
        .map(|c| {
            let p = prev.and_then(|r| r.conclusions.iter().find(|x| x.item_id == c.item_id));
            let change = match p {
                None => {
                    if c.is_problem() {
                        "new"
                    } else if c.is_unknown() {
                        "unknown"
                    } else {
                        "unchanged_ok"
                    }
                }
                Some(p) => {
                    if c.is_problem() && p.is_problem() {
                        "persistent"
                    } else if c.is_problem() {
                        "new"
                    } else if p.is_problem() && c.status == "ok" {
                        "recovered"
                    } else if c.is_unknown() {
                        "unknown"
                    } else {
                        "unchanged_ok"
                    }
                }
            };
            CheckDiff {
                item_id: c.item_id.clone(),
                name: c.name.clone(),
                change: change.into(),
                prev_status: p.map(|x| x.status.clone()),
                curr_status: c.status.clone(),
            }
        })
        .collect()
}

fn status_label(status: &str) -> &'static str {
    match status {
        "ok" => "正常",
        "warn" => "警告",
        "fail" => "异常",
        "not_collected" => "未采集",
        "permission_denied" => "权限不足",
        "offline" => "离线",
        "unsupported" => "不支持",
        "timeout" => "超时",
        _ => "未知",
    }
}

/// 导出脱敏 Markdown：目标/详情经 redact_text 打码。
pub fn export_markdown(report: &CheckReport, diff: &[CheckDiff]) -> String {
    let mut md = String::new();
    md.push_str(&format!(
        "# 巡检报告 {}\n\n- 项目：{}\n- 环境：{}\n- 触发：{}\n- 时间：{} ~ {}\n\n",
        report.id,
        report.project_id,
        if report.env.is_empty() { "-" } else { &report.env },
        if report.trigger == "scheduled" { "计划巡检" } else { "手动巡检" },
        report.started_at_ms,
        report.finished_at_ms
    ));
    md.push_str("| 检查项 | 目标 | 实际值 | 阈值 | 状态 | 变化 | 详情 |\n|---|---|---|---|---|---|---|\n");
    for c in &report.conclusions {
        let change = diff
            .iter()
            .find(|d| d.item_id == c.item_id)
            .map(|d| match d.change.as_str() {
                "new" => "新增",
                "persistent" => "持续",
                "recovered" => "已恢复",
                "unknown" => "未知",
                _ => "-",
            })
            .unwrap_or("-");
        let actual = c
            .actual
            .map(|v| format!("{v:.1}{}", c.unit))
            .unwrap_or_else(|| "-".into());
        md.push_str(&format!(
            "| {} | {} | {} | {}{} | {} | {} | {} |\n",
            redact_text(&c.name),
            redact_text(&c.target_name),
            actual,
            c.warn_threshold,
            c.unit,
            status_label(&c.status),
            change,
            redact_text(&c.detail).replace('|', "\\|")
        ));
    }
    md
}

/// 历史报告保留（上限截断，保留最新）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CheckHistory {
    #[serde(default)]
    pub reports: Vec<CheckReport>,
}

impl CheckHistory {
    pub fn push(&mut self, report: CheckReport, keep: usize) {
        self.reports.push(report);
        let keep = keep.max(1);
        if self.reports.len() > keep {
            let drop = self.reports.len() - keep;
            self.reports.drain(..drop);
        }
    }
    pub fn latest_for(&self, project_id: &str, env: &str) -> Option<&CheckReport> {
        self.reports
            .iter()
            .rev()
            .find(|r| r.project_id == project_id && r.env == env)
    }
}

// ---- CHECK04 计划巡检 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckSchedule {
    pub project_id: String,
    #[serde(default)]
    pub env: String,
    pub interval_secs: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub last_run_ms: Option<i64>,
}
fn yes() -> bool {
    true
}

impl CheckSchedule {
    pub fn next_due_ms(&self) -> Option<i64> {
        if !self.enabled || self.interval_secs <= 0 {
            return None;
        }
        Some(match self.last_run_ms {
            None => 0,
            Some(t) => t + self.interval_secs * 1000,
        })
    }
    pub fn is_due(&self, now_ms: i64) -> bool {
        self.next_due_ms().map_or(false, |due| now_ms >= due)
    }
}

/// 异常摘要（通知正文）：只列问题与未知项，全部正常时一句话。
pub fn abnormal_summary(report: &CheckReport) -> String {
    let problems: Vec<&CheckConclusion> = report.conclusions.iter().filter(|c| c.is_problem()).collect();
    let unknowns: Vec<&CheckConclusion> = report.conclusions.iter().filter(|c| c.is_unknown()).collect();
    if problems.is_empty() && unknowns.is_empty() {
        return format!(
            "巡检正常：{} 项全部通过（项目 {} {}）",
            report.conclusions.len(),
            report.project_id,
            report.env
        );
    }
    let mut s = format!(
        "巡检发现 {} 个问题、{} 项未知（项目 {} {}）：",
        problems.len(),
        unknowns.len(),
        report.project_id,
        report.env
    );
    for c in problems.iter().chain(unknowns.iter()) {
        s.push_str(&format!(
            "\n- [{}] {}（{}）{}",
            status_label(&c.status),
            c.name,
            redact_text(&c.target_name),
            c.actual.map(|v| format!(" 实际 {v:.1}{}", c.unit)).unwrap_or_default()
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, warn: f64, fail: Option<f64>) -> CheckItem {
        CheckItem {
            id: id.into(), name: format!("检查{id}"), project_id: "p1".into(), env: "生产".into(),
            target_id: "h1".into(), target_name: "10.0.0.1 主机".into(), metric: "cpu".into(),
            warn_threshold: warn, fail_threshold: fail, unit: "%".into(),
            detail_ref: "monitor:h1".into(),
        }
    }
    fn obs(id: &str, value: Option<f64>, status: CollectStatus) -> CheckObservation {
        CheckObservation { item_id: id.into(), sampled_at_ms: 1000, value, status, detail: "password=x".into() }
    }

    #[test]
    fn check02_statuses_each_shown() {
        let items = vec![
            item("a", 80.0, Some(95.0)), item("b", 80.0, Some(95.0)),
            item("c", 80.0, None), item("d", 80.0, None),
            item("e", 80.0, None), item("f", 80.0, None), item("g", 80.0, None),
        ];
        let observations = vec![
            obs("a", Some(50.0), CollectStatus::Collected),
            obs("b", Some(99.0), CollectStatus::Collected),
            obs("c", Some(85.0), CollectStatus::Collected),
            obs("d", None, CollectStatus::PermissionDenied),
            obs("e", None, CollectStatus::Offline),
            obs("f", None, CollectStatus::Unsupported),
            // g 无观测 = 未采集
        ];
        let report = evaluate(&items, &observations, "r1", "manual", 0, 2000);
        let st: Vec<&str> = report.conclusions.iter().map(|c| c.status.as_str()).collect();
        assert_eq!(st, vec!["ok", "fail", "warn", "permission_denied", "offline", "unsupported", "not_collected"]);
        assert_eq!(report.conclusions[0].sampled_at_ms, Some(1000));
        assert_eq!(report.conclusions[0].detail_ref, "monitor:h1");
    }

    #[test]
    fn check01_concurrency_and_single_timeout_isolated() {
        let items: Vec<CheckItem> = (0..6).map(|i| item(&i.to_string(), 80.0, None)).collect();
        let running = Arc::new(Mutex::new(0usize));
        let peak = Arc::new(Mutex::new(0usize));
        let (r2, p2) = (running.clone(), peak.clone());
        let got = run_checks(&items, 2, 300, move |item| {
            {
                let mut cur = r2.lock().unwrap();
                *cur += 1;
                let mut pk = p2.lock().unwrap();
                *pk = (*pk).max(*cur);
            }
            if item.id == "3" {
                std::thread::sleep(Duration::from_millis(2000)); // 单台超时
            } else {
                std::thread::sleep(Duration::from_millis(30));
            }
            *r2.lock().unwrap() -= 1;
            obs(&item.id, Some(10.0), CollectStatus::Collected)
        });
        assert_eq!(got.len(), 6, "整份报告不被单台超时拖垮");
        assert_eq!(got.iter().filter(|o| o.status == CollectStatus::Timeout).count(), 1);
        assert!(*peak.lock().unwrap() <= 2, "并发上限生效");
    }

    #[test]
    fn check03_diff_markdown_redacted_history() {
        let items = vec![item("a", 80.0, None), item("b", 80.0, None), item("c", 80.0, None)];
        let prev = evaluate(&items, &[
            obs("a", Some(90.0), CollectStatus::Collected),
            obs("b", Some(90.0), CollectStatus::Collected),
            obs("c", Some(10.0), CollectStatus::Collected),
        ], "r0", "manual", 0, 1);
        let curr = evaluate(&items, &[
            obs("a", Some(90.0), CollectStatus::Collected),
            obs("b", Some(10.0), CollectStatus::Collected),
            obs("c", Some(90.0), CollectStatus::Collected),
        ], "r1", "manual", 2, 3);
        let diff = diff_reports(Some(&prev), &curr);
        let change = |id: &str| diff.iter().find(|d| d.item_id == id).unwrap().change.as_str();
        assert_eq!(change("a"), "persistent");
        assert_eq!(change("b"), "recovered");
        assert_eq!(change("c"), "new");
        let md = export_markdown(&curr, &diff);
        assert!(md.contains("持续") && md.contains("已恢复") && md.contains("新增"));
        assert!(!md.contains("10.0.0.1"), "Markdown 脱敏 IP");
        assert!(!md.contains("password=x"), "Markdown 脱敏密码");
        let mut history = CheckHistory::default();
        for i in 0..5 {
            let mut r = curr.clone();
            r.id = format!("r{i}");
            history.push(r, 3);
        }
        assert_eq!(history.reports.len(), 3);
        assert_eq!(history.latest_for("p1", "生产").unwrap().id, "r4");
    }

    #[test]
    fn check04_schedule_and_summary_same_rules() {
        let mut sched = CheckSchedule {
            project_id: "p1".into(), env: "生产".into(), interval_secs: 3600,
            enabled: true, last_run_ms: None,
        };
        assert!(sched.is_due(0), "从未跑过立即到期");
        sched.last_run_ms = Some(0);
        assert!(!sched.is_due(1000));
        assert!(sched.is_due(3600_000));
        sched.enabled = false;
        assert!(!sched.is_due(i64::MAX / 2));
        // 手动与计划共用 evaluate：仅 trigger 不同
        let items = vec![item("a", 80.0, None)];
        let manual = evaluate(&items, &[obs("a", Some(99.0), CollectStatus::Collected)], "m", "manual", 0, 1);
        let scheduled = evaluate(&items, &[obs("a", Some(99.0), CollectStatus::Collected)], "s", "scheduled", 0, 1);
        assert_eq!(manual.conclusions, scheduled.conclusions);
        let summary = abnormal_summary(&manual);
        assert!(summary.contains("1 个问题"));
        assert!(!summary.contains("10.0.0.1"));
    }
}
