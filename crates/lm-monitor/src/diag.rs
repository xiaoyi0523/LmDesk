//! 数据库性能诊断（路线图 DIAG01-06）：MySQL / PostgreSQL 真实采集 SQL
//! 生成 + 纯分析逻辑（排名、阻塞链、时间对齐、空间/索引、复制/配置、
//! 健康报告）。采集经应用层既有驱动 execute 执行本模块给出的只读 SQL；
//! 拿不到/没权限的项以 Unknown 标注，绝不默认判健康、不填假数据。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagEngine {
    Mysql,
    Postgres,
}

impl DiagEngine {
    pub fn from_kind(kind: &str) -> Option<Self> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "mysql" | "mariadb" => Some(Self::Mysql),
            "postgres" | "postgresql" | "pgsql" => Some(Self::Postgres),
            _ => None,
        }
    }
}

/// 一条诊断采集查询：只读 SQL + 所需权限说明（前端原样展示口径）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagQuery {
    pub name: String,
    pub sql: String,
    pub note: String,
    pub required_privilege: String,
}

fn q(name: &str, sql: &str, note: &str, priv_: &str) -> DiagQuery {
    DiagQuery {
        name: name.into(),
        sql: sql.into(),
        note: note.into(),
        required_privilege: priv_.into(),
    }
}

/// DIAG01-05 各分区的采集 SQL。section: slow|sessions|metrics|space|
/// replication|config|all。未知分区返回空（调用方报错，不猜）。
pub fn diag_queries(engine: DiagEngine, section: &str) -> Vec<DiagQuery> {
    let all = match engine {
        DiagEngine::Mysql => mysql_queries(),
        DiagEngine::Postgres => postgres_queries(),
    };
    if section == "all" {
        return all.into_iter().flat_map(|(_, qs)| qs).collect();
    }
    all.into_iter()
        .filter(|(s, _)| *s == section)
        .flat_map(|(_, qs)| qs)
        .collect()
}

/// query_text/sample_sql 脱敏（26/38）：字面量凭据不进前端/审计/AI。
pub fn redact_diag_text(text: &str) -> String {
    lm_core::guard::redact_str(text)
}
pub fn parse_version(v: &str) -> (u32, u32, u32) {
    let mut it = v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty()).map(|s| s.parse::<u32>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}
/// 按服务端版本分发 SQL（26）：MySQL 8 阻塞链 data_lock_waits、
/// 8.0.22+ SHOW REPLICA STATUS、旧版/MariaDB 回退 INNODB_LOCK_WAITS +
/// SHOW SLAVE STATUS + SHOW GLOBAL VARIABLES；PG 13 前 pg_stat_statements
/// 列名为 total_time/mean_time。version 为空按现代版并在 note 标注。
pub fn diag_queries_versioned(engine: DiagEngine, section: &str, version: &str)
    -> Vec<DiagQuery> {
    let mut qs = diag_queries(engine, section);
    let (maj, min, patch) = parse_version(version);
    let known = maj > 0;
    for query in &mut qs {
        match (engine, query.name.as_str()) {
            (DiagEngine::Mysql, "阻塞链") if known && maj >= 8 => {
                query.sql = "SELECT w.REQUESTING_THREAD_ID AS waiting_session, \
                    w.BLOCKING_THREAD_ID AS blocking_session, \
                    w.REQUESTING_ENGINE_LOCK_ID AS waiting_lock, \
                    w.BLOCKING_ENGINE_LOCK_ID AS blocking_lock \
                    FROM performance_schema.data_lock_waits w".into();
                query.note = "MySQL 8 performance_schema.data_lock_waits 行锁等待边".into();
            }
            (DiagEngine::Mysql, "复制状态") if known
                && (maj < 8 || (maj == 8 && min == 0 && patch < 22)) => {
                query.sql = "SHOW SLAVE STATUS".into();
                query.note = "旧版 MySQL/MariaDB：Seconds_Behind_Master 为延迟；空结果表示不是从库".into();
            }
            (DiagEngine::Mysql, "参数与来源") if known && maj < 8 => {
                query.sql = "SHOW GLOBAL VARIABLES".into();
                query.note = "旧版无 variables_info：仅参数值，来源/生效时间未知（不编造）".into();
                query.required_privilege = "无特殊权限".into();
            }
            (DiagEngine::Postgres, "慢SQL摘要") if known && maj < 13 => {
                query.sql = "SELECT queryid::text AS digest, query AS sample_sql, \
                    calls AS exec_count, round(total_time::numeric,2) AS total_ms, \
                    round(mean_time::numeric,2) AS avg_ms, rows AS rows_sent \
                    FROM pg_stat_statements ORDER BY total_time DESC LIMIT 100".into();
                query.note = "PG 12 及更早 pg_stat_statements 列名为 total_time/mean_time".into();
            }
            _ => {}
        }
    }
    qs
}

