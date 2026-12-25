//! 持久化层（路线 5.4/5.5）：RunJournal、知识库、用量账本。
//! 数据目录下 JSON 文件，原子写（临时文件 + rename）；进程内全局锁
//! 串行化读-改-写。SQLite/FTS 为后续演进，接口保持不变。

use super::policy::UsageRecord;
use super::redact::redact_outbound;
use super::types::{RunRecord, RunStatus};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static STORE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => {
            serde_json::from_str(&text).map_err(|e| format!("{} 数据损坏：{e}", path.display()))
        }
        Ok(_) => Ok(T::default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("读取 {} 失败：{e}", path.display())),
    }
}

/// 私有落盘（A07）：临时文件创建时即 0600（Unix），权限设置失败
/// 明确报错不静默降级；写完复核模式再 rename。非 Unix 靠用户目录
/// ACL，不假装校验（真机验收边界）。
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建数据目录 {} 失败：{e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("落盘 {} 失败：{e}", path.display()))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(path)
        .map_err(|e| format!("创建 {} 失败：{e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // 已存在的临时文件可能带旧宽松权限：写入内容前先收紧并复核
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("设置 {} 私有权限失败：{e}", path.display()))?;
        let mode = f
            .metadata()
            .map_err(|e| format!("复核 {} 权限失败：{e}", path.display()))?
            .permissions()
            .mode();
        if mode & 0o777 != 0o600 {
            return Err(format!(
                "{} 权限应为 0600，当前 {:o}，拒绝写入",
                path.display(),
                mode & 0o777
            ));
        }
    }
    f.write_all(bytes)
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

/// 落盘字段最小化（A07）：选区摘录不落盘；证据标题/详情、事件
/// payload、计划参数中的字符串一律过脱敏器；evidence_refs 只保留
/// 类型化引用形态（kind:id），自由文本（如错误摘要）不进日志。
fn sanitize_run_for_disk(run: &mut RunRecord) {
    run.context.selection.excerpt = None;
    run.context.evidence_refs.retain(|r| {
        let mut parts = r.splitn(2, ':');
        match (parts.next(), parts.next()) {
            (Some(kind), Some(id)) => {
                !kind.is_empty()
                    && kind.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                    && !id.is_empty()
                    && id.len() <= 200
                    && !id.contains(char::is_whitespace)
            }
            _ => false,
        }
    });
    for ev in &mut run.evidence {
        ev.title = redact_outbound(&ev.title).0;
        ev.detail = redact_outbound(&ev.detail).0;
    }
    for event in &mut run.events {
        event.message = redact_outbound(&event.message).0;
        redact_json_strings(&mut event.payload);
    }
    if let Some(proposal) = &mut run.proposal {
        for step in &mut proposal.steps {
            redact_json_strings(&mut step.params);
        }
    }
    if let Some(diag) = &mut run.diagnosis {
        diag.summary = redact_outbound(&diag.summary).0;
    }
}

