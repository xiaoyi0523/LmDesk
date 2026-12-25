//! 智能动态优化：一键处理映射 + 作息学习安静时段。
//!
//! - 一键处理：每条动态配一个可直接执行的动作（安全动作直接执行，
//!   危险动作标 danger，前端走统一确认弹窗后才执行）；
//! - 安静时段：从审计/查询/任务时间戳学作息（活动最少的连续时段），
//!   安静期内只推要紧动态，其余暂缓并计数，设置可调可关。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::feed::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeedQuick {
    /// recheck 重新检测 / disk-scan 直达自动扫描 / retry-task 重试(危险) / open 直达
    pub kind: String,
    #[serde(default)]
    pub label: String,
    /// 危险动作：前端走统一确认弹窗
    #[serde(default)]
    pub danger: bool,
    #[serde(default)]
    pub payload: String,
}

/// 安静时段设置（前端设置页下发；默认关，命令层按设置开启）
#[derive(Debug, Clone, Deserialize)]
pub struct FeedQuiet {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_quiet_start")]
    pub start_min: i64,
    #[serde(default = "default_quiet_end")]
    pub end_min: i64,
    /// 按活动时间戳学作息
    #[serde(default = "default_true")]
    pub learn: bool,
}
fn default_quiet_start() -> i64 { 23 * 60 }
fn default_quiet_end() -> i64 { 7 * 60 }
fn default_true() -> bool { true }
impl Default for FeedQuiet {
    fn default() -> Self {
        Self { enabled: false, start_min: default_quiet_start(),
               end_min: default_quiet_end(), learn: true }
    }
}

/// 预测回头验证：汇聚当前实际值，验证到期预测（误差进校准表）。
pub fn verify_from_input(store: &FeedStore, input: &FeedInput, online: usize) {
    let mut actuals: HashMap<String, f64> = HashMap::new();
    if let Some(l) = &input.local {
        actuals.insert("local:disk_pct".into(), l.disk_used_percent);
        actuals.insert("local:memory_pct".into(), l.memory_percent);
        actuals.insert("local:cpu_pct".into(), l.cpu_percent);
    }
    if !input.health.is_empty() {
        actuals.insert("conn:online_count".into(), online as f64);
    }
    for h in &input.health {
        if let Some(lat) = h.latency_ms {
            actuals.insert(format!("latency:{}", h.asset_id), lat as f64);
        }
    }
    // A05：只读构造不回写预测验证/校准
    if store.is_learning() {
        super::feed_learn::verify_due(store.conn(), &actuals, input.now_ms);
    }
}

/// 安静时段过滤：安静期内只留要紧动态，返回 (状态, 暂缓条数)。
pub fn apply_quiet(items: &mut Vec<FeedItem>, input: &FeedInput, now: i64) -> (QuietState, usize) {
    let activity: Vec<i64> = input.audits.iter().map(|a| a.created_at)
        .chain(input.queries.iter().map(|q| q.created_at))
        .chain(input.tasks.iter().map(|t| t.started_at).filter(|&t| t > 0))
        .collect();
    let quiet = quiet_state(&input.quiet, &activity, now);
    let mut held = 0usize;
    if quiet.active {
        let before = items.len();
        items.retain(|i| i.level == "critical");
        held = before - items.len();
    }
    (quiet, held)
}

/* ---------------- 一键处理 ---------------- */

fn quick(kind: &str, label: &str, danger: bool, payload: &str) -> FeedQuick {
    FeedQuick {
        kind: kind.into(),
        label: label.into(),
        danger,
        payload: payload.into(),
    }
}

/// 按动态类型配一键处理动作。安全动作（重新检测/直达扫描/看进程）
/// 前端直接执行；重试任务这类写操作标 danger 走统一确认。
pub fn assign_quick(items: &mut [FeedItem]) {
    for it in items.iter_mut() {
        it.quick = match it.kind.as_str() {
            // 连不上/延迟高：直接重新探活，不用先打开连接
            "offline" | "latency" => {
                quick("recheck", "一键重新检测", false, &it.asset_id)
            }
            // 磁盘类：直达磁盘分析并自动开始扫描（清理在面板内走收集器确认）
            "disk" => quick("disk-scan", "一键扫描磁盘", false, "local"),
            "predict" if it.id.starts_with("predict:disk-full") => {
                quick("disk-scan", "一键扫描磁盘", false, "local")
            }
            "predict" if it.id.starts_with("predict:latency") => {
                quick("recheck", "一键重新检测", false, &it.asset_id)
            }
            "predict" if it.id.starts_with("predict:memory") => {
                quick("open", "看占用进程", false, "")
            }
            // 任务/备份失败：重试是写操作，危险走统一确认
            "backup" | "task" if it.id.starts_with("task-failed:") => quick(
                "retry-task",
                "一键重试",
                true,
                it.id.trim_start_matches("task-failed:"),
            ),
            // 结果未知绝不自动重试：直达任务中心核对
            "task" if it.id.starts_with("task-unknown:") => {
                quick("open", "去核对结果", false, "")
            }
            // 慢查询/数据库类：直达诊断并带上连接（预填目标）
            "slow" | "db" | "growth" | "redis" | "docker" | "cert" | "habit" => {
                quick("open", "一键直达处理", false, &it.asset_id)
            }
            "memory" | "cpu" | "insight" | "audit" => {
                quick("open", "一键直达处理", false, "")
            }
            _ => quick("open", "一键直达处理", false, &it.asset_id),
        };
    }
}

