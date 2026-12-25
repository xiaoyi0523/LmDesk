//! 智能动态首页后端：纯统计学习，不用大模型。
//!
//! - 基线：每指标 EWMA 均值/方差 + 按小时(24)/星期(7)季节性桶，
//!   偏离 z 分数超阈值判异常（夜里高峰有自己的基线，不误报）。
//! - 习惯：常连连接（最近连接+查询频次）、忽略/点击反馈降权升权。
//! - 动态生成：连接异常/磁盘/内存/CPU 偏离/慢查询/备份与任务失败/
//!   结果未知/审计失败/数据增长/Redis 大 key/Docker 重启/证书到期
//!   （后三者只在审计、任务或连接配置里有实据时才生成，不编造）。
//! - 落库去重冷却：同一动态冷却期内只更新不重复推；忽略后 7 天不再推。
use std::collections::HashMap;
use std::path::Path;
use rusqlite::{params, Connection};
pub use super::feed_tune::{FeedQuick, FeedQuiet};
use super::feed_baseline::Baseline;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeedAction {
    /// conn 打开连接 / monitor 资源监控 / hub 任务枢纽 / setting 设置 / list 连接列表
    pub kind: String,
    #[serde(default)] pub target: String,
    #[serde(default)] pub tab: String,
    #[serde(default)] pub label: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeedItem {
    pub id: String,
    pub kind: String,
    /// critical / warning / info / habit
    pub level: String,
    pub title: String,
    pub body: String,
    pub score: f64,
    /// 动态生成/刷新时刻，禁止当作事发时刻（A01）。
    pub created_at_ms: i64,
    /// 原始事件时间（毫秒）：任务失败=finished/started、健康=
    /// checked_at、审计聚合=最近失败 created_at；0=当前快照/未知，
    /// 历史窗诊断不得用 created_at_ms 代替。
    #[serde(default)] pub event_at_ms: i64,
    /// 原始记录 id（任务 id 等），证据跳转定位用（A04）。
    #[serde(default)] pub source_id: String,
    #[serde(default)] pub asset_id: String,
    #[serde(default)] pub asset_name: String,
    #[serde(default)] pub icon: String,
    #[serde(default)] pub metric_label: String,
    #[serde(default)] pub metric_value: String,
    #[serde(default)] pub spark: Vec<f64>,
    /// 深层分析依据（数据来源与统计口径）
    #[serde(default)] pub evidence: String,
    /// 趋势外推预测（时间 + 置信度）
    #[serde(default)] pub prediction: String,
    /// 0..=1 置信度，0 表示无预测
    #[serde(default)] pub confidence: f64,
    /// 预测历史准确率文案（回头验证后才有）
    #[serde(default)] pub accuracy: String,
    pub action: FeedAction,
    /// 一键处理动作
    #[serde(default)] pub quick: FeedQuick,
}
#[derive(Debug, Clone, Default)]
pub struct FeedAsset {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub env: String,
    pub favorite: bool,
    pub last_connected_at: i64, // 秒，0 未知
    pub cert_expires_at: i64,   // 秒，0 未知（连接配置里有才填）
}
#[derive(Debug, Clone, Default)]
pub struct FeedHealth {
    pub asset_id: String,
    pub status: String,
    pub latency_ms: Option<i64>,
    pub error: String,
    pub checked_at: i64,
    pub last_success_at: i64,
}
#[derive(Debug, Clone, Default)]
pub struct FeedTask {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub asset_id: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub error: String,
}
#[derive(Debug, Clone, Default)]
pub struct FeedAudit {
    pub created_at: i64,
    pub asset_id: String,
    pub asset_name: String,
    pub entrypoint: String,
    pub action: String,
    pub failed: bool,
    pub detail: String,
}
#[derive(Debug, Clone, Default)]
pub struct FeedQuery {
    pub asset_id: String,
    pub asset_name: String,
    pub duration_ms: i64,
    pub success: bool,
    pub created_at: i64,
    /// SQL 指纹哈希（不存原文）
    pub fingerprint: String,
    pub verb: String,
    pub tables: Vec<String>,
}
#[derive(Debug, Clone, Default)]
pub struct FeedLocal {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub disk_mount: String,
    pub disk_used_percent: f64,
    pub disk_available_bytes: u64,
}
#[derive(Debug, Clone, Default)]
pub struct FeedHistPoint {
    pub ts_ms: i64,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub load1: f64,
    pub disk_write_bps: f64,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
}
#[derive(Debug, Clone, Default)]
pub struct FeedInput {
    pub now_ms: i64,
    pub assets: Vec<FeedAsset>,
    pub health: Vec<FeedHealth>,
    pub tasks: Vec<FeedTask>,
    pub audits: Vec<FeedAudit>,
    pub queries: Vec<FeedQuery>,
    pub local: Option<FeedLocal>,
    pub history: Vec<FeedHistPoint>,
    pub quiet: FeedQuiet,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct FeedSummary {
    pub critical: usize,
    pub warning: usize,
    pub info: usize,
    pub habit: usize,
    pub online: usize,
    pub offline: usize,
    pub total_assets: usize,
    pub learned_metrics: usize,
    pub headline: String,
    /// 安静时段中（只推要紧，其余暂缓）
    #[serde(default)] pub quiet_active: bool,
    #[serde(default)] pub quiet_text: String,
    #[serde(default)] pub held_count: usize,
    /// 预测总体历史准确率文案
    #[serde(default)] pub accuracy_text: String,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct FeedResult {
    pub items: Vec<FeedItem>,
    pub summary: FeedSummary,
    pub generated_at_ms: i64,
}
/* ---------------- 落库 ---------------- */
pub struct FeedStore {
    conn: Connection,
    /// A05：false=只读构造（诊断复盘），不学习基线/不落动态/
    /// 不写序列与预测；true=首页刷新学习路径。
    learning: std::cell::Cell<bool>,
}
const COOLDOWN_MS: i64 = 6 * 3600 * 1000;
const DISMISS_MS: i64 = 7 * 24 * 3600 * 1000;
const OBSERVE_GAP_MS: i64 = 10 * 60 * 1000;
impl FeedStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        // 与连接库/历史库同口径：WAL+NORMAL，避免每次观察指标都全量 fsync
        // （generate 一次写 20+ 个基线，delete 日志下首页刷新明显卡顿）。
        let _ = conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;",
        );
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS feed_baselines(key TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS feed_items(id TEXT PRIMARY KEY, kind TEXT, level TEXT,
               title TEXT, body TEXT, score REAL, created_at_ms INTEGER, asset_id TEXT,
               asset_name TEXT, icon TEXT, metric_label TEXT, metric_value TEXT,
               spark_json TEXT, action_json TEXT, dismissed_until_ms INTEGER DEFAULT 0);
             CREATE TABLE IF NOT EXISTS feed_feedback(kind TEXT PRIMARY KEY,
               ignore_count INTEGER DEFAULT 0, click_count INTEGER DEFAULT 0);",
        )
        .map_err(|e| e.to_string())?;
        super::feed_learn::ensure_series_table(&conn);
        // 深层分析字段迁移（旧库补列）
        for col in ["evidence TEXT DEFAULT ''", "prediction TEXT DEFAULT ''", "confidence REAL DEFAULT 0"] {
            let _ = conn.execute(&format!("ALTER TABLE feed_items ADD COLUMN {}", col), []);
        }
        Ok(Self { conn, learning: std::cell::Cell::new(true) })
    }
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
    fn load_baseline(&self, key: &str) -> Baseline {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT json FROM feed_baselines WHERE key=?1", params![key], |r| r.get(0))
            .ok();
        raw.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(Baseline::new)
    }
    fn save_baseline(&self, key: &str, b: &Baseline) {
        if let Ok(json) = serde_json::to_string(b) {
            let _ = self.conn.execute(
                "INSERT INTO feed_baselines(key,json) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET json=?2",
                params![key, json],
            );
        }
    }
    /// 观察一个指标：距上次观察太近不重复学（刷新首页不刷基线）。
    /// 返回观察前的 z 分数与期望值（先判异常再学习，避免异常污染基线）。
    fn observe_metric(&self, key: &str, x: f64, now_ms: i64) -> Option<(f64, f64)> {
        let mut b = self.load_baseline(key);
        let z = b.zscore(x, now_ms);
        if self.learning.get() && now_ms - b.updated_ms >= OBSERVE_GAP_MS {
            // 异常值降权学习：只学一半距离，防基线被故障带跑
            let learn = match z {
                Some((zv, mean)) if zv.abs() > 3.0 => mean + (x - mean) * 0.3,
                _ => x,
            };
            b.observe(learn, now_ms);
            self.save_baseline(key, &b);
        }
        z
    }
    fn feedback_weight(&self, kind: &str) -> f64 {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT ignore_count, click_count FROM feed_feedback WHERE kind=?1",
                params![kind],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        match row {
            Some((ig, ck)) => (1.0 - 0.18 * ig as f64 + 0.1 * ck as f64).clamp(0.25, 1.6),
            None => 1.0,
        }
    }
    pub fn feedback(&self, id: &str, kind: &str, action: &str, now_ms: i64) -> Result<(), String> {
        match action {
            "dismiss" => {
                self.conn
                    .execute(
                        "UPDATE feed_items SET dismissed_until_ms=?2 WHERE id=?1",
                        params![id, now_ms + DISMISS_MS],
                    )
                    .map_err(|e| e.to_string())?;
                self.conn
                    .execute(
                        "INSERT INTO feed_feedback(kind,ignore_count) VALUES(?1,1)
                         ON CONFLICT(kind) DO UPDATE SET ignore_count=ignore_count+1",
                        params![kind],
                    )
                    .map_err(|e| e.to_string())?;
            }
            "click" => {
                self.conn
                    .execute(
                        "INSERT INTO feed_feedback(kind,click_count) VALUES(?1,1)
                         ON CONFLICT(kind) DO UPDATE SET click_count=click_count+1",
                        params![kind],
                    )
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err("未知反馈动作".into()),
        }
        Ok(())
    }
    fn upsert_items(&self, items: &[FeedItem], now_ms: i64) -> Vec<FeedItem> {
        let mut out = Vec::new();
        for it in items {
            let existing: Option<(i64, i64)> = self
                .conn
                .query_row(
                    "SELECT created_at_ms, dismissed_until_ms FROM feed_items WHERE id=?1",
                    params![it.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            if let Some((_, dismissed_until)) = existing {
                if dismissed_until > now_ms {
                    continue; // 忽略冷却中，不再推
                }
            }
            // 冷却期内保留首次创建时间（动态不因刷新变“新”），内容与分数更新
            let created = match existing {
                Some((c, _)) if now_ms - c < COOLDOWN_MS => c,
                _ => it.created_at_ms,
            };
            let mut item = it.clone();
            item.created_at_ms = created;
            if !self.learning.get() {
                // A05 只读构造：只借已有冷却/忽略状态过滤，不落库
                out.push(item);
                continue;
            }
            let _ = self.conn.execute(
                "INSERT INTO feed_items(id,kind,level,title,body,score,created_at_ms,asset_id,
                   asset_name,icon,metric_label,metric_value,spark_json,action_json,dismissed_until_ms,evidence,prediction,confidence)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,0,?15,?16,?17)
                 ON CONFLICT(id) DO UPDATE SET kind=?2,level=?3,title=?4,body=?5,score=?6,
                   created_at_ms=?7,asset_id=?8,asset_name=?9,icon=?10,metric_label=?11,
                   metric_value=?12,spark_json=?13,action_json=?14,evidence=?15,prediction=?16,confidence=?17",
                params![
                    item.id, item.kind, item.level, item.title, item.body, item.score,
                    item.created_at_ms, item.asset_id, item.asset_name, item.icon,
                    item.metric_label, item.metric_value,
                    serde_json::to_string(&item.spark).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&item.action).unwrap_or_else(|_| "{}".into()),
                    item.evidence, item.prediction, item.confidence,
                ],
            );
            out.push(item);
        }
        out
    }
    fn learned_metrics(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM feed_baselines", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }
    pub fn is_learning(&self) -> bool {
        self.learning.get()
    }
    /// 生成一轮动态：学习 + 规则/异常检测 + 去重冷却 + 排序。
    /// 首页刷新走此路径（会更新基线/序列/预测/动态落库）。
    pub fn generate(&self, input: &FeedInput) -> FeedResult {
        self.generate_inner(input, true)
    }
    /// A05 只读构造：诊断/历史复盘专用。只读已有基线与冷却状态
    /// 构造结果，不更新学习基线、不写 feed_items/序列/预测，
    /// 重复回放不改变输入证据与表计数。
    pub fn generate_readonly(&self, input: &FeedInput) -> FeedResult {
        self.generate_inner(input, false)
    }
    fn generate_inner(&self, input: &FeedInput, learn: bool) -> FeedResult {
        let prev = self.learning.replace(learn);
        let result = self.generate_body(input);
        self.learning.set(prev);
        result
    }
    fn generate_body(&self, input: &FeedInput) -> FeedResult {
        let now = input.now_ms;
        let now_s = now / 1000;
        let asset_by_id: HashMap<&str, &FeedAsset> =
            input.assets.iter().map(|a| (a.id.as_str(), a)).collect();
        let mut items: Vec<FeedItem> = Vec::new();
        let mut push = |it: FeedItem| items.push(it);
        /* ---- 本机指标：阈值 + 基线偏离 ---- */
        if let Some(local) = &input.local {
            let spark_cpu: Vec<f64> = tail(&input.history.iter().map(|p| p.cpu_percent).collect::<Vec<_>>(), 24);
            let spark_mem: Vec<f64> = tail(&input.history.iter().map(|p| p.memory_percent).collect::<Vec<_>>(), 24);
            if local.disk_used_percent >= 80.0 {
                let crit = local.disk_used_percent >= 90.0;
                push(FeedItem {
                    id: format!("disk:{}", local.disk_mount),
                    kind: "disk".into(),
                    level: if crit { "critical" } else { "warning" }.into(),
                    title: format!("磁盘 {} 已用 {:.0}%", local.disk_mount, local.disk_used_percent),
                    body: format!("剩余 {}，建议看磁盘分析找出大头", fmt_bytes(local.disk_available_bytes)),
                    score: if crit { 95.0 } else { 78.0 },
                    created_at_ms: now,
                    icon: "mdi-harddisk".into(),
                    metric_label: "磁盘已用".into(),
                    metric_value: format!("{:.0}%", local.disk_used_percent),
                    spark: vec![local.disk_used_percent],
                    action: act("monitor", "local", "disk", "看磁盘分析"),
                    ..Default::default()
                });
            }
            self.observe_metric("local:disk", local.disk_used_percent, now);
            if local.memory_percent >= 90.0 {
                push(FeedItem {
                    id: "memory:local".into(), kind: "memory".into(), level: "warning".into(),
                    title: format!("本机内存已用 {:.0}%", local.memory_percent),
                    body: "内存接近上限，打开资源监控看哪个进程占得多".into(),
                    score: 72.0, created_at_ms: now, icon: "mdi-memory".into(),
                    metric_label: "内存".into(),
                    metric_value: format!("{:.0}%", local.memory_percent),
                    spark: spark_mem.clone(),
                    action: act("monitor", "local", "processes", "看进程"),
                    ..Default::default()
                });
            } else if let Some((z, mean)) = self.observe_metric("local:memory", local.memory_percent, now) {
                if z > 2.5 {
                    push(anomaly_item("memory:anomaly", "memory", "本机内存比平时高很多",
                        local.memory_percent, mean, z, "%", spark_mem.clone(), now,
                        act("monitor", "local", "overview", "看监控")));
                }
            }
            if let Some((z, mean)) = self.observe_metric("local:cpu", local.cpu_percent, now) {
                if z > 2.5 && local.cpu_percent > 50.0 {
                    push(anomaly_item("cpu:anomaly", "cpu", "本机 CPU 比这个时段平时高",
                        local.cpu_percent, mean, z, "%", spark_cpu, now,
                        act("monitor", "local", "processes", "看进程")));
                }
            }
            // 趋势：历史内存斜率（数据增长类信号）
            if let Some(slope) = trend_slope(&input.history.iter().map(|p| p.memory_percent).collect::<Vec<_>>()) {
                if slope > 0.5 && local.memory_percent > 70.0 {
                    push(FeedItem {
                        id: "trend:memory".into(), kind: "growth".into(), level: "info".into(),
                        title: "本机内存占用在持续上涨".into(),
                        body: format!("近期每帧约 +{:.1}%，留意是否有进程在涨内存", slope),
                        score: 45.0, created_at_ms: now, icon: "mdi-trending-up".into(),
                        metric_label: "内存".into(),
                        metric_value: format!("{:.0}%", local.memory_percent),
                        spark: spark_mem,
                        action: act("monitor", "local", "history", "看历史"),
                        ..Default::default()
                    });
                }
            }
        }
        /* ---- 连接健康 ---- */
        let (mut online, mut offline) = (0usize, 0usize);
        for h in &input.health {
            let Some(asset) = asset_by_id.get(h.asset_id.as_str()) else { continue };
            match h.status.as_str() {
                "online" => online += 1,
                "offline" => {
                    offline += 1;
                    let prod = asset.env.contains("生产") || asset.env.eq_ignore_ascii_case("prod");
                    let since = if h.last_success_at > 0 {
                        format!("，上次成功 {}", ago(now_s - h.last_success_at))
                    } else { String::new() };
                    push(FeedItem {
                        id: format!("offline:{}", asset.id),
                        kind: "offline".into(),
                        level: if prod { "critical" } else { "warning" }.into(),
                        title: format!("「{}」连不上了", asset.name),
                        body: format!("{}{}", if h.error.is_empty() { "健康检查失败".into() } else { h.error.clone() }, since),
                        score: if prod { 98.0 } else { 85.0 },
                        created_at_ms: now,
                        event_at_ms: if h.checked_at > 0 { h.checked_at * 1000 } else { 0 },
                        source_id: asset.id.clone(),
                        asset_id: asset.id.clone(), asset_name: asset.name.clone(),
                        icon: "mdi-lan-disconnect".into(),
                        metric_label: "状态".into(), metric_value: "离线".into(),
                        action: act("conn", &asset.id, "", "打开连接"),
                        ..Default::default()
                    });
                }
                _ => {}
            }
            if let Some(lat) = h.latency_ms {
                let key = format!("latency:{}", asset.id);
                let z = self.observe_metric(&key, lat as f64, now);
                if h.status == "online" && lat >= 500 {
                    push(FeedItem {
                        id: format!("latency:{}", asset.id), kind: "latency".into(),
                        level: "warning".into(),
                        title: format!("「{}」延迟 {}ms", asset.name, lat),
                        body: "连接延迟偏高，查询和终端都会变慢".into(),
                        score: 60.0, created_at_ms: now,
                        event_at_ms: if h.checked_at > 0 { h.checked_at * 1000 } else { 0 },
                        source_id: asset.id.clone(),
                        asset_id: asset.id.clone(), asset_name: asset.name.clone(),
                        icon: "mdi-speedometer-slow".into(),
                        metric_label: "延迟".into(), metric_value: format!("{}ms", lat),
                        spark: vec![lat as f64],
                        action: act("conn", &asset.id, "", "打开连接"),
                        ..Default::default()
                    });
                } else if h.status == "online" {
                    if let Some((zv, mean)) = z {
                        if zv > 3.0 && lat > 100 {
                            let mut it = anomaly_item(&format!("latency-anomaly:{}", asset.id),
                                "latency", &format!("「{}」延迟比平时高很多", asset.name),
                                lat as f64, mean, zv, "ms", vec![mean, lat as f64], now,
                                act("conn", &asset.id, "", "打开连接"));
                            it.asset_id = asset.id.clone();
                            it.asset_name = asset.name.clone();
                            push(it);
                        }
                    }
                }
            }
            // 证书到期（配置里有实据才报）
            if asset.cert_expires_at > 0 {
                let days = (asset.cert_expires_at - now_s) / 86400;
                if days < 30 {
                    push(FeedItem {
                        id: format!("cert:{}", asset.id), kind: "cert".into(),
                        level: if days < 7 { "critical" } else { "warning" }.into(),
                        title: format!("「{}」证书{}天后到期", asset.name, days.max(0)),
                        body: "到期后连接会直接失败，提前续期".into(),
                        score: if days < 7 { 92.0 } else { 70.0 },
                        created_at_ms: now,
                        asset_id: asset.id.clone(), asset_name: asset.name.clone(),
                        icon: "mdi-certificate-outline".into(),
                        metric_label: "剩余".into(), metric_value: format!("{}天", days.max(0)),
                        action: act("conn", &asset.id, "", "打开连接"),
                        ..Default::default()
                    });
                }
            }
        }
        /* ---- 任务：失败/未知/未完成/备份 ---- */
        for t in &input.tasks {
            let age_s = now_s - t.finished_at.max(t.started_at);
            let name = asset_by_id.get(t.asset_id.as_str()).map(|a| a.name.clone()).unwrap_or_default();
            match t.status.as_str() {
                "unknown" => push(FeedItem {
                    id: format!("task-unknown:{}", t.id), kind: "task".into(),
                    level: "critical".into(),
                    title: format!("任务「{}」结果未知", t.title),
                    body: "写入可能已生效也可能没有，先核对再决定是否重试".into(),
                    score: 96.0, created_at_ms: now,
                    event_at_ms: t.finished_at.max(t.started_at) * 1000,
                    source_id: t.id.clone(),
                    asset_id: t.asset_id.clone(), asset_name: name,
                    icon: "mdi-help-circle-outline".into(),
                    metric_label: "状态".into(), metric_value: "待核对".into(),
                    action: act("hub", "tasks", "", "去任务中心"),
                    ..Default::default()
                }),
                "failed" | "partial" if age_s < 7 * 86400 => {
                    let backup = t.kind.contains("backup") || t.title.contains("备份");
                    push(FeedItem {
                        id: format!("task-failed:{}", t.id),
                        kind: if backup { "backup".into() } else { "task".into() },
                        level: "warning".into(),
                        title: if backup { format!("备份「{}」失败了", t.title) }
                               else { format!("任务「{}」失败了", t.title) },
                        body: if t.error.is_empty() { format!("{}前失败", ago(age_s)) }
                              else { t.error.chars().take(80).collect() },
                        score: if backup { 88.0 } else { 76.0 },
                        created_at_ms: now,
                        event_at_ms: t.finished_at.max(t.started_at) * 1000,
                        source_id: t.id.clone(),
                        asset_id: t.asset_id.clone(), asset_name: name,
                        icon: if backup { "mdi-backup-restore".into() } else { "mdi-alert-circle-outline".into() },
                        metric_label: "状态".into(), metric_value: "失败".into(),
                        action: act("hub", "tasks", "", "看任务"),
                        ..Default::default()
                    });
                }
                "running" | "queued" | "paused" => {
                    let run_s = now_s - t.started_at;
                    if t.started_at > 0 && run_s > 2 * 3600 {
                        push(FeedItem {
                            id: format!("task-long:{}", t.id), kind: "task".into(),
                            level: "info".into(),
                            title: format!("任务「{}」还没跑完", t.title),
                            body: format!("已运行 {}", ago(run_s)),
                            score: 50.0, created_at_ms: now,
                            asset_id: t.asset_id.clone(), asset_name: name,
                            icon: "mdi-timer-sand".into(),
                            metric_label: "已运行".into(), metric_value: ago(run_s),
                            action: act("hub", "tasks", "", "看任务"),
                            ..Default::default()
                        });
                    }
                }
                "completed" if age_s < 86400 && (t.kind.contains("backup") || t.kind.contains("sync")) => {
                    push(FeedItem {
                        id: format!("task-done:{}", t.id), kind: "task".into(),
                        level: "info".into(),
                        title: format!("「{}」已完成", t.title),
                        body: format!("{}前完成", ago(age_s)),
                        score: 30.0, created_at_ms: now,
                        asset_id: t.asset_id.clone(), asset_name: name,
                        icon: "mdi-check-circle-outline".into(),
                        metric_label: "状态".into(), metric_value: "完成".into(),
                        action: act("hub", "tasks", "", "看任务"),
                        ..Default::default()
                    });
                }
                _ => {}
            }
        }
        /* ---- 审计失败聚合 + Docker 重启 / Redis 大 key（有实据才报） ---- */
        let mut fail_by_asset: HashMap<String, (usize, String, String, i64)> = HashMap::new();
        for a in &input.audits {
            if now_s - a.created_at > 86400 {
                continue;
            }
            let text = format!("{} {}", a.action, a.detail).to_lowercase();
            if a.entrypoint == "docker" && (text.contains("restart") || text.contains("重启")) {
                push(FeedItem {
                    id: format!("docker-restart:{}:{}", a.asset_id, a.created_at / 3600),
                    kind: "docker".into(), level: "info".into(),
                    title: format!("「{}」有容器重启过", a.asset_name),
                    body: format!("{}前 · {}", ago(now_s - a.created_at), a.action),
                    score: 42.0, created_at_ms: now,
                    asset_id: a.asset_id.clone(), asset_name: a.asset_name.clone(),
                    icon: "mdi-docker".into(),
                    metric_label: "事件".into(), metric_value: "重启".into(),
                    action: act("conn", &a.asset_id, "", "打开连接"),
                    ..Default::default()
                });
            }
            if text.contains("big key") || text.contains("大 key") || text.contains("大key") {
                push(FeedItem {
                    id: format!("redis-bigkey:{}:{}", a.asset_id, a.created_at / 86400),
                    kind: "redis".into(), level: "info".into(),
                    title: format!("「{}」做过大 key 分析", a.asset_name),
                    body: "大 key 会拖慢 Redis 并占内存，定期复查".into(),
                    score: 38.0, created_at_ms: now,
                    asset_id: a.asset_id.clone(), asset_name: a.asset_name.clone(),
                    icon: "mdi-chart-bar".into(),
                    metric_label: "事件".into(), metric_value: "大 key".into(),
                    action: act("conn", &a.asset_id, "", "打开连接"),
                    ..Default::default()
                });
            }
            if a.failed {
                let e = fail_by_asset.entry(a.asset_id.clone())
                    .or_insert((0, a.asset_name.clone(), a.action.clone(), 0));
                e.0 += 1;
                if a.created_at >= e.3 {
                    e.3 = a.created_at;
                    e.2 = a.action.clone();
                }
            }
        }
        for (asset_id, (count, name, last_action, last_at)) in fail_by_asset {
            if count >= 3 {
                push(FeedItem {
                    id: format!("audit-fail:{}", asset_id), kind: "audit".into(),
                    level: "warning".into(),
                    title: format!("「{}」今天失败了 {} 次操作", name, count),
                    body: format!("最近一次：{}", last_action),
                    score: 65.0, created_at_ms: now,
                    event_at_ms: last_at * 1000,
                    asset_id: asset_id.clone(), asset_name: name,
                    icon: "mdi-shield-alert-outline".into(),
                    metric_label: "失败".into(), metric_value: format!("{}次", count),
                    action: act("hub", "audit", "", "看审计"),
                    ..Default::default()
                });
            }
        }
        /* ---- 慢查询：计数 + 时长基线偏离 ---- */
        let recent_q: Vec<&FeedQuery> = input.queries.iter()
            .filter(|q| now_s - q.created_at < 7 * 86400).collect();
        let slow: Vec<&&FeedQuery> = recent_q.iter().filter(|q| q.duration_ms >= 3000).collect();
        if !slow.is_empty() {
            let worst = slow.iter().max_by_key(|q| q.duration_ms).unwrap();
            let spark: Vec<f64> = tail(&recent_q.iter().map(|q| q.duration_ms as f64).collect::<Vec<_>>(), 24);
            push(FeedItem {
                id: "slow-query:week".into(), kind: "slow".into(), level: "warning".into(),
                title: format!("近 7 天有 {} 条慢查询", slow.len()),
                body: format!("最慢一条在「{}」跑了 {:.1} 秒", worst.asset_name, worst.duration_ms as f64 / 1000.0),
                score: 68.0, created_at_ms: now,
                asset_id: worst.asset_id.clone(), asset_name: worst.asset_name.clone(),
                icon: "mdi-turtle".into(),
                metric_label: "最慢".into(),
                metric_value: format!("{:.1}s", worst.duration_ms as f64 / 1000.0),
                spark,
                action: act("conn", &worst.asset_id, "", "打开连接"),
                ..Default::default()
            });
        }
        if !recent_q.is_empty() {
            let avg = recent_q.iter().map(|q| q.duration_ms as f64).sum::<f64>() / recent_q.len() as f64;
            if let Some((z, mean)) = self.observe_metric("query:avg-ms", avg, now) {
                if z > 2.5 && avg > 500.0 {
                    push(anomaly_item("slow:anomaly", "slow", "查询平均耗时比平时高很多",
                        avg, mean, z, "ms",
                        tail(&recent_q.iter().map(|q| q.duration_ms as f64).collect::<Vec<_>>(), 24),
                        now, act("hub", "diag", "", "看诊断")));
                }
            }
            // 查询量增长（数据/使用增长信号）：近 7 天 vs 前 7 天
            let prev = input.queries.iter()
                .filter(|q| (7 * 86400..14 * 86400).contains(&(now_s - q.created_at))).count();
            if prev >= 10 && recent_q.len() as f64 > prev as f64 * 1.8 {
                push(FeedItem {
                    id: "growth:queries".into(), kind: "growth".into(), level: "info".into(),
                    title: "这周查询量涨了很多".into(),
                    body: format!("近 7 天 {} 条，前一周 {} 条", recent_q.len(), prev),
                    score: 35.0, created_at_ms: now, icon: "mdi-trending-up".into(),
                    metric_label: "查询".into(), metric_value: format!("{}条", recent_q.len()),
                    action: act("list", "", "", "看连接"),
                    ..Default::default()
                });
            }
        }
        /* ---- 习惯：常连 / 最近 ---- */
        let mut habit_score: HashMap<String, f64> = HashMap::new();
        for q in &input.queries {
            *habit_score.entry(q.asset_id.clone()).or_default() += 1.0;
        }
        for a in &input.audits {
            *habit_score.entry(a.asset_id.clone()).or_default() += 0.5;
        }
        let mut ranked: Vec<(&FeedAsset, f64)> = input.assets.iter().map(|a| {
            let mut s = habit_score.get(&a.id).copied().unwrap_or(0.0);
            if a.last_connected_at > 0 {
                let days = ((now_s - a.last_connected_at) as f64 / 86400.0).max(0.0);
                s += 20.0 * (-days / 7.0).exp(); // 最近连接衰减
            }
            if a.favorite {
                s += 5.0;
            }
            (a, s)
        }).filter(|(_, s)| *s > 3.0).collect();
        ranked.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal));
        for (i, (a, s)) in ranked.iter().take(3).enumerate() {
            push(FeedItem {
                id: format!("habit:{}", a.id), kind: "habit".into(), level: "habit".into(),
                title: format!("常去「{}」", a.name),
                body: if a.last_connected_at > 0 {
                    format!("上次连接 {}前 · {} 连接", ago(now_s - a.last_connected_at), a.kind)
                } else {
                    format!("{} 连接，你经常在这上面操作", a.kind)
                },
                score: 20.0 - i as f64 * 2.0 + s.min(10.0) * 0.1,
                created_at_ms: now,
                asset_id: a.id.clone(), asset_name: a.name.clone(),
                icon: "mdi-star-outline".into(),
                metric_label: "习惯".into(), metric_value: format!("第{}常去", i + 1),
                action: act("conn", &a.id, "", "打开"),
                ..Default::default()
            });
        }
        super::feed_tune::verify_from_input(self, input, online);
        /* ---- 深层分析：各模块底层信号 + 趋势外推预测 ---- */
        items.extend(super::feed_deep::deep_items(self, input));
        /* ---- 一键处理 + 安静时段（半夜只推要紧，其余暂缓） ---- */
        super::feed_tune::assign_quick(&mut items);
        let (quiet, held_count) = super::feed_tune::apply_quiet(&mut items, input, now);
        /* ---- 反馈降权 + 去重冷却 + 排序 ---- */
        for it in &mut items {
            it.score *= self.feedback_weight(&it.kind);
        }
        let mut items = self.upsert_items(&items, now);
        items.sort_by(|x, y| {
            level_rank(&y.level).cmp(&level_rank(&x.level))
                .then(y.score.partial_cmp(&x.score).unwrap_or(std::cmp::Ordering::Equal))
                .then(y.created_at_ms.cmp(&x.created_at_ms))
        });
        items.truncate(30);
        let count = |lv: &str| items.iter().filter(|i| i.level == lv).count();
        let summary = FeedSummary {
            critical: count("critical"),
            warning: count("warning"),
            info: count("info"),
            habit: count("habit"),
            online,
            offline,
            total_assets: input.assets.len(),
            learned_metrics: self.learned_metrics(),
            headline: if quiet.active && held_count > 0 {
                format!("{}，已暂缓 {} 条不重要动态", quiet.text, held_count)
            } else {
                headline(count("critical"), count("warning"), offline)
            },
            quiet_active: quiet.active,
            quiet_text: quiet.text.clone(),
            held_count,
            accuracy_text: super::feed_learn::overall_accuracy_text(self.conn()),
        };
        FeedResult { items, summary, generated_at_ms: now }
    }
}
fn level_rank(l: &str) -> i32 {
    match l { "critical" => 4, "warning" => 3, "info" => 2, "habit" => 1, _ => 0 }
}
fn headline(critical: usize, warning: usize, offline: usize) -> String {
    if critical > 0 {
        format!("有 {} 件要紧的事，先看最上面", critical)
    } else if warning > 0 {
        format!("有 {} 件值得留意", warning)
    } else if offline > 0 {
        format!("{} 个连接离线，其余正常", offline)
    } else {
        "一切正常，没什么要操心的".into()
    }
}
fn act(kind: &str, target: &str, tab: &str, label: &str) -> FeedAction {
    FeedAction {
        kind: kind.into(), target: target.into(), tab: tab.into(), label: label.into(),
    }
}
fn anomaly_item(
    id: &str, kind: &str, title: &str, value: f64, mean: f64, z: f64, unit: &str,
    spark: Vec<f64>, now: i64, action: FeedAction,
) -> FeedItem {
    FeedItem {
        id: id.into(), kind: kind.into(), level: "warning".into(),
        title: title.into(),
        body: format!("现在 {:.0}{}，这个时段平时约 {:.0}{}（偏离 {:.1} 个标准差）", value, unit, mean, unit, z),
        score: (55.0 + z * 6.0).min(90.0),
        created_at_ms: now,
        icon: "mdi-chart-line-variant".into(),
        metric_label: "现在".into(),
        metric_value: format!("{:.0}{}", value, unit),
        spark, action,
        ..Default::default()
    }
}
fn tail(v: &[f64], n: usize) -> Vec<f64> {
    if v.len() <= n { v.to_vec() } else { v[v.len() - n..].to_vec() }
}
/// 最小二乘斜率（每帧变化量），样本太少返回 None。
fn trend_slope(v: &[f64]) -> Option<f64> {
    if v.len() < 8 {
        return None;
    }
    let n = v.len() as f64;
    let mx = (n - 1.0) / 2.0;
    let my = v.iter().sum::<f64>() / n;
    let (mut num, mut den) = (0.0, 0.0);
    for (i, y) in v.iter().enumerate() {
        num += (i as f64 - mx) * (y - my);
        den += (i as f64 - mx).powi(2);
    }
    if den == 0.0 { None } else { Some(num / den) }
}
fn ago(secs: i64) -> String {
    if secs < 60 {
        "刚刚".into()
    } else if secs < 3600 {
        format!("{} 分钟", secs / 60)
    } else if secs < 86400 {
        format!("{} 小时", secs / 3600)
    } else {
        format!("{} 天", secs / 86400)
    }
}
fn fmt_bytes(b: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if b as f64 >= GB {
        format!("{:.1} GB", b as f64 / GB)
    } else {
        format!("{:.0} MB", b as f64 / 1024.0 / 1024.0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn store() -> FeedStore {
        FeedStore::open(Path::new(":memory:")).unwrap()
    }
    #[test]
    fn baseline_learns_and_detects_anomaly() {
        let s = store();
        let base = 1_700_000_000_000i64;
        // 每 11 分钟观察一次，绕过观察间隔；值稳定在 40 附近
        for i in 0..30 {
            s.observe_metric("cpu", 40.0 + (i % 3) as f64, base + i * 11 * 60 * 1000);
        }
        let z = s.observe_metric("cpu", 95.0, base + 31 * 11 * 60 * 1000);
        assert!(z.is_some() && z.unwrap().0 > 3.0, "异常值应给出大 z: {:?}", z);
        // 样本不足不报
        assert!(s.observe_metric("new", 999.0, base).is_none());
    }
    #[test]
    fn generate_offline_disk_and_dedupe_dismiss() {
        let s = store();
        let now = 1_700_000_000_000i64;
        let input = FeedInput {
            now_ms: now,
            assets: vec![FeedAsset {
                id: "a1".into(), name: "生产库".into(), kind: "MySQL".into(),
                env: "生产".into(), favorite: true,
                last_connected_at: now / 1000 - 3600, cert_expires_at: 0,
            }],
            health: vec![FeedHealth {
                asset_id: "a1".into(), status: "offline".into(), latency_ms: None,
                error: "连接超时".into(), checked_at: now / 1000,
                last_success_at: now / 1000 - 7200,
            }],
            local: Some(FeedLocal {
                cpu_percent: 20.0, memory_percent: 50.0, disk_mount: "/".into(),
                disk_used_percent: 93.0, disk_available_bytes: 5 << 30,
            }),
            ..Default::default()
        };
        let r = s.generate(&input);
        assert!(r.items.iter().any(|i| i.kind == "offline" && i.level == "critical"));
        assert!(r.items.iter().any(|i| i.kind == "disk" && i.level == "critical"));
        assert_eq!(r.summary.offline, 1);
        // 忽略后不再推
        s.feedback("offline:a1", "offline", "dismiss", now).unwrap();
        let r2 = s.generate(&input);
        assert!(!r2.items.iter().any(|i| i.id == "offline:a1"));
        // 反馈降权
        assert!(s.feedback_weight("offline") < 1.0);
    }
    #[test]
    fn generate_readonly_does_not_learn_or_persist() {
        // A05：两轮只读构造后基线/动态/序列表计数不变，
        // 且任务告警带原始事件时间而非刷新时刻（A01）。
        let s = store();
        let now = 1_700_000_000_000i64;
        let input = FeedInput {
            now_ms: now,
            assets: vec![FeedAsset {
                id: "a1".into(), name: "生产库".into(), kind: "MySQL".into(),
                env: "生产".into(), favorite: true,
                last_connected_at: now / 1000 - 3600, cert_expires_at: 0,
            }],
            health: vec![FeedHealth {
                asset_id: "a1".into(), status: "offline".into(), latency_ms: Some(900),
                error: "连接超时".into(), checked_at: now / 1000 - 600,
                last_success_at: now / 1000 - 7200,
            }],
            tasks: vec![FeedTask {
                id: "t1".into(), kind: "backup".into(), title: "夜间备份".into(),
                status: "failed".into(), asset_id: "a1".into(),
                started_at: now / 1000 - 7200, finished_at: now / 1000 - 3600,
                error: "磁盘满".into(),
            }],
            local: Some(FeedLocal {
                cpu_percent: 95.0, memory_percent: 95.0, disk_mount: "/".into(),
                disk_used_percent: 93.0, disk_available_bytes: 5 << 30,
            }),
            ..Default::default()
        };
        let counts = |s: &FeedStore| -> (i64, i64, i64) {
            let q = |sql: &str| {
                s.conn().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(-1)
            };
            (
                q("SELECT COUNT(*) FROM feed_baselines"),
                q("SELECT COUNT(*) FROM feed_items"),
                q("SELECT COUNT(*) FROM feed_series"),
            )
        };
        let before = counts(&s);
        let r1 = s.generate_readonly(&input);
        let r2 = s.generate_readonly(&input);
        assert_eq!(counts(&s), before, "只读构造不得写基线/动态/序列");
        // 重复回放结果一致（不改变输入证据）
        let ids1: Vec<&str> = r1.items.iter().map(|i| i.id.as_str()).collect();
        let ids2: Vec<&str> = r2.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids1, ids2);
        let backup = r1.items.iter().find(|i| i.id == "task-failed:t1").unwrap();
        assert_eq!(backup.event_at_ms, now - 3600_000);
        assert_eq!(backup.source_id, "t1");
        let offline = r1.items.iter().find(|i| i.id == "offline:a1").unwrap();
        assert_eq!(offline.event_at_ms, now - 600_000);
        // 刷新路径仍学习（对照）
        s.generate(&input);
        assert!(counts(&s).0 > before.0 || counts(&s).1 > before.1);
    }
    #[test]
    fn seasonal_bucket_separates_hours() {
        let mut b = Baseline::new();
        // 同一天不同小时喂不同水平，小时基线应分开
        let day = 1_700_006_400_000i64; // 某日 00:00 UTC 附近
        for d in 0..10 {
            b.observe(10.0, day + d * 86400_000); // 凌晨
            b.observe(80.0, day + d * 86400_000 + 12 * 3600_000); // 中午
        }
        let (mean_noon, _, _) = b.expected(day + 12 * 3600_000);
        let (mean_night, _, _) = b.expected(day);
        assert!(mean_noon > mean_night + 20.0, "noon {} night {}", mean_noon, mean_night);
    }
    #[test]
    fn quiet_hours_hold_non_critical() {
        let s = store();
        // 北京时间凌晨 3 点 = UTC 前日 19 点
        let now = 1_700_006_400_000i64 - 5 * 3600_000; // UTC 19:00 -> 北京 03:00
        let input = FeedInput {
            now_ms: now,
            assets: vec![FeedAsset { id: "a1".into(), name: "生产库".into(),
                kind: "MySQL".into(), env: "生产".into(), ..Default::default() }],
            health: vec![FeedHealth { asset_id: "a1".into(), status: "offline".into(),
                error: "超时".into(), ..Default::default() }],
            local: Some(FeedLocal { cpu_percent: 20.0, memory_percent: 50.0,
                disk_mount: "/".into(), disk_used_percent: 85.0,
                disk_available_bytes: 5 << 30 }),
            quiet: FeedQuiet { enabled: true, start_min: 23 * 60, end_min: 7 * 60, learn: false },
            ..Default::default()
        };
        let r = s.generate(&input);
        assert!(r.summary.quiet_active, "{}", r.summary.headline);
        assert!(r.items.iter().all(|i| i.level == "critical"), "安静期只推要紧");
        assert!(r.summary.held_count >= 1, "磁盘 warning 应被暂缓");
        assert!(r.items.iter().any(|i| i.kind == "offline"));
        assert_eq!(r.items[0].quick.kind, "recheck");
    }
}