fn redact_json_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => *text = redact_outbound(text).0,
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact_json_strings),
        serde_json::Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if ["password", "token", "secret", "api_key", "authorization", "credential"]
                    .iter()
                    .any(|k| lower.contains(k))
                    && !lower.ends_with("secret_ref")
                {
                    *item = serde_json::Value::String("***".to_string());
                } else {
                    redact_json_strings(item);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- RunJournal

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RunStore {
    runs: Vec<RunRecord>,
}

/// Agent 运行日志：run→事件(seq)→证据→诊断→计划全量持久化。
#[derive(Debug, Clone)]
pub struct RunJournal {
    path: PathBuf,
}

impl RunJournal {
    /// dir 为数据目录，文件落在 dir/ai-fusion/runs.json。
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("ai-fusion").join("runs.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn create(&self, mut run: RunRecord) -> Result<RunRecord, String> {
        let _guard = lock();
        let mut store: RunStore = read_json(&self.path)?;
        if store.runs.iter().any(|r| r.id == run.id) {
            return Err(format!("run 已存在：{}", run.id));
        }
        sanitize_run_for_disk(&mut run);
        run.revision = 1;
        store.runs.push(run.clone());
        // 容量清理（A06）：只淘汰终态记录，活跃记录永不参与清理；
        // 活跃记录超过 500 时如实超限保留，不丢正在执行的 run。
        if store.runs.len() > 500 {
            let mut excess = store.runs.len() - 500;
            store.runs.retain(|r| {
                if excess > 0 && r.status.is_terminal() {
                    excess -= 1;
                    false
                } else {
                    true
                }
            });
        }
        write_json(&self.path, &store)?;
        Ok(run)
    }

    pub fn get(&self, run_id: &str) -> Result<Option<RunRecord>, String> {
        let _guard = lock();
        let store: RunStore = read_json(&self.path)?;
        Ok(store.runs.into_iter().find(|r| r.id == run_id))
    }

    pub fn list(&self, status: Option<RunStatus>, limit: usize) -> Result<Vec<RunRecord>, String> {
        let _guard = lock();
        let store: RunStore = read_json(&self.path)?;
        let mut runs: Vec<RunRecord> = store
            .runs
            .into_iter()
            .filter(|r| status.map_or(true, |s| r.status == s))
            .collect();
        runs.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        runs.truncate(limit.clamp(1, 500));
        Ok(runs)
    }

    /// 保存已推进的 run（A06 条件更新）：run.revision 必须是读到
    /// 的版本，与落盘版本不一致说明有并发写者先行保存，直接拒绝
    /// 不覆盖（相同 seq 不同载荷的后写者在此被挡下）。成功后
    /// revision+1 并回写到传入 run，后续保存带新版本。
    pub fn save(&self, run: &mut RunRecord) -> Result<(), String> {
        let _guard = lock();
        let mut store: RunStore = read_json(&self.path)?;
        let slot = store
            .runs
            .iter_mut()
            .find(|r| r.id == run.id)
            .ok_or_else(|| format!("run 不存在：{}", run.id))?;
        if slot.revision != run.revision {
            return Err(format!(
                "run {} 版本冲突（读到 revision={}，落盘已是 {}），                 有并发写入先行保存，拒绝覆盖；请重新读取后再保存",
                run.id, run.revision, slot.revision
            ));
        }
        if run.next_seq < slot.next_seq {
            return Err(format!(
                "run {} 事件 seq 回退（{} < {}），拒绝保存",
                run.id, run.next_seq, slot.next_seq
            ));
        }
        // 事件 seq 唯一且单调（追加唯一约束，A06）
        let mut prev_seq = 0u64;
        for event in &run.events {
            if event.seq <= prev_seq {
                return Err(format!(
                    "run {} 事件 seq 不单调或重复（seq={}），拒绝保存",
                    run.id, event.seq
                ));
            }
            prev_seq = event.seq;
        }
        if slot.status != run.status && !slot.status.can_transition_to(run.status) {
            // 中间状态可能已在内存连续推进多次：只拒绝终态复活这类硬违规
            if slot.status.is_terminal() {
                return Err(format!(
                    "run {} 已终态 {}，不能迁移到 {}",
                    run.id,
                    slot.status.as_str(),
                    run.status.as_str()
                ));
            }
        }
        sanitize_run_for_disk(run);
        run.revision += 1;
        *slot = run.clone();
        write_json(&self.path, &store)
    }

    /// 原子认领执行（A06）：单锁内完成 waiting_approval->executing
    /// + expected_revision 条件 + 幂等执行 ID。同一 execution_id
    /// 重复提交返回 (已有 run, false) 不重复执行；不同执行 ID
    /// 抢同一 run 时后到者因状态/版本不符被拒绝。
    /// 返回 (run, 是否本次新认领)。
    pub fn claim_execution(
        &self,
        run_id: &str,
        expected_revision: u64,
        execution_id: &str,
        now_ms: i64,
    ) -> Result<(RunRecord, bool), String> {
        if execution_id.trim().is_empty() {
            return Err("execution_id 不能为空".to_string());
        }
        let _guard = lock();
        let mut store: RunStore = read_json(&self.path)?;
        let slot = store
            .runs
            .iter_mut()
            .find(|r| r.id == run_id)
            .ok_or_else(|| format!("run 不存在：{run_id}"))?;
        if slot.execution_id == execution_id
            && slot.status != RunStatus::WaitingApproval
        {
            return Ok((slot.clone(), false));
        }
        if slot.revision != expected_revision {
            return Err(format!(
                "run {run_id} 版本冲突（读到 revision={expected_revision}，                 落盘已是 {}），请重新读取确认后再执行",
                slot.revision
            ));
        }
        if slot.status != RunStatus::WaitingApproval {
            return Err(format!(
                "run 当前状态 {}，只有 waiting_approval 可执行计划",
                slot.status.as_str()
            ));
        }
        slot.execution_id = execution_id.to_string();
        slot.transition(RunStatus::Executing, now_ms, "开始执行计划（原子认领）")?;
        sanitize_run_for_disk(slot);
        slot.revision += 1;
        let claimed = slot.clone();
        write_json(&self.path, &store)?;
        Ok((claimed, true))
    }

    pub fn count_by_status(&self) -> Result<Vec<(String, usize)>, String> {
        let runs = self.list(None, 500)?;
        let mut counts: Vec<(String, usize)> = Vec::new();
        for run in runs {
            let key = run.status.as_str().to_string();
            if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == key) {
                entry.1 += 1;
            } else {
                counts.push((key, 1));
            }
        }
        Ok(counts)
    }
}

