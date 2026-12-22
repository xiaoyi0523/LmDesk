//! 智能动态 EWMA 基线（含小时/星期季节性桶），从 feed.rs 拆出守文件大小规范。

use serde::{Deserialize, Serialize};

/* ---------------- EWMA 基线（含季节性） ---------------- */

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Bucket {
    mean: f64,
    var: f64,
    n: u64,
}

impl Bucket {
    pub(crate) fn observe(&mut self, x: f64) {
        // alpha 随样本量衰减：早期学得快，稳定后慢漂移跟随
        let alpha = if self.n < 20 { 0.3 } else { 0.08 };
        if self.n == 0 {
            self.mean = x;
            self.var = 0.0;
        } else {
            let d = x - self.mean;
            self.mean += alpha * d;
            self.var = (1.0 - alpha) * (self.var + alpha * d * d);
        }
        self.n += 1;
    }
    pub(crate) fn std(&self) -> f64 {
        self.var.sqrt()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Baseline {
    global: Bucket,
    hours: Vec<Bucket>,    // 24
    weekdays: Vec<Bucket>, // 7
    pub(crate) updated_ms: i64,
}

impl Baseline {
    pub(crate) fn new() -> Self {
        Self {
            global: Bucket::default(),
            hours: vec![Bucket::default(); 24],
            weekdays: vec![Bucket::default(); 7],
            updated_ms: 0,
        }
    }
    pub(crate) fn observe(&mut self, x: f64, ts_ms: i64) {
        let (h, w) = hour_weekday(ts_ms);
        self.global.observe(x);
        if let Some(b) = self.hours.get_mut(h) {
            b.observe(x);
        }
        if let Some(b) = self.weekdays.get_mut(w) {
            b.observe(x);
        }
        self.updated_ms = ts_ms;
    }
    /// 期望值：小时桶样本够时以小时基线为主（季节性），否则全局。
    pub(crate) fn expected(&self, ts_ms: i64) -> (f64, f64, u64) {
        let (h, w) = hour_weekday(ts_ms);
        let hb = self.hours.get(h);
        let wb = self.weekdays.get(w);
        if let Some(hb) = hb.filter(|b| b.n >= 3) {
            let mut mean = hb.mean * 0.7 + self.global.mean * 0.3;
            if let Some(wb) = wb.filter(|b| b.n >= 3) {
                mean = mean * 0.8 + wb.mean * 0.2;
            }
            (mean, hb.std().max(self.global.std() * 0.5), hb.n)
        } else {
            (self.global.mean, self.global.std(), self.global.n)
        }
    }
    /// z 分数；样本不足或波动为 0 时返回 None（不乱报）。
    pub(crate) fn zscore(&self, x: f64, ts_ms: i64) -> Option<(f64, f64)> {
        let (mean, std, _) = self.expected(ts_ms);
        // 样本充足看全局；小时桶只调整期望值，不单独卡门槛
        if self.global.n < 8 || std < 1e-9 {
            return None;
        }
        Some(((x - mean) / std, mean))
    }
}

/// UTC 小时/星期（本地时区偏移由调用方无法得知时按 UTC+8 估算，
/// 季节性只要求同一口径稳定分桶，不要求与墙钟完全一致）。
pub(crate) fn hour_weekday(ts_ms: i64) -> (usize, usize) {
    let secs = ts_ms / 1000 + 8 * 3600;
    let hour = ((secs.rem_euclid(86400)) / 3600) as usize;
    let days = secs.div_euclid(86400);
    // 1970-01-01 周四；weekday 0=周一
    let wd = (days + 3).rem_euclid(7) as usize;
    (hour.min(23), wd.min(6))
}

