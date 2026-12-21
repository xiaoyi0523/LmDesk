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
}
impl Default for AuditEntry {
    fn default() -> Self { Self { id: String::new(), created_at: 0, project: String::new(),
        asset_id: String::new(), asset_name: String::new(), env: String::new(),
        target: String::new(), entrypoint: String::new(), action: String::new(),
        result: AuditResult::Completed, task_id: String::new(), detail: String::new() } }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuditFilter {
    #[serde(default)] pub from: Option<i64>, #[serde(default)] pub to: Option<i64>,
    #[serde(default)] pub project: String, #[serde(default)] pub target: String,
    #[serde(default)] pub entrypoint: String, #[serde(default)] pub result: String,
    #[serde(default)] pub task_id: String, #[serde(default)] pub limit: usize,
}

const SECRET_KEYS: &[&str] = &["password","passwd","pwd","token","secret","api_key",
    "apikey","authorization","private_key","credential","密码","令牌","密钥"];

/// 脱敏任意文本：key=value / "key":"value" / Bearer xxx / sk-xxx 形态。
pub fn redact_text(input: &str) -> String {
    let mut out = input.to_string();
    for key in SECRET_KEYS {
        // 逐个定位键名（大小写不敏感近似：同时处理原样与首字母大写）
        for variant in [key.to_string(), capitalize(key)] {
            let mut search_from = 0;
            while let Some(pos) = out[search_from..].find(&variant) {
                let start = search_from + pos + variant.len();
                let rest = &out[start..];
                let sep_len = rest.len() - rest.trim_start_matches(['"', '\'', ' ', ':', '=']).len();
                let val_start = start + sep_len;
                let val_end = out[val_start..].find(['"', '\'', ' ', ',', ';', '\n', '}'])
                    .map(|i| val_start + i).unwrap_or(out.len());
                if val_end > val_start {
                    out.replace_range(val_start..val_end, "***");
                    search_from = val_start + 3;
                } else { break; }
            }
        }
    }
    for marker in ["Bearer ", "bearer ", "sk-"] {
        let mut from = 0;
        while let Some(pos) = out[from..].find(marker) {
            let start = from + pos + marker.len();
            let end = out[start..].find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                .map(|i| start + i).unwrap_or(out.len());
            if end > start { out.replace_range(start..end, "***"); from = start + 3; }
            else { break; }
        }
    }
    out
}
fn capitalize(s: &str) -> String {
    let mut c = s.chars(); match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(), None => String::new() }
}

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
           updated_at INTEGER NOT NULL DEFAULT 0);")?;
    Ok(())
}

impl AssetStore {
    pub fn audit_append(&self, mut entry: AuditEntry) -> Result<AuditEntry> {
        ensure_safety_tables(&self.conn)?;
        if entry.id.trim().is_empty() { entry.id = uuid::Uuid::new_v4().to_string(); }
        if entry.created_at == 0 { entry.created_at = now_secs(); }
        entry.detail = redact_text(&entry.detail);
        entry.action = redact_text(&entry.action);
        self.conn.execute(
            "INSERT OR REPLACE INTO audit_log(id,created_at,project,asset_id,asset_name,env,\
             target,entrypoint,action,result,task_id,detail) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![entry.id, entry.created_at, entry.project, entry.asset_id,
                entry.asset_name, entry.env, entry.target, entry.entrypoint,
                entry.action, entry.result.as_str(), entry.task_id, entry.detail])?;
        Ok(entry)
    }
    pub fn audit_list(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>> {
        ensure_safety_tables(&self.conn)?;
        let limit = if filter.limit == 0 { 200 } else { filter.limit.min(1000) };
        let mut sql = String::from(
            "SELECT id,created_at,project,asset_id,asset_name,env,target,entrypoint,\
             action,result,task_id,detail FROM audit_log WHERE 1=1");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        let mut add = |sql: &mut String, clause: &str, v: rusqlite::types::Value| {
            sql.push_str(clause); vals.push(v);
        };
        if let Some(f) = filter.from { add(&mut sql, " AND created_at>=?", f.into()); }
        if let Some(t) = filter.to { add(&mut sql, " AND created_at<=?", t.into()); }
        for (col, v) in [("project",&filter.project),("entrypoint",&filter.entrypoint),
                         ("result",&filter.result),("task_id",&filter.task_id)] {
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
        sql.push_str(" ORDER BY created_at DESC, rowid DESC LIMIT ?");
        vals.push((limit as i64).into());
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(vals.iter()), |r| {
            Ok(AuditEntry { id: r.get(0)?, created_at: r.get(1)?, project: r.get(2)?,
                asset_id: r.get(3)?, asset_name: r.get(4)?, env: r.get(5)?,
                target: r.get(6)?, entrypoint: r.get(7)?, action: r.get(8)?,
                result: AuditResult::parse(&r.get::<_, String>(9)?),
                task_id: r.get(10)?, detail: r.get(11)? })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// 清理早于 cutoff 的审计（返回删除条数）。
    pub fn audit_prune(&self, cutoff: i64) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute("DELETE FROM audit_log WHERE created_at<?1", params![cutoff])?)
    }
}
