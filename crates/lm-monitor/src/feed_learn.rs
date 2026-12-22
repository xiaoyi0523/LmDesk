//! 智能动态深层学习：时序序列 + 趋势外推预测 + 相关性 + SQL 指纹。
//!
//! 纯统计，不用大模型：
//! - 序列落库（feed_series，保留 90 天），每次生成动态时节流记录关键指标，
//!   越用数据越长，预测越准；
//! - 线性回归外推：斜率/天、R²、置信度，预测到达阈值的时间
//!   （磁盘满、内存到顶、表翻倍、连接打满）；
//! - 皮尔逊相关：多指标联动解释异常（如 CPU 与负载、内存与磁盘写入）；
//! - SQL 指纹：归一化字面量后只留哈希+动词+表名，不存原始 SQL 与数据。

use rusqlite::{params, Connection};

pub const SERIES_KEEP_MS: i64 = 90 * 86400 * 1000;
const RECORD_GAP_MS: i64 = 10 * 60 * 1000;

pub fn ensure_series_table(conn: &Connection) {
    let _ = conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS feed_series(
           key TEXT NOT NULL, ts_ms INTEGER NOT NULL, value REAL NOT NULL,
           PRIMARY KEY(key, ts_ms));
         CREATE INDEX IF NOT EXISTS idx_feed_series_key_ts ON feed_series(key, ts_ms);",
    );
}

/// 节流记录一个指标点（同 key 10 分钟内只记一次），顺带清理过期。
pub fn record(conn: &Connection, key: &str, value: f64, now_ms: i64) {
    if !value.is_finite() {
        return;
    }
    let last: Option<i64> = conn
        .query_row(
            "SELECT MAX(ts_ms) FROM feed_series WHERE key=?1",
            params![key],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    if let Some(last) = last {
        if now_ms - last < RECORD_GAP_MS {
            return;
        }
    }
    let _ = conn.execute(
        "INSERT OR REPLACE INTO feed_series(key,ts_ms,value) VALUES(?1,?2,?3)",
        params![key, now_ms, value],
    );
    let _ = conn.execute(
        "DELETE FROM feed_series WHERE key=?1 AND ts_ms<?2",
        params![key, now_ms - SERIES_KEEP_MS],
    );
}

pub fn series(conn: &Connection, key: &str, since_ms: i64) -> Vec<(i64, f64)> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT ts_ms,value FROM feed_series WHERE key=?1 AND ts_ms>=?2 ORDER BY ts_ms",
    ) else {
        return Vec::new();
    };
    let rows = stmt.query_map(params![key, since_ms], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
    });
    match rows {
        Ok(it) => it.filter_map(|r| r.ok()).collect(),
        Err(_) => Vec::new(),
    }
}

/* ---------------- 趋势外推预测 ---------------- */

#[derive(Debug, Clone, Default)]
pub struct Forecast {
    /// 每单位时间（天）变化量
    pub slope_per_day: f64,
    pub r2: f64,
    /// 0..=1，样本量 × 拟合优度 × 跨度
    pub confidence: f64,
    pub samples: usize,
    pub span_days: f64,
    pub current: f64,
    /// 预测到达阈值的天数（>0），达不到/已超过为 None
    pub days_to: Option<f64>,
}

