//! 历史存储：SQLite 落盘采样（默认 5 秒一条、保留 7 天、上限防膨胀），
//! 回溯查询（降采样）、点击时刻最忙进程、持续高占用事件检测；
//! 另有内存环形缓冲（最小版 5 分钟曲线）。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::model::*;

/// 落盘的一帧（本机或某台远程服务器，source 区分）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HistoryPoint {
    pub source: String,
    pub ts_ms: i64,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub memory_used_bytes: u64,
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
    pub net_rx_bytes_per_sec: f64,
    pub net_tx_bytes_per_sec: f64,
    pub load1: f64,
    #[serde(default)] pub gpu_percent: Option<f64>,
    /// 当时最忙进程（Top 8，支撑点击时刻回溯）
    #[serde(default)]
    pub top_processes: Vec<TopProcess>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TopProcess {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f64,
    pub memory_bytes: u64,
}

impl HistoryPoint {
    pub fn from_local(source: &str, sample: &LocalSample) -> Self {
        Self {
            source: source.to_string(),
            ts_ms: sample.sampled_at_ms,
            cpu_percent: sample.cpu_usage_percent,
            memory_percent: sample.memory.used_percent,
            memory_used_bytes: sample.memory.used_bytes,
            disk_read_bytes_per_sec: sample.disk_read_bytes_per_sec,
            disk_write_bytes_per_sec: sample.disk_write_bytes_per_sec,
            net_rx_bytes_per_sec: sample.net_rx_bytes_per_sec,
            net_tx_bytes_per_sec: sample.net_tx_bytes_per_sec,
            load1: sample.load_average[0],
            gpu_percent: sample.gpu_percent,
            top_processes: sample
                .processes
                .iter()
                .take(8)
                .map(|p| TopProcess {
                    pid: p.pid,
                    name: p.name.clone(),
                    cpu_percent: p.cpu_percent,
                    memory_bytes: p.memory_bytes,
                })
                .collect(),
        }
    }
}

/// 持续高占用事件（历史曲线打点用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HistoryEvent {
    /// cpu / memory / disk / network
    pub kind: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub peak: f64,
    pub threshold: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct EventThresholds {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub disk_bytes_per_sec: f64,
    pub net_bytes_per_sec: f64,
    /// 持续至少多少秒才算事件
    pub min_duration_secs: i64,
    /// 相邻帧间隔超过此毫秒视为断开（采样停过）
    pub max_gap_ms: i64,
}

impl Default for EventThresholds {
    fn default() -> Self {
        Self {
            cpu_percent: 90.0,
            memory_percent: 90.0,
            disk_bytes_per_sec: 100.0 * 1024.0 * 1024.0,
            net_bytes_per_sec: 100.0 * 1024.0 * 1024.0,
            min_duration_secs: 60,
            max_gap_ms: 30_000,
        }
    }
}

/// 纯函数事件检测：points 须按 ts 升序。
pub fn detect_events(points: &[HistoryPoint], th: &EventThresholds) -> Vec<HistoryEvent> {
    let series: [(&str, f64, fn(&HistoryPoint) -> f64); 4] = [
        ("cpu", th.cpu_percent, |p| p.cpu_percent),
        ("memory", th.memory_percent, |p| p.memory_percent),
        ("disk", th.disk_bytes_per_sec, |p| {
            p.disk_read_bytes_per_sec + p.disk_write_bytes_per_sec
        }),
        ("network", th.net_bytes_per_sec, |p| {
            p.net_rx_bytes_per_sec + p.net_tx_bytes_per_sec
        }),
    ];
    let mut events = Vec::new();
    for (kind, threshold, value) in series {
        let mut run: Option<(i64, i64, f64)> = None; // start, last, peak
        let flush = |run: &mut Option<(i64, i64, f64)>, events: &mut Vec<HistoryEvent>| {
            if let Some((start, end, peak)) = run.take() {
                if end - start >= th.min_duration_secs * 1000 {
                    events.push(HistoryEvent {
                        kind: kind.to_string(),
                        start_ms: start,
                        end_ms: end,
                        peak,
                        threshold,
                    });
                }
            }
        };
        for p in points {
            let v = value(p);
            if v >= threshold {
                match &mut run {
                    Some((_, last, peak)) if p.ts_ms - *last <= th.max_gap_ms => {
                        *last = p.ts_ms;
                        *peak = peak.max(v);
                    }
                    _ => {
                        flush(&mut run, &mut events);
                        run = Some((p.ts_ms, p.ts_ms, v));
                    }
                }
            } else {
                flush(&mut run, &mut events);
            }
        }
        flush(&mut run, &mut events);
    }
    events.sort_by_key(|e| e.start_ms);
    events
}

