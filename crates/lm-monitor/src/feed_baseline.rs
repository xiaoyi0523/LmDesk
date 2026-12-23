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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_and_baseline() {
        let mut b = Bucket::default();
        assert_eq!(b.std(), 0.0);
        b.observe(10.0);
        assert_eq!(b.mean, 10.0);
        for i in 0..30 {
            b.observe(10.0 + (i % 2) as f64);
        }
        assert!(b.std() > 0.0);
        assert!(b.mean > 10.0 && b.mean < 11.0);

        let mut base = Baseline::new();
        assert!(base.zscore(100.0, 0).is_none()); // 样本不足
        for i in 0..20 {
            base.observe(50.0 + (i % 2) as f64, 1_700_000_000_000 + i * 3600_000);
        }
        assert_eq!(base.updated_ms, 1_700_000_000_000 + 19 * 3600_000);
        let (z, mean) = base.zscore(90.0, 1_700_000_000_000).unwrap();
        assert!(z > 3.0 && mean > 49.0 && mean < 52.0);
        // 常量序列 std=0 不报
        let mut flat = Baseline::new();
        for _ in 0..20 {
            flat.observe(50.0, 1_700_000_000_000);
        }
        assert!(flat.zscore(90.0, 1_700_000_000_000).is_none());
        // serde 往返
        let json = serde_json::to_string(&base).unwrap();
        let back: Baseline = serde_json::from_str(&json).unwrap();
        assert_eq!(back.updated_ms, base.updated_ms);
        assert!(serde_json::from_str::<Baseline>("{}").is_err());
    }

    #[test]
    fn hour_weekday_buckets() {
        // epoch 0 = UTC 1970-01-01 00:00 周四；UTC+8 -> 08:00
        let (h, w) = hour_weekday(0);
        assert_eq!(h, 8);
        assert_eq!(w, 3); // 周四（0=周一）
        let (h, _) = hour_weekday(-3600_000);
        assert_eq!(h, 7);
        for ts in [0, 1_700_000_000_000, -1, i64::MAX / 2] {
            let (h, w) = hour_weekday(ts);
            assert!(h < 24 && w < 7);
        }
    }
}