/// 对 (ts_ms, value) 序列做最小二乘回归并外推到 threshold。
/// 样本 <5 或跨度 <1 小时不预测（不编造）。
pub fn forecast(points: &[(i64, f64)], threshold: f64) -> Option<Forecast> {
    if points.len() < 5 {
        return None;
    }
    let t0 = points[0].0 as f64;
    let xs: Vec<f64> = points.iter().map(|p| (p.0 as f64 - t0) / 86400_000.0).collect();
    let ys: Vec<f64> = points.iter().map(|p| p.1).collect();
    let span = xs[xs.len() - 1] - xs[0];
    if span < 1.0 / 24.0 {
        return None;
    }
    let n = xs.len() as f64;
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for i in 0..xs.len() {
        sxy += (xs[i] - mx) * (ys[i] - my);
        sxx += (xs[i] - mx).powi(2);
        syy += (ys[i] - my).powi(2);
    }
    if sxx < 1e-12 {
        return None;
    }
    let slope = sxy / sxx;
    let intercept = my - slope * mx;
    let r2 = if syy < 1e-12 { 0.0 } else { (sxy * sxy) / (sxx * syy) };
    let current = *ys.last().unwrap();
    // 置信度：样本量（30 个封顶）× R² × 跨度（7 天封顶）
    let confidence = ((points.len() as f64 / 30.0).min(1.0) * 0.35
        + r2.clamp(0.0, 1.0) * 0.45
        + (span / 7.0).min(1.0) * 0.20)
        .clamp(0.05, 0.97);
    let days_to = if slope.abs() > 1e-12 {
        let x_hit = (threshold - intercept) / slope;
        let remain = x_hit - xs[xs.len() - 1];
        if remain > 0.0 && remain < 3650.0 {
            Some(remain)
        } else {
            None
        }
    } else {
        None
    };
    Some(Forecast {
        slope_per_day: slope,
        r2,
        confidence,
        samples: points.len(),
        span_days: span,
        current,
        days_to,
    })
}

/// 预测天数的人话：约 X 天后（日期）。
pub fn eta_text(days: f64, now_ms: i64) -> String {
    let when = now_ms + (days * 86400_000.0) as i64;
    let (y, m, d) = ymd(when);
    if days < 1.0 {
        format!("约 {:.0} 小时后（{}-{:02}-{:02}）", days * 24.0, y, m, d)
    } else if days < 90.0 {
        format!("约 {:.0} 天后（{}-{:02}-{:02}）", days, y, m, d)
    } else {
        format!("约 {:.1} 个月后（{}-{:02}-{:02}）", days / 30.0, y, m, d)
    }
}

fn ymd(ts_ms: i64) -> (i64, u32, u32) {
    // UTC+8 民用日期（Howard Hinnant 算法）
    let days = (ts_ms / 1000 + 8 * 3600).div_euclid(86400) + 719468;
    let era = days.div_euclid(146097);
    let doe = days.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/* ---------------- 相关性 ---------------- */

/// 皮尔逊相关系数；样本 <8 或无波动返回 None。
pub fn pearson(a: &[f64], b: &[f64]) -> Option<f64> {
    let n = a.len().min(b.len());
    if n < 8 {
        return None;
    }
    let (a, b) = (&a[a.len() - n..], &b[b.len() - n..]);
    let ma = a.iter().sum::<f64>() / n as f64;
    let mb = b.iter().sum::<f64>() / n as f64;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        sxy += (a[i] - ma) * (b[i] - mb);
        sxx += (a[i] - ma).powi(2);
        syy += (b[i] - mb).powi(2);
    }
    if sxx < 1e-12 || syy < 1e-12 {
        return None;
    }
    Some(sxy / (sxx * syy).sqrt())
}

/* ---------------- SQL 指纹（隐私：不存原文） ---------------- */

#[derive(Debug, Clone, Default)]
pub struct SqlFingerprint {
    pub hash: String,
    pub verb: String,
    pub tables: Vec<String>,
}

