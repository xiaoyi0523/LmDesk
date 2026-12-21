//! 总览聚合与托盘读数格式化（纯函数）。

use crate::model::*;

/// 由各机器条目算总览汇总（只统计在线且有读数的）。
pub fn summarize(entries: &[OverviewEntry]) -> OverviewSummary {
    let online: Vec<&OverviewEntry> = entries.iter().filter(|e| e.online).collect();
    let avg = |pick: fn(&OverviewEntry) -> Option<f64>| -> Option<f64> {
        let vals: Vec<f64> = online.iter().filter_map(|e| pick(e)).collect();
        if vals.is_empty() {
            None
        } else {
            Some(vals.iter().sum::<f64>() / vals.len() as f64)
        }
    };
    let max_by = |pick: fn(&OverviewEntry) -> Option<f64>| {
        online
            .iter()
            .filter_map(|e| pick(e).map(|v| (e.source_id.clone(), v)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    };
    let (max_cpu_id, max_cpu) = match max_by(|e| e.cpu_percent) {
        Some((id, v)) => (Some(id), Some(v)),
        None => (None, None),
    };
    let (max_mem_id, max_mem) = match max_by(|e| e.memory_percent) {
        Some((id, v)) => (Some(id), Some(v)),
        None => (None, None),
    };
    OverviewSummary {
        total: entries.len(),
        online: online.len(),
        offline: entries.len() - online.len(),
        avg_cpu_percent: avg(|e| e.cpu_percent),
        avg_memory_percent: avg(|e| e.memory_percent),
        max_cpu_source_id: max_cpu_id,
        max_cpu_percent: max_cpu,
        max_memory_source_id: max_mem_id,
        max_memory_percent: max_mem,
        total_net_rx_bytes_per_sec: online
            .iter()
            .filter_map(|e| e.net_rx_bytes_per_sec)
            .sum(),
        total_net_tx_bytes_per_sec: online
            .iter()
            .filter_map(|e| e.net_tx_bytes_per_sec)
            .sum(),
    }
}

pub fn overview(entries: Vec<OverviewEntry>) -> Overview {
    let summary = summarize(&entries);
    Overview { entries, summary, sampled_at_ms: now_ms() }
}

/// 托盘读数：标题短（菜单栏寸土寸金），悬停给全。
pub fn tray_metrics(sample: &LocalSample) -> TrayMetrics {
    let cpu = sample.cpu_usage_percent;
    let mem = sample.memory.used_percent;
    TrayMetrics {
        cpu_percent: cpu,
        memory_percent: mem,
        text: format!("CPU {cpu:.0}% · 内存 {mem:.0}%"),
        tooltip: format!(
            "LmDesk 监控\nCPU {cpu:.1}%（{} 核）\n内存 {mem:.1}%（{:.1}/{:.1} GiB）\n网络 ↓{:.1} KiB/s ↑{:.1} KiB/s",
            sample.cpu_cores.len(),
            sample.memory.used_bytes as f64 / 1073741824.0,
            sample.memory.total_bytes as f64 / 1073741824.0,
            sample.net_rx_bytes_per_sec / 1024.0,
            sample.net_tx_bytes_per_sec / 1024.0,
        ),
        sampled_at_ms: sample.sampled_at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, online: bool, cpu: Option<f64>, mem: Option<f64>) -> OverviewEntry {
        OverviewEntry {
            source_id: id.into(),
            name: id.into(),
            kind: "ssh".into(),
            online,
            cpu_percent: cpu,
            memory_percent: mem,
            net_rx_bytes_per_sec: Some(100.0),
            ..Default::default()
        }
    }

    #[test]
    fn summarize_online_only() {
        let entries = vec![
            entry("a", true, Some(80.0), Some(60.0)),
            entry("b", true, Some(40.0), Some(90.0)),
            entry("c", false, Some(100.0), Some(100.0)),
        ];
        let s = summarize(&entries);
        assert_eq!((s.total, s.online, s.offline), (3, 2, 1));
        assert_eq!(s.avg_cpu_percent, Some(60.0));
        assert_eq!(s.max_cpu_source_id.as_deref(), Some("a"));
        assert_eq!(s.max_memory_source_id.as_deref(), Some("b"));
        assert_eq!(s.total_net_rx_bytes_per_sec, 200.0);
        assert_eq!(summarize(&[]).avg_cpu_percent, None);
    }

    #[test]
    fn tray_text_short_tooltip_full() {
        let mut sample = LocalSample::default();
        sample.cpu_usage_percent = 23.4;
        sample.memory.used_percent = 61.2;
        let tray = tray_metrics(&sample);
        assert_eq!(tray.text, "CPU 23% · 内存 61%");
        assert!(tray.tooltip.contains("23.4%"));
    }
}
