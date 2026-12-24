//! R11 调度队列原子领取 + 防重入租约（SQLite 事务版）。
//!
//! 旧实现把排队项放在内存 Vec + 加密 KV 里：take 时先清持久化副本
//! 再逐项启动，崩溃窗口丢任务；active_count 取每状态最近 500 条再
//! 过滤，旧活跃记录会漏算；进程内互斥锁覆盖不了多实例。
//!
//! 本模块把三件事落到同一 SQLite 库的事务里：
//! - 排队项：一行一任务（schedule_id 主键即唯一约束），extra 加密存；
//!   领取 = BEGIN IMMEDIATE 内挑未领取/租约过期行并打 claim_token，
//!   启动成功才 ack 删除，崩溃后租约过期可重领（attempts 累计）。
//! - 启动领取：事务内先回收租约过期的 queued/running（原进程已死，
//!   写任务落 unknown、只读落 cancelled），再按 schedule_id COUNT
//!   活跃数，非 parallel 且已有活跃则拒绝领取；领取成功同事务插入
//!   queued 占位任务 + 租约行，多实例只有一个能领到。
//! - 心跳：执行期间周期续租；paused（等审批）不靠租约判活，永远
//!   计入活跃，审批等多久都不会被第二个运行挤掉。
use super::*;
use crate::audit::ensure_safety_tables;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedScheduleRun {
    /// 逐 occurrence 唯一 id（S17）：同任务不同 payload 各占一行不合并丢失。
    #[serde(default)] pub occurrence_id: String,
    pub schedule_id: String,
    pub trigger: String,
    pub extra: serde_json::Value,
    pub queued_at: i64,
    /// 本次领取令牌；ack/release 必须带它，防误删别人重领的行。
    pub claim_token: String,
    /// 累计领取次数（>1 说明上次领取后没 ack 就崩了/超时了）。
    pub attempts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleClaim {
    Claimed,
    /// 已有活跃运行（非 parallel 策略），本次未领取。
    ActiveExists(usize),
}

impl AssetStore {
    /// BEGIN IMMEDIATE 事务包裹：多实例下写锁串行化临界区，
    /// busy_timeout（open 时已设 5s）内等锁，超时报错不假装成功。
    /// 已在外层事务内时直接加入（外层须为 BEGIN IMMEDIATE，
    /// 本仓所有外层事务均如此），不嵌套 BEGIN。
    pub(crate) fn immediate_tx<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        ensure_safety_tables(&self.conn)?;
        if !self.conn.is_autocommit() {
            return f(&self.conn);
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(&self.conn) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// 活跃运行数：直接 COUNT，不再取最近 N 条过滤（旧实现 500 条
    /// 上限会把更旧的活跃记录漏掉，防重入失效）。
    pub fn task_active_count(&self, schedule_id: &str) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        // queued/running 且租约已过期 = 原进程已死，不算活跃
        // （否则排队项永远等一个不会结束的死运行）；paused 等
        // 审批永远算活跃。无租约行的旧记录保守算活跃。
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM task_records t WHERE t.schedule_id=?1 \
             AND (t.status='paused' OR (t.status IN ('queued','running') \
               AND NOT EXISTS (SELECT 1 FROM schedule_active_runs l \
                 WHERE l.run_id=t.id \
                   AND l.lease_until < CAST(strftime('%s','now') AS INTEGER))))",
            params![schedule_id], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }
    /// 每日配额计数：同样走 COUNT，不受列表上限影响。
    pub fn task_count_since(&self, schedule_id: &str, since: i64) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM task_records WHERE schedule_id=?1 \
             AND started_at>=?2 AND status<>'cancelled'",
            params![schedule_id, since], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }
    /// 状态原子转换（审批 paused->running 等）：只有当前状态等于
    /// from 才更新，多窗口/多实例重复点审批只有一个能成功。
    pub fn task_transition_status(&self, id: &str, from: TaskStatus,
        to: TaskStatus) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "UPDATE task_records SET status=?3 WHERE id=?1 AND status=?2",
            params![id, from.as_str(), to.as_str()])? > 0)
    }
    /// R10 带 owner/fencing 的状态转移：当前状态须等于 from，且
    /// owner 为空/本人/租约已过期才允许（旧 worker 不能抢审批）；
    /// 取消/未知是安全动作，任何窗口都可发起。
    pub fn task_transition_status_owned(&self, id: &str, from: TaskStatus,
        to: TaskStatus, owner: &str, now: i64) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "UPDATE task_records SET status=?3,owner_token=?4 \
             WHERE id=?1 AND status=?2 \
               AND (?3 IN ('cancelled','unknown') \
                 OR owner_token='' OR owner_token=?4 \
                 OR NOT EXISTS (SELECT 1 FROM schedule_active_runs \
                   WHERE run_id=task_records.id AND lease_until>=?5 \
                     AND owner_token<>?4))",
            params![id, from.as_str(), to.as_str(), owner, now])? > 0)
    }

    /// 入队（S17 逐 occurrence）：同任务不同 trigger/payload 各占一行，
    /// 不再合并丢弃（webhook 不同事件 payload 全部保留）；仅当已有
    /// 未领取行与本次 trigger+extra 完全相同时才合并返回 false。
    /// extra 加密落盘（webhook 载荷可能含敏感字段）。
    pub fn schedule_queue_enqueue(&self, schedule_id: &str, trigger: &str,
        extra: &serde_json::Value) -> Result<bool> {
        self.schedule_queue_enqueue_occurrence(schedule_id, trigger, extra)
            .map(|id| id.is_some())
    }
    /// 入队并返回 occurrence_id；与已有未领取行完全相同而合并时返回 None。
    pub fn schedule_queue_enqueue_occurrence(&self, schedule_id: &str,
        trigger: &str, extra: &serde_json::Value) -> Result<Option<String>> {
        ensure_safety_tables(&self.conn)?;
        let plain = serde_json::to_string(extra)?;
        // 相同 payload 判定须比明文（加密含随机 nonce，密文不可比）
        let mut stmt = self.conn.prepare(
            "SELECT extra_enc FROM schedule_queue \
             WHERE schedule_id=?1 AND trigger=?2 AND claim_token=''")?;
        let rows = stmt.query_map(params![schedule_id, trigger],
            |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        for enc in rows {
            if decrypt_with(&self.cipher, &enc).ok().as_deref() == Some(&plain) {
                return Ok(None); } }
        let occurrence_id = uuid::Uuid::new_v4().to_string();
        let enc = encrypt_with(&self.cipher, &plain)?;
        self.conn.execute(
            "INSERT INTO schedule_queue(occurrence_id,schedule_id,trigger,extra_enc,queued_at) \
             VALUES(?1,?2,?3,?4,?5)",
            params![occurrence_id, schedule_id, trigger, enc, now_secs()])?;
        Ok(Some(occurrence_id))
    }
    /// 原子领取至多 limit 项：事务内挑未领取或租约已过期的行，
    /// 打上本次 claim_token + 租约后才返回。领取后崩溃未 ack 的行
    /// 租约过期会被重领（attempts+1），不丢任务；ack 前绝不删行。
    /// extra 解密失败的行是毒丸：打死信标记不再反复阻塞其他任务。
    pub fn schedule_queue_claim(&self, limit: usize, lease_secs: i64,
        now: i64) -> Result<Vec<QueuedScheduleRun>> {
        let cipher = self.cipher.clone();
        self.immediate_tx(|conn| {
            let mut stmt = conn.prepare(
                "SELECT occurrence_id,schedule_id,trigger,extra_enc,queued_at,attempts \
                 FROM schedule_queue WHERE claim_token='' OR lease_until<?1 \
                 ORDER BY queued_at ASC, rowid ASC LIMIT ?2")?;
            let rows = stmt.query_map(
                params![now, limit.max(1) as i64],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?, r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?, r.get::<_, i64>(5)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            drop(stmt);
            let mut out = Vec::new();
            for (occurrence_id, id, trigger, enc, queued_at, attempts) in rows {
                let extra = decrypt_with(&cipher, &enc).ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok());
                let Some(extra) = extra else {
                    // 毒丸行：死信标记 + 远期租约，留库可查，不再重领
                    conn.execute(
                        "UPDATE schedule_queue SET claim_token='dead:decrypt',\
                         lease_until=?2,attempts=attempts+1 WHERE occurrence_id=?1",
                        params![occurrence_id, now + 365 * 86400])?;
                    continue;
                };
                let token = uuid::Uuid::new_v4().to_string();
                let changed = conn.execute(
                    "UPDATE schedule_queue SET claim_token=?2,claimed_at=?3,\
                     lease_until=?4,attempts=attempts+1 \
                     WHERE occurrence_id=?1 AND (claim_token='' OR lease_until<?3)",
                    params![occurrence_id, token, now, now + lease_secs.max(1)])?;
                if changed > 0 {
                    out.push(QueuedScheduleRun { occurrence_id, schedule_id: id,
                        trigger, extra, queued_at, claim_token: token,
                        attempts: attempts + 1 });
                }
            }
            Ok(out)
        })
    }
    /// 启动成功/明确丢弃后确认删除；令牌不符（已被别人重领）不删。
    /// 返回值可感知（S17）：true=确实删掉本 occurrence，false=令牌已失效，
    /// 调用方不应假装已确认。claim_token 全局唯一，只删对应一行。
    pub fn schedule_queue_ack(&self, schedule_id: &str, token: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "DELETE FROM schedule_queue WHERE schedule_id=?1 AND claim_token=?2",
            params![schedule_id, token])? > 0)
    }
    /// 按 occurrence_id 精确 ack（S17）。
    pub fn schedule_queue_ack_occurrence(&self, occurrence_id: &str,
        token: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "DELETE FROM schedule_queue WHERE occurrence_id=?1 AND claim_token=?2",
            params![occurrence_id, token])? > 0)
    }
    /// 领取后发现还不能跑（上次仍活跃）：立即释放回未领取状态，
    /// 不等租约过期。令牌不符不释放别人的领取，返回 false 可感知。
    pub fn schedule_queue_release(&self, schedule_id: &str, token: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "UPDATE schedule_queue SET claim_token='',lease_until=0 \
             WHERE schedule_id=?1 AND claim_token=?2",
            params![schedule_id, token])? > 0)
    }
    /// 按 occurrence_id 精确 release（S17）。
    pub fn schedule_queue_release_occurrence(&self, occurrence_id: &str,
        token: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "UPDATE schedule_queue SET claim_token='',lease_until=0 \
             WHERE occurrence_id=?1 AND claim_token=?2",
            params![occurrence_id, token])? > 0)
    }
    /// 禁用/删除任务清队（含已被领取但尚未 ack 的行；启动路径还会
    /// 复查 enabled，领取方随后 ack 只会无-op，不会误跑）。
    pub fn schedule_queue_purge(&self, schedule_id: &str) -> Result<usize> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "DELETE FROM schedule_queue WHERE schedule_id=?1",
            params![schedule_id])?)
    }
    /// 旧版 KV 排队项一次性迁移：同一事务内读加密 KV、入队、删 KV
    /// 行、打迁移标记，崩溃要么全成要么全不成，不会重复复活。
    pub fn schedule_queue_migrate_legacy(&self) -> Result<usize> {
        self.immediate_tx(|conn| {
            let done: i64 = conn.query_row(
                "SELECT COUNT(*) FROM meta WHERE key='schedule_queue_migrated'",
                [], |r| r.get(0)).unwrap_or(0);
            if done > 0 { return Ok(0); }
            let mut moved = 0usize;
            if let Some(state) = self.guard_state_get("schedule_pending_queue")? {
                if let Some(items) = state.value.get("items").and_then(|v| v.as_array()) {
                    for item in items {
                        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        if id.is_empty() { continue; }
                        let trigger = item.get("trigger").and_then(|v| v.as_str())
                            .unwrap_or("time");
                        let extra = item.get("extra").cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        let queued_at = item.get("queued_at")
                            .and_then(|v| v.as_i64()).unwrap_or_else(now_secs);
                        let enc = encrypt_with(&self.cipher,
                            &serde_json::to_string(&extra)?)?;
                        moved += conn.execute(
                            "INSERT OR IGNORE INTO schedule_queue\
                             (occurrence_id,schedule_id,trigger,extra_enc,queued_at) \
                             VALUES(?1,?2,?3,?4,?5)",
                            params![uuid::Uuid::new_v4().to_string(), id, trigger,
                                enc, queued_at])?;
                    }
                }
            }
            conn.execute("DELETE FROM settings WHERE key='guard:schedule_pending_queue'", [])?;
            conn.execute("DELETE FROM guard_state WHERE key='schedule_pending_queue'", [])?;
            conn.execute(
                "INSERT OR REPLACE INTO meta(key,value) \
                 VALUES('schedule_queue_migrated',?1)",
                params![now_secs().to_string()])?;
            Ok(moved)
        })
    }

    /// 原子启动领取：事务内回收死租约 -> COUNT 活跃 -> 插入 queued
    /// 占位 + 租约行。allow_parallel 时不查活跃直接领取（仍落租约，
    /// 供崩溃回收）。持久化任何一步失败整体回滚并报错，调用方必须
    /// 拒绝启动，不许无占位裸跑。
    pub fn schedule_try_claim_run(&self, task: &TaskRecord,
        allow_parallel: bool, owner: &str, lease_secs: i64,
        now: i64) -> Result<ScheduleClaim> {
        self.immediate_tx(|conn| {
            // 回收：queued/running 且租约已过期 = 原进程已死/强杀。
            // 写任务结果未知落 unknown，只读落 cancelled（同重启核对口径）。
            conn.execute(
                "UPDATE task_records SET \
                   status=CASE WHEN is_write<>0 THEN 'unknown' ELSE 'cancelled' END,\
                   finished_at=?2,\
                   error='运行进程已退出（租约过期），结果需核对，未自动重跑' \
                 WHERE schedule_id=?1 AND status IN ('queued','running') \
                   AND id IN (SELECT run_id FROM schedule_active_runs \
                              WHERE lease_until<?2)",
                params![task.schedule_id, now])?;
            conn.execute(
                "DELETE FROM schedule_active_runs WHERE lease_until<?1 \
                 AND run_id NOT IN (SELECT id FROM task_records \
                   WHERE status IN ('queued','running','paused'))",
                params![now])?;
            if !allow_parallel {
                let active: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM task_records WHERE schedule_id=?1 \
                     AND status IN ('queued','running','paused')",
                    params![task.schedule_id], |r| r.get(0))?;
                if active > 0 {
                    return Ok(ScheduleClaim::ActiveExists(active as usize));
                }
            }
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM task_records WHERE id=?1",
                params![task.id], |r| r.get(0))?;
            if exists > 0 {
                return Err(CoreError::Invalid(format!(
                    "运行记录 {} 已存在，拒绝重复领取", task.id)));
            }
            self.task_upsert(task.clone())?;
            conn.execute(
                "UPDATE task_records SET owner_token=?2 WHERE id=?1",
                params![task.id, owner])?;
            conn.execute(
                "INSERT INTO schedule_active_runs\
                 (run_id,schedule_id,owner_token,heartbeat_at,lease_until,created_at) \
                 VALUES(?1,?2,?3,?4,?5,?4)",
                params![task.id, task.schedule_id, owner, now,
                    now + lease_secs.max(1)])?;
            Ok(ScheduleClaim::Claimed)
        })
    }
    /// 心跳续租：自己持有或租约已过期才续；别人未过期的租约不抢。
    /// 审批恢复/重试等未走领取的路径靠它补登记租约。
    pub fn schedule_run_heartbeat(&self, run_id: &str, schedule_id: &str,
        owner: &str, lease_secs: i64, now: i64) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "INSERT INTO schedule_active_runs\
             (run_id,schedule_id,owner_token,heartbeat_at,lease_until,created_at) \
             VALUES(?1,?2,?3,?4,?5,?4) \
             ON CONFLICT(run_id) DO UPDATE SET owner_token=excluded.owner_token,\
               heartbeat_at=excluded.heartbeat_at,lease_until=excluded.lease_until \
             WHERE schedule_active_runs.owner_token=excluded.owner_token \
                OR schedule_active_runs.lease_until<?4",
            params![run_id, schedule_id, owner, now, now + lease_secs.max(1)])? > 0)
    }
    /// 运行结束释放租约（只删自己持有的）。返回是否确实删掉（S17 可感知：
    /// false 说明租约已被别人接管/已不存在，旧 worker 不应假装仍持有）。
    pub fn schedule_run_release_lease(&self, run_id: &str, owner: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "DELETE FROM schedule_active_runs WHERE run_id=?1 AND owner_token=?2",
            params![run_id, owner])? > 0)
    }
}