// ---------------------------------------------------------------- 知识库

/// 精选知识材料：已审核 runbook/脱敏事故/笔记。模型结论不自动入选，
/// verified 需人工确认；过期材料搜索时过滤（路线 5.5）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KnowledgeEntry {
    #[serde(default)]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub environment: String,
    /// runbook|incident|note|schema
    #[serde(default = "default_knowledge_source")]
    pub source: String,
    #[serde(default)]
    pub source_ref: String,
    #[serde(default = "default_knowledge_version")]
    pub version: u32,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
    /// 0 = 不过期
    #[serde(default)]
    pub expires_at_ms: i64,
}

fn default_knowledge_source() -> String {
    "note".to_string()
}
fn default_knowledge_version() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct KnowledgeStore {
    entries: Vec<KnowledgeEntry>,
}

#[derive(Debug, Clone)]
pub struct KnowledgeBase {
    path: PathBuf,
}

impl KnowledgeBase {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("ai-fusion").join("knowledge.json"),
        }
    }

    /// 新增或更新（同 id 更新并 version+1）。id 为空时由调用方先生成。
    pub fn add(&self, mut entry: KnowledgeEntry, now_ms: i64) -> Result<KnowledgeEntry, String> {
        if entry.title.trim().is_empty() {
            return Err("知识条目标题不能为空".to_string());
        }
        if entry.id.trim().is_empty() {
            return Err("知识条目 id 不能为空".to_string());
        }
        let _guard = lock();
        let mut store: KnowledgeStore = read_json(&self.path)?;
        if let Some(existing) = store.entries.iter_mut().find(|e| e.id == entry.id) {
            entry.version = existing.version + 1;
            entry.created_at_ms = existing.created_at_ms;
            entry.updated_at_ms = now_ms;
            *existing = entry.clone();
        } else {
            entry.version = 1;
            entry.created_at_ms = now_ms;
            entry.updated_at_ms = now_ms;
            store.entries.push(entry.clone());
        }
        write_json(&self.path, &store)?;
        Ok(entry)
    }

    pub fn remove(&self, id: &str) -> Result<bool, String> {
        let _guard = lock();
        let mut store: KnowledgeStore = read_json(&self.path)?;
        let before = store.entries.len();
        store.entries.retain(|e| e.id != id);
        let removed = store.entries.len() != before;
        if removed {
            write_json(&self.path, &store)?;
        }
        Ok(removed)
    }

    pub fn count(&self) -> Result<usize, String> {
        let _guard = lock();
        let store: KnowledgeStore = read_json(&self.path)?;
        Ok(store.entries.len())
    }

    /// 关键词检索：标题/标签权重高于正文；按项目/环境过滤，过期不返回。
    /// 空 query 返回最近更新的条目。
    pub fn search(
        &self,
        query: &str,
        project_id: &str,
        environment: &str,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<KnowledgeEntry>, String> {
        let _guard = lock();
        let store: KnowledgeStore = read_json(&self.path)?;
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let mut scored: Vec<(i64, KnowledgeEntry)> = store
            .entries
            .into_iter()
            .filter(|e| e.expires_at_ms == 0 || e.expires_at_ms > now_ms)
            .filter(|e| {
                project_id.is_empty() || e.project_id.is_empty() || e.project_id == project_id
            })
            .filter(|e| {
                environment.is_empty() || e.environment.is_empty() || e.environment == environment
            })
            .filter_map(|e| {
                if terms.is_empty() {
                    return Some((e.updated_at_ms / 1000, e));
                }
                let title = e.title.to_lowercase();
                let body = e.body.to_lowercase();
                let tags = e.tags.join(" ").to_lowercase();
                let mut score = 0i64;
                for term in &terms {
                    if title.contains(term.as_str()) {
                        score += 10;
                    }
                    if tags.contains(term.as_str()) {
                        score += 6;
                    }
                    if body.contains(term.as_str()) {
                        score += 2;
                    }
                }
                if score == 0 {
                    None
                } else {
                    if e.verified {
                        score += 3;
                    }
                    Some((score, e))
                }
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.updated_at_ms.cmp(&a.1.updated_at_ms)));
        scored.truncate(limit.clamp(1, 100));
        Ok(scored.into_iter().map(|(_, e)| e).collect())
    }
}