fn mysql_queries() -> Vec<(&'static str, Vec<DiagQuery>)> {
    vec![
        ("slow", vec![q("慢SQL摘要",
            "SELECT DIGEST AS digest, DIGEST_TEXT AS sample_sql, COUNT_STAR AS exec_count, \
             ROUND(SUM_TIMER_WAIT/1000000000,2) AS total_ms, \
             ROUND(AVG_TIMER_WAIT/1000000000,2) AS avg_ms, \
             SUM_ROWS_EXAMINED AS rows_examined, SUM_ROWS_SENT AS rows_sent, \
             FIRST_SEEN AS first_seen, LAST_SEEN AS last_seen \
             FROM performance_schema.events_statements_summary_by_digest \
             WHERE DIGEST IS NOT NULL ORDER BY SUM_TIMER_WAIT DESC LIMIT 100",
            "performance_schema 语句摘要：按累计耗时取前100，排名口径可前端切换",
            "performance_schema 读取权限（SELECT）")]),
        ("sessions", vec![
            q("活跃与空闲连接",
              "SELECT ID AS session_id, USER AS user_name, HOST AS host, DB AS database_name, \
               COMMAND AS command, TIME AS elapsed_secs, STATE AS state, INFO AS query_text \
               FROM information_schema.PROCESSLIST ORDER BY TIME DESC",
              "PROCESSLIST 全量会话；只能看到自己会话时说明缺 PROCESS 权限", "PROCESS"),
            q("长事务",
              "SELECT trx_mysql_thread_id AS session_id, trx_started AS txn_started, \
               TIMESTAMPDIFF(SECOND, trx_started, NOW()) AS txn_secs, trx_state, \
               trx_rows_locked, trx_rows_modified \
               FROM information_schema.INNODB_TRX ORDER BY trx_started",
              "InnoDB 未提交事务，txn_secs 超阈值即长事务", "PROCESS"),
            q("阻塞链",
              "SELECT r.trx_mysql_thread_id AS waiting_session, b.trx_mysql_thread_id AS blocking_session, \
               r.trx_started AS waiting_since, r.trx_query AS waiting_query \
               FROM information_schema.INNODB_LOCK_WAITS w \
               JOIN information_schema.INNODB_TRX r ON r.trx_id = w.requesting_trx_id \
               JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id",
              "行锁等待边：waiting 被 blocking 阻塞（8.0 可用 data_lock_waits 复核）", "PROCESS"),
            q("死锁记录",
              "SHOW ENGINE INNODB STATUS",
              "解析 LATEST DETECTED DEADLOCK 段；无该段表示自启动未记录到死锁", "PROCESS"),
        ]),
        ("metrics", vec![q("全局状态",
            "SHOW GLOBAL STATUS WHERE Variable_name IN ('Uptime','Threads_connected',\
             'Threads_running','Questions','Slow_queries','Innodb_buffer_pool_read_requests',\
             'Innodb_buffer_pool_reads','Com_commit','Com_rollback','Bytes_received','Bytes_sent')",
            "两次采样差分得 QPS/TPS；缓存命中率=1-reads/read_requests", "无特殊权限")]),
        ("space", vec![
            q("表空间与碎片",
              "SELECT TABLE_SCHEMA AS schema_name, TABLE_NAME AS table_name, TABLE_ROWS AS approx_rows, \
               DATA_LENGTH AS data_bytes, INDEX_LENGTH AS index_bytes, DATA_FREE AS free_bytes \
               FROM information_schema.TABLES WHERE TABLE_TYPE='BASE TABLE' \
               AND TABLE_SCHEMA NOT IN ('information_schema','performance_schema','mysql','sys') \
               ORDER BY DATA_LENGTH+INDEX_LENGTH DESC LIMIT 200",
              "DATA_FREE 为碎片估算；TABLE_ROWS 为估算行数", "information_schema 读取"),
            q("索引使用与冗余",
              "SELECT object_schema AS schema_name, object_name AS table_name, index_name \
               FROM sys.schema_unused_indexes",
              "自统计重置以来未被使用的索引；sys 视图需相应权限，查不到标未知", "SELECT on sys"),
            q("冗余索引",
              "SELECT table_schema AS schema_name, table_name, redundant_index_name, \
               dominant_index_name, redundant_index_columns \
               FROM sys.schema_redundant_indexes",
              "被另一索引完全覆盖的疑似重复索引", "SELECT on sys"),
        ]),
        ("replication", vec![
            q("复制状态", "SHOW REPLICA STATUS",
              "Seconds_Behind_Source 为延迟；空结果表示本机不是从库（非故障）", "REPLICATION CLIENT"),
            q("主库状态", "SHOW MASTER STATUS", "binlog 位点；空结果表示未开 binlog", "REPLICATION CLIENT"),
        ]),
        ("config", vec![q("参数与来源",
            "SELECT VARIABLE_NAME AS name, VARIABLE_VALUE AS value, VARIABLE_SOURCE AS source, \
             SET_TIME AS set_time, SET_USER AS set_user \
             FROM performance_schema.variables_info ORDER BY VARIABLE_NAME",
            "VARIABLE_SOURCE/SET_TIME 给出来源与生效时间；作用范围见 variables_info 口径",
            "performance_schema 读取")]),
    ]
}

