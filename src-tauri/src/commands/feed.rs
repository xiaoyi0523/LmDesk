//! 命令层分组：feed（智能动态首页）。
//! 汇聚现有数据（连接/健康/任务/审计/查询历史/本机采样与历史）
//! 交 lm-monitor 统计学习引擎生成动态；连接库未解锁时降级为仅本机动态。

use crate::*;
use lm_monitor::feed::*;

pub(crate) fn feed_store() -> Result<FeedStore, String> {
    let path = store_path()
        .parent()
        .map(|p| p.join("feed.db"))
        .unwrap_or_else(|| PathBuf::from("feed.db"));
    FeedStore::open(&path)
}

fn cert_expiry(extra: &serde_json::Value) -> i64 {
    // 连接配置里确有到期字段才用（秒或毫秒都认），没有返回 0 不编造
    for key in ["cert_expires_at", "certExpiresAt", "ssl_expires_at", "expires_at"] {
        for scope in [extra, &extra["config"]] {
            if let Some(v) = scope.get(key).and_then(|v| v.as_i64()) {
                return if v > 10_000_000_000 { v / 1000 } else { v };
            }
        }
    }
    0
}

pub(crate) fn gather(state: &AppState) -> FeedInput {
    gather_scoped(state, &[], 0, 0)
}

