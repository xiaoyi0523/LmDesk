//! 智能动态深层分析：深入各模块底层信号，提前判断 + 趋势外推预测。
//!
//! 数据只用现有可得信号（查询历史指纹/审计/任务/健康/本机历史/序列落库），
//! 不主动连各连接采集、不编造；卡片写清依据、预测与置信度。

use std::collections::HashMap;

use super::feed::*;
use super::feed_learn::*;

const DAY_MS: i64 = 86400_000;

fn item(
    id: String, kind: &str, level: &str, title: String, body: String,
    evidence: String, prediction: String, confidence: f64, score: f64,
    now: i64, icon: &str, metric_label: &str, metric_value: String,
    spark: Vec<f64>, action: FeedAction,
) -> FeedItem {
    FeedItem {
        id, kind: kind.into(), level: level.into(), title, body,
        evidence, prediction, confidence,
        score, created_at_ms: now, icon: icon.into(),
        metric_label: metric_label.into(), metric_value, spark, action,
        ..Default::default()
    }
}

fn act(kind: &str, target: &str, tab: &str, label: &str) -> FeedAction {
    FeedAction { kind: kind.into(), target: target.into(), tab: tab.into(), label: label.into() }
}

/// 深层分析入口：由 FeedStore::generate 调用，items 追加后统一排序冷却。
pub fn deep_items(store: &FeedStore, input: &FeedInput) -> Vec<FeedItem> {
    let now = input.now_ms;
    let now_s = now / 1000;
    let mut out = Vec::new();
    let conn = store.conn();

    /* ===== 序列记录：越用越长，预测的数据基础 ===== */
    // A05：只读构造不写序列/预测（诊断复盘不改变学习状态）
    let learn = store.is_learning();
    let online = input.health.iter().filter(|h| h.status == "online").count();
    if learn {
    if let Some(l) = &input.local {
        record(conn, "local:disk_pct", l.disk_used_percent, now);
        record(conn, "local:memory_pct", l.memory_percent, now);
        record(conn, "local:cpu_pct", l.cpu_percent, now);
    }
    if !input.health.is_empty() {
        record(conn, "conn:online_count", online as f64, now);
    }
    for h in &input.health {
        if let Some(lat) = h.latency_ms {
            record(conn, &format!("latency:{}", h.asset_id), lat as f64, now);
        }
    }
    }

    /* ===== 预测：磁盘多久满 ===== */
    if let Some(l) = &input.local {
        let pts = series(conn, "local:disk_pct", now - 90 * DAY_MS);
        // 序列不够时用本机历史无磁盘字段，不硬凑；序列攒够自然出预测
        if let Some(mut f) = forecast(&pts, 100.0) {
            tune_forecast(conn, "local:disk_pct", &mut f);
            if f.slope_per_day > 0.02 {
                if let Some(days) = f.days_to {
                    if days < 180.0 && l.disk_used_percent < 100.0 {
                        let level = if days < 14.0 { "critical" } else if days < 45.0 { "warning" } else { "info" };
                        if learn { record_prediction(conn, &format!("predict:disk-full:{}", l.disk_mount),
                            "local:disk_pct", l.disk_used_percent, f.slope_per_day, 100.0,
                            days, f.confidence, now); }
                        let mut it = item(
                            format!("predict:disk-full:{}", l.disk_mount), "predict", level,
                            format!("磁盘 {} 预计{}写满", l.disk_mount, eta_text(days, now)),
                            format!("现在已用 {:.0}%，按最近涨势外推", l.disk_used_percent),
                            format!("依据：{} 个采样点跨 {:.0} 天，每天约 +{:.2}%，拟合 R²={:.2}",
                                f.samples, f.span_days, f.slope_per_day, f.r2),
                            format!("预测：{}达到 100%（{}）", eta_text(days, now), confidence_text(f.confidence)),
                            f.confidence,
                            if days < 14.0 { 94.0 } else if days < 45.0 { 80.0 } else { 48.0 },
                            now, "mdi-harddisk-plus", "预计写满",
                            format!("{:.0}天后", days),
                            pts.iter().map(|p| p.1).collect(),
                            act("monitor", "local", "disk", "看磁盘分析"),
                        );
                        it.accuracy = accuracy_text(conn, "local:disk_pct");
                        out.push(it);
                    }
                }
            }
        }
        /* ===== 预测：内存何时到顶（历史曲线回归） ===== */
        let mem_pts: Vec<(i64, f64)> = input.history.iter()
            .map(|p| (p.ts_ms, p.memory_percent)).collect();
        if let Some(mut f) = forecast(&mem_pts, 95.0) {
            tune_forecast(conn, "local:memory_pct", &mut f);
            if f.slope_per_day > 1.0 {
                if let Some(days) = f.days_to {
                    if days < 30.0 && l.memory_percent < 95.0 {
                        if learn { record_prediction(conn, "predict:memory-top", "local:memory_pct",
                            l.memory_percent, f.slope_per_day, 95.0, days, f.confidence, now); }
                        let mut it = item(
                            "predict:memory-top".into(), "predict",
                            if days < 3.0 { "warning" } else { "info" },
                            format!("内存预计{}到顶", eta_text(days, now)),
                            format!("现在 {:.0}%，持续上涨中", l.memory_percent),
                            format!("依据：近 24 小时 {} 帧，每天约 +{:.1}%，R²={:.2}",
                                f.samples, f.slope_per_day, f.r2),
                            format!("预测：{}达到 95%（{}）", eta_text(days, now), confidence_text(f.confidence)),
                            f.confidence, if days < 3.0 { 74.0 } else { 52.0 },
                            now, "mdi-memory", "预计到顶", format!("{:.0}天后", days),
                            mem_pts.iter().map(|p| p.1).collect(),
                            act("monitor", "local", "processes", "看进程"),
                        );
                        it.accuracy = accuracy_text(conn, "local:memory_pct");
                        out.push(it);
                    }
                }
            }
        }
    }

    /* ===== 多指标相关性：解释异常联动 ===== */
    if input.history.len() >= 12 {
        let cpu: Vec<f64> = input.history.iter().map(|p| p.cpu_percent).collect();
        let load: Vec<f64> = input.history.iter().map(|p| p.load1).collect();
        let mem: Vec<f64> = input.history.iter().map(|p| p.memory_percent).collect();
        let dw: Vec<f64> = input.history.iter().map(|p| p.disk_write_bps).collect();
        let net: Vec<f64> = input.history.iter().map(|p| p.net_rx_bps + p.net_tx_bps).collect();
        for (a, b, an, bn) in [
            (&cpu, &load, "CPU", "系统负载"),
            (&mem, &dw, "内存", "磁盘写入"),
            (&cpu, &net, "CPU", "网络流量"),
        ] {
            if let Some(r) = pearson(a, b) {
                if r > 0.85 {
                    out.push(item(
                        format!("corr:{}-{}", an, bn), "insight", "info",
                        format!("{}和{}强相关", an, bn),
                        format!("一个涨另一个跟着涨，排查时一起看"),
                        format!("依据：近 24 小时 {} 帧，相关系数 r={:.2}", cpu.len(), r),
                        "预测：下次{}异常时{}大概率同步异常".replace("{}", an).replacen("{}", bn, 1),
                        (r * 0.9).clamp(0.0, 0.95), 40.0,
                        now, "mdi-chart-scatter-plot", "相关系数", format!("{:.2}", r),
                        cpu.clone(), act("monitor", "local", "history", "看历史"),
                    ));
                    break; // 一轮只推最强一条，避免刷屏
                }
            }
        }
    }

    /* ===== 数据库：慢查询指纹 / 查询模式 / 表访问增长 ===== */
    // 指纹聚合：同一类 SQL 反复慢、耗时变差
    let mut by_fp: HashMap<String, Vec<&FeedQuery>> = HashMap::new();
    for q in &input.queries {
        if !q.fingerprint.is_empty() {
            by_fp.entry(q.fingerprint.clone()).or_default().push(q);
        }
    }
    for (fp, qs) in &by_fp {
        let slow: Vec<&&FeedQuery> = qs.iter().filter(|q| q.duration_ms >= 3000).collect();
        if slow.len() >= 3 {
            let avg = qs.iter().map(|q| q.duration_ms as f64).sum::<f64>() / qs.len() as f64;
            let recent: Vec<&&FeedQuery> = qs.iter().filter(|q| now_s - q.created_at < 7 * 86400).collect();
            let prior: Vec<&&FeedQuery> = qs.iter()
                .filter(|q| (7 * 86400..14 * 86400).contains(&(now_s - q.created_at))).collect();
            let (mut pred, mut conf) = (String::new(), 0.6);
            if recent.len() >= 3 && prior.len() >= 3 {
                let ra = recent.iter().map(|q| q.duration_ms as f64).sum::<f64>() / recent.len() as f64;
                let pa = prior.iter().map(|q| q.duration_ms as f64).sum::<f64>() / prior.len() as f64;
                if pa > 0.0 && ra > pa * 1.3 {
                    // 耗时翻倍预测：按周增速外推
                    let weekly = ra / pa;
                    let weeks = (2.0f64).ln() / weekly.ln();
                    pred = format!("预测：按这增速，约 {:.0} 天后平均耗时翻倍（{}）",
                        weeks * 7.0, confidence_text(0.65));
                    conf = 0.65;
                }
            }
            let q0 = qs[0];
            let tables = if q0.tables.is_empty() { "相关表".into() } else { q0.tables.join("、") };
            out.push(item(
                format!("slow-fp:{}", fp), "slow", "warning",
                format!("同一类查询在「{}」反复慢", q0.asset_name),
                format!("{} {} 次里 {} 次超过 3 秒，平均 {:.1} 秒",
                    q0.verb.to_uppercase(), qs.len(), slow.len(), avg / 1000.0),
                format!("依据：SQL 指纹 {}… 涉及表 {}（不存原文）", &fp[..8.min(fp.len())], tables),
                pred, conf, 72.0, now, "mdi-turtle", "平均耗时",
                format!("{:.1}s", avg / 1000.0),
                qs.iter().map(|q| q.duration_ms as f64).collect(),
                act("conn", &q0.asset_id, "", "打开连接"),
            ));
        }
    }
    // 表访问增长 → 表何时翻倍（访问量代理，写清口径）
    let mut table_recent: HashMap<String, (usize, usize, String, String)> = HashMap::new();
    for q in &input.queries {
        for t in &q.tables {
            let e = table_recent.entry(t.clone())
                .or_insert((0, 0, q.asset_id.clone(), q.asset_name.clone()));
            let age = now_s - q.created_at;
            if age < 7 * 86400 {
                e.0 += 1;
            } else if age < 14 * 86400 {
                e.1 += 1;
            }
        }
    }
    for (table, (recent, prior, asset_id, asset_name)) in &table_recent {
        if *prior >= 10 && *recent as f64 > *prior as f64 * 1.8 {
            let weekly = *recent as f64 / *prior as f64;
            let weeks = (2.0f64).ln() / weekly.ln();
            out.push(item(
                format!("table-growth:{}", table), "growth", "info",
                format!("表 {} 访问量在翻倍涨", table),
                format!("「{}」近 7 天查了 {} 次，前一周 {} 次", asset_name, recent, prior),
                format!("依据：查询历史表名统计，周增速 ×{:.1}", weekly),
                format!("预测：按这增速约 {:.0} 天后访问量再翻倍，表数据大概率同步变大（{}）",
                    weeks * 7.0, confidence_text(0.6)),
                0.6, 46.0, now, "mdi-table-arrow-up", "周增速",
                format!("×{:.1}", weekly), vec![*prior as f64, *recent as f64],
                act("conn", asset_id, "", "打开连接"),
            ));
        }
    }
    // 查询失败率上升（连接何时打满的先兆之一）
    for asset in &input.assets {
        let qs: Vec<&FeedQuery> = input.queries.iter()
            .filter(|q| q.asset_id == asset.id && now_s - q.created_at < 7 * 86400).collect();
        if qs.len() >= 20 {
            let fail = qs.iter().filter(|q| !q.success).count();
            let rate = fail as f64 / qs.len() as f64;
            if rate > 0.15 {
                out.push(item(
                    format!("query-fail:{}", asset.id), "db", "warning",
                    format!("「{}」查询失败率 {:.0}%", asset.name, rate * 100.0),
                    format!("近 7 天 {} 条查询失败 {} 条", qs.len(), fail),
                    "依据：查询历史成功标记统计".into(),
                    "预测：失败率继续升通常是连接数/超时先兆，建议查连接池".into(),
                    0.7, 70.0, now, "mdi-database-alert-outline", "失败率",
                    format!("{:.0}%", rate * 100.0), vec![],
                    act("conn", &asset.id, "", "打开连接"),
                ));
            }
        }
    }

    /* ===== 连接打满预测：在线连接数趋势 vs 总数 ===== */
    if input.assets.len() >= 5 {
        let pts = series(conn, "conn:online_count", now - 90 * DAY_MS);
        if let Some(mut f) = forecast(&pts, input.assets.len() as f64) {
            tune_forecast(conn, "conn:online_count", &mut f);
            if f.slope_per_day > 0.05 {
                if let Some(days) = f.days_to {
                    if days < 90.0 {
                        if learn { record_prediction(conn, "predict:conn-full", "conn:online_count",
                            online as f64, f.slope_per_day, input.assets.len() as f64,
                            days, f.confidence, now); }
                        let mut it = item(
                            "predict:conn-full".into(), "predict", "info",
                            format!("在线连接预计{}打满", eta_text(days, now)),
                            format!("现在 {}/{} 个在线，持续增加", online, input.assets.len()),
                            format!("依据：{} 个采样点跨 {:.0} 天，每天约 +{:.2} 个，R²={:.2}",
                                f.samples, f.span_days, f.slope_per_day, f.r2),
                            format!("预测：{}全部在线（{}）", eta_text(days, now), confidence_text(f.confidence)),
                            f.confidence, 44.0, now, "mdi-lan-connect", "预计打满",
                            format!("{:.0}天后", days),
                            pts.iter().map(|p| p.1).collect(),
                            act("list", "", "", "看连接"),
                        );
                        it.accuracy = accuracy_text(conn, "conn:online_count");
                        out.push(it);
                    }
                }
            }
        }
    }
    // 延迟趋势预测：某连接延迟外推到 1 秒
    for asset in &input.assets {
        let pts = series(conn, &format!("latency:{}", asset.id), now - 90 * DAY_MS);
        if let Some(mut f) = forecast(&pts, 1000.0) {
            tune_forecast(conn, &format!("latency:{}", asset.id), &mut f);
            if f.slope_per_day > 1.0 && f.current < 1000.0 {
                if let Some(days) = f.days_to {
                    if days < 60.0 {
                        if learn { record_prediction(conn, &format!("predict:latency:{}", asset.id),
                            &format!("latency:{}", asset.id), f.current, f.slope_per_day,
                            1000.0, days, f.confidence, now); }
                        let mut it = item(
                            format!("predict:latency:{}", asset.id), "predict", "warning",
                            format!("「{}」延迟预计{}破 1 秒", asset.name, eta_text(days, now)),
                            format!("现在约 {:.0}ms，持续变慢", f.current),
                            format!("依据：{} 个采样点跨 {:.0} 天，每天约 +{:.0}ms，R²={:.2}",
                                f.samples, f.span_days, f.slope_per_day, f.r2),
                            format!("预测：{}延迟达到 1000ms（{}）", eta_text(days, now), confidence_text(f.confidence)),
                            f.confidence, 66.0, now, "mdi-speedometer-slow", "预计破1秒",
                            format!("{:.0}天后", days),
                            pts.iter().map(|p| p.1).collect(),
                            act("conn", &asset.id, "", "打开连接"),
                        );
                        it.asset_id = asset.id.clone();
                        it.asset_name = asset.name.clone();
                        it.accuracy = accuracy_text(conn, &format!("latency:{}", asset.id));
                        out.push(it);
                    }
                }
            }
        }
    }

    /* ===== 审计模式：SSH / Redis / Docker / 文件 各模块频率与失败 ===== */
    let modules: [(&str, &str, &str); 5] = [
        ("terminal", "SSH 终端", "mdi-console"),
        ("redis", "Redis", "mdi-chart-bar"),
        ("docker", "Docker", "mdi-docker"),
        ("file", "文件操作", "mdi-folder-outline"),
        ("sql", "SQL 操作", "mdi-database-outline"),
    ];
    for (entry, label, icon) in modules {
        let recent: Vec<&FeedAudit> = input.audits.iter()
            .filter(|a| a.entrypoint == entry && now_s - a.created_at < 86400).collect();
        let prior: Vec<&FeedAudit> = input.audits.iter()
            .filter(|a| a.entrypoint == entry && (86400..7 * 86400).contains(&(now_s - a.created_at))).collect();
        let prior_daily = prior.len() as f64 / 6.0;
        if prior_daily >= 2.0 && recent.len() as f64 > prior_daily * 2.5 && recent.len() >= 8 {
            out.push(item(
                format!("module-surge:{}", entry), "insight", "info",
                format!("{}今天操作量异常多", label),
                format!("今天 {} 次，平时每天约 {:.0} 次", recent.len(), prior_daily),
                "依据：审计记录按入口统计（只计次数，不记内容）".into(),
                String::new(), 0.65, 42.0, now, icon, "今天",
                format!("{}次", recent.len()),
                vec![prior_daily, recent.len() as f64],
                act("hub", "audit", "", "看审计"),
            ));
        }
        let fails = recent.iter().filter(|a| a.failed).count();
        if recent.len() >= 5 && fails as f64 / recent.len() as f64 > 0.3 {
            out.push(item(
                format!("module-fail:{}", entry), "insight", "warning",
                format!("{}今天失败率偏高", label),
                format!("{} 次操作失败 {} 次", recent.len(), fails),
                "依据：审计结果统计".into(),
                "预测：失败率不降通常会演变成连接不可用".into(),
                0.65, 62.0, now, icon, "失败率",
                format!("{:.0}%", fails as f64 / recent.len() as f64 * 100.0),
                vec![], act("hub", "audit", "", "看审计"),
            ));
        }
    }
    // Docker 重启频率趋势
    let restarts = |from: i64, to: i64| input.audits.iter().filter(|a| {
        a.entrypoint == "docker"
            && format!("{} {}", a.action, a.detail).to_lowercase().contains("restart")
            && (from..to).contains(&(now_s - a.created_at))
    }).count();
    let (r_recent, r_prior) = (restarts(0, 7 * 86400), restarts(7 * 86400, 14 * 86400));
    if r_recent >= 3 && r_recent > r_prior * 2 {
        out.push(item(
            "docker-restart-trend".into(), "docker", "warning",
            "容器重启越来越频繁".into(),
            format!("近 7 天重启 {} 次，前一周 {} 次", r_recent, r_prior),
            "依据：审计 Docker 重启动作统计".into(),
            "预测：重启频率继续翻倍多半是内存不足或健康检查在杀容器".into(),
            0.6, 64.0, now, "mdi-docker", "重启",
            format!("{}次/周", r_recent), vec![r_prior as f64, r_recent as f64],
            act("hub", "audit", "", "看审计"),
        ));
    }

    /* ===== 任务/备份/传输：成功率与时长偏离、时长外推 ===== */
    let mut by_kind: HashMap<String, Vec<&FeedTask>> = HashMap::new();
    for t in &input.tasks {
        by_kind.entry(t.kind.clone()).or_default().push(t);
    }
    for (kind, tasks) in &by_kind {
        let done: Vec<&&FeedTask> = tasks.iter()
            .filter(|t| matches!(t.status.as_str(), "completed" | "failed" | "partial"))
            .collect();
        if done.len() >= 6 {
            let ok = done.iter().filter(|t| t.status == "completed").count();
            let rate = ok as f64 / done.len() as f64;
            if rate < 0.7 {
                let label = kind_label(kind);
                out.push(item(
                    format!("task-rate:{}", kind), "task", "warning",
                    format!("{}成功率只有 {:.0}%", label, rate * 100.0),
                    format!("最近 {} 次成功 {} 次", done.len(), ok),
                    "依据：任务中心完成状态统计".into(),
                    "预测：成功率不回升，下一次大概率还会失败".into(),
                    0.7, 68.0, now, "mdi-clipboard-alert-outline", "成功率",
                    format!("{:.0}%", rate * 100.0), vec![],
                    act("hub", "tasks", "", "看任务"),
                ));
            }
        }
        // 时长趋势外推（备份/传输越跑越久 → 预测翻倍时间）
        let mut dur_pts: Vec<(i64, f64)> = tasks.iter()
            .filter(|t| t.finished_at > t.started_at && t.started_at > 0)
            .map(|t| (t.finished_at * 1000, (t.finished_at - t.started_at) as f64))
            .collect();
        dur_pts.sort_by_key(|p| p.0);
        if dur_pts.len() >= 5 {
            let first = dur_pts[0].1;
            // 任务时长预测回头验证（实际=最近一次时长）
            {
                let mut actuals = std::collections::HashMap::new();
                if let Some(last) = dur_pts.last() {
                    actuals.insert(format!("task-duration:{}", kind), last.1);
                }
                if learn { verify_due(conn, &actuals, now); }
            }
            if let Some(mut f) = forecast(&dur_pts, first * 2.0) {
                tune_forecast(conn, &format!("task-duration:{}", kind), &mut f);
                if f.slope_per_day > 0.0 && f.current > first * 1.3 {
                    if let Some(days) = f.days_to {
                        if days < 120.0 {
                            let label = kind_label(kind);
                            if learn { record_prediction(conn, &format!("predict:task-duration:{}", kind),
                                &format!("task-duration:{}", kind), f.current,
                                f.slope_per_day, first * 2.0, days, f.confidence, now); }
                            let mut it = item(
                                format!("predict:task-duration:{}", kind), "predict", "info",
                                format!("{}时长预计{}翻倍", label, eta_text(days, now)),
                                format!("现在约 {:.0} 秒，最早约 {:.0} 秒", f.current, first),
                                format!("依据：{} 次任务时长回归，每天约 +{:.0} 秒，R²={:.2}",
                                    f.samples, f.slope_per_day, f.r2),
                                format!("预测：{}单次时长翻倍（{}）", eta_text(days, now), confidence_text(f.confidence)),
                                f.confidence, 50.0, now, "mdi-timer-outline", "预计翻倍",
                                format!("{:.0}天后", days),
                                dur_pts.iter().map(|p| p.1).collect(),
                                act("hub", "tasks", "", "看任务"),
                            );
                            it.accuracy = accuracy_text(conn, &format!("task-duration:{}", kind));
                            out.push(it);
                        }
                    }
                }
            }
        }
    }

    out
}