// ---------------------------------------------------------------- 用量账本

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UsageStore {
    records: Vec<UsageRecord>,
}

#[derive(Debug, Clone)]
pub struct UsageLedger {
    path: PathBuf,
}

impl UsageLedger {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("ai-fusion").join("usage.json"),
        }
    }

    pub fn append(&self, record: UsageRecord) -> Result<(), String> {
        let _guard = lock();
        let mut store: UsageStore = read_json(&self.path)?;
        store.records.push(record);
        if store.records.len() > 5000 {
            store.records.drain(..store.records.len() - 5000);
        }
        write_json(&self.path, &store)
    }

    pub fn records_since(&self, from_ms: i64) -> Result<Vec<UsageRecord>, String> {
        let _guard = lock();
        let store: UsageStore = read_json(&self.path)?;
        Ok(store
            .records
            .into_iter()
            .filter(|r| r.ts_ms >= from_ms)
            .collect())
    }

    /// (总 token, 调用次数, 按模型聚合)
    pub fn aggregate_since(
        &self,
        from_ms: i64,
    ) -> Result<(u64, usize, Vec<(String, u64, usize)>), String> {
        let records = self.records_since(from_ms)?;
        let total: u64 = records.iter().map(|r| r.total_tokens).sum();
        let calls = records.len();
        let mut by_model: Vec<(String, u64, usize)> = Vec::new();
        for r in records {
            if let Some(entry) = by_model.iter_mut().find(|(m, _, _)| *m == r.model_id) {
                entry.1 += r.total_tokens;
                entry.2 += 1;
            } else {
                by_model.push((r.model_id, r.total_tokens, 1));
            }
        }
        by_model.sort_by(|a, b| b.1.cmp(&a.1));
        Ok((total, calls, by_model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::types::ContextEnvelope;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-fusion-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn journal_persist_and_seq_guard() {
        let dir = temp_dir("journal");
        let journal = RunJournal::new(&dir);
        let mut run = RunRecord::new("r1", "诊断", ContextEnvelope::default(), 100);
        run = journal.create(run).unwrap();
        assert_eq!(run.revision, 1);
        assert!(journal.create(run.clone()).is_err());
        run.transition(RunStatus::Collecting, 101, "采集").unwrap();
        run.transition(RunStatus::Analyzing, 102, "分析").unwrap();
        journal.save(&mut run).unwrap();
        assert_eq!(run.revision, 2);
        let loaded = journal.get("r1").unwrap().unwrap();
        assert_eq!(loaded.status, RunStatus::Analyzing);
        assert_eq!(loaded.events.len(), 3);
        assert_eq!(loaded.events_after(1).len(), 2);
        // seq 回退拒绝（版本对齐时也挡）
        let mut stale = loaded.clone();
        stale.next_seq = 1;
        assert!(journal.save(&mut stale).is_err());
        assert_eq!(journal.list(Some(RunStatus::Analyzing), 10).unwrap().len(), 1);
        assert_eq!(journal.list(Some(RunStatus::Failed), 10).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_same_seq_writers_do_not_overwrite() {
        // A06 复现：两个读者从同一版本各追加一条 seq=2，
        // 先保存 A 成功，后保存 B 必须冲突拒绝，最终保留 A。
        let dir = temp_dir("concurrent");
        let journal = RunJournal::new(&dir);
        let run = journal
            .create(RunRecord::new("r1", "诊断", ContextEnvelope::default(), 100))
            .unwrap();
        let mut a = run.clone();
        let mut b = run.clone();
        a.append_event(101, "note", "A 的结果", serde_json::Value::Null);
        b.append_event(101, "note", "B 的结果", serde_json::Value::Null);
        assert_eq!(a.events[1].seq, b.events[1].seq);
        journal.save(&mut a).unwrap();
        let err = journal.save(&mut b).unwrap_err();
        assert!(err.contains("版本冲突"), "{err}");
        let loaded = journal.get("r1").unwrap().unwrap();
        assert_eq!(loaded.events.len(), 2);
        assert_eq!(loaded.events[1].message, "A 的结果");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_execution_is_atomic_and_idempotent() {
        let dir = temp_dir("claim");
        let journal = RunJournal::new(&dir);
        let mut run = journal
            .create(RunRecord::new("r1", "诊断", ContextEnvelope::default(), 100))
            .unwrap();
        run.transition(RunStatus::Collecting, 101, "采集").unwrap();
        run.transition(RunStatus::Analyzing, 102, "分析").unwrap();
        run.transition(RunStatus::WaitingApproval, 103, "等审批").unwrap();
        journal.save(&mut run).unwrap();
        // 双击：同一 execution_id 第二次不重复认领
        let (claimed, fresh) = journal
            .claim_execution("r1", run.revision, "exec-1", 104)
            .unwrap();
        assert!(fresh && claimed.status == RunStatus::Executing);
        let (again, fresh2) = journal
            .claim_execution("r1", run.revision, "exec-1", 105)
            .unwrap();
        assert!(!fresh2 && again.execution_id == "exec-1");
        // 另一窗口不同执行 ID 抢同一 run：拒绝
        assert!(journal
            .claim_execution("r1", claimed.revision, "exec-2", 106)
            .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capacity_prune_never_drops_active_runs() {
        let dir = temp_dir("capacity");
        let journal = RunJournal::new(&dir);
        for i in 0..501 {
            journal
                .create(RunRecord::new(
                    format!("active-{i}"),
                    "诊断",
                    ContextEnvelope::default(),
                    100 + i,
                ))
                .unwrap();
        }
        // 501 个活跃 run 全部保留（超限不丢活跃）
        assert_eq!(journal.list(None, 500).unwrap().len(), 500);
        assert!(journal.get("active-0").unwrap().is_some());
        assert!(journal.get("active-500").unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_sanitization_and_private_permissions() {
        // A07 合成标记：摘录/自由文本引用/密钥形态不落盘，文件 0600
        let dir = temp_dir("sanitize");
        let journal = RunJournal::new(&dir);
        let mut ctx = ContextEnvelope::default();
        ctx.selection.excerpt = Some("SELECT * FROM t WHERE token='SYNTHETIC_MARKER'".into());
        ctx.evidence_refs = vec![
            "incident:inc-1".into(),
            "报错摘要 SYNTHETIC_MARKER 自由文本".into(),
        ];
        let mut run = RunRecord::new("r1", "诊断", ctx, 100);
        run.evidence = vec![crate::orchestrator::types::Evidence::new(
            "e1", "audit", "failure", "失败 password=SYNTHETIC_MARKER",
            "detail token=SYNTHETIC_MARKER", 100,
        )];
        journal.create(run).unwrap();
        let text = std::fs::read_to_string(journal.path()).unwrap();
        assert!(!text.contains("SYNTHETIC_MARKER"), "{text}");
        assert!(text.contains("incident:inc-1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(journal.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{:o}", mode & 0o777);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn knowledge_search_filter_expire() {
        let dir = temp_dir("knowledge");
        let kb = KnowledgeBase::new(&dir);
        kb.add(
            KnowledgeEntry {
                id: "k1".into(),
                title: "慢 SQL 排查手册".into(),
                body: "先看 EXPLAIN 再查索引".into(),
                tags: vec!["sql".into()],
                project_id: "p1".into(),
                verified: true,
                ..Default::default()
            },
            100,
        )
        .unwrap();
        kb.add(
            KnowledgeEntry {
                id: "k2".into(),
                title: "过期材料".into(),
                body: "sql".into(),
                expires_at_ms: 50,
                ..Default::default()
            },
            100,
        )
        .unwrap();
        let hits = kb.search("sql", "p1", "", 10, 200).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "k1");
        // 项目不匹配过滤
        assert!(kb.search("sql", "p2", "", 10, 200).unwrap().is_empty()
            || kb.search("慢", "p2", "", 10, 200).unwrap().is_empty());
        // 更新 version+1
        let updated = kb
            .add(
                KnowledgeEntry {
                    id: "k1".into(),
                    title: "慢 SQL 排查手册 v2".into(),
                    ..Default::default()
                },
                300,
            )
            .unwrap();
        assert_eq!(updated.version, 2);
        assert!(kb.remove("k1").unwrap());
        assert_eq!(kb.count().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_aggregate() {
        let dir = temp_dir("usage");
        let ledger = UsageLedger::new(&dir);
        ledger
            .append(UsageRecord {
                ts_ms: 100,
                model_id: "m1".into(),
                total_tokens: 50,
                ..Default::default()
            })
            .unwrap();
        ledger
            .append(UsageRecord {
                ts_ms: 200,
                model_id: "m1".into(),
                total_tokens: 70,
                ..Default::default()
            })
            .unwrap();
        let (total, calls, by_model) = ledger.aggregate_since(150).unwrap();
        assert_eq!((total, calls), (70, 1));
        assert_eq!(by_model[0].0, "m1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
