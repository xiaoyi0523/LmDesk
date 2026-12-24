use super::*;

/// Docker 容器指标（13）：list + 逐容器 stats 聚合，速率靠累计差分，
/// 历史按 source=连接 id 落盘；失败带原因不假在线。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct DockerContainerMetric {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub cpu_percent: Option<f64>,
    pub memory_used_bytes: u64,
    pub memory_limit_bytes: u64,
    pub memory_percent: Option<f64>,
    pub net_rx_bytes_per_sec: Option<f64>,
    pub net_tx_bytes_per_sec: Option<f64>,
    pub blk_read_bytes_per_sec: Option<f64>,
    pub blk_write_bytes_per_sec: Option<f64>,
    pub error: Option<String>,
}
pub(super) fn json_u64(v: &serde_json::Value, path: &[&str]) -> u64 {
    let mut cur = v;
    for key in path {
        match cur.get(key) { Some(next) => cur = next, None => return 0 }
    }
    cur.as_u64().unwrap_or(0)
}
pub(crate) async fn docker_containers_inner(state: &AppState, asset: &Asset)
    -> Result<Vec<DockerContainerMetric>, String> {
    let client = docker_client_cached(state, asset).await?;
    let list = tokio::time::timeout(std::time::Duration::from_secs(10),
        client.list_containers(true)).await
        .map_err(|_| "Docker 容器列表超时（10 秒）".to_string())?
        .map_err(friendly)?;
    let containers = list.as_array().cloned().unwrap_or_default();
    let now = lm_monitor::now_ms();
    let mut out = Vec::new();
    // 并发上限 8（20）：分批采集 stats
    for chunk in containers.chunks(8) {
        let mut join_set = tokio::task::JoinSet::new();
        for c in chunk {
            let client = client.clone();
            let c = c.clone();
            join_set.spawn(async move {
                let id = c.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let name = c.get("Names").and_then(|v| v.as_array())
                    .and_then(|a| a.first()).and_then(|v| v.as_str())
                    .unwrap_or("").trim_start_matches('/').to_string();
                let state_str = c.get("State").and_then(|v| v.as_str())
                    .unwrap_or("").to_string();
                let mut metric = DockerContainerMetric {
                    id: id.clone(), name,
                    image: c.get("Image").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    state: state_str.clone(),
                    status: c.get("Status").and_then(|v| v.as_str())
                        .unwrap_or("").to_string(),
                    cpu_percent: None, memory_used_bytes: 0,
                    memory_limit_bytes: 0, memory_percent: None,
                    net_rx_bytes_per_sec: None, net_tx_bytes_per_sec: None,
                    blk_read_bytes_per_sec: None,
                    blk_write_bytes_per_sec: None, error: None,
                };
                if state_str != "running" {
                    return (metric, None);
                }
                match tokio::time::timeout(std::time::Duration::from_secs(8),
                    client.container_stats(&id)).await {
                    Ok(Ok(stats)) => {
                        let cpu_delta = json_u64(&stats,
                            &["cpu_stats", "cpu_usage", "total_usage"])
                            .saturating_sub(json_u64(&stats,
                                &["precpu_stats", "cpu_usage", "total_usage"]));
                        let sys_delta = json_u64(&stats,
                            &["cpu_stats", "system_cpu_usage"])
                            .saturating_sub(json_u64(&stats,
                                &["precpu_stats", "system_cpu_usage"]));
                        let online = json_u64(&stats, &["cpu_stats", "online_cpus"])
                            .max(1);
                        if sys_delta > 0 {
                            metric.cpu_percent = Some(
                                cpu_delta as f64 / sys_delta as f64
                                    * online as f64 * 100.0);
                        }
                        metric.memory_used_bytes =
                            json_u64(&stats, &["memory_stats", "usage"]);
                        metric.memory_limit_bytes =
                            json_u64(&stats, &["memory_stats", "limit"]);
                        if metric.memory_limit_bytes > 0 {
                            metric.memory_percent = Some(
                                metric.memory_used_bytes as f64
                                    / metric.memory_limit_bytes as f64 * 100.0);
                        }
                        let (mut rx, mut tx) = (0u64, 0u64);
                        if let Some(nets) = stats.get("networks")
                            .and_then(|v| v.as_object()) {
                            for net in nets.values() {
                                rx += net.get("rx_bytes").and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                tx += net.get("tx_bytes").and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                            }
                        }
                        let (mut blk_r, mut blk_w) = (0u64, 0u64);
                        if let Some(entries) = stats.get("blkio_stats")
                            .and_then(|v| v.get("io_service_bytes_recursive"))
                            .and_then(|v| v.as_array()) {
                            for e in entries {
                                let value = e.get("value")
                                    .and_then(|v| v.as_u64()).unwrap_or(0);
                                match e.get("op").and_then(|v| v.as_str())
                                    .unwrap_or("").to_ascii_lowercase().as_str() {
                                    "read" => blk_r += value,
                                    "write" => blk_w += value,
                                    _ => {}
                                }
                            }
                        }
                        (metric, Some((rx, tx, blk_r, blk_w)))
                    }
                    Ok(Err(e)) => {
                        metric.error = Some(friendly(e));
                        (metric, None)
                    }
                    Err(_) => {
                        metric.error = Some("容器 stats 超时（8 秒）".into());
                        (metric, None)
                    }
                }
            });
        }
        while let Some(joined) = join_set.join_next().await {
            if let Ok((mut metric, counters)) = joined {
                if let Some((rx, tx, blk_r, blk_w)) = counters {
                    if let Ok(mut prev) = state.monitor.docker_prev.lock() {
                        if let Some((prx, ptx, pbr, pbw, pts)) =
                            prev.insert(metric.id.clone(), (rx, tx, blk_r, blk_w, now)) {
                            let dt = ((now - pts) as f64 / 1000.0).max(0.001);
                            metric.net_rx_bytes_per_sec =
                                Some(rx.saturating_sub(prx) as f64 / dt);
                            metric.net_tx_bytes_per_sec =
                                Some(tx.saturating_sub(ptx) as f64 / dt);
                            metric.blk_read_bytes_per_sec =
                                Some(blk_r.saturating_sub(pbr) as f64 / dt);
                            metric.blk_write_bytes_per_sec =
                                Some(blk_w.saturating_sub(pbw) as f64 / dt);
                        }
                    }
                }
                out.push(metric);
            }
        }
    }
    out.sort_by(|a, b| b.cpu_percent.unwrap_or(0.0)
        .partial_cmp(&a.cpu_percent.unwrap_or(0.0))
        .unwrap_or(std::cmp::Ordering::Equal));
    // 历史落盘（13）：聚合帧 source=连接 id
    let running: Vec<&DockerContainerMetric> = out.iter()
        .filter(|c| c.state == "running").collect();
    if !running.is_empty() {
        let cpu = running.iter().filter_map(|c| c.cpu_percent).sum::<f64>()
            / running.len() as f64;
        let mem_used: u64 = running.iter().map(|c| c.memory_used_bytes).sum();
        let mem_limit: u64 = running.iter().map(|c| c.memory_limit_bytes).sum();
        let point = lm_monitor::HistoryPoint {
            source: remote_source(asset),
            ts_ms: now,
            cpu_percent: cpu,
            memory_percent: if mem_limit > 0 {
                mem_used as f64 / mem_limit as f64 * 100.0
            } else { 0.0 },
            memory_used_bytes: mem_used,
            disk_read_bytes_per_sec: running.iter()
                .filter_map(|c| c.blk_read_bytes_per_sec).sum(),
            disk_write_bytes_per_sec: running.iter()
                .filter_map(|c| c.blk_write_bytes_per_sec).sum(),
            net_rx_bytes_per_sec: running.iter()
                .filter_map(|c| c.net_rx_bytes_per_sec).sum(),
            net_tx_bytes_per_sec: running.iter()
                .filter_map(|c| c.net_tx_bytes_per_sec).sum(),
            load1: 0.0,
            gpu_percent: None,
            top_processes: running.iter().take(8).map(|c| lm_monitor::TopProcess {
                pid: 0, name: c.name.clone(),
                cpu_percent: c.cpu_percent.unwrap_or(0.0),
                memory_bytes: c.memory_used_bytes,
            }).collect(),
        };
        state.monitor.record_history(&point, 5000);
    }
    Ok(out)
}