/// A02 诊断用汇聚：资产/时间范围下推到存储层查询（审计按资产+
/// 时间逐个查、任务按资产+事件时间窗查），不全局截取后过滤；
/// asset_ids 为空=全局（首页）。from/to 为毫秒，0=不限。
pub(crate) fn gather_scoped(
    state: &AppState,
    asset_ids: &[String],
    from_ms: i64,
    to_ms: i64,
) -> FeedInput {
    let now_ms = lm_monitor::now_ms();
    let mut input = FeedInput { now_ms, ..Default::default() };

    // 连接库数据（未解锁时静默降级，首页仍有本机动态）
    let _ = with_store_state(state, |store| {
        if let Ok(assets) = store.list(None) {
            input.assets = assets
                .iter()
                .filter(|a| a.deleted_at.is_none())
                .filter(|a| asset_ids.is_empty() || asset_ids.contains(&a.id))
                .map(|a| FeedAsset {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    kind: format!("{:?}", a.kind),
                    env: a.extra["config"]["env"].as_str().unwrap_or("").to_string(),
                    favorite: a.favorite,
                    last_connected_at: a.last_connected_at.unwrap_or(0),
                    cert_expires_at: cert_expiry(&a.extra),
                })
                .collect();
        }
        if let Ok(health) = store.health_list() {
            input.health = health
                .iter()
                .filter(|h| asset_ids.is_empty() || asset_ids.contains(&h.asset_id))
                .map(|h| FeedHealth {
                    asset_id: h.asset_id.clone(),
                    status: h.status.clone(),
                    latency_ms: h.latency_ms,
                    error: h.error.clone().unwrap_or_default(),
                    checked_at: h.checked_at,
                    last_success_at: h.last_success_at.unwrap_or(0),
                })
                .collect();
        }
        let task_rows = if asset_ids.is_empty() && from_ms <= 0 {
            store.task_list(None, None, 200)
        } else {
            store
                .task_query_window(
                    asset_ids,
                    &["failed", "partial", "unknown", "running", "queued", "paused", "completed"],
                    from_ms.div_euclid(1000),
                    if to_ms > 0 { to_ms.div_euclid(1000) } else { 0 },
                    500,
                )
                .map(|(rows, _, unknown, _)| {
                    let mut rows = rows;
                    rows.extend(unknown);
                    rows
                })
        };
        if let Ok(tasks) = task_rows {
            input.tasks = tasks
                .iter()
                .map(|t| FeedTask {
                    id: t.id.clone(),
                    kind: t.kind.clone(),
                    title: t.title.clone(),
                    status: t.status.as_str().to_string(),
                    asset_id: t.asset_id.clone(),
                    started_at: t.started_at,
                    finished_at: t.finished_at,
                    error: t.error.clone(),
                })
                .collect();
        }
        let scopes: Vec<String> = if asset_ids.is_empty() {
            vec![String::new()]
        } else {
            asset_ids.to_vec()
        };
        let mut audit_rows = Vec::new();
        for asset_id in &scopes {
            let filter = lm_core::AuditFilter {
                from: if from_ms > 0 { Some(from_ms.div_euclid(1000)) } else { None },
                to: if to_ms > 0 { Some(to_ms.div_euclid(1000)) } else { None },
                asset_id: asset_id.clone(),
                limit: if asset_ids.is_empty() { 2000 } else { 500 },
                ..Default::default()
            };
            if let Ok(rows) = store.audit_list(&filter) {
                audit_rows.extend(rows);
            }
        }
        audit_rows.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        audit_rows.truncate(2000);
        {
            let audits = audit_rows;
            input.audits = audits
                .iter()
                .map(|a| FeedAudit {
                    created_at: a.created_at,
                    asset_id: a.asset_id.clone(),
                    asset_name: a.asset_name.clone(),
                    entrypoint: a.entrypoint.clone(),
                    action: a.action.clone(),
                    failed: matches!(a.result, lm_core::AuditResult::Failed),
                    detail: a.detail.clone(),
                })
                .collect();
        }
        if let Ok(queries) = store.history_list(None, None, false, 3000) {
            input.queries = queries
                .iter()
                .filter(|q| asset_ids.is_empty() || asset_ids.contains(&q.asset_id))
                .map(|q| {
                    // 只传指纹哈希+动词+表名，原始 SQL 不进学习引擎
                    let fp = lm_monitor::feed_learn::sql_fingerprint(&q.sql);
                    FeedQuery {
                        asset_id: q.asset_id.clone(),
                        asset_name: q.asset_name.clone(),
                        duration_ms: q.duration_ms,
                        success: q.success,
                        created_at: q.created_at,
                        fingerprint: fp.hash,
                        verb: fp.verb,
                        tables: fp.tables,
                    }
                })
                .collect();
        }
        Ok::<(), String>(())
    });

    // 本机采样 + 历史曲线（基线学习与 sparkline 数据源）
    if let Ok(sample) = state.monitor.sample_local(lm_monitor::SampleOptions {
        include_processes: false,
        process_limit: 0,
        sort: lm_monitor::ProcessSort::Cpu,
    }) {
        let disk = sample
            .disks
            .iter()
            .filter(|d| !d.is_removable && d.total_bytes > 0)
            .max_by(|a, b| a.used_percent.partial_cmp(&b.used_percent).unwrap_or(std::cmp::Ordering::Equal));
        input.local = Some(FeedLocal {
            cpu_percent: sample.cpu_usage_percent,
            memory_percent: sample.memory.used_percent,
            disk_mount: disk.map(|d| d.mount_point.clone()).unwrap_or_default(),
            disk_used_percent: disk.map(|d| d.used_percent).unwrap_or(0.0),
            disk_available_bytes: disk.map(|d| d.available_bytes).unwrap_or(0),
        });
    }
    let _ = state.monitor.with_history(|store| {
        if let Ok(points) = store.query("local", now_ms - 24 * 3600 * 1000, now_ms, 200) {
            input.history = points
                .iter()
                .map(|p| FeedHistPoint {
                    ts_ms: p.ts_ms,
                    cpu_percent: p.cpu_percent,
                    memory_percent: p.memory_percent,
                    load1: p.load1,
                    disk_write_bps: p.disk_write_bytes_per_sec,
                    net_rx_bps: p.net_rx_bytes_per_sec,
                    net_tx_bps: p.net_tx_bytes_per_sec,
                })
                .collect();
        }
        Ok::<(), String>(())
    });
    input
}

#[tauri::command]
pub(crate) async fn feed_generate(
    state: State<'_, AppState>, quiet: Option<FeedQuiet>,
) -> Result<FeedResult, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let mut input = gather(&state);
        if let Some(q) = quiet {
            input.quiet = q;
        }
        Ok(feed_store()?.generate(&input))
    })
    .await
    .map_err(friendly)?
}

#[tauri::command]
pub(crate) fn feed_feedback(id: String, kind: String, action: String) -> Result<(), String> {
    feed_store()?.feedback(&id, &kind, &action, lm_monitor::now_ms())
}