fn postgres_queries() -> Vec<(&'static str, Vec<DiagQuery>)> {
    vec![
        ("slow", vec![q("慢SQL摘要",
            "SELECT queryid::text AS digest, query AS sample_sql, calls AS exec_count, \
             round(total_exec_time::numeric,2) AS total_ms, round(mean_exec_time::numeric,2) AS avg_ms, \
             rows AS rows_sent FROM pg_stat_statements ORDER BY total_exec_time DESC LIMIT 100",
            "需 pg_stat_statements 扩展；未安装时如实报不支持，不编数据",
            "pg_stat_statements 扩展 + pg_read_all_stats 或超级用户")]),
        ("sessions", vec![
            q("活跃与空闲连接",
              "SELECT pid AS session_id, usename AS user_name, client_addr::text AS host, \
               datname AS database_name, state, wait_event_type, wait_event, \
               EXTRACT(EPOCH FROM now()-query_start)::bigint AS elapsed_secs, \
               EXTRACT(EPOCH FROM now()-xact_start)::bigint AS txn_secs, query AS query_text \
               FROM pg_stat_activity WHERE pid <> pg_backend_pid() ORDER BY query_start",
              "state=active/idle/idle in transaction 区分活跃、空闲与空闲事务", "pg_read_all_stats"),
            q("阻塞链",
              "SELECT pid AS waiting_session, unnest(pg_blocking_pids(pid)) AS blocking_session, \
               wait_event_type, wait_event, query AS waiting_query \
               FROM pg_stat_activity WHERE cardinality(pg_blocking_pids(pid)) > 0",
              "pg_blocking_pids 给出直接阻塞者边", "pg_read_all_stats"),
            q("死锁计数",
              "SELECT datname AS database_name, deadlocks, stats_reset \
               FROM pg_stat_database WHERE datname IS NOT NULL ORDER BY deadlocks DESC",
              "deadlocks 为自 stats_reset 以来累计；明细需日志 log_lock_waits", "pg_read_all_stats"),
        ]),
        ("metrics", vec![q("库级指标",
            "SELECT datname AS database_name, numbackends AS connections, xact_commit, xact_rollback, \
             blks_read, blks_hit, tup_returned, tup_fetched, stats_reset \
             FROM pg_stat_database WHERE datname = current_database()",
            "两次采样差分得 TPS；缓存命中率=blks_hit/(blks_hit+blks_read)", "pg_read_all_stats")]),
        ("space", vec![
            q("表空间与膨胀",
              "SELECT schemaname AS schema_name, relname AS table_name, n_live_tup AS approx_rows, \
               pg_total_relation_size(relid) AS total_bytes, pg_relation_size(relid) AS data_bytes, \
               pg_indexes_size(relid) AS index_bytes, n_dead_tup AS dead_rows, last_autovacuum \
               FROM pg_stat_user_tables ORDER BY pg_total_relation_size(relid) DESC LIMIT 200",
              "n_dead_tup 占比高提示膨胀/碎片，需 VACUUM 观察", "pg_read_all_stats"),
            q("索引使用",
              "SELECT schemaname AS schema_name, relname AS table_name, indexrelname AS index_name, \
               idx_scan AS scans, pg_relation_size(indexrelid) AS index_bytes \
               FROM pg_stat_user_indexes ORDER BY idx_scan ASC LIMIT 200",
              "idx_scan=0 且观察窗口足够长才是低使用率候选", "pg_read_all_stats"),
            q("统计重置时间",
              "SELECT stats_reset FROM pg_stat_database WHERE datname = current_database()",
              "判断索引低使用率的观察窗口起点；为空表示从未重置/未知", "pg_read_all_stats"),
        ]),
        ("replication", vec![
            q("复制状态",
              "SELECT application_name, client_addr::text AS host, state, sync_state, \
               pg_wal_lsn_diff(pg_current_wal_lsn(), replay_lsn) AS lag_bytes, \
               EXTRACT(EPOCH FROM replay_lag) AS lag_secs FROM pg_stat_replication",
              "主库视角从库延迟；空结果表示无从库连接", "pg_read_all_stats"),
            q("本机角色",
              "SELECT pg_is_in_recovery() AS is_replica, \
               CASE WHEN pg_is_in_recovery() THEN EXTRACT(EPOCH FROM now()-pg_last_xact_replay_timestamp()) END AS lag_secs",
              "从库视角回放延迟", "无特殊权限"),
        ]),
        ("config", vec![q("参数与来源",
            "SELECT name, setting AS value, unit, context AS scope, source, pending_restart, \
             sourcefile FROM pg_settings ORDER BY name",
            "context 给作用范围（postmaster 需重启）；pending_restart 标已改未生效",
            "无特殊权限（部分参数值需超级用户才可见）")]),
    ]
}

// ---- DIAG01 慢 SQL 排名 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SlowQuery {
    pub digest: String,
    pub sample_sql: String,
    pub exec_count: u64,
    pub total_ms: f64,
    pub avg_ms: f64,
    #[serde(default)]
    pub rows_examined: u64,
    #[serde(default)]
    pub rows_sent: u64,
    #[serde(default)]
    pub first_seen_ms: Option<i64>,
    #[serde(default)]
    pub last_seen_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlowSort {
    TotalMs,
    AvgMs,
    ExecCount,
    RowsExamined,
}