/// 归一化：去字符串/数字字面量、压空白、小写；提取动词与表名；FNV-1a 哈希。
pub fn sql_fingerprint(sql: &str) -> SqlFingerprint {
    let mut norm = String::with_capacity(sql.len());
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' {
            // 跳过字符串字面量
            let q = c;
            i += 1;
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            norm.push('?');
        } else if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            norm.push('?');
        } else {
            norm.push(c.to_ascii_lowercase());
            i += 1;
        }
    }
    let norm: String = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    let verb = norm
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_ascii_alphabetic())
        .to_string();
    let mut tables = Vec::new();
    let toks: Vec<&str> = norm.split_whitespace().collect();
    for w in toks.windows(2) {
        if matches!(w[0], "from" | "join" | "into" | "update" | "table") {
            let t = w[1]
                .trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_string();
            if !t.is_empty() && t != "?" && !tables.contains(&t) && tables.len() < 4 {
                tables.push(t);
            }
        }
    }
    // FNV-1a 64
    let mut h: u64 = 0xcbf29ce484222325;
    for b in norm.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    SqlFingerprint {
        hash: format!("{:016x}", h),
        verb,
        tables,
    }
}

/// 置信度人话。
pub fn confidence_text(c: f64) -> String {
    format!("置信度 {:.0}%", c * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forecast_disk_full_eta() {
        // 磁盘 14 天从 70% 线性涨到 83%（约 +1%/天），预测到 100% 约 17 天
        let base = 1_700_000_000_000i64;
        let pts: Vec<(i64, f64)> = (0..15)
            .map(|d| (base + d * 86400_000, 70.0 + d as f64))
            .collect();
        let f = forecast(&pts, 100.0).unwrap();
        assert!((f.slope_per_day - 1.0).abs() < 0.01);
        assert!(f.r2 > 0.99);
        let days = f.days_to.unwrap();
        assert!((days - 16.0).abs() < 1.5, "days={days}");
        assert!(f.confidence > 0.7);
        // 样本太少不预测
        assert!(forecast(&pts[..3], 100.0).is_none());
    }

    #[test]
    fn pearson_and_fingerprint() {
        let a: Vec<f64> = (0..20).map(|i| i as f64).collect();
        let b: Vec<f64> = (0..20).map(|i| i as f64 * 2.0 + 1.0).collect();
        assert!(pearson(&a, &b).unwrap() > 0.99);
        let f1 = sql_fingerprint("SELECT * FROM orders WHERE id = 123 AND name = '张三'");
        let f2 = sql_fingerprint("select * from orders where id = 999 and name = '李四'");
        assert_eq!(f1.hash, f2.hash, "字面量不同指纹应相同");
        assert_eq!(f1.verb, "select");
        assert_eq!(f1.tables, vec!["orders".to_string()]);
        assert!(!f1.hash.contains("张三"));
    }

    #[test]
    fn eta_and_ymd() {
        let now = 1_700_000_000_000i64; // 2023-11-14 UTC
        let s = eta_text(16.0, now);
        assert!(s.contains("16 天后"), "{s}");
        assert!(s.contains("2023-11-30") || s.contains("2023-12-01"), "{s}");
    }
}

/* ---------------- 预测回头验证与误差修正 ----------------
   每次发出预测时落库（基值/斜率/阈值/到期时间/到期预测值）；
   到期后与实际值对比，误差进校准表（EWMA 平均误差 + 有符号偏差）；
   后续同类预测的置信度按历史误差打折、斜率按偏差修正，
   预测越不准，下次越保守、越贴近实际增速。 */

pub fn ensure_prediction_tables(conn: &Connection) {
    let _ = conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS feed_predictions(
           id TEXT PRIMARY KEY, metric_key TEXT NOT NULL, created_ms INTEGER NOT NULL,
           due_ms INTEGER NOT NULL, base_value REAL NOT NULL, slope_per_day REAL NOT NULL,
           threshold REAL NOT NULL, predicted_value REAL NOT NULL, confidence REAL NOT NULL,
           status TEXT NOT NULL DEFAULT 'pending', actual_value REAL, error_pct REAL,
           verified_ms INTEGER);
         CREATE TABLE IF NOT EXISTS feed_calibration(
           metric_key TEXT PRIMARY KEY, n INTEGER NOT NULL DEFAULT 0,
           mean_error REAL NOT NULL DEFAULT 0, bias REAL NOT NULL DEFAULT 0,
           updated_ms INTEGER NOT NULL DEFAULT 0);",
    );
}