/// 内存环形缓冲：保留最近 N 帧（默认 300 帧 = 1 秒采样 5 分钟）。
#[derive(Debug, Clone)]
pub struct RingBuffer {
    capacity: usize,
    buf: VecDeque<HistoryPoint>,
}

impl RingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), buf: VecDeque::new() }
    }
    pub fn push(&mut self, point: HistoryPoint) {
        if self.buf.len() >= self.capacity {
            self.buf.pop_front();
        }
        self.buf.push_back(point);
    }
    pub fn points(&self) -> Vec<HistoryPoint> {
        self.buf.iter().cloned().collect()
    }
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HistoryStats {
    pub rows: i64,
    pub sources: Vec<String>,
    pub oldest_ms: Option<i64>,
    pub newest_ms: Option<i64>,
    pub db_bytes: u64,
    pub db_path: String,
}

fn ensure_gpu_column(conn: &Connection) {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('monitor_samples') WHERE name='gpu_percent'",
        [], |r| r.get(0)).unwrap_or(0);
    if exists == 0 {
        let _ = conn.execute("ALTER TABLE monitor_samples ADD COLUMN gpu_percent REAL", []);
    }
}
pub struct HistoryStore {
    conn: Connection,
    path: PathBuf,
}

impl HistoryStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建历史目录失败：{e}"))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("打开历史库失败：{e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS monitor_samples (
                 source TEXT NOT NULL,
                 ts_ms INTEGER NOT NULL,
                 cpu_percent REAL NOT NULL,
                 memory_percent REAL NOT NULL,
                 memory_used_bytes INTEGER NOT NULL,
                 disk_read_bps REAL NOT NULL,
                 disk_write_bps REAL NOT NULL,
                 net_rx_bps REAL NOT NULL,
                 net_tx_bps REAL NOT NULL,
                 load1 REAL NOT NULL,
                 top_json TEXT NOT NULL DEFAULT '[]',
                 PRIMARY KEY (source, ts_ms)
             );
             CREATE INDEX IF NOT EXISTS idx_monitor_samples_ts
                 ON monitor_samples (source, ts_ms);",
        )
        .map_err(|e| format!("初始化历史库失败：{e}"))?;
        ensure_gpu_column(&conn);
        Ok(Self { conn, path: path.to_path_buf() })
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let store = Self {
            conn: Connection::open_in_memory().map_err(|e| e.to_string())?,
            path: PathBuf::from(":memory:"),
        };
        // 复用 open 的建表语句：走一遍 execute_batch
        store
            .conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS monitor_samples (
                     source TEXT NOT NULL, ts_ms INTEGER NOT NULL,
                     cpu_percent REAL NOT NULL, memory_percent REAL NOT NULL,
                     memory_used_bytes INTEGER NOT NULL, disk_read_bps REAL NOT NULL,
                     disk_write_bps REAL NOT NULL, net_rx_bps REAL NOT NULL,
                     net_tx_bps REAL NOT NULL, load1 REAL NOT NULL,
                     top_json TEXT NOT NULL DEFAULT '[]',
                     PRIMARY KEY (source, ts_ms));
                 CREATE INDEX IF NOT EXISTS idx_monitor_samples_ts
                     ON monitor_samples (source, ts_ms);",
            )
            .map_err(|e| e.to_string())?;
        ensure_gpu_column(&store.conn);
        Ok(store)
    }

    pub fn insert(&mut self, point: &HistoryPoint) -> Result<(), String> {
        let top_json = serde_json::to_string(&point.top_processes).unwrap_or_else(|_| "[]".into());
        self.conn
            .execute(
                "INSERT OR REPLACE INTO monitor_samples
                 (source, ts_ms, cpu_percent, memory_percent, memory_used_bytes,
                  disk_read_bps, disk_write_bps, net_rx_bps, net_tx_bps, load1, top_json, gpu_percent)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    point.source,
                    point.ts_ms,
                    point.cpu_percent,
                    point.memory_percent,
                    point.memory_used_bytes as i64,
                    point.disk_read_bytes_per_sec,
                    point.disk_write_bytes_per_sec,
                    point.net_rx_bytes_per_sec,
                    point.net_tx_bytes_per_sec,
                    point.load1,
                    top_json,
                    point.gpu_percent,
                ],
            )
            .map_err(|e| format!("写入历史采样失败：{e}"))?;
        Ok(())
    }

    /// 区间查询；点数超过 max_points 时按时间桶取平均降采样
    /// （top_processes 只在未降采样时带回，降采样帧为空）。
    pub fn query(
        &self,
        source: &str,
        from_ms: i64,
        to_ms: i64,
        max_points: usize,
    ) -> Result<Vec<HistoryPoint>, String> {
        let max_points = max_points.clamp(1, 10_000);
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM monitor_samples WHERE source=?1 AND ts_ms BETWEEN ?2 AND ?3",
                params![source, from_ms, to_ms],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if count as usize <= max_points {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT ts_ms, cpu_percent, memory_percent, memory_used_bytes,
                            disk_read_bps, disk_write_bps, net_rx_bps, net_tx_bps, load1, top_json, gpu_percent
                     FROM monitor_samples WHERE source=?1 AND ts_ms BETWEEN ?2 AND ?3
                     ORDER BY ts_ms ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![source, from_ms, to_ms], |r| {
                    Ok(HistoryPoint {
                        source: source.to_string(),
                        ts_ms: r.get(0)?,
                        cpu_percent: r.get(1)?,
                        memory_percent: r.get(2)?,
                        memory_used_bytes: r.get::<_, i64>(3)? as u64,
                        disk_read_bytes_per_sec: r.get(4)?,
                        disk_write_bytes_per_sec: r.get(5)?,
                        net_rx_bytes_per_sec: r.get(6)?,
                        net_tx_bytes_per_sec: r.get(7)?,
                        load1: r.get(8)?,
                        top_processes: serde_json::from_str(&r.get::<_, String>(9)?)
                            .unwrap_or_default(), gpu_percent: r.get(10)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            Ok(out)
        } else {
            let span = (to_ms - from_ms).max(1);
            let bucket = (span / max_points as i64).max(1);
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT (ts_ms / ?4) * ?4 AS bucket_ts,
                            MAX(cpu_percent), MAX(memory_percent), AVG(memory_used_bytes),
                            AVG(disk_read_bps), AVG(disk_write_bps),
                            AVG(net_rx_bps), AVG(net_tx_bps), AVG(load1), MAX(gpu_percent)
                     FROM monitor_samples WHERE source=?1 AND ts_ms BETWEEN ?2 AND ?3
                     GROUP BY bucket_ts ORDER BY bucket_ts ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![source, from_ms, to_ms, bucket], |r| {
                    Ok(HistoryPoint {
                        source: source.to_string(),
                        ts_ms: r.get(0)?,
                        cpu_percent: r.get(1)?,
                        memory_percent: r.get(2)?,
                        memory_used_bytes: r.get::<_, f64>(3)? as u64,
                        disk_read_bytes_per_sec: r.get(4)?,
                        disk_write_bytes_per_sec: r.get(5)?,
                        net_rx_bytes_per_sec: r.get(6)?,
                        net_tx_bytes_per_sec: r.get(7)?,
                        load1: r.get(8)?,
                        top_processes: Vec::new(), gpu_percent: r.get(9)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            Ok(out)
        }
    }

    /// 点击时刻回溯：取离 ts 最近的一帧（含 Top 进程）。
    pub fn nearest(&self, source: &str, ts_ms: i64) -> Result<Option<HistoryPoint>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT ts_ms, cpu_percent, memory_percent, memory_used_bytes,
                        disk_read_bps, disk_write_bps, net_rx_bps, net_tx_bps, load1, top_json, gpu_percent
                 FROM monitor_samples WHERE source=?1
                 ORDER BY ABS(ts_ms - ?2) ASC LIMIT 1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![source, ts_ms], |r| {
                Ok(HistoryPoint {
                    source: source.to_string(),
                    ts_ms: r.get(0)?,
                    cpu_percent: r.get(1)?,
                    memory_percent: r.get(2)?,
                    memory_used_bytes: r.get::<_, i64>(3)? as u64,
                    disk_read_bytes_per_sec: r.get(4)?,
                    disk_write_bytes_per_sec: r.get(5)?,
                    net_rx_bytes_per_sec: r.get(6)?,
                    net_tx_bytes_per_sec: r.get(7)?,
                    load1: r.get(8)?,
                    top_processes: serde_json::from_str(&r.get::<_, String>(9)?)
                        .unwrap_or_default(), gpu_percent: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        match rows.next() {
            Some(row) => Ok(Some(row.map_err(|e| e.to_string())?)),
            None => Ok(None),
        }
    }

    pub fn events(
        &self,
        source: &str,
        from_ms: i64,
        to_ms: i64,
        thresholds: &EventThresholds,
    ) -> Result<Vec<HistoryEvent>, String> {
        // 事件检测始终走原始采样（19），降采样会漏峰值
        let raw = self.query_raw(source, from_ms, to_ms, 500_000)?;
        Ok(detect_events(&raw, thresholds))
    }

    fn query_raw(
        &self,
        source: &str,
        from_ms: i64,
        to_ms: i64,
        limit: usize,
    ) -> Result<Vec<HistoryPoint>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT ts_ms, cpu_percent, memory_percent, disk_read_bps, disk_write_bps,
                        net_rx_bps, net_tx_bps
                 FROM monitor_samples WHERE source=?1 AND ts_ms BETWEEN ?2 AND ?3
                 ORDER BY ts_ms ASC LIMIT ?4",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![source, from_ms, to_ms, limit as i64], |r| {
                Ok(HistoryPoint {
                    source: source.to_string(),
                    ts_ms: r.get(0)?,
                    cpu_percent: r.get(1)?,
                    memory_percent: r.get(2)?,
                    disk_read_bytes_per_sec: r.get(3)?,
                    disk_write_bytes_per_sec: r.get(4)?,
                    net_rx_bytes_per_sec: r.get(5)?,
                    net_tx_bytes_per_sec: r.get(6)?,
                    ..Default::default()
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// 清理：删 retention_days 之前的帧；每源行数超 max_rows_per_source
    /// 时删最旧的（防膨胀上限）。返回删除行数。
    pub fn prune(
        &mut self,
        retention_days: i64,
        max_rows_per_source: usize,
        now_ms_value: i64,
    ) -> Result<usize, String> {
        if retention_days < 0 {
            return Err("历史保留天数不能为负数".into());
        }
        // retention=0 永久保留（14）：跳过按天清理，只做行数上限
        let mut deleted = 0usize;
        if retention_days > 0 {
            let cutoff = now_ms_value - retention_days * 24 * 3600 * 1000;
            let n: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM monitor_samples WHERE ts_ms < ?1",
                params![cutoff], |r| r.get(0)).unwrap_or(0);
            eprintln!("[monitor] prune 将删 {n} 条（cutoff {cutoff}）");
            deleted = self.conn
                .execute("DELETE FROM monitor_samples WHERE ts_ms < ?1", params![cutoff])
                .map_err(|e| e.to_string())?;
        }
        if max_rows_per_source > 0 {
            let sources = self.stats()?.sources;
            for source in sources {
                deleted += self
                    .conn
                    .execute(
                        "DELETE FROM monitor_samples WHERE source=?1 AND ts_ms IN
                         (SELECT ts_ms FROM monitor_samples WHERE source=?1
                          ORDER BY ts_ms DESC LIMIT -1 OFFSET ?2)",
                        params![source, max_rows_per_source as i64],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(deleted)
    }

    /// 手动清理预计删除量（14）：retention=0 永久保留返回 0；负数报错。
    pub fn prune_preview(&self, retention_days: i64, now_ms_value: i64)
        -> Result<usize, String> {
        if retention_days < 0 { return Err("历史保留天数不能为负数".into()); }
        if retention_days == 0 { return Ok(0); }
        let cutoff = now_ms_value - retention_days * 24 * 3600 * 1000;
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM monitor_samples WHERE ts_ms < ?1",
            params![cutoff], |r| r.get(0)).map_err(|e| e.to_string())?;
        Ok(n as usize)
    }

    pub fn stats(&self) -> Result<HistoryStats, String> {
        let (rows, oldest, newest): (i64, Option<i64>, Option<i64>) = self
            .conn
            .query_row(
                "SELECT COUNT(*), MIN(ts_ms), MAX(ts_ms) FROM monitor_samples",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT source FROM monitor_samples ORDER BY source")
            .map_err(|e| e.to_string())?;
        let sources = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(HistoryStats {
            rows,
            sources,
            oldest_ms: oldest,
            newest_ms: newest,
            db_bytes: std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0),
            db_path: self.path.to_string_lossy().into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(ts: i64, cpu: f64) -> HistoryPoint {
        HistoryPoint {
            source: "local".into(),
            ts_ms: ts,
            cpu_percent: cpu,
            memory_percent: 50.0,
            top_processes: vec![TopProcess {
                pid: 42,
                name: "busy".into(),
                cpu_percent: cpu,
                memory_bytes: 1024,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn store_insert_query_nearest_prune() {
        let mut store = HistoryStore::open_in_memory().unwrap();
        for i in 0..100 {
            store.insert(&point(i * 5000, i as f64)).unwrap();
        }
        // 同 (source, ts) 覆盖不重复
        store.insert(&point(0, 99.0)).unwrap();
        assert_eq!(store.stats().unwrap().rows, 100);

        let all = store.query("local", 0, 500_000, 1000).unwrap();
        assert_eq!(all.len(), 100);
        assert_eq!(all[0].cpu_percent, 99.0);
        assert_eq!(all[0].top_processes[0].name, "busy");

        // 降采样到约 10 点
        let down = store.query("local", 0, 500_000, 10).unwrap();
        assert!(down.len() <= 11 && down.len() >= 9, "{}", down.len());
        assert!(down[0].top_processes.is_empty());

        let near = store.nearest("local", 12_400).unwrap().unwrap();
        assert_eq!(near.ts_ms, 10_000);
        assert!(store.nearest("nope", 0).unwrap().is_none());

        // 保留 0 天=永久保留（14）：一条不删
        let deleted = store.prune(0, 0, 250_000).unwrap();
        assert_eq!(deleted, 0);
        assert!(store.prune(-1, 0, 250_000).is_err());
        let deleted = store.prune(1, 0, 250_000 + 86_400_000).unwrap();
        assert_eq!(deleted, 50);
        // 每源上限 10 行
        let deleted = store.prune(365, 10, 500_000 + 86_400_000).unwrap();
        assert_eq!(deleted, 40);
        assert_eq!(store.stats().unwrap().rows, 10);
    }

    #[test]
    fn events_sustained_only() {
        // 5 秒一帧，CPU 95% 持续 2 分钟 -> 1 个事件；短暂尖峰不算
        let mut points: Vec<HistoryPoint> = (0..30).map(|i| point(i * 5000, 95.0)).collect();
        points.extend((30..40).map(|i| point(i * 5000, 10.0)));
        points.extend((40..45).map(|i| point(i * 5000, 99.0))); // 20 秒尖峰
        let events = detect_events(&points, &EventThresholds::default());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "cpu");
        assert_eq!(events[0].peak, 95.0);
        assert_eq!(events[0].end_ms - events[0].start_ms, 145_000);
    }

    #[test]
    fn ring_buffer_caps() {
        let mut ring = RingBuffer::new(3);
        for i in 0..5 {
            ring.push(point(i, 0.0));
        }
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.points()[0].ts_ms, 2);
    }

    #[test]
    fn from_local_takes_top8() {
        let mut sample = LocalSample::default();
        sample.processes = (0..20)
            .map(|i| ProcessInfo { pid: i, name: format!("p{i}"), ..Default::default() })
            .collect();
        let p = HistoryPoint::from_local("local", &sample);
        assert_eq!(p.top_processes.len(), 8);
    }
}