/// 按口径排名；window 给定则只保留 last_seen 落在异常时间段内的语句
/// （无 last_seen 的保留并由调用方标注时间未知，不静默丢弃）。
pub fn rank_slow(
    mut rows: Vec<SlowQuery>,
    sort: SlowSort,
    window: Option<(i64, i64)>,
    limit: usize,
) -> Vec<SlowQuery> {
    if let Some((from, to)) = window {
        rows.retain(|r| r.last_seen_ms.map_or(true, |t| t >= from && t <= to));
    }
    let key = |r: &SlowQuery| match sort {
        SlowSort::TotalMs => r.total_ms,
        SlowSort::AvgMs => r.avg_ms,
        SlowSort::ExecCount => r.exec_count as f64,
        SlowSort::RowsExamined => r.rows_examined as f64,
    };
    rows.sort_by(|a, b| {
        key(b)
            .partial_cmp(&key(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.digest.cmp(&b.digest))
    });
    rows.truncate(limit.max(1));
    rows
}

// ---- DIAG02 会话 / 阻塞链 / 终止计划 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DbSession {
    pub session_id: String,
    pub user_name: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub database_name: String,
    /// active | idle | idle_in_transaction | sleep | 其他原样
    pub state: String,
    #[serde(default)]
    pub elapsed_secs: u64,
    #[serde(default)]
    pub txn_secs: Option<u64>,
    #[serde(default)]
    pub query_text: String,
    #[serde(default)]
    pub blocked_by: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionSummary {
    pub total: usize,
    pub active: usize,
    pub idle: usize,
    pub idle_in_transaction: usize,
    pub long_transactions: Vec<String>,
    pub blocked: Vec<String>,
}

pub fn summarize_sessions(sessions: &[DbSession], long_txn_secs: u64) -> SessionSummary {
    let mut s = SessionSummary { total: sessions.len(), ..Default::default() };
    for x in sessions {
        match x.state.to_ascii_lowercase().as_str() {
            "active" | "query" | "executing" => s.active += 1,
            "idle in transaction" | "idle_in_transaction" => {
                s.idle_in_transaction += 1;
                s.idle += 1;
            }
            "idle" | "sleep" => s.idle += 1,
            _ => {}
        }
        if x.txn_secs.map_or(false, |t| t >= long_txn_secs) {
            s.long_transactions.push(x.session_id.clone());
        }
        if !x.blocked_by.is_empty() {
            s.blocked.push(x.session_id.clone());
        }
    }
    s
}

/// 阻塞链：从根阻塞者（自己不被阻塞）向下展开；环路截断并标注。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BlockingChain {
    pub root_session: String,
    pub waiting_sessions: Vec<String>,
    pub max_depth: usize,
    pub has_cycle: bool,
}