/* ---------------- 作息学习 + 安静时段 ---------------- */

#[derive(Debug, Clone, Default)]
pub struct QuietState {
    pub active: bool,
    pub start_min: i64,
    pub end_min: i64,
    pub learned: bool,
    pub text: String,
}

fn fmt_min(m: i64) -> String {
    format!("{:02}:{:02}", (m / 60).rem_euclid(24), m.rem_euclid(60))
}

fn in_window(min: i64, start: i64, end: i64) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        min >= start && min < end
    } else {
        min >= start || min < end // 跨午夜
    }
}

/// 从活动时间戳（秒）学作息：按小时统计，找活动占比最低的连续时段
/// （至少 4 小时、优先覆盖凌晨）。样本 <50 不学，返回 None。
pub fn learn_quiet_window(activity_secs: &[i64]) -> Option<(i64, i64)> {
    if activity_secs.len() < 50 {
        return None;
    }
    let mut hours = [0usize; 24];
    for &ts in activity_secs {
        let h = (((ts + 8 * 3600).rem_euclid(86400)) / 3600) as usize;
        hours[h.min(23)] += 1;
    }
    let total = activity_secs.len() as f64;
    // 活动占比 <2% 的小时算安静小时
    let quiet: Vec<bool> = hours.iter().map(|&c| (c as f64) / total < 0.02).collect();
    // 找最长连续安静段（环形），并列时优先覆盖 0-6 点的
    let (mut best_len, mut best_start) = (0usize, 0usize);
    for start in 0..24 {
        if !quiet[start] {
            continue;
        }
        let mut len = 0;
        while len < 24 && quiet[(start + len) % 24] {
            len += 1;
        }
        let covers_night = (0..len).any(|i| (start + i) % 24 < 6);
        let best_covers = (0..best_len).any(|i| (best_start + i) % 24 < 6);
        if len > best_len || (len == best_len && covers_night && !best_covers) {
            best_len = len;
            best_start = start;
        }
    }
    if best_len < 4 {
        return None;
    }
    // 安静段最长按 10 小时封顶，避免白天没活动把整天都学成安静
    let len = best_len.min(10);
    Some(((best_start * 60) as i64, (((best_start + len) % 24) * 60) as i64))
}

/// 计算当前安静状态：学习开启且学到作息时用学习窗口，否则用设置窗口。
pub fn quiet_state(cfg: &FeedQuiet, activity_secs: &[i64], now_ms: i64) -> QuietState {
    if !cfg.enabled {
        return QuietState::default();
    }
    let (start, end, learned) = if cfg.learn {
        match learn_quiet_window(activity_secs) {
            Some((s, e)) => (s, e, true),
            None => (cfg.start_min, cfg.end_min, false),
        }
    } else {
        (cfg.start_min, cfg.end_min, false)
    };
    let now_min = (((now_ms / 1000 + 8 * 3600).rem_euclid(86400)) / 60) as i64;
    let active = in_window(now_min, start, end);
    QuietState {
        active,
        start_min: start,
        end_min: end,
        learned,
        text: format!(
            "安静时段 {}–{}{}",
            fmt_min(start),
            fmt_min(end),
            if learned { "（按你的作息学的）" } else { "" }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_night_quiet_and_window_wraps() {
        // 活动集中在 9-23 点（UTC+8），凌晨无活动
        let base_day = 1_700_006_400i64; // 某日 00:00 UTC
        let mut acts = Vec::new();
        for d in 0..10 {
            for h in 1..15 {
                // UTC 1-14 点 = 北京时间 9-22 点
                acts.push(base_day + d * 86400 + h * 3600);
            }
        }
        let (s, e) = learn_quiet_window(&acts).expect("应学到安静窗口");
        // 北京时间 23 点到次日 9 点附近（封顶 10 小时）
        assert!(s >= 22 * 60 || s <= 2 * 60, "start={s}");
        assert!(in_window(3 * 60, s, e), "凌晨 3 点应在安静内 s={s} e={e}");
        assert!(!in_window(14 * 60, s, e));
        // 样本太少不学
        assert!(learn_quiet_window(&acts[..10]).is_none());
    }

    #[test]
    fn quick_actions_mark_danger() {
        let mut items = vec![
            FeedItem { id: "offline:a1".into(), kind: "offline".into(), asset_id: "a1".into(), ..Default::default() },
            FeedItem { id: "task-failed:t9".into(), kind: "backup".into(), ..Default::default() },
            FeedItem { id: "task-unknown:t1".into(), kind: "task".into(), ..Default::default() },
            FeedItem { id: "disk:/".into(), kind: "disk".into(), ..Default::default() },
        ];
        assign_quick(&mut items);
        assert_eq!(items[0].quick.kind, "recheck");
        assert!(!items[0].quick.danger);
        assert_eq!(items[1].quick.kind, "retry-task");
        assert!(items[1].quick.danger, "重试必须走统一确认");
        assert_eq!(items[1].quick.payload, "t9");
        assert_ne!(items[2].quick.kind, "retry-task", "结果未知绝不自动重试");
        assert_eq!(items[3].quick.kind, "disk-scan");
    }
}
