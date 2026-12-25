//! SAFE04 操作审计：落连接库 audit_log 表（懒建表，开发阶段不做旧库兼容分支）。
//! 详情写入前脱敏：敏感键名与常见密钥形态一律替换为 ***。
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditResult { Completed, Partial, Failed, Cancelled, Unknown }
impl AuditResult {
    pub fn as_str(&self) -> &'static str {
        match self { Self::Completed=>"completed",Self::Partial=>"partial",
            Self::Failed=>"failed",Self::Cancelled=>"cancelled",Self::Unknown=>"unknown" }
    }
    pub fn parse(s: &str) -> Self {
        match s { "partial"=>Self::Partial,"failed"=>Self::Failed,
            "cancelled"=>Self::Cancelled,"unknown"=>Self::Unknown,_=>Self::Completed }
    }
    pub fn label(&self) -> &'static str {
        match self { Self::Completed=>"已完成",Self::Partial=>"部分成功",
            Self::Failed=>"失败",Self::Cancelled=>"已取消",Self::Unknown=>"结果未知" }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    #[serde(default)] pub id: String,
    #[serde(default)] pub created_at: i64,
    #[serde(default)] pub project: String,
    #[serde(default)] pub asset_id: String,
    #[serde(default)] pub asset_name: String,
    #[serde(default)] pub env: String,
    #[serde(default)] pub target: String,
    /// 入口：sql/table/sync/redis/file/docker/ai/terminal/schedule…
    #[serde(default)] pub entrypoint: String,
    #[serde(default)] pub action: String,
    pub result: AuditResult,
    #[serde(default)] pub task_id: String,
    #[serde(default)] pub detail: String,
    /// 场景链来源（阶段 3 意图审计）：module:label，可按 source 查。
    #[serde(default)] pub source: String,
}
impl Default for AuditEntry {
    fn default() -> Self { Self { id: String::new(), created_at: 0, project: String::new(),
        asset_id: String::new(), asset_name: String::new(), env: String::new(),
        target: String::new(), entrypoint: String::new(), action: String::new(),
        result: AuditResult::Completed, task_id: String::new(), detail: String::new(),
        source: String::new() } }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuditFilter {
    #[serde(default)] pub from: Option<i64>, #[serde(default)] pub to: Option<i64>,
    #[serde(default)] pub project: String, #[serde(default)] pub target: String,
    #[serde(default)] pub entrypoint: String, #[serde(default)] pub result: String,
    #[serde(default)] pub task_id: String, #[serde(default)] pub limit: usize,
    #[serde(default)] pub offset: usize, #[serde(default)] pub asset_id: String,
    #[serde(default)] pub source: String,
    /// 按审计行 id 精确定位（A04 证据跳转）。
    #[serde(default)] pub id: String,
}

const SECRET_KEYS: &[&str] = &["password","passwd","pwd","token","secret","api_key",
    "apikey","authorization","private_key","credential","密码","令牌","密钥"];

/// 脱敏任意文本：统一走 guard 脱敏引擎（34/38）。
pub fn redact_text(input: &str) -> String { crate::guard::redact_str(input) }
pub(crate) fn ensure_safety_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS audit_log(
           id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, project TEXT NOT NULL DEFAULT '',
           asset_id TEXT NOT NULL DEFAULT '', asset_name TEXT NOT NULL DEFAULT '',
           env TEXT NOT NULL DEFAULT '', target TEXT NOT NULL DEFAULT '',
           entrypoint TEXT NOT NULL DEFAULT '', action TEXT NOT NULL DEFAULT '',
           result TEXT NOT NULL, task_id TEXT NOT NULL DEFAULT '', detail TEXT NOT NULL DEFAULT '');
         CREATE INDEX IF NOT EXISTS idx_audit_time ON audit_log(created_at DESC);
         CREATE INDEX IF NOT EXISTS idx_audit_task ON audit_log(task_id);
         CREATE TABLE IF NOT EXISTS task_records(
           id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL DEFAULT '',
           source TEXT NOT NULL DEFAULT '', project TEXT NOT NULL DEFAULT '',
           asset_id TEXT NOT NULL DEFAULT '', target TEXT NOT NULL DEFAULT '',
           status TEXT NOT NULL, progress REAL NOT NULL DEFAULT 0,
           started_at INTEGER NOT NULL DEFAULT 0, finished_at INTEGER NOT NULL DEFAULT 0,
           error TEXT NOT NULL DEFAULT '', detail TEXT NOT NULL DEFAULT '',
           supports_pause INTEGER NOT NULL DEFAULT 0, supports_cancel INTEGER NOT NULL DEFAULT 1,
           supports_retry INTEGER NOT NULL DEFAULT 0, is_write INTEGER NOT NULL DEFAULT 0,
           resume_offset INTEGER);
         CREATE INDEX IF NOT EXISTS idx_tasks_status ON task_records(status, started_at DESC);
         CREATE TABLE IF NOT EXISTS schedules(
           id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL,
           payload TEXT NOT NULL DEFAULT '{}', enabled INTEGER NOT NULL DEFAULT 1,
           updated_at INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS schedule_queue(
           occurrence_id TEXT PRIMARY KEY, schedule_id TEXT NOT NULL DEFAULT '',
           trigger TEXT NOT NULL DEFAULT 'time',
           extra_enc TEXT NOT NULL DEFAULT '', queued_at INTEGER NOT NULL DEFAULT 0,
           claim_token TEXT NOT NULL DEFAULT '', claimed_at INTEGER NOT NULL DEFAULT 0,
           lease_until INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS schedule_active_runs(
           run_id TEXT PRIMARY KEY, schedule_id TEXT NOT NULL DEFAULT '',
           owner_token TEXT NOT NULL DEFAULT '', heartbeat_at INTEGER NOT NULL DEFAULT 0,
           lease_until INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS idx_schedule_active_lease
           ON schedule_active_runs(schedule_id, lease_until);
         CREATE TABLE IF NOT EXISTS guard_state(
           key TEXT PRIMARY KEY, version INTEGER NOT NULL,
           updated_at INTEGER NOT NULL DEFAULT 0, value_enc TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS task_secrets(
           ref_id TEXT PRIMARY KEY, owner_kind TEXT NOT NULL,
           owner_id TEXT NOT NULL, field_path TEXT NOT NULL,
           version INTEGER NOT NULL DEFAULT 1, value_enc TEXT NOT NULL,
           created_at INTEGER NOT NULL DEFAULT 0,
           updated_at INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS idx_task_secrets_owner
           ON task_secrets(owner_kind, owner_id);
         CREATE TABLE IF NOT EXISTS schedule_occurrences(
           schedule_id TEXT NOT NULL, scheduled_at INTEGER NOT NULL,
           status TEXT NOT NULL, run_id TEXT NOT NULL DEFAULT '',
           owner_token TEXT NOT NULL DEFAULT '',
           dispatch_state TEXT NOT NULL DEFAULT 'not_dispatched',
           created_at INTEGER NOT NULL DEFAULT 0,
           updated_at INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY(schedule_id, scheduled_at));
         CREATE TABLE IF NOT EXISTS schedule_occurrence_cursor(
           schedule_id TEXT PRIMARY KEY, cursor INTEGER NOT NULL DEFAULT 0);")?;
    // 审计链式哈希 + 任务 payload/日志/尝试 列（幂等补列）
    for (table, col, ddl) in [
        ("audit_log","prev_hash","ALTER TABLE audit_log ADD COLUMN prev_hash TEXT NOT NULL DEFAULT ''"),
        ("audit_log","hash","ALTER TABLE audit_log ADD COLUMN hash TEXT NOT NULL DEFAULT ''"),
        ("audit_log","source","ALTER TABLE audit_log ADD COLUMN source TEXT NOT NULL DEFAULT ''"),
        ("task_records","payload","ALTER TABLE task_records ADD COLUMN payload TEXT NOT NULL DEFAULT '{}'"),
        ("task_records","log","ALTER TABLE task_records ADD COLUMN log TEXT NOT NULL DEFAULT ''"),
        ("task_records","attempt","ALTER TABLE task_records ADD COLUMN attempt INTEGER NOT NULL DEFAULT 1"),
        ("task_records","parent_id","ALTER TABLE task_records ADD COLUMN parent_id TEXT NOT NULL DEFAULT ''"),
        ("task_records","schedule_id","ALTER TABLE task_records ADD COLUMN schedule_id TEXT NOT NULL DEFAULT ''"),
        ("task_records","owner_token","ALTER TABLE task_records ADD COLUMN owner_token TEXT NOT NULL DEFAULT ''"),
    ] {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name=?2",
            params![table, col], |r| r.get(0)).unwrap_or(0);
        if exists == 0 { conn.execute(ddl, [])?; }
    }
    // schedule_id 列补齐后才能建索引（旧库/新库首建时列尚不存在）
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_schedule_status \
         ON task_records(schedule_id, status);\
         CREATE INDEX IF NOT EXISTS idx_tasks_source_schedule_status_started \
         ON task_records(source, schedule_id, status, started_at DESC);\
         CREATE INDEX IF NOT EXISTS idx_tasks_source_schedule_started \
         ON task_records(source, schedule_id, started_at DESC);")?;
    // S17：旧队列以 schedule_id 为主键（一任务一行、不同 payload 被合并丢弃），
    // 迁移为逐 occurrence 一行，保留已有排队项不丢。
    let has_occurrence: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('schedule_queue') \
         WHERE name='occurrence_id'", [], |r| r.get(0)).unwrap_or(0);
    if has_occurrence == 0 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE schedule_queue_new(
               occurrence_id TEXT PRIMARY KEY, schedule_id TEXT NOT NULL DEFAULT '',
               trigger TEXT NOT NULL DEFAULT 'time',
               extra_enc TEXT NOT NULL DEFAULT '', queued_at INTEGER NOT NULL DEFAULT 0,
               claim_token TEXT NOT NULL DEFAULT '', claimed_at INTEGER NOT NULL DEFAULT 0,
               lease_until INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0);
             INSERT INTO schedule_queue_new(occurrence_id,schedule_id,trigger,extra_enc,\
               queued_at,claim_token,claimed_at,lease_until,attempts)
               SELECT schedule_id || ':legacy:' || rowid, schedule_id, trigger, extra_enc,\
                 queued_at, claim_token, claimed_at, lease_until, attempts
               FROM schedule_queue;
             DROP TABLE schedule_queue;
             ALTER TABLE schedule_queue_new RENAME TO schedule_queue;
             COMMIT;")?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_schedule_queue_schedule \
         ON schedule_queue(schedule_id, queued_at);")?;
    // A02：诊断按资产/结果/时间下推查询的复合索引，避免全局截取后过滤
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_audit_asset_result_time \
         ON audit_log(asset_id, result, created_at DESC);\
         CREATE INDEX IF NOT EXISTS idx_tasks_asset_status_event \
         ON task_records(asset_id, status, finished_at DESC, started_at DESC);")?;
    Ok(())
}

/// 审计链哈希：source 非空时纳入公式；为空沿用旧公式，
/// 旧记录（source 列补齐前）校验不误报。
fn audit_hash(prev: &str, id: &str, at: i64, entrypoint: &str,
    action: &str, result: &str, detail: &str, source: &str) -> String {
    if source.is_empty() {
        crate::guard::fnv_hex(format!(
            "{prev}|{id}|{at}|{entrypoint}|{action}|{result}|{detail}")
            .as_bytes())
    } else {
        crate::guard::fnv_hex(format!(
            "{prev}|{id}|{at}|{entrypoint}|{action}|{result}|{detail}|{source}")
            .as_bytes())
    }
}

impl AssetStore {
    pub fn audit_append(&self, mut entry: AuditEntry) -> Result<AuditEntry> {
        ensure_safety_tables(&self.conn)?;
        if entry.id.trim().is_empty() { entry.id = uuid::Uuid::new_v4().to_string(); }
        if entry.created_at == 0 { entry.created_at = now_secs(); }
        let custom = self.custom_redact_rules();
        entry.detail = crate::guard::redact_full(&entry.detail, &custom).0;
        entry.action = crate::guard::redact_full(&entry.action, &custom).0;
        entry.target = crate::guard::redact_full(&entry.target, &custom).0;
        let prev_hash: String = self.conn.query_row(
            "SELECT hash FROM audit_log ORDER BY rowid DESC LIMIT 1", [],
            |r| r.get(0)).unwrap_or_default();
        let hash = audit_hash(&prev_hash, &entry.id, entry.created_at,
            &entry.entrypoint, &entry.action, entry.result.as_str(),
            &entry.detail, &entry.source);
        self.conn.execute(
            "INSERT OR REPLACE INTO audit_log(id,created_at,project,asset_id,asset_name,env,\
             target,entrypoint,action,result,task_id,detail,prev_hash,hash,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![entry.id, entry.created_at, entry.project, entry.asset_id,
                entry.asset_name, entry.env, entry.target, entry.entrypoint,
                entry.action, entry.result.as_str(), entry.task_id, entry.detail,
                prev_hash, hash, entry.source])?;
        Ok(entry)
    }
    pub fn audit_list(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>> {
        ensure_safety_tables(&self.conn)?;
        let limit = if filter.limit == 0 { 200 } else { filter.limit.min(1000) };
        let mut sql = String::from(
            "SELECT id,created_at,project,asset_id,asset_name,env,target,entrypoint,\
             action,result,task_id,detail,source FROM audit_log WHERE 1=1");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        let mut add = |sql: &mut String, clause: &str, v: rusqlite::types::Value| {
            sql.push_str(clause); vals.push(v);
        };
        if let Some(f) = filter.from { add(&mut sql, " AND created_at>=?", f.into()); }
        if let Some(t) = filter.to { add(&mut sql, " AND created_at<=?", t.into()); }
        for (col, v) in [("project",&filter.project),("entrypoint",&filter.entrypoint),
                         ("result",&filter.result),("task_id",&filter.task_id),
                         ("asset_id",&filter.asset_id),("source",&filter.source),
                         ("id",&filter.id)] {
            if !v.trim().is_empty() {
                add(&mut sql, &format!(" AND {col}=?"), v.trim().to_string().into());
            }
        }
        if !filter.target.trim().is_empty() {
            add(&mut sql, " AND (target LIKE ? OR asset_name LIKE ? OR asset_id=?)",
                format!("%{}%", filter.target.trim()).into());
            vals.push(format!("%{}%", filter.target.trim()).into());
            vals.push(filter.target.trim().to_string().into());
        }
        sql.push_str(" ORDER BY created_at DESC, rowid DESC LIMIT ? OFFSET ?");
        vals.push((limit as i64).into());
        vals.push((filter.offset as i64).into());
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(vals.iter()), |r| {
            Ok(AuditEntry { id: r.get(0)?, created_at: r.get(1)?, project: r.get(2)?,
                asset_id: r.get(3)?, asset_name: r.get(4)?, env: r.get(5)?,
                target: r.get(6)?, entrypoint: r.get(7)?, action: r.get(8)?,
                result: AuditResult::parse(&r.get::<_, String>(9)?),
                task_id: r.get(10)?, detail: r.get(11)?, source: r.get(12)? })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    pub fn audit_count(&self, filter: &AuditFilter) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        let mut sql = String::from("SELECT COUNT(*) FROM audit_log WHERE 1=1");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(f) = filter.from { sql.push_str(" AND created_at>=?"); vals.push(f.into()); }
        if let Some(t) = filter.to { sql.push_str(" AND created_at<=?"); vals.push(t.into()); }
        for (col, v) in [("project",&filter.project),("entrypoint",&filter.entrypoint),
                         ("result",&filter.result),("task_id",&filter.task_id),
                         ("asset_id",&filter.asset_id),("source",&filter.source),
                         ("id",&filter.id)] {
            if !v.trim().is_empty() {
                sql.push_str(&format!(" AND {col}=?"));
                vals.push(v.trim().to_string().into());
            }
        }
        if !filter.target.trim().is_empty() {
            sql.push_str(" AND (target LIKE ? OR asset_name LIKE ? OR asset_id=?)");
            vals.push(format!("%{}%", filter.target.trim()).into());
            vals.push(format!("%{}%", filter.target.trim()).into());
            vals.push(filter.target.trim().to_string().into());
        }
        let n: i64 = self.conn.query_row(&sql,
            rusqlite::params_from_iter(vals.iter()), |r| r.get(0))?;
        Ok(n as usize)
    }
    /// 链式哈希校验（40）：返回首个被篡改的审计 id，None=完好。
    pub fn audit_verify_chain(&self) -> Result<Option<String>> {
        ensure_safety_tables(&self.conn)?;
        let mut stmt = self.conn.prepare("SELECT id,created_at,entrypoint,action,result,detail,prev_hash,hash,source FROM audit_log ORDER BY rowid ASC")?;
        let rows = stmt.query_map([], |r| Ok((
            r.get::<_,String>(0)?, r.get::<_,i64>(1)?, r.get::<_,String>(2)?,
            r.get::<_,String>(3)?, r.get::<_,String>(4)?, r.get::<_,String>(5)?,
            r.get::<_,String>(6)?, r.get::<_,String>(7)?,
            r.get::<_,String>(8)?)))?
            .collect::<std::result::Result<Vec<_>,_>>()?;
        let mut prev = String::new();
        for (id, at, ep, action, result, detail, ph, hash, source) in rows {
            if hash.is_empty() { continue; } // 链启用前旧记录跳过
            if ph != prev { return Ok(Some(id)); }
            let expect = audit_hash(&ph, &id, at, &ep, &action, &result,
                &detail, &source);
            if expect != hash { return Ok(Some(id)); }
            prev = hash;
        }
        Ok(None)
    }
    /// 清理早于 cutoff 的审计（返回删除条数）。
    pub fn audit_prune(&self, cutoff: i64) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute("DELETE FROM audit_log WHERE created_at<?1", params![cutoff])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_center::{TaskRecord, TaskStatus};
    use std::path::Path;

    fn store() -> AssetStore {
        AssetStore::open(Path::new(":memory:"), "pw").unwrap()
    }

    fn audit(id: &str, asset: &str, at: i64, result: AuditResult) -> AuditEntry {
        AuditEntry {
            id: id.into(),
            created_at: at,
            asset_id: asset.into(),
            entrypoint: "sql".into(),
            action: "query".into(),
            result,
            ..Default::default()
        }
    }

    #[test]
    fn audit_pushdown_ignores_noisy_neighbor() {
        // A02：B 的 501 条较新成功记录不得挤掉 A 窗内失败审计
        let store = store();
        store.audit_append(audit("a-fail", "A", 1_000, AuditResult::Failed)).unwrap();
        // 噪声行直插（绕过逐条脱敏/链哈希，查询口径不变，避免测试过慢）
        ensure_safety_tables(&store.conn).unwrap();
        for i in 0..501 {
            store.conn.execute(
                "INSERT INTO audit_log(id,created_at,asset_id,entrypoint,action,result) \
                 VALUES(?1,?2,'B','sql','query','completed')",
                params![format!("b-{i}"), 2_000 + i],
            ).unwrap();
        }
        let filter = AuditFilter {
            from: Some(500),
            to: Some(1_500),
            result: "failed".into(),
            asset_id: "A".into(),
            limit: 21,
            ..Default::default()
        };
        let rows = store.audit_list(&filter).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "a-fail");
        assert_eq!(store.audit_count(&filter).unwrap(), 1);
        // 按 id 精确定位（A04）
        let by_id = AuditFilter { id: "a-fail".into(), limit: 1, ..Default::default() };
        assert_eq!(store.audit_list(&by_id).unwrap()[0].asset_id, "A");
        // 边界：499/500/501 条同条件时 count 如实、limit 截断可判
        for i in 0..500 {
            store.conn.execute(
                "INSERT INTO audit_log(id,created_at,asset_id,entrypoint,action,result) \
                 VALUES(?1,1100,'A','sql','query','failed')",
                params![format!("a-{i}")],
            ).unwrap();
        }
        assert_eq!(store.audit_count(&filter).unwrap(), 501);
        assert_eq!(store.audit_list(&filter).unwrap().len(), 21);
    }

    #[test]
    fn task_window_pushdown_and_unknown_time() {
        // A01/A02：跨窗任务按结束时刻入窗；时间未知单独返回；
        // B 的 201 条较新任务不改变 A 的事实。
        let store = store();
        let mut past = TaskRecord::new("backup", "past");
        past.id = "past".into();
        past.asset_id = "A".into();
        past.status = TaskStatus::Failed;
        past.started_at = 100; // 窗外开始
        past.finished_at = 1_000; // 窗内结束
        store.task_upsert(past).unwrap();
        let mut unknown = TaskRecord::new("backup", "unknown-time");
        unknown.id = "unknown-time".into();
        unknown.asset_id = "A".into();
        unknown.status = TaskStatus::Failed;
        store.task_upsert(unknown).unwrap();
        for i in 0..201 {
            let mut t = TaskRecord::new("backup", "noise");
            t.id = format!("b-{i}");
            t.asset_id = "B".into();
            t.status = TaskStatus::Failed;
            t.started_at = 5_000 + i;
            t.finished_at = 5_100 + i;
            store.task_upsert(t).unwrap();
        }
        let (rows, total, unknown_rows, unknown_total) = store
            .task_query_window(&["A".into()], &["failed", "partial", "unknown"], 500, 1_500, 21)
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(rows[0].id, "past");
        assert_eq!(unknown_total, 1);
        assert_eq!(unknown_rows[0].id, "unknown-time");
        // 窗口边界含起止
        let (_, total, _, _) = store
            .task_query_window(&["A".into()], &["failed"], 1_000, 1_000, 21)
            .unwrap();
        assert_eq!(total, 1);
    }
}