pub fn blocking_chains(sessions: &[DbSession]) -> Vec<BlockingChain> {
    // 边 blocking -> [waiting]
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut blocked: HashSet<&str> = HashSet::new();
    for s in sessions {
        for b in &s.blocked_by {
            children.entry(b.as_str()).or_default().push(&s.session_id);
            blocked.insert(&s.session_id);
        }
    }
    let mut roots: Vec<&str> = children
        .keys()
        .copied()
        .filter(|r| !blocked.contains(r))
        .collect();
    // 全是环时没有根：任取环上一点作根并标 has_cycle
    let mut cycle_only = false;
    if roots.is_empty() && !children.is_empty() {
        cycle_only = true;
        roots.push(children.keys().next().unwrap());
    }
    roots.sort_unstable();
    roots
        .into_iter()
        .map(|root| {
            let mut waiting = Vec::new();
            let mut seen: HashSet<&str> = HashSet::from([root]);
            let mut frontier = vec![root];
            let mut depth = 0;
            let mut has_cycle = cycle_only;
            while !frontier.is_empty() {
                let mut next = Vec::new();
                for node in frontier {
                    for c in children.get(node).cloned().unwrap_or_default() {
                        if seen.contains(c) {
                            has_cycle = true;
                        } else {
                            seen.insert(c);
                            waiting.push(c.to_string());
                            next.push(c);
                        }
                    }
                }
                if !next.is_empty() {
                    depth += 1;
                }
                frontier = next;
            }
            waiting.sort();
            BlockingChain {
                root_session: root.to_string(),
                waiting_sessions: waiting,
                max_depth: depth,
                has_cycle,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillMode {
    /// 只终止当前查询，连接保留
    Query,
    /// 断开整个连接（事务回滚）
    Connection,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KillPlan {
    pub mode: KillMode,
    pub session_id: String,
    /// 执行前复核会话身份的查询（须核对 user/host 与预期一致才执行）
    pub recheck_sql: String,
    pub kill_sql: String,
    pub warning: String,
}

/// 生成终止计划：session_id 必须纯数字（防注入）；身份复核与终止分开，
/// 调用方先跑 recheck_sql 核对预期 user/host，再跑 kill_sql。
pub fn kill_plan(engine: DiagEngine, session_id: &str, mode: KillMode) -> Result<KillPlan, String> {
    let id = session_id.trim();
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("会话 id 必须为纯数字：{session_id}"));
    }
    let (recheck_sql, kill_sql, warning) = match (engine, mode) {
        (DiagEngine::Mysql, KillMode::Query) => (
            format!("SELECT ID AS session_id, USER AS user_name, HOST AS host, COMMAND AS command, TIME AS elapsed_secs FROM information_schema.PROCESSLIST WHERE ID = {id}"),
            format!("KILL QUERY {id}"),
            "只终止当前查询，连接与事务保留".into(),
        ),
        (DiagEngine::Mysql, KillMode::Connection) => (
            format!("SELECT ID AS session_id, USER AS user_name, HOST AS host, COMMAND AS command, TIME AS elapsed_secs FROM information_schema.PROCESSLIST WHERE ID = {id}"),
            format!("KILL CONNECTION {id}"),
            "断开连接，未提交事务将回滚".into(),
        ),
        (DiagEngine::Postgres, KillMode::Query) => (
            format!("SELECT pid AS session_id, usename AS user_name, host(client_addr) AS host, state FROM pg_stat_activity WHERE pid = {id}"),
            format!("SELECT pg_cancel_backend({id}) AS cancelled"),
            "只取消当前查询，连接保留".into(),
        ),
        (DiagEngine::Postgres, KillMode::Connection) => (
            format!("SELECT pid AS session_id, usename AS user_name, host(client_addr) AS host, state FROM pg_stat_activity WHERE pid = {id}"),
            format!("SELECT pg_terminate_backend({id}) AS terminated"),
            "断开连接，未提交事务将回滚".into(),
        ),
    };
    Ok(KillPlan { mode, session_id: id.into(), recheck_sql, kill_sql, warning })
}

// ---- DIAG03 统一时间轴对齐 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MetricPoint {
    pub ts_ms: i64,
    #[serde(default)]
    pub qps: Option<f64>,
    #[serde(default)]
    pub tps: Option<f64>,
    #[serde(default)]
    pub cache_hit_percent: Option<f64>,
    #[serde(default)]
    pub connections: Option<f64>,
    #[serde(default)]
    pub host_cpu_percent: Option<f64>,
    #[serde(default)]
    pub disk_latency_ms: Option<f64>,
}

/// 按桶宽对齐到统一时间轴：桶内多点取均值；无采样的桶保留全 None
/// （前端画空白段，不插值冒充数据）。
pub fn align_metrics(points: &[MetricPoint], from_ms: i64, to_ms: i64, bucket_ms: i64) -> Vec<MetricPoint> {
    if bucket_ms <= 0 || to_ms < from_ms {
        return Vec::new();
    }
    let mut buckets: BTreeMap<i64, Vec<&MetricPoint>> = BTreeMap::new();
    for p in points {
        if p.ts_ms < from_ms || p.ts_ms > to_ms {
            continue;
        }
        let start = from_ms + (p.ts_ms - from_ms) / bucket_ms * bucket_ms;
        buckets.entry(start).or_default().push(p);
    }
    let avg = |vals: Vec<f64>| {
        if vals.is_empty() { None } else { Some(vals.iter().sum::<f64>() / vals.len() as f64) }
    };
    let mut out = Vec::new();
    let mut t = from_ms;
    while t <= to_ms {
        let empty: Vec<&MetricPoint> = Vec::new();
        let pts = buckets.get(&t).unwrap_or(&empty);
        let pick = |f: fn(&MetricPoint) -> Option<f64>| avg(pts.iter().filter_map(|p| f(p)).collect());
        out.push(MetricPoint {
            ts_ms: t,
            qps: pick(|p| p.qps),
            tps: pick(|p| p.tps),
            cache_hit_percent: pick(|p| p.cache_hit_percent),
            connections: pick(|p| p.connections),
            host_cpu_percent: pick(|p| p.host_cpu_percent),
            disk_latency_ms: pick(|p| p.disk_latency_ms),
        });
        t += bucket_ms;
    }
    out
}

// ---- DIAG04 空间 / 索引分析 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TableSpace {
    pub schema_name: String,
    pub table_name: String,
    pub data_bytes: u64,
    pub index_bytes: u64,
    #[serde(default)]
    pub free_bytes: u64,
    #[serde(default)]
    pub dead_rows: u64,
    #[serde(default)]
    pub approx_rows: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct IndexInfo {
    pub schema_name: String,
    pub table_name: String,
    pub index_name: String,
    /// 索引列（按序）；为空表示采集未拿到列信息，重复判断跳过
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub scans: Option<u64>,
    #[serde(default)]
    pub index_bytes: u64,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default)]
    pub is_unique: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpaceFinding {
    pub kind: String, // fragmentation | duplicate_index | low_use_index | unknown
    pub target: String,
    pub basis: String,
    pub suggestion: String,
}

/// 分析空间与索引。stats_reset_ms 为统计重置时刻（None=未知）：
/// 观察窗口不足 min_window_secs 时低使用率只报 unknown，不下结论。
pub fn analyze_space(
    tables: &[TableSpace],
    indexes: &[IndexInfo],
    stats_reset_ms: Option<i64>,
    now_ms: i64,
    min_window_secs: i64,
) -> Vec<SpaceFinding> {
    let mut out = Vec::new();
    for t in tables {
        let total = t.data_bytes + t.index_bytes + t.free_bytes;
        if total > 0 && t.free_bytes as f64 / total as f64 >= 0.3 && t.free_bytes >= 64 * 1024 * 1024 {
            out.push(SpaceFinding {
                kind: "fragmentation".into(),
                target: format!("{}.{}", t.schema_name, t.table_name),
                basis: format!(
                    "空闲/碎片 {} 字节，占总空间 {:.1}%",
                    t.free_bytes,
                    t.free_bytes as f64 / total as f64 * 100.0
                ),
                suggestion: "评估 OPTIMIZE TABLE / VACUUM FULL（需停机窗口）或重建表".into(),
            });
        }
        if t.approx_rows > 0 && t.dead_rows as f64 / (t.approx_rows + t.dead_rows) as f64 >= 0.2 {
            out.push(SpaceFinding {
                kind: "fragmentation".into(),
                target: format!("{}.{}", t.schema_name, t.table_name),
                basis: format!("死行 {} / 活行约 {}，占比偏高", t.dead_rows, t.approx_rows),
                suggestion: "检查 autovacuum 是否跟得上，必要时手动 VACUUM".into(),
            });
        }
    }
    // 疑似重复：同表同列序（或为另一索引列序前缀）且非主键/唯一
    for (i, a) in indexes.iter().enumerate() {
        if a.columns.is_empty() || a.is_primary || a.is_unique {
            continue;
        }
        for (j, b) in indexes.iter().enumerate() {
            if i == j || a.schema_name != b.schema_name || a.table_name != b.table_name {
                continue;
            }
            if b.columns.len() >= a.columns.len()
                && b.columns[..a.columns.len()] == a.columns[..]
                && (b.columns.len() > a.columns.len() || j < i)
            {
                out.push(SpaceFinding {
                    kind: "duplicate_index".into(),
                    target: format!("{}.{}.{}", a.schema_name, a.table_name, a.index_name),
                    basis: format!(
                        "列 ({}) 被索引 {} 的列 ({}) 覆盖",
                        a.columns.join(","),
                        b.index_name,
                        b.columns.join(",")
                    ),
                    suggestion: "确认无唯一约束/外键依赖后评估删除".into(),
                });
                break;
            }
        }
    }
    let window_secs = stats_reset_ms.map(|r| (now_ms - r) / 1000);
    for ix in indexes {
        if ix.is_primary {
            continue;
        }
        if let Some(0) = ix.scans {
            match window_secs {
                Some(w) if w >= min_window_secs => out.push(SpaceFinding {
                    kind: "low_use_index".into(),
                    target: format!("{}.{}.{}", ix.schema_name, ix.table_name, ix.index_name),
                    basis: format!("统计窗口 {w} 秒内扫描次数为 0（统计重置于 {stats_reset_ms:?}）"),
                    suggestion: "结合业务周期确认后评估删除，先观察一个完整业务周期".into(),
                }),
                _ => out.push(SpaceFinding {
                    kind: "unknown".into(),
                    target: format!("{}.{}.{}", ix.schema_name, ix.table_name, ix.index_name),
                    basis: match window_secs {
                        Some(w) => format!("扫描次数为 0，但观察窗口仅 {w} 秒，不足 {min_window_secs} 秒"),
                        None => "扫描次数为 0，但统计重置时间未知，观察窗口无法确定".into(),
                    },
                    suggestion: "延长观察窗口后再判断，不直接删除".into(),
                }),
            }
        }
    }
    out
}

// ---- DIAG05 复制 / 配置 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReplicationStatus {
    pub is_replica: bool,
    #[serde(default)]
    pub lag_secs: Option<f64>,
    #[serde(default)]
    pub lag_bytes: Option<u64>,
    #[serde(default)]
    pub state: String,
    /// 采集失败/权限不足原因；有值时 lag 不可信
    #[serde(default)]
    pub unknown_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConfigParam {
    pub name: String,
    pub value: String,
    /// 作用范围：global/session/postmaster/sighup/user 等原样保留
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub effective_at_ms: Option<i64>,
    #[serde(default)]
    pub needs_restart: bool,
    #[serde(default)]
    pub pending_restart: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConfigChange {
    pub name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub scope: String,
    pub needs_restart: bool,
    pub pending_restart: bool,
}

/// 两次配置快照 diff = 变更记录（新增/删除/改值）。
pub fn diff_config(old: &[ConfigParam], new: &[ConfigParam]) -> Vec<ConfigChange> {
    let old_map: HashMap<&str, &ConfigParam> = old.iter().map(|p| (p.name.as_str(), p)).collect();
    let new_map: HashMap<&str, &ConfigParam> = new.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut out = Vec::new();
    for (name, n) in &new_map {
        match old_map.get(name) {
            Some(o) if o.value == n.value => {}
            o => out.push(ConfigChange {
                name: name.to_string(),
                old_value: o.map(|p| p.value.clone()),
                new_value: Some(n.value.clone()),
                scope: n.scope.clone(),
                needs_restart: n.needs_restart,
                pending_restart: n.pending_restart,
            }),
        }
    }
    for (name, o) in &old_map {
        if !new_map.contains_key(name) {
            out.push(ConfigChange {
                name: name.to_string(),
                old_value: Some(o.value.clone()),
                new_value: None,
                scope: o.scope.clone(),
                needs_restart: o.needs_restart,
                pending_restart: false,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

// ---- DIAG06 健康报告 ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Known,
    /// 缺权限/采集失败：不能默认判健康
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HealthFinding {
    pub title: String,
    /// critical | warn | info
    pub severity: String,
    pub evidence: String,
    pub impact: String,
    pub suggestion: String,
    pub deduction: f64,
    #[serde(default = "known")]
    pub status: FindingStatus,
}
fn known() -> FindingStatus {
    FindingStatus::Known
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HealthReport {
    /// 仅按已知项扣分；未诊断（无 findings）为 None，不展示假满分（25）
    pub score: Option<f64>,
    /// healthy | attention | critical | unknown | not_diagnosed
    pub grade: String,
    pub diagnosed: bool,
    pub findings: Vec<HealthFinding>,
    pub unknown_count: usize,
    /// 评分依据（可展开）：每条扣分来源 + 未知项说明
    pub score_basis: Vec<String>,
}

pub fn health_report(findings: Vec<HealthFinding>) -> HealthReport {
    if findings.is_empty() {
        return HealthReport { score: None, grade: "not_diagnosed".into(),
            diagnosed: false, findings, unknown_count: 0,
            score_basis: vec!["尚未运行诊断或无采集数据，不评分".into()] };
    }
    let unknown_count = findings.iter().filter(|f| f.status == FindingStatus::Unknown).count();
    let mut score = 100.0f64;
    let mut basis = Vec::new();
    for f in &findings {
        if f.status == FindingStatus::Unknown {
            basis.push(format!("未知（不扣分、不可判健康）：{}——{}", f.title, f.evidence));
        } else if f.deduction > 0.0 {
            score -= f.deduction;
            basis.push(format!("-{}：{}（{}）", f.deduction, f.title, f.evidence));
        }
    }
    score = score.clamp(0.0, 100.0);
    let has_critical = findings
        .iter()
        .any(|f| f.status == FindingStatus::Known && f.severity == "critical");
    let grade = if has_critical || score < 60.0 {
        "critical"
    } else if unknown_count > 0 && score >= 90.0 {
        // 有未知项时最高只能到 unknown，绝不报 healthy
        "unknown"
    } else if score >= 90.0 {
        "healthy"
    } else {
        "attention"
    }
    .to_string();
    HealthReport { score: Some(score), grade, diagnosed: true, findings,
        unknown_count, score_basis: basis }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slow(digest: &str, count: u64, total: f64, avg: f64, rows: u64, last: Option<i64>) -> SlowQuery {
        SlowQuery {
            digest: digest.into(),
            sample_sql: "SELECT ?".into(),
            exec_count: count,
            total_ms: total,
            avg_ms: avg,
            rows_examined: rows,
            rows_sent: 1,
            first_seen_ms: None,
            last_seen_ms: last,
        }
    }

    #[test]
    fn diag01_rank_by_each_key_and_window() {
        let rows = vec![
            slow("a", 10, 500.0, 50.0, 100, Some(1000)),
            slow("b", 100, 300.0, 3.0, 9999, Some(2000)),
            slow("c", 1, 900.0, 900.0, 5, Some(99999)),
        ];
        assert_eq!(rank_slow(rows.clone(), SlowSort::TotalMs, None, 10)[0].digest, "c");
        assert_eq!(rank_slow(rows.clone(), SlowSort::ExecCount, None, 10)[0].digest, "b");
        assert_eq!(rank_slow(rows.clone(), SlowSort::RowsExamined, None, 10)[0].digest, "b");
        // 异常时间段 [0,5000] 排除 c
        let w = rank_slow(rows, SlowSort::AvgMs, Some((0, 5000)), 10);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].digest, "a");
    }

    #[test]
    fn diag02_sessions_chains_and_kill_plan() {
        let s = |id: &str, state: &str, txn: Option<u64>, by: &[&str]| DbSession {
            session_id: id.into(),
            user_name: "app".into(),
            host: "10.0.0.1".into(),
            database_name: "db".into(),
            state: state.into(),
            elapsed_secs: 0,
            txn_secs: txn,
            query_text: String::new(),
            blocked_by: by.iter().map(|x| x.to_string()).collect(),
        };
        let sessions = vec![
            s("1", "active", Some(3600), &[]),
            s("2", "active", Some(10), &["1"]),
            s("3", "idle in transaction", Some(7200), &["2"]),
            s("4", "sleep", None, &[]),
        ];
        let sum = summarize_sessions(&sessions, 1800);
        assert_eq!((sum.total, sum.active, sum.idle), (4, 2, 2));
        assert_eq!(sum.long_transactions, vec!["1", "3"]);
        let chains = blocking_chains(&sessions);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].root_session, "1");
        assert_eq!(chains[0].waiting_sessions, vec!["2", "3"]);
        assert_eq!(chains[0].max_depth, 2);
        // 环
        let cyc = vec![s("1", "active", None, &["2"]), s("2", "active", None, &["1"])];
        assert!(blocking_chains(&cyc)[0].has_cycle);
        // 终止计划：区分查询/连接、身份复核、注入拒绝
        let p = kill_plan(DiagEngine::Mysql, "42", KillMode::Query).unwrap();
        assert_eq!(p.kill_sql, "KILL QUERY 42");
        assert!(p.recheck_sql.contains("WHERE ID = 42"));
        let p = kill_plan(DiagEngine::Postgres, "42", KillMode::Connection).unwrap();
        assert!(p.kill_sql.contains("pg_terminate_backend(42)"));
        assert!(kill_plan(DiagEngine::Mysql, "1; DROP TABLE t", KillMode::Query).is_err());
    }

    #[test]
    fn diag03_align_keeps_gaps_blank() {
        let pts = vec![
            MetricPoint { ts_ms: 0, qps: Some(10.0), host_cpu_percent: Some(50.0), ..Default::default() },
            MetricPoint { ts_ms: 500, qps: Some(20.0), ..Default::default() },
            MetricPoint { ts_ms: 3000, qps: Some(30.0), disk_latency_ms: Some(2.0), ..Default::default() },
        ];
        let aligned = align_metrics(&pts, 0, 3000, 1000);
        assert_eq!(aligned.len(), 4);
        assert_eq!(aligned[0].qps, Some(15.0));
        assert_eq!(aligned[1].qps, None, "缺失采样必须空白不插值");
        assert_eq!(aligned[3].disk_latency_ms, Some(2.0));
    }

    #[test]
    fn diag04_space_index_findings_with_window() {
        let tables = vec![TableSpace {
            schema_name: "app".into(), table_name: "orders".into(),
            data_bytes: 100 << 20, index_bytes: 10 << 20, free_bytes: 80 << 20,
            dead_rows: 0, approx_rows: 1000,
        }];
        let ix = |name: &str, cols: &[&str], scans: Option<u64>| IndexInfo {
            schema_name: "app".into(), table_name: "orders".into(), index_name: name.into(),
            columns: cols.iter().map(|c| c.to_string()).collect(), scans,
            index_bytes: 1024, is_primary: false, is_unique: false,
        };
        let indexes = vec![
            ix("idx_user", &["user_id"], Some(0)),
            ix("idx_user_time", &["user_id", "created_at"], Some(500)),
            ix("idx_status", &["status"], Some(0)),
        ];
        // 窗口足够：重复 + 低使用率
        let f = analyze_space(&tables, &indexes, Some(0), 10 * 86400 * 1000, 7 * 86400);
        assert!(f.iter().any(|x| x.kind == "fragmentation"));
        assert!(f.iter().any(|x| x.kind == "duplicate_index" && x.target.contains("idx_user") && !x.target.contains("time")));
        assert!(f.iter().any(|x| x.kind == "low_use_index" && x.target.contains("idx_status")));
        // 窗口未知：低使用率降级 unknown
        let f2 = analyze_space(&[], &indexes, None, 1000, 7 * 86400);
        assert!(f2.iter().all(|x| x.kind != "low_use_index"));
        assert!(f2.iter().any(|x| x.kind == "unknown"));
    }

    #[test]
    fn diag05_config_diff_and_queries_exist() {
        let p = |n: &str, v: &str, restart: bool| ConfigParam {
            name: n.into(), value: v.into(), scope: "postmaster".into(), source: "file".into(),
            effective_at_ms: None, needs_restart: restart, pending_restart: restart,
        };
        let changes = diff_config(
            &[p("max_connections", "100", true), p("old_param", "1", false)],
            &[p("max_connections", "200", true), p("new_param", "2", false)],
        );
        assert_eq!(changes.len(), 3);
        let mc = changes.iter().find(|c| c.name == "max_connections").unwrap();
        assert_eq!(mc.old_value.as_deref(), Some("100"));
        assert!(mc.needs_restart && mc.pending_restart);
        for engine in [DiagEngine::Mysql, DiagEngine::Postgres] {
            for section in ["slow", "sessions", "metrics", "space", "replication", "config"] {
                assert!(!diag_queries(engine, section).is_empty(), "{engine:?} {section}");
            }
        }
        assert!(diag_queries(DiagEngine::Mysql, "nope").is_empty());
        assert_eq!(DiagEngine::from_kind("sqlite"), None);
    }

    #[test]
    fn diag06_unknown_never_healthy() {
        let f = |sev: &str, ded: f64, st: FindingStatus| HealthFinding {
            title: "t".into(), severity: sev.into(), evidence: "e".into(),
            impact: "i".into(), suggestion: "s".into(), deduction: ded, status: st,
        };
        let r = health_report(vec![f("info", 0.0, FindingStatus::Unknown)]);
        assert_eq!(r.grade, "unknown");
        assert_eq!(r.score, Some(100.0));
        assert_eq!(r.unknown_count, 1);
        assert!(!r.score_basis.is_empty());
        let r = health_report(vec![f("warn", 20.0, FindingStatus::Known)]);
        assert_eq!(r.grade, "attention");
        assert_eq!(r.score, Some(80.0));
        let r = health_report(vec![f("critical", 5.0, FindingStatus::Known)]);
        assert_eq!(r.grade, "critical");
        let empty = health_report(vec![]);
        assert_eq!(empty.grade, "not_diagnosed");
        assert_eq!(empty.score, None);
        assert!(!empty.diagnosed);
    }
}