/// 落库一条待验证预测。已有 pending 同 id 不覆盖（保留首次预测，到期才验）；
/// 验证窗口最长 14 天：到期预测值 = 基值 + 斜率 × 窗口天数。
pub fn record_prediction(
    conn: &Connection, id: &str, metric_key: &str, base: f64, slope_per_day: f64,
    threshold: f64, days_to: f64, confidence: f64, now_ms: i64,
) {
    ensure_prediction_tables(conn);
    let window_days = days_to.min(14.0).max(0.05);
    let _ = conn.execute(
        "INSERT OR IGNORE INTO feed_predictions
           (id,metric_key,created_ms,due_ms,base_value,slope_per_day,threshold,predicted_value,confidence)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![id, metric_key, now_ms,
            now_ms + (window_days * 86400_000.0) as i64,
            base, slope_per_day, threshold,
            base + slope_per_day * window_days, confidence],
    );
}

/// 到期验证：actuals 为 metric_key -> 当前实际值。
/// 实际已越过阈值（提前命中）也立即验证。返回本次验证条数。
pub fn verify_due(
    conn: &Connection, actuals: &std::collections::HashMap<String, f64>, now_ms: i64,
) -> usize {
    ensure_prediction_tables(conn);
    let mut stmt = match conn.prepare(
        "SELECT id,metric_key,due_ms,base_value,slope_per_day,threshold,predicted_value,created_ms
         FROM feed_predictions WHERE status='pending'",
    ) { Ok(s) => s, Err(_) => return 0 };
    let rows: Vec<(String, String, i64, f64, f64, f64, f64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?,
            r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .map(|it| it.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    drop(stmt);
    let mut verified = 0;
    for (id, key, due, base, slope, threshold, predicted, created) in rows {
        let Some(&actual) = actuals.get(&key) else { continue };
        let hit = (slope > 0.0 && actual >= threshold) || (slope < 0.0 && actual <= threshold);
        if now_ms < due && !hit {
            continue;
        }
        // 提前命中时按当前时刻的预测值比；到期按到期预测值比
        let expected = if hit && now_ms < due {
            base + slope * ((now_ms - created) as f64 / 86400_000.0)
        } else { predicted };
        let denom = expected.abs().max(1.0);
        let signed = (actual - expected) / denom; // >0 实际涨得比预测快
        let error = signed.abs().min(2.0);
        let _ = conn.execute(
            "UPDATE feed_predictions SET status='verified',actual_value=?2,error_pct=?3,verified_ms=?4 WHERE id=?1",
            params![id, actual, error, now_ms],
        );
        // 校准 EWMA：新误差权重 0.4，越近的验证越影响修正
        let _ = conn.execute(
            "INSERT INTO feed_calibration(metric_key,n,mean_error,bias,updated_ms)
             VALUES(?1,1,?2,?3,?4)
             ON CONFLICT(metric_key) DO UPDATE SET
               n=n+1,
               mean_error=mean_error*0.6+?2*0.4,
               bias=bias*0.6+?3*0.4,
               updated_ms=?4",
            params![key, error, signed.clamp(-1.0, 1.0), now_ms],
        );
        verified += 1;
    }
    // 只留最近 200 条已验证记录
    let _ = conn.execute(
        "DELETE FROM feed_predictions WHERE status='verified' AND id NOT IN
           (SELECT id FROM feed_predictions WHERE status='verified' ORDER BY verified_ms DESC LIMIT 200)",
        [],
    );
    verified
}

/// 某指标校准：(已验证次数, 平均误差, 偏差)。无记录返回 None。
pub fn calibration(conn: &Connection, metric_key: &str) -> Option<(i64, f64, f64)> {
    ensure_prediction_tables(conn);
    conn.query_row(
        "SELECT n,mean_error,bias FROM feed_calibration WHERE metric_key=?1",
        params![metric_key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).ok().filter(|(n, _, _)| *n > 0)
}

/// 用历史误差修正一次预测：置信度按误差打折，斜率按偏差修正
/// （实际总比预测涨得快 bias>0 → 斜率调高、预计更早到达）。
pub fn tune_forecast(conn: &Connection, metric_key: &str, f: &mut Forecast) {
    if let Some((_, mean_error, bias)) = calibration(conn, metric_key) {
        f.confidence = (f.confidence * (1.0 - mean_error.min(0.9) * 0.7)).clamp(0.05, 0.97);
        let factor = (1.0 + bias.clamp(-0.5, 0.5)).max(0.2);
        if f.slope_per_day.abs() > 1e-12 {
            let gap = f.slope_per_day * f.days_to.unwrap_or(0.0);
            f.slope_per_day *= factor;
            if f.days_to.is_some() {
                f.days_to = Some((gap / f.slope_per_day).max(0.01));
            }
        }
    }
}

/// 卡片历史准确率文案；无验证记录返回空（不编造）。
pub fn accuracy_text(conn: &Connection, metric_key: &str) -> String {
    match calibration(conn, metric_key) {
        Some((n, mean_error, _)) => format!(
            "历史准确率 {:.0}%（已验证 {} 次，误差已修正置信度与增速）",
            (1.0 - mean_error.min(1.0)) * 100.0, n),
        None => String::new(),
    }
}

/// 全部预测的总体准确率文案（首页总览用）。
pub fn overall_accuracy_text(conn: &Connection) -> String {
    ensure_prediction_tables(conn);
    let row: Option<(i64, f64)> = conn.query_row(
        "SELECT COALESCE(SUM(n),0), COALESCE(SUM(mean_error*n)/NULLIF(SUM(n),0),0) FROM feed_calibration",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).ok();
    match row {
        Some((n, err)) if n > 0 => format!(
            "预测历史准确率 {:.0}%（已回头验证 {} 次）", (1.0 - err.min(1.0)) * 100.0, n),
        _ => String::new(),
    }
}

#[cfg(test)]
mod verify_tests {
    use super::*;

    #[test]
    fn prediction_verified_and_calibrates() {
        let conn = Connection::open_in_memory().unwrap();
        let now = 1_700_000_000_000i64;
        // 预测磁盘 80% 每天+1%，14 天后到 94%；实际只到 87%（涨得慢一半）
        record_prediction(&conn, "predict:disk-full:/", "local:disk_pct",
            80.0, 1.0, 100.0, 20.0, 0.8, now);
        // 未到期不验证
        let mut actuals = std::collections::HashMap::new();
        actuals.insert("local:disk_pct".to_string(), 84.0);
        assert_eq!(verify_due(&conn, &actuals, now + 86400_000), 0);
        // 到期验证
        actuals.insert("local:disk_pct".to_string(), 87.0);
        assert_eq!(verify_due(&conn, &actuals, now + 15 * 86400_000), 1);
        let (n, err, bias) = calibration(&conn, "local:disk_pct").unwrap();
        assert_eq!(n, 1);
        assert!(err > 0.05 && bias < 0.0, "err={err} bias={bias}");
        assert!(accuracy_text(&conn, "local:disk_pct").contains("历史准确率"));
        assert!(overall_accuracy_text(&conn).contains("已回头验证 1 次"));
        // 修正：置信度打折、斜率调低（实际涨得慢）
        let pts: Vec<(i64, f64)> = (0..15)
            .map(|d| (now + d * 86400_000, 80.0 + d as f64)).collect();
        let mut f = forecast(&pts, 100.0).unwrap();
        let (conf0, slope0) = (f.confidence, f.slope_per_day);
        tune_forecast(&conn, "local:disk_pct", &mut f);
        assert!(f.confidence < conf0, "{} vs {}", f.confidence, conf0);
        assert!(f.slope_per_day < slope0);
        assert!(f.days_to.unwrap() > 5.0);
    }
}