// ---------------- R10 occurrence 原子登记与崩溃恢复 ----------------
/// occurrence 登记结果：Claimed=本调用原子登记成功（slot+queue/
/// run stub 同事务）；AlreadyExists=同一 slot 已被登记（不重复
/// 派发）；ActiveExists=已有活跃运行，本 slot 未登记，调用方按
/// overlap 策略改登记 queued/skipped。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OccurrenceRegister {
    Claimed,
    AlreadyExists { status: String, run_id: String },
    ActiveExists(usize),
}
/// 崩溃恢复分类：redispatch=未派发可安全重派；unknown=已派发
/// 结果未知禁止自动重跑；finished=已结束只做状态收尾。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OccurrenceRecovery {
    pub schedule_id: String,
    pub scheduled_at: i64,
    pub run_id: String,
    pub action: String,
}

impl AssetStore {
    /// 旧 schedule_state.occurrences（加密 KV）一次性迁入
    /// schedule_occurrences 表：claimed/started 无 run stub 的
    /// 旧记录按 unknown 分类，绝不因迁移重跑。
    fn migrate_legacy_occurrences(&self) -> Result<()> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let done: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM meta WHERE key='occurrence_migration_v1'",
            [], |r| r.get(0)).unwrap_or(0);
        if done > 0 { return Ok(()); }
        let legacy = self.guard_state_get("schedule_state")?
            .map(|g| g.value).unwrap_or_else(|| serde_json::json!({}));
        self.immediate_tx(|_| {
            let done: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM meta \
                 WHERE key='occurrence_migration_v1'",
                [], |r| r.get(0)).unwrap_or(0);
            if done > 0 { return Ok(()); }
            if let Some(occ) = legacy.get("occurrences")
                .and_then(|v| v.as_object()) {
                for (schedule_id, entry) in occ {
                    let cursor = entry.get("cursor")
                        .and_then(|v| v.as_i64()).unwrap_or(0);
                    if cursor > 0 {
                        self.conn.execute(
                            "INSERT INTO schedule_occurrence_cursor\
                             (schedule_id,cursor) VALUES(?1,?2) \
                             ON CONFLICT(schedule_id) DO UPDATE SET \
                             cursor=MAX(cursor,excluded.cursor)",
                            params![schedule_id, cursor])?;
                    }
                    if let Some(slots) = entry.get("slots")
                        .and_then(|v| v.as_object()) {
                        for (slot, info) in slots {
                            let Ok(scheduled_at) = slot.parse::<i64>()
                            else { continue };
                            let status = info.get("status")
                                .and_then(|v| v.as_str()).unwrap_or("unknown");
                            let dispatch = match status {
                                "skipped" | "cancelled" => "finished",
                                "queued" => "not_dispatched",
                                _ => "unknown",
                            };
                            let at = info.get("at")
                                .and_then(|v| v.as_i64()).unwrap_or(0);
                            self.conn.execute(
                                "INSERT OR IGNORE INTO schedule_occurrences\
                                 (schedule_id,scheduled_at,status,run_id,\
                                  owner_token,dispatch_state,created_at,\
                                  updated_at) VALUES(?1,?2,?3,'','',?4,?5,?5)",
                                params![schedule_id, scheduled_at, status,
                                    dispatch, at])?;
                        }
                    }
                }
            }
            self.conn.execute(
                "INSERT OR REPLACE INTO meta(key,value) \
                 VALUES('occurrence_migration_v1',?1)",
                params![now_secs().to_string()])?;
            Ok(())
        })
    }
    pub fn occurrence_cursor(&self, schedule_id: &str) -> Result<i64> {
        self.migrate_legacy_occurrences()?;
        let cursor: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(cursor),0) FROM \
             schedule_occurrence_cursor WHERE schedule_id=?1",
            params![schedule_id], |r| r.get(0)).unwrap_or(0);
        let slot: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(scheduled_at),0) FROM \
             schedule_occurrences WHERE schedule_id=?1",
            params![schedule_id], |r| r.get(0)).unwrap_or(0);
        Ok(cursor.max(slot))
    }
    fn occurrence_prune_locked(&self, schedule_id: &str) -> Result<()> {
        // 有界保留最近 500 个已结束 slot；未结束永不裁剪，
        // 更旧的靠 cursor 挡住重算。
        self.conn.execute(
            "DELETE FROM schedule_occurrences WHERE schedule_id=?1 \
             AND status IN ('skipped','cancelled','completed','failed',\
                            'unknown','started') \
             AND scheduled_at NOT IN (SELECT scheduled_at FROM \
               schedule_occurrences WHERE schedule_id=?1 \
               ORDER BY scheduled_at DESC LIMIT 500)",
            params![schedule_id])?;
        Ok(())
    }
    /// 原子登记 occurrence：slot 唯一键、queue 行、run stub、
    /// 租约、cursor 在同一 BEGIN IMMEDIATE 事务内落库，进程在
    /// 任意点崩溃要么全有要么全无，不再「slot 已去重但无 run
    /// 永久漏跑」。status=claimed/queued/skipped/cancelled。
    #[allow(clippy::too_many_arguments)]
    pub fn occurrence_register(&self, schedule_id: &str,
        scheduled_at: i64, status: &str, task: Option<&TaskRecord>,
        queue: Option<(&str, &serde_json::Value)>, owner: &str,
        lease_secs: i64, allow_parallel: bool, now: i64)
        -> Result<OccurrenceRegister> {
        self.migrate_legacy_occurrences()?;
        let task = task.cloned();
        let queue = queue.map(|(t, e)| (t.to_string(), e.clone()));
        self.immediate_tx(|_| {
            let existing: Option<(String, String)> = self.conn.query_row(
                "SELECT status,run_id FROM schedule_occurrences \
                 WHERE schedule_id=?1 AND scheduled_at=?2",
                params![schedule_id, scheduled_at],
                |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            // queued/recoverable -> claimed 是合法推进（排队消费/
            // 崩溃恢复重派），其余已存在一律不重复登记。
            let advancing = matches!(&existing,
                Some((s, _)) if ((s == "queued" || s == "recoverable")
                        && status == "claimed")
                    || (s == "recoverable"
                        && matches!(status, "queued" | "cancelled"))
                    || (s == "queued" && status == "cancelled"));
            if let Some((old_status, old_run)) = &existing {
                if !advancing {
                    return Ok(OccurrenceRegister::AlreadyExists {
                        status: old_status.clone(),
                        run_id: old_run.clone() });
                }
            }
            if status == "claimed" && !allow_parallel {
                // 先回收死租约再数活跃（同 schedule_try_claim_run）
                self.conn.execute(
                    "UPDATE task_records SET \
                       status=CASE WHEN is_write<>0 THEN 'unknown' \
                                   ELSE 'cancelled' END,\
                       finished_at=?2,\
                       error='运行进程已退出（租约过期），结果需核对，未自动重跑' \
                     WHERE schedule_id=?1 AND status IN ('queued','running') \
                       AND id IN (SELECT run_id FROM schedule_active_runs \
                                  WHERE lease_until<?2) \
                       AND id<>?3",
                    params![schedule_id, now,
                        task.as_ref().map(|t| t.id.as_str()).unwrap_or("")])?;
                let active: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM task_records WHERE schedule_id=?1 \
                     AND status IN ('queued','running','paused') AND id<>?2",
                    params![schedule_id,
                        task.as_ref().map(|t| t.id.as_str()).unwrap_or("")],
                    |r| r.get(0))?;
                if active > 0 {
                    return Ok(OccurrenceRegister::ActiveExists(
                        active as usize));
                }
            }
            let run_id = task.as_ref().map(|t| t.id.clone())
                .unwrap_or_default();
            let dispatch = if matches!(status, "skipped" | "cancelled") {
                "finished"
            } else { "not_dispatched" };
            if advancing {
                let changed = self.conn.execute(
                    "UPDATE schedule_occurrences SET status=?6,\
                     run_id=?3,owner_token=?4,\
                     dispatch_state=?7,updated_at=?5 \
                     WHERE schedule_id=?1 AND scheduled_at=?2 \
                       AND status IN ('queued','recoverable')",
                    params![schedule_id, scheduled_at, run_id, owner, now,
                        status, dispatch])?;
                if changed != 1 {
                    let (s, r) = existing.unwrap_or_default();
                    return Ok(OccurrenceRegister::AlreadyExists {
                        status: s, run_id: r });
                }
            } else {
                self.conn.execute(
                    "INSERT INTO schedule_occurrences(schedule_id,\
                     scheduled_at,status,run_id,owner_token,dispatch_state,\
                     created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7)",
                    params![schedule_id, scheduled_at, status, run_id,
                        owner, dispatch, now])?;
            }
            if let Some((trigger, extra)) = &queue {
                // queue 行与 occurrence 同事务，确定性 occurrence_id
                // 防重复入队；extra 加密存。
                let enc = encrypt_with(&self.cipher,
                    &serde_json::to_string(extra)?)?;
                self.conn.execute(
                    "INSERT OR IGNORE INTO schedule_queue(occurrence_id,\
                     schedule_id,trigger,extra_enc,queued_at) \
                     VALUES(?1,?2,?3,?4,?5)",
                    params![format!("occ:{schedule_id}:{scheduled_at}"),
                        schedule_id, trigger, enc, now])?;
            }
            if let Some(task) = &task {
                self.task_upsert(task.clone())?;
                if status == "claimed" {
                    self.conn.execute(
                        "UPDATE task_records SET owner_token=?2 WHERE id=?1",
                        params![task.id, owner])?;
                    self.conn.execute(
                        "INSERT INTO schedule_active_runs(run_id,\
                         schedule_id,owner_token,heartbeat_at,lease_until,\
                         created_at) VALUES(?1,?2,?3,?4,?5,?4) \
                         ON CONFLICT(run_id) DO UPDATE SET \
                         owner_token=excluded.owner_token,\
                         heartbeat_at=excluded.heartbeat_at,\
                         lease_until=excluded.lease_until \
                         WHERE schedule_active_runs.owner_token=\
                                 excluded.owner_token \
                            OR schedule_active_runs.lease_until<?4",
                        params![task.id, schedule_id, owner, now,
                            now + lease_secs.max(1)])?;
                }
            }
            self.conn.execute(
                "INSERT INTO schedule_occurrence_cursor(schedule_id,cursor) \
                 VALUES(?1,?2) ON CONFLICT(schedule_id) DO UPDATE SET \
                 cursor=MAX(cursor,excluded.cursor)",
                params![schedule_id, scheduled_at])?;
            self.occurrence_prune_locked(schedule_id)?;
            Ok(OccurrenceRegister::Claimed)
        })
    }
    /// 条件状态转移：WHERE status IN (from) 且 owner 匹配才生效，
    /// 取消/未知等终态不被旧进程覆盖。返回是否真转移。
    pub fn occurrence_transition(&self, schedule_id: &str,
        scheduled_at: i64, from: &[&str], to_status: &str,
        dispatch_state: Option<&str>, owner: Option<&str>)
        -> Result<bool> {
        self.migrate_legacy_occurrences()?;
        if from.is_empty() { return Ok(false); }
        let placeholders = from.iter().map(|_| "?").collect::<Vec<_>>()
            .join(",");
        let mut sql = format!(
            "UPDATE schedule_occurrences SET status=?,updated_at=? \
             WHERE schedule_id=? AND scheduled_at=? \
               AND status IN ({placeholders})");
        let mut vals: Vec<rusqlite::types::Value> = vec![
            to_status.to_string().into(), now_secs().into(),
            schedule_id.to_string().into(), scheduled_at.into()];
        for f in from { vals.push(f.to_string().into()); }
        if let Some(d) = dispatch_state {
            sql = sql.replace("SET status=?,updated_at=?",
                "SET status=?,dispatch_state=?,updated_at=?");
            vals.insert(1, d.to_string().into());
        }
        if let Some(o) = owner {
            sql.push_str(" AND (owner_token='' OR owner_token=?)");
            vals.push(o.to_string().into());
        }
        Ok(self.conn.execute(&sql,
            rusqlite::params_from_iter(vals.iter()))? > 0)
    }
    /// 派发意图落盘：执行入口先把 not_dispatched -> dispatched
    /// （带 owner 条件），之后崩溃按 unknown 分类不自动重跑。
    pub fn occurrence_mark_dispatched(&self, run_id: &str, owner: &str)
        -> Result<bool> {
        self.migrate_legacy_occurrences()?;
        Ok(self.conn.execute(
            "UPDATE schedule_occurrences SET status='started',\
             dispatch_state='dispatched',updated_at=?3 \
             WHERE run_id=?1 AND dispatch_state='not_dispatched' \
               AND status IN ('claimed','recoverable') \
               AND (owner_token='' OR owner_token=?2)",
            params![run_id, owner, now_secs()])? > 0)
    }
    pub fn occurrence_finish(&self, run_id: &str, status: &str)
        -> Result<bool> {
        self.migrate_legacy_occurrences()?;
        Ok(self.conn.execute(
            "UPDATE schedule_occurrences SET status=?2,\
             dispatch_state='finished',updated_at=?3 \
             WHERE run_id=?1 \
               AND status IN ('claimed','started','queued','recoverable')",
            params![run_id, status, now_secs()])? > 0)
    }
    /// 崩溃恢复分类（每 tick/启动调用）：未派发且租约过期 ->
    /// recoverable 待重派；已派发且租约过期 -> unknown 且 stub
    /// 落 unknown/cancelled，禁止自动重跑；stub 已结束 -> 收尾。
    /// paused（等审批）与租约未过期一律不动。
    pub fn occurrence_recover(&self, now: i64)
        -> Result<Vec<OccurrenceRecovery>> {
        self.migrate_legacy_occurrences()?;
        self.immediate_tx(|_| {
            let rows: Vec<(String, i64, String, String, String,
                Option<String>, Option<i64>, Option<i64>)> = {
                let mut stmt = self.conn.prepare(
                    "SELECT o.schedule_id,o.scheduled_at,o.status,o.run_id,\
                     o.dispatch_state,t.status,t.is_write,l.lease_until \
                     FROM schedule_occurrences o \
                     LEFT JOIN task_records t ON t.id=o.run_id \
                     LEFT JOIN schedule_active_runs l ON l.run_id=o.run_id \
                     WHERE o.status IN ('claimed','started','recoverable')")?;
                let rows = stmt.query_map([], |r| Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?,
                    r.get(5)?, r.get(6)?, r.get(7)?)))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                rows
            };
            let mut out = Vec::new();
            for (schedule_id, scheduled_at, status, run_id, dispatch,
                 task_status, is_write, lease_until) in rows {
                let push = |out: &mut Vec<OccurrenceRecovery>, action: &str| {
                    out.push(OccurrenceRecovery {
                        schedule_id: schedule_id.clone(), scheduled_at,
                        run_id: run_id.clone(), action: action.into() });
                };
                if status == "recoverable" {
                    push(&mut out, "redispatch");
                    continue;
                }
                let Some(task_status) = task_status else {
                    // stub 缺失（旧数据/被删）：结果不可知，不重跑
                    self.conn.execute(
                        "UPDATE schedule_occurrences SET status='unknown',\
                         dispatch_state='unknown',updated_at=?3 \
                         WHERE schedule_id=?1 AND scheduled_at=?2 \
                           AND status IN ('claimed','started')",
                        params![schedule_id, scheduled_at, now])?;
                    push(&mut out, "unknown");
                    continue;
                };
                if task_status == "paused" { continue; }
                if matches!(task_status.as_str(),
                    "completed" | "partial" | "failed" | "cancelled") {
                    self.conn.execute(
                        "UPDATE schedule_occurrences SET status=?3,\
                         dispatch_state='finished',updated_at=?4 \
                         WHERE schedule_id=?1 AND scheduled_at=?2 \
                           AND status IN ('claimed','started')",
                        params![schedule_id, scheduled_at, task_status,
                            now])?;
                    push(&mut out, "finished");
                    continue;
                }
                if lease_until.map(|l| l >= now).unwrap_or(false) {
                    continue; // 持有者还活着
                }
                if dispatch == "not_dispatched"
                    && task_status == "queued" {
                    // 未派发：安全重派（同 stub 重新 claim）
                    self.conn.execute(
                        "UPDATE schedule_occurrences \
                         SET status='recoverable',owner_token='',\
                         updated_at=?3 \
                         WHERE schedule_id=?1 AND scheduled_at=?2 \
                           AND status='claimed' \
                           AND dispatch_state='not_dispatched'",
                        params![schedule_id, scheduled_at, now])?;
                    push(&mut out, "redispatch");
                } else {
                    // 已派发/状态含糊：外部效果未知，禁止自动重跑
                    self.conn.execute(
                        "UPDATE schedule_occurrences SET status='unknown',\
                         dispatch_state='unknown',updated_at=?3 \
                         WHERE schedule_id=?1 AND scheduled_at=?2 \
                           AND status IN ('claimed','started')",
                        params![schedule_id, scheduled_at, now])?;
                    self.conn.execute(
                        "UPDATE task_records SET status=?2,finished_at=?3,\
                         error='运行进程已退出，派发后结果未知，未自动重跑' \
                         WHERE id=?1 AND status IN ('queued','running')",
                        params![run_id,
                            if is_write.unwrap_or(0) != 0 {
                                "unknown" } else { "cancelled" },
                            now])?;
                    push(&mut out, "unknown");
                }
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp_store(tag: &str) -> (AssetStore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "lmdesk-r11-{tag}-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("assets.db");
        (AssetStore::open(&path, "r11-pw").unwrap(), path)
    }
    fn run_task(schedule_id: &str, status: TaskStatus) -> TaskRecord {
        let mut t = TaskRecord::new("pipeline", "r11");
        t.schedule_id = schedule_id.into();
        t.status = status;
        t
    }

    #[test]
    fn active_count_not_capped_by_recent_500() {
        // R11：600 条更新的其他任务活跃记录 + 1 条更旧的目标记录，
        // 旧实现取最近 500 条过滤会漏掉目标，COUNT 不会。
        let (store, path) = temp_store("cap");
        // 直插造数：逐条 task_upsert 会反复 ensure 表结构，太慢
        crate::audit::ensure_safety_tables(&store.conn).unwrap();
        store.conn.execute_batch(
            "INSERT INTO task_records(id,kind,status,started_at,schedule_id) \
             VALUES('old-target','pipeline','running',1,'target');").unwrap();
        let mut sql = String::from("BEGIN;");
        for i in 0..600 {
            sql.push_str(&format!(
                "INSERT INTO task_records(id,kind,status,started_at,schedule_id) \
                 VALUES('other-{i}','pipeline','running',{},'other');", 1_000 + i));
        }
        sql.push_str("COMMIT;");
        store.conn.execute_batch(&sql).unwrap();
        assert_eq!(store.task_active_count("target").unwrap(), 1);
        assert_eq!(store.task_active_count("other").unwrap(), 600);
        assert_eq!(store.task_count_since("other", 1_000).unwrap(), 600);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn queue_claim_ack_release_and_kill_reclaim() {
        let (store, path) = temp_store("queue");
        let now = now_secs();
        assert!(store.schedule_queue_enqueue("s1", "time",
            &serde_json::json!({ "k": 1 })).unwrap());
        // S17：同任务不同 payload 逐 occurrence 保留，不合并丢失；
        // 完全相同的 payload 才合并
        assert!(store.schedule_queue_enqueue("s1", "time",
            &serde_json::json!({ "k": 2 })).unwrap());
        assert!(!store.schedule_queue_enqueue("s1", "time",
            &serde_json::json!({ "k": 1 })).unwrap());
        // 先 ack 掉 k=2 那行，下面的租约流程只看 k=1
        let both = store.schedule_queue_claim(10, 60, now).unwrap();
        assert_eq!(both.len(), 2);
        let k2 = both.iter().find(|q| q.extra["k"] == 2).unwrap();
        assert!(store.schedule_queue_ack_occurrence(
            &k2.occurrence_id, &k2.claim_token).unwrap());
        let claimed: Vec<_> = both.into_iter()
            .filter(|q| q.extra["k"] == 1).collect();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].attempts, 1);
        // 租约内别人领不到
        assert!(store.schedule_queue_claim(10, 60, now + 10).unwrap().is_empty());
        // 领取后强杀（没 ack）：租约过期可重领，attempts 累计
        let reclaimed = store.schedule_queue_claim(10, 60, now + 61).unwrap();
        assert_eq!(reclaimed.len(), 1);
        assert_eq!(reclaimed[0].attempts, 2);
        // 旧令牌 ack 不掉新领取
        assert!(!store.schedule_queue_ack("s1", &claimed[0].claim_token).unwrap());
        // release 后立即可重领
        assert!(store.schedule_queue_release("s1", &reclaimed[0].claim_token).unwrap());
        let again = store.schedule_queue_claim(10, 60, now + 62).unwrap();
        assert_eq!(again.len(), 1);
        assert!(store.schedule_queue_ack("s1", &again[0].claim_token).unwrap());
        assert!(store.schedule_queue_claim(10, 60, now + 63).unwrap().is_empty());
        // purge（禁用/删除）
        assert!(store.schedule_queue_enqueue("s2", "time",
            &serde_json::json!({})).unwrap());
        assert_eq!(store.schedule_queue_purge("s2").unwrap(), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn two_connections_only_one_claims_queue_and_run() {
        // 两个连接 = 两个进程的 DB 锁语义：并发领取只有一个成功。
        let (store, path) = temp_store("race");
        let now = now_secs();
        store.schedule_queue_enqueue("s1", "time", &serde_json::json!({})).unwrap();
        let path2 = path.clone();
        let h = std::thread::spawn(move || {
            let other = AssetStore::open(&path2, "r11-pw").unwrap();
            other.schedule_queue_claim(10, 60, now).unwrap().len()
        });
        let mine = store.schedule_queue_claim(10, 60, now).unwrap().len();
        assert_eq!(mine + h.join().unwrap(), 1, "队列项只能被领一次");
        // 启动领取同样：两边同时 claim 同一 schedule，只有一个 Claimed
        let t1 = run_task("sched", TaskStatus::Queued);
        let t2 = run_task("sched", TaskStatus::Queued);
        let path3 = path.clone();
        let h2 = std::thread::spawn(move || {
            let other = AssetStore::open(&path3, "r11-pw").unwrap();
            other.schedule_try_claim_run(&t2, false, "proc-b", 120, now).unwrap()
        });
        let mine = store.schedule_try_claim_run(&t1, false, "proc-a", 120, now).unwrap();
        let theirs = h2.join().unwrap();
        let claimed = [mine, theirs].iter()
            .filter(|c| **c == ScheduleClaim::Claimed).count();
        assert_eq!(claimed, 1, "防重入领取只能一个成功: {mine:?} {theirs:?}");
        assert_eq!(store.task_active_count("sched").unwrap(), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn expired_lease_reconciled_and_paused_never_stolen() {
        let (store, path) = temp_store("lease");
        let now = now_secs();
        // 写任务领取后进程死掉：租约过期后新领取先把它落 unknown
        let mut dead = run_task("sched", TaskStatus::Queued);
        dead.is_write = true;
        assert_eq!(store.schedule_try_claim_run(&dead, false, "dead", 30, now - 100).unwrap(),
            ScheduleClaim::Claimed);
        assert_eq!(store.task_active_count("sched").unwrap(), 0,
            "死租约不算活跃，排队项不会被永久堵住");
        let next = run_task("sched", TaskStatus::Queued);
        assert_eq!(store.schedule_try_claim_run(&next, false, "alive", 30, now + 31).unwrap(),
            ScheduleClaim::Claimed, "死租约回收后可重新领取");
        assert_eq!(store.task_get(&dead.id).unwrap().unwrap().status,
            TaskStatus::Unknown);
        // paused 等审批：哪怕租约过期也不回收、不放行第二个
        let mut paused = run_task("sched2", TaskStatus::Paused);
        paused.is_write = true;
        store.task_upsert(paused.clone()).unwrap();
        store.schedule_run_heartbeat(&paused.id, "sched2", "old", 1, now).unwrap();
        let intruder = run_task("sched2", TaskStatus::Queued);
        assert!(matches!(
            store.schedule_try_claim_run(&intruder, false, "new", 30, now + 3600).unwrap(),
            ScheduleClaim::ActiveExists(1)));
        assert_eq!(store.task_get(&paused.id).unwrap().unwrap().status,
            TaskStatus::Paused);
        // parallel 策略可多领，但仍落租约
        let p1 = run_task("par", TaskStatus::Queued);
        let p2 = run_task("par", TaskStatus::Queued);
        assert_eq!(store.schedule_try_claim_run(&p1, true, "a", 30, now).unwrap(),
            ScheduleClaim::Claimed);
        assert_eq!(store.schedule_try_claim_run(&p2, true, "a", 30, now).unwrap(),
            ScheduleClaim::Claimed);
        assert_eq!(store.task_active_count("par").unwrap(), 2);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn old_queue_schema_migrates_keeping_rows() {
        // S17：旧库 schedule_id 主键表迁移为逐 occurrence，已有行不丢
        let (store, path) = temp_store("oldschema");
        crate::audit::ensure_safety_tables(&store.conn).unwrap();
        let enc = encrypt_with(&store.cipher, "{\"k\":9}").unwrap();
        store.conn.execute_batch(&format!(
            "DROP TABLE schedule_queue;
             CREATE TABLE schedule_queue(
               schedule_id TEXT PRIMARY KEY, trigger TEXT NOT NULL DEFAULT 'time',
               extra_enc TEXT NOT NULL DEFAULT '', queued_at INTEGER NOT NULL DEFAULT 0,
               claim_token TEXT NOT NULL DEFAULT '', claimed_at INTEGER NOT NULL DEFAULT 0,
               lease_until INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0);
             INSERT INTO schedule_queue(schedule_id,trigger,extra_enc,queued_at)
               VALUES('legacy','webhook','{enc}',123);")).unwrap();
        // 任一队列操作触发 ensure 迁移
        assert!(store.schedule_queue_enqueue("legacy", "webhook",
            &serde_json::json!({ "k": 10 })).unwrap());
        let claimed = store.schedule_queue_claim(10, 60, now_secs()).unwrap();
        assert_eq!(claimed.len(), 2);
        assert!(claimed.iter().any(|q| q.extra["k"] == 9));
        assert!(claimed.iter().any(|q| q.extra["k"] == 10));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn legacy_kv_queue_migrates_once() {
        let (store, path) = temp_store("migrate");
        store.guard_state_set("schedule_pending_queue", serde_json::json!({
            "items": [{ "id": "legacy-1", "trigger": "time",
                        "extra": { "a": 1 }, "queued_at": 123 }]
        }), None).unwrap();
        assert_eq!(store.schedule_queue_migrate_legacy().unwrap(), 1);
        // 第二次迁移无-op，ack 后不会从 KV 复活
        assert_eq!(store.schedule_queue_migrate_legacy().unwrap(), 0);
        let claimed = store.schedule_queue_claim(10, 60, now_secs()).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].schedule_id, "legacy-1");
        assert!(store.schedule_queue_ack("legacy-1", &claimed[0].claim_token).unwrap());
        assert_eq!(store.schedule_queue_migrate_legacy().unwrap(), 0);
        assert!(store.schedule_queue_claim(10, 60, now_secs()).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