fn kind_label(kind: &str) -> String {
    match kind {
        "backup" => "备份".into(),
        "transfer" => "文件传输".into(),
        "sync" => "数据同步".into(),
        "docker_build" => "Docker 构建".into(),
        "query" => "查询任务".into(),
        "script" => "脚本任务".into(),
        _ => format!("{}任务", kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn deep_predicts_disk_and_slow_fingerprint() {
        let store = FeedStore::open(Path::new(":memory:")).unwrap();
        let now = 1_700_000_000_000i64;
        // 种 15 天磁盘序列 70→84%
        for d in 0..15 {
            record(store.conn(), "local:disk_pct", 70.0 + d as f64, now - (14 - d) * DAY_MS);
        }
        let fp = sql_fingerprint("SELECT * FROM orders WHERE id=1");
        let queries: Vec<FeedQuery> = (0..6).map(|i| FeedQuery {
            asset_id: "a1".into(), asset_name: "订单库".into(),
            duration_ms: 4000 + i * 100, success: true,
            created_at: now / 1000 - i * 3600,
            fingerprint: fp.hash.clone(), verb: fp.verb.clone(), tables: fp.tables.clone(),
        }).collect();
        let input = FeedInput {
            now_ms: now,
            assets: vec![FeedAsset { id: "a1".into(), name: "订单库".into(), kind: "MySQL".into(), ..Default::default() }],
            queries,
            local: Some(FeedLocal {
                cpu_percent: 20.0, memory_percent: 50.0, disk_mount: "/".into(),
                disk_used_percent: 84.0, disk_available_bytes: 10 << 30,
            }),
            ..Default::default()
        };
        let r = store.generate(&input);
        let disk = r.items.iter().find(|i| i.id.starts_with("predict:disk-full"))
            .expect("应有磁盘写满预测");
        assert!(disk.prediction.contains("置信度"), "{}", disk.prediction);
        assert!(disk.confidence > 0.5);
        assert!(disk.evidence.contains("采样点"));
        assert!(r.items.iter().any(|i| i.id.starts_with("slow-fp:")), "应有慢查询指纹卡");
    }
}